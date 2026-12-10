//! Lightweight, pure-Rust WASM-safe Mustache-subset template parser, validator, and renderer.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateValue {
    Text(String),
    Flag(bool),
    List(Vec<TemplateContext>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateContext {
    fields: BTreeMap<String, TemplateValue>,
}

impl TemplateContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields
            .insert(key.into(), TemplateValue::Text(value.into()));
        self
    }

    pub fn opt_text(mut self, key: impl Into<String>, value: Option<String>) -> Self {
        self.fields
            .insert(key.into(), TemplateValue::Text(value.unwrap_or_default()));
        self
    }

    pub fn flag(mut self, key: impl Into<String>, value: bool) -> Self {
        self.fields.insert(key.into(), TemplateValue::Flag(value));
        self
    }

    pub fn list(mut self, key: impl Into<String>, items: Vec<TemplateContext>) -> Self {
        self.fields.insert(key.into(), TemplateValue::List(items));
        self
    }

    fn get(&self, key: &str) -> Option<&TemplateValue> {
        self.fields.get(key)
    }
}

pub struct TemplateSchema {
    pub scalars: &'static [&'static str],
    pub flags: &'static [&'static str],
    pub lists: &'static [(&'static str, &'static TemplateSchema)],
}

impl TemplateSchema {
    fn has_scalar(&self, name: &str) -> bool {
        self.scalars.contains(&name)
    }

    fn has_flag(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }

