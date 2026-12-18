//! Structured release notes under `.kazix/notes/<slug>.json`.

use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::config::{BumpLevel, Config, directory_of};
use crate::versions::parse_semver;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind {
    Feature,
    Improvement,
    Fix,
    Internal,
}

impl NoteKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Feature => "feature",
            Self::Improvement => "improvement",
            Self::Fix => "fix",
            Self::Internal => "internal",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteDocument {
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub kind: NoteKind,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub changes: IndexMap<String, BumpLevel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drops: Vec<String>,
    #[serde(
        default,
        rename = "releaseAs",
        skip_serializing_if = "IndexMap::is_empty"
    )]
    pub release_as: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub name: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub kind: NoteKind,
    pub changes: IndexMap<String, BumpLevel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drops: Vec<String>,
    #[serde(
        default,
        rename = "releaseAs",
        skip_serializing_if = "IndexMap::is_empty"
    )]
    pub release_as: IndexMap<String, String>,
}

fn note_slug_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9]+(?:-[a-z0-9]+)*$").unwrap())
}

pub fn is_valid_note_slug(name: &str) -> bool {
    note_slug_regex().is_match(name)
}

pub fn note_name_of<'a>(config: &Config, path: &'a str) -> Option<&'a str> {
    let dir = directory_of(&config.notes);
    let rest = path.strip_prefix(&dir)?;
    let name = rest.strip_suffix(".json")?;
    if name.contains('/') || name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub fn note_path_of(config: &Config, name: &str) -> String {
    format!("{}{name}.json", directory_of(&config.notes))
}

pub fn parse_draft_note(path: &str, name: &str, text: &str) -> Result<Note, String> {
    if !is_valid_note_slug(name) {
        return Err(format!("{path}: a note's name is kebab-case"));
    }
    let doc: NoteDocument = serde_json::from_str(text).map_err(|err| format!("{path}: {err}"))?;
    if doc.summary.trim().is_empty() {
        return Err(format!("{path}: summary must not be empty"));
    }
    if doc.details.as_deref().is_some_and(|d| d.trim().is_empty()) {
        return Err(format!("{path}: details must not be empty when provided"));
    }
    for (pkg, ver) in &doc.release_as {
        parse_semver(ver).map_err(|err| format!("{path}: releaseAs.{pkg}: {err}"))?;
    }
    Ok(Note {
        name: name.to_owned(),
        summary: doc.summary,
        details: doc.details,
        kind: doc.kind,
        changes: doc.changes,
        drops: doc.drops,
        release_as: doc.release_as,
    })
}

pub fn parse_note(
    path: &str,
    name: &str,
    text: &str,
    config: Option<&Config>,
) -> Result<Note, String> {
    let draft = parse_draft_note(path, name, text)?;
    if draft.changes.is_empty() && draft.release_as.is_empty() {
        return Err(format!(
            "{path}: changes names no package: run kazix version"
        ));
    }
    if let Some(cfg) = config {
        let unknown: Vec<&str> = draft
            .changes
            .keys()
            .chain(draft.release_as.keys())
            .filter(|pkg| !cfg.packages.contains_key(pkg.as_str()))
            .map(String::as_str)
            .collect();
        if !unknown.is_empty() {
            return Err(format!(
                "{path}: changes names {}, which config does not configure",
                unknown.join(", ")
            ));
        }
    }
    Ok(draft)
}

pub fn serialize_note_doc(doc: &NoteDocument) -> Result<String, String> {
    let mut json = serde_json::to_string_pretty(doc)
        .map_err(|err| format!("failed to serialize note: {err}"))?;
    json.push('\n');
    Ok(json)
}

pub fn rewrite_note_changes(
    existing_text: &str,
    changes: &IndexMap<String, BumpLevel>,
) -> Result<String, String> {
    let mut fields: IndexMap<String, serde_json::Value> =
        serde_json::from_str(existing_text).map_err(|err| format!("invalid note JSON: {err}"))?;
    let val = serde_json::to_value(changes)
        .map_err(|err| format!("failed to serialize changes: {err}"))?;
    fields.insert("changes".to_owned(), val);
    let mut json = serde_json::to_string_pretty(&fields)
        .map_err(|err| format!("failed to serialize note: {err}"))?;
    json.push('\n');
    Ok(json)
}

pub fn rewrite_note_drops(existing_text: &str, drops: &[String]) -> Result<String, String> {
    let mut fields: IndexMap<String, serde_json::Value> =
        serde_json::from_str(existing_text).map_err(|err| format!("invalid note JSON: {err}"))?;
    let val =
        serde_json::to_value(drops).map_err(|err| format!("failed to serialize drops: {err}"))?;
    fields.insert("drops".to_owned(), val);
    let mut json = serde_json::to_string_pretty(&fields)
        .map_err(|err| format!("failed to serialize note: {err}"))?;
    json.push('\n');
    Ok(json)
}