    fn list_child(&self, name: &str) -> Option<&'static TemplateSchema> {
        self.lists
            .iter()
            .find_map(|(k, child)| (*k == name).then_some(*child))
    }

    fn allowed_names(&self) -> Vec<&'static str> {
        let mut names =
            Vec::with_capacity(self.scalars.len() + self.flags.len() + self.lists.len());
        names.extend_from_slice(self.scalars);
        names.extend_from_slice(self.flags);
        names.extend(self.lists.iter().map(|(k, _)| *k));
        names
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Text(String),
    Var(String),
    SectionOpen(String),
    InvertedOpen(String),
    SectionClose(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Text(String),
    Var(String),
    Section {
        name: String,
        inverted: bool,
        body: Vec<Node>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledTemplate {
    nodes: Vec<Node>,
}

fn is_valid_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn tokenize(source: &str) -> Result<Vec<Token>, String> {
    let normalized = source.replace("\r\n", "\n");
    let mut raw: Vec<(Token, bool)> = Vec::new();
    let mut rest = normalized.as_str();

    while !rest.is_empty() {
        if let Some(open_idx) = rest.find("{{") {
            let before = &rest[..open_idx];
            if before.contains("}}") {
                return Err("unexpected closing `}}` without matching `{{`".to_owned());
            }
            if !before.is_empty() {
                raw.push((Token::Text(before.to_owned()), false));
            }
            let after_open = &rest[open_idx + 2..];
            let Some(close_idx) = after_open.find("}}") else {
                return Err("unclosed template tag `{{`".to_owned());
            };
            let inner = after_open[..close_idx].trim();
            if inner.is_empty() {
                return Err("empty template tag `{{}}`".to_owned());
            }
            if inner.contains("{{") {
                return Err(format!(
                    "nested `{{{{` inside template tag `{{{{{inner}}}}}`"
                ));
            }
            let (token, is_section_tag) = if let Some(name) = inner.strip_prefix('#') {
                let name = name.trim();
                if !is_valid_ident(name) {
                    return Err(format!(
                        "invalid section name `{name}` in `{{{{#{name}}}}}`"
                    ));
                }
                (Token::SectionOpen(name.to_owned()), true)
            } else if let Some(name) = inner.strip_prefix('^') {
                let name = name.trim();
                if !is_valid_ident(name) {
                    return Err(format!(
                        "invalid inverted section name `{name}` in `{{{{^{name}}}}}`"
                    ));
                }
                (Token::InvertedOpen(name.to_owned()), true)
            } else if let Some(name) = inner.strip_prefix('/') {
                let name = name.trim();
                if !is_valid_ident(name) {
                    return Err(format!(
                        "invalid closing section name `{name}` in `{{{{/{name}}}}}`"
                    ));
                }
                (Token::SectionClose(name.to_owned()), true)
            } else {
                if !is_valid_ident(inner) {
                    return Err(format!("invalid placeholder name `{inner}`"));
                }
                (Token::Var(inner.to_owned()), false)
            };
            raw.push((token, is_section_tag));
            rest = &after_open[close_idx + 2..];
        } else {
            if rest.contains("}}") {
                return Err("unexpected closing `}}` without matching `{{`".to_owned());
            }
            raw.push((Token::Text(rest.to_owned()), false));
            break;
        }
    }

    strip_standalone_section_lines(&mut raw);
    Ok(raw.into_iter().map(|(tok, _)| tok).collect())
}

fn strip_standalone_section_lines(tokens: &mut Vec<(Token, bool)>) {
    let mut i = 0;
    while i < tokens.len() {
        if !tokens[i].1 {
            i += 1;
            continue;
        }
        let line_start_ok = if i == 0 {
            true
        } else {
            match &tokens[i - 1].0 {
                Token::Text(text) => match text.rfind('\n') {
                    Some(pos) => text[pos + 1..].chars().all(|c| c == ' ' || c == '\t'),
                    None => text.chars().all(|c| c == ' ' || c == '\t'),
                },
                _ => false,
            }
        };
        let line_end_ok = if i + 1 >= tokens.len() {
            true
        } else {
            match &tokens[i + 1].0 {
                Token::Text(text) => match text.find('\n') {
                    Some(pos) => text[..pos].chars().all(|c| c == ' ' || c == '\t'),
                    None => text.chars().all(|c| c == ' ' || c == '\t'),
                },
                _ => false,
            }
        };

        if line_start_ok && line_end_ok {
            if i > 0
                && let Token::Text(ref mut prev) = tokens[i - 1].0
            {
                match prev.rfind('\n') {
                    Some(pos) => prev.truncate(pos + 1),
                    None => prev.clear(),
                }
            }
            if i + 1 < tokens.len()
                && let Token::Text(ref mut next) = tokens[i + 1].0
            {
                match next.find('\n') {
                    Some(pos) => {
                        next.drain(..=pos);
                    }
                    None => next.clear(),
                }
            }
        }
        i += 1;
    }
    tokens.retain(|(tok, _)| !matches!(tok, Token::Text(t) if t.is_empty()));
}

fn parse_nodes(
    tokens: &[Token],
    index: &mut usize,
    open_section: Option<&str>,
) -> Result<Vec<Node>, String> {
    let mut nodes = Vec::new();
    while *index < tokens.len() {
        match &tokens[*index] {
            Token::Text(text) => {
                nodes.push(Node::Text(text.clone()));
                *index += 1;
            }
            Token::Var(name) => {
                nodes.push(Node::Var(name.clone()));
                *index += 1;
            }
            Token::SectionOpen(name) => {
                let section_name = name.clone();
                *index += 1;
                let body = parse_nodes(tokens, index, Some(&section_name))?;
                nodes.push(Node::Section {
                    name: section_name,
                    inverted: false,
                    body,
                });
            }
            Token::InvertedOpen(name) => {
                let section_name = name.clone();
                *index += 1;
                let body = parse_nodes(tokens, index, Some(&section_name))?;
                nodes.push(Node::Section {
                    name: section_name,
                    inverted: true,
                    body,
                });
            }
            Token::SectionClose(name) => {
                *index += 1;
                match open_section {
                    Some(expected) if expected == name => return Ok(nodes),
                    Some(expected) => {
                        return Err(format!(
                            "mismatched closing tag `{{{{/{name}}}}}` for open section `{{{{#{expected}}}}}`"
                        ));
                    }
                    None => {
                        return Err(format!(
                            "unexpected closing tag `{{{{/{name}}}}}` without matching open section"
                        ));
                    }
                }
            }
        }
    }
    if let Some(expected) = open_section {
        return Err(format!(
            "unclosed section `{{{{#{expected}}}}}` (missing `{{{{/{expected}}}}}`)"
        ));
    }
    Ok(nodes)
}

fn validate_nodes(nodes: &[Node], scopes: &[&TemplateSchema]) -> Result<(), String> {
    for node in nodes {
        match node {
            Node::Text(_) => {}
            Node::Var(name) => {
                let known_scalar = scopes.iter().rev().any(|s| s.has_scalar(name));
                if !known_scalar {
                    let is_section_only = scopes
                        .iter()
                        .rev()
                        .any(|s| s.has_flag(name) || s.list_child(name).is_some());
                    if is_section_only {
                        return Err(format!(
                            "`{{{{{name}}}}}` is a section, not a scalar value; use `{{{{#{name}}}}}...{{{{/{name}}}}}`"
                        ));
                    }
                    return Err(format!(
                        "unknown template placeholder `{{{{{name}}}}}` (allowed: {})",
                        allowed_in_scopes(scopes)
                    ));
                }
            }
            Node::Section {
                name,
                inverted,
                body,
            } => {
                let mut child_scope: Option<&TemplateSchema> = None;
                let mut found = false;
                for scope in scopes.iter().rev() {
                    if let Some(child) = scope.list_child(name) {
                        found = true;
                        if !*inverted {
                            child_scope = Some(child);
                        }
                        break;
                    }
                    if scope.has_scalar(name) || scope.has_flag(name) {
                        found = true;
                        break;
                    }
                }
                if !found {
                    let sigil = if *inverted { "^" } else { "#" };
                    return Err(format!(
                        "unknown template section `{{{{{sigil}{name}}}}}` (allowed: {})",
                        allowed_in_scopes(scopes)
                    ));
                }
                let mut next_scopes = scopes.to_vec();
                if let Some(child) = child_scope {
                    next_scopes.push(child);
                }
                validate_nodes(body, &next_scopes)?;
            }
        }
    }
    Ok(())
}

fn allowed_in_scopes(scopes: &[&TemplateSchema]) -> String {
    let mut names = Vec::new();
    for scope in scopes {
        for name in scope.allowed_names() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names.join(", ")
}

fn lookup<'a>(scopes: &[&'a TemplateContext], name: &str) -> Option<&'a TemplateValue> {
    scopes.iter().rev().find_map(|ctx| ctx.get(name))
}

fn is_truthy(value: Option<&TemplateValue>) -> bool {
    match value {
        Some(TemplateValue::Text(s)) => !s.is_empty(),
        Some(TemplateValue::Flag(b)) => *b,
        Some(TemplateValue::List(items)) => !items.is_empty(),
        None => false,
    }
}

fn render_nodes(nodes: &[Node], scopes: &[&TemplateContext], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Var(name) => {
                if let Some(TemplateValue::Text(text)) = lookup(scopes, name) {
                    out.push_str(text);
                }
            }
            Node::Section {
                name,
                inverted,
                body,
            } => {
                let value = lookup(scopes, name);
                if *inverted {
                    if !is_truthy(value) {
                        render_nodes(body, scopes, out);
                    }
                } else {
                    match value {
                        Some(TemplateValue::List(items)) => {
                            for item in items {
                                let mut next = scopes.to_vec();
                                next.push(item);
                                render_nodes(body, &next, out);
                            }
                        }
                        other if is_truthy(other) => {
                            render_nodes(body, scopes, out);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

impl CompiledTemplate {
    pub fn compile(source: &str, schema: &TemplateSchema) -> Result<Self, String> {
        if source.trim().is_empty() {
            return Err("template must not be empty".to_owned());
        }
        let tokens = tokenize(source)?;
        let mut idx = 0;
        let nodes = parse_nodes(&tokens, &mut idx, None)?;
        validate_nodes(&nodes, &[schema])?;
        Ok(Self { nodes })
    }

    pub fn render(&self, context: &TemplateContext) -> String {
        let mut out = String::new();
        render_nodes(&self.nodes, &[context], &mut out);
        out
    }
}
