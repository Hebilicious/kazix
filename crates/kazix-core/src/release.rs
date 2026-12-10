//! Release markdown parser, translation verification, anti-copy-paste guard, and GitHub body renderer.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use indexmap::IndexMap;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use regex::Regex;
use saphyr::{LoadableYamlNode, Scalar, Yaml};
use sha2::{Digest, Sha256};

use crate::blocks::{ReleaseBlock, ReleaseSpan, compare_versions, release_area_of};
use crate::changelog::is_unversioned_only_note;
use crate::config::{Config, directory_of};
use crate::notes::Note;

pub const RELEASE_FILE_NAME: &str = "release.md";
const COPIED_SENTENCE_WORDS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub package: Option<String>,
    pub version: String,
    pub date: String,
    pub title: String,
    pub notes: Vec<String>,
    pub body: String,
    pub blocks: Vec<ReleaseBlock>,
    pub media: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Translation {
    pub release: Release,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslatedRelease {
    pub source: Release,
    pub translations: IndexMap<String, Release>,
}

#[derive(Debug, Clone, Default)]
pub struct TranslationCheck {
    pub problems: Vec<String>,
    pub release: Option<TranslatedRelease>,
}

fn date_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap())
}

fn image_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w.-]+\.(png|jpe?g|webp)$").unwrap())
}

fn video_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[\w.-]+\.webm$").unwrap())
}

fn film_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^https://[^\s?#]+\.mp4$").unwrap())
}

fn html_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<[a-z/!]").unwrap())
}

fn translation_file_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^release\.([^/]+)\.md$").unwrap())
}

fn fallback_of(clip: &str) -> String {
    clip.strip_suffix(".webm")
        .map(|stem| format!("{stem}.mp4"))
        .unwrap_or_else(|| clip.to_owned())
}

pub fn release_dir_of(config: &Config, package: Option<&str>, version: &str) -> String {
    let base = directory_of(&config.releases);
    match package {
        Some(pkg)
            if !config.is_single_release() && config.release.package.as_deref() != Some(pkg) =>
        {
            format!("{base}{pkg}/{version}/")
        }
        _ => format!("{base}{version}/"),
    }
}

pub fn release_path_of(config: &Config, version: &str) -> String {
    release_path_for(config, None, version)
}

pub fn release_path_for(config: &Config, package: Option<&str>, version: &str) -> String {
    format!(
        "{}{RELEASE_FILE_NAME}",
        release_dir_of(config, package, version)
    )
}

pub fn release_location_of(config: &Config, path: &str) -> Option<(Option<String>, String)> {
    let dir = directory_of(&config.releases);
    let suffix = format!("/{RELEASE_FILE_NAME}");
    let middle = path.strip_prefix(&dir)?.strip_suffix(&suffix)?;
    if middle.is_empty() {
        return None;
    }
    if let Some((pkg, ver)) = middle.split_once('/') {
        if ver.contains('/') || ver.is_empty() || config.is_single_release() {
            return None;
        }
        if config.packages.contains_key(pkg) {
            return Some((Some(pkg.to_owned()), ver.to_owned()));
        }
        return None;
    }
    Some((None, middle.to_owned()))
}

pub fn release_version_of(config: &Config, path: &str) -> Option<String> {
    release_location_of(config, path).map(|(_, ver)| ver)
}

pub fn translation_file_name_of(tag: &str) -> String {
    format!("release.{tag}.md")
}

pub fn translation_tag_of(file: &str) -> Option<String> {
    translation_file_regex()
        .captures(file)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_owned())
}

pub fn is_release_document(file: &str) -> bool {
    file == RELEASE_FILE_NAME || translation_tag_of(file).is_some()
}

pub fn languages_due_at(config: &Config, version: &str) -> Vec<String> {
    config
        .release
        .languages
        .iter()
        .filter(|lang| !compare_versions(version, &lang.since).is_lt())
        .map(|lang| lang.tag.clone())
        .collect()
}

pub fn is_valid_release_date(date: &str) -> bool {
    date_regex().is_match(date)
}

fn yaml_safe_scalar(value: &str) -> String {
    let is_safe_plain = !value.is_empty()
        && !value.contains('\n')
        && !value.contains('\r')
        && value.trim() == value
        && matches!(
            Yaml::load_from_str(value).as_deref(),
            Ok([Yaml::Value(Scalar::String(parsed))]) if parsed.as_ref() == value
        );
    if is_safe_plain {
        value.to_owned()
    } else {
        serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
    }
}

pub fn render_release_shell(version: &str, date: &str, notes: &[String]) -> Result<String, String> {
    if version.trim().is_empty() || version.contains('\n') || version.contains('\r') {
        return Err("version must be a non-empty single-line string".to_owned());
    }
    if !is_valid_release_date(date) {
        return Err("date must be YYYY-MM-DD".to_owned());
    }
    let mut out = format!(
        "---\nversion: {}\ndate: {}\ntitle: \"\"\n",
        yaml_safe_scalar(version),
        yaml_safe_scalar(date),
    );
    if notes.is_empty() {
        out.push_str("notes: []\n---\n");
    } else {
        out.push_str("notes:\n");
        for note in notes {
            out.push_str(&format!("  - {}\n", yaml_safe_scalar(note)));
        }
        out.push_str("---\n");
    }
    Ok(out)
}

pub fn render_translation_shell(version: &str, source_fingerprint: &str) -> Result<String, String> {
    if version.trim().is_empty() || version.contains('\n') || version.contains('\r') {
        return Err("version must be a non-empty single-line string".to_owned());
    }
    if source_fingerprint.trim().is_empty()
        || source_fingerprint.contains('\n')
        || source_fingerprint.contains('\r')
    {
        return Err("source fingerprint must be a non-empty single-line string".to_owned());
    }
    let quoted_source = serde_json::to_string(source_fingerprint)
        .unwrap_or_else(|_| format!("\"{source_fingerprint}\""));
    Ok(format!(
        "---\nversion: {}\ntitle: \"\"\nsource: {quoted_source}\n---\n",
        yaml_safe_scalar(version),
    ))
}

pub fn expected_authored_notes<'a>(
    config: &Config,
    notes: &'a [Note],
    package: &str,
    is_carrier: bool,
) -> Vec<&'a Note> {
    if config.is_single_release() {
        notes.iter().collect()
    } else {
        notes
            .iter()
            .filter(|n| {
                n.changes.contains_key(package)
                    || n.release_as.contains_key(package)
                    || (is_carrier && is_unversioned_only_note(config, n))
            })
            .collect()
    }
}

pub fn source_fingerprint_of(source: &Release) -> String {
    let input = format!("{}\n\n{}", source.title, source.body);
    let digest = Sha256::digest(input.as_bytes());
    hex::encode(digest)[..12].to_owned()
}

fn split_front_matter(text: &str) -> Result<(&str, &str), String> {
    if !text.starts_with("---\n") {
        return Err("it opens with --- front matter ---".to_owned());
    }
    let after_open = &text[4..];
    if let Some(close_idx) = after_open.find("\n---\n") {
        let yaml = &after_open[..close_idx];
        let body = after_open[close_idx + 5..].trim();
        Ok((yaml, body))
    } else if let Some(yaml) = after_open.strip_suffix("\n---") {
        Ok((yaml, ""))
    } else {
        Err("it opens with --- front matter ---".to_owned())
    }
}

fn yaml_non_empty_string(node: &Yaml<'_>) -> Option<String> {
    match node {
        Yaml::Value(Scalar::String(s)) if !s.trim().is_empty() => Some(s.to_string()),
        Yaml::Value(Scalar::Integer(i)) => Some(i.to_string()),
        _ => None,
    }
}

fn yaml_string_array(node: &Yaml<'_>) -> Option<Vec<String>> {
    let seq = node.as_sequence()?;
    let mut out = Vec::with_capacity(seq.len());
    for item in seq {
        out.push(yaml_non_empty_string(item)?);
    }
    Some(out)
}

fn parse_yaml_mapping<T>(
    yaml_str: &str,
    allowed: &[&str],
    fields_msg: &str,
    build: impl FnOnce(&IndexMap<&str, &Yaml<'_>>) -> Result<T, String>,
) -> Result<T, String> {
    let docs = Yaml::load_from_str(yaml_str)
        .map_err(|err| format!("its front matter is not YAML: {err}"))?;
    if docs.len() != 1 {
        return Err(format!("its front matter takes {fields_msg}"));
    }
    let Some(mapping) = docs[0].as_mapping() else {
        return Err(format!("its front matter takes {fields_msg}"));
    };
    let mut map: IndexMap<&str, &Yaml<'_>> = IndexMap::new();
    for (k, v) in mapping {
        let Some(key) = k.as_str() else {
            return Err(format!("its front matter takes {fields_msg}"));
        };
        if !allowed.contains(&key) || map.contains_key(key) {
            return Err(format!("its front matter takes {fields_msg}"));
        }
        map.insert(key, v);
    }
    if map.len() != allowed.len() {
        return Err(format!("its front matter takes {fields_msg}"));
    }
    build(&map)
}

struct SourceFrontMatter {
    version: String,
    date: String,
    title: String,
    notes: Vec<String>,
}

struct TranslationFrontMatter {
    version: String,
    title: String,
    source: String,
}

fn parse_source_front_matter(text: &str) -> Result<(SourceFrontMatter, String), String> {
    let normalized = text.replace("\r\n", "\n");
    let (yaml_str, body) = split_front_matter(&normalized)?;
    let fields = "version, date, title and notes";
    let front = parse_yaml_mapping(
        yaml_str,
        &["version", "date", "title", "notes"],
        fields,
        |map| {
            let version = yaml_non_empty_string(map["version"])
                .ok_or_else(|| format!("its front matter takes {fields}"))?;
            let date = yaml_non_empty_string(map["date"])
                .ok_or_else(|| format!("its front matter takes {fields}"))?;
            let title = yaml_non_empty_string(map["title"])
                .ok_or_else(|| format!("its front matter takes {fields}"))?;
            let notes = yaml_string_array(map["notes"])
                .ok_or_else(|| format!("its front matter takes {fields}"))?;
            Ok(SourceFrontMatter {
                version,
                date,
                title,
                notes,
            })
        },
    )?;
    if body.is_empty() {
        return Err("it says nothing".to_owned());
    }
    Ok((front, body.to_owned()))
}

fn parse_translation_front_matter(text: &str) -> Result<(TranslationFrontMatter, String), String> {
    let normalized = text.replace("\r\n", "\n");
    let (yaml_str, body) = split_front_matter(&normalized)?;
    let fields = "version, title and source";
    let front = parse_yaml_mapping(yaml_str, &["version", "title", "source"], fields, |map| {
        let version = yaml_non_empty_string(map["version"])
            .ok_or_else(|| format!("its front matter takes {fields}"))?;
        let title = yaml_non_empty_string(map["title"])
            .ok_or_else(|| format!("its front matter takes {fields}"))?;
        let source = yaml_non_empty_string(map["source"])
            .ok_or_else(|| format!("its front matter takes {fields}"))?;
        Ok(TranslationFrontMatter {
            version,
            title,
            source,
        })
    })?;
    if body.is_empty() {
        return Err("it says nothing".to_owned());
    }
    Ok((front, body.to_owned()))
}

#[derive(Clone, PartialEq, Eq)]
struct Marks {
    strong: bool,
    emphasis: bool,
    code: bool,
    href: Option<String>,
}

fn push_span(spans: &mut Vec<ReleaseSpan>, text: &str, marks: &Marks) {
    if text.is_empty() {
        return;
    }
    if !marks.code
        && let Some(last) = spans.last_mut()
        && last.strong == marks.strong
        && last.emphasis == marks.emphasis
        && !last.code
        && last.href == marks.href
    {
        last.text.push_str(text);
        return;
    }
    spans.push(ReleaseSpan {
        text: text.to_owned(),
        strong: marks.strong,
        emphasis: marks.emphasis,
        code: marks.code,
        href: marks.href.clone(),
    });
}

fn spans_of(events: &[Event<'_>]) -> Result<Vec<ReleaseSpan>, String> {
    let mut spans = Vec::new();
    let mut strong_depth = 0usize;
    let mut emphasis_depth = 0usize;
    let mut href: Option<String> = None;

    for ev in events {
        match ev {
            Event::Start(Tag::Strong) => strong_depth += 1,
            Event::End(TagEnd::Strong) => strong_depth = strong_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => emphasis_depth += 1,
            Event::End(TagEnd::Emphasis) => emphasis_depth = emphasis_depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let target = dest_url.as_ref();
                if !target.starts_with("http://") && !target.starts_with("https://") {
                    return Err(format!(
                        "the link to {} is not an http or https address",
                        serde_json::to_string(target).unwrap()
                    ));
                }
                href = Some(target.to_owned());
            }
            Event::End(TagEnd::Link) => href = None,
            Event::Start(Tag::Image { dest_url, .. }) => {
                return Err(format!(
                    "{} must stand in a paragraph of its own",
                    dest_url.as_ref()
                ));
            }
            Event::End(TagEnd::Image) => {}
            Event::Text(text) => {
                let raw = text.as_ref();
                if html_tag_regex().is_match(raw) {
                    return Err(format!(
                        "{} is HTML, which a release shows as its raw characters",
                        serde_json::to_string(raw).unwrap()
                    ));
                }
                push_span(
                    &mut spans,
                    raw,
                    &Marks {
                        strong: strong_depth > 0,
                        emphasis: emphasis_depth > 0,
                        code: false,
                        href: href.clone(),
                    },
                );
            }
            Event::InlineHtml(html) => {
                let raw = html.as_ref();
                if html_tag_regex().is_match(raw) {
                    return Err(format!(
                        "{} is HTML, which a release shows as its raw characters",
                        serde_json::to_string(raw).unwrap()
                    ));
                }
                return Err("markdown inline_html is not something a release shows".to_owned());
            }
            Event::Code(code) => {
                push_span(
                    &mut spans,
                    code.as_ref(),
                    &Marks {
                        strong: strong_depth > 0,
                        emphasis: emphasis_depth > 0,
                        code: true,
                        href: href.clone(),
                    },
                );
            }
            Event::SoftBreak => {
                push_span(
                    &mut spans,
                    " ",
                    &Marks {
                        strong: strong_depth > 0,
                        emphasis: emphasis_depth > 0,
                        code: false,
                        href: href.clone(),
                    },
                );
            }
            Event::HardBreak => {
                return Err("markdown hardbreak is not something a release shows".to_owned());
            }
            other => {
                return Err(format!(
                    "markdown {} is not something a release shows",
                    event_name(other)
                ));
            }
        }
    }

    Ok(spans)
}

fn event_name(ev: &Event<'_>) -> &'static str {
    match ev {
        Event::Start(tag) => tag_name(tag),
        Event::End(_) => "end",
        Event::Text(_) => "text",
        Event::Code(_) => "code_inline",
        Event::InlineHtml(_) | Event::Html(_) => "html",
        Event::SoftBreak => "softbreak",
        Event::HardBreak => "hardbreak",
        Event::Rule => "hr",
        Event::FootnoteReference(_) => "footnote",
        Event::TaskListMarker(_) => "task_list",
        Event::InlineMath(_) | Event::DisplayMath(_) => "math",
    }
}

fn tag_name(tag: &Tag<'_>) -> &'static str {
    match tag {
        Tag::Paragraph => "paragraph",
        Tag::Heading { .. } => "heading",
        Tag::BlockQuote(_) => "blockquote",
        Tag::CodeBlock(CodeBlockKind::Indented) => "code_block",
        Tag::CodeBlock(CodeBlockKind::Fenced(_)) => "fence",
        Tag::HtmlBlock => "html_block",
        Tag::List(_) => "list",
        Tag::Item => "list_item",
        Tag::FootnoteDefinition(_) => "footnote",
        Tag::Table(_) | Tag::TableHead | Tag::TableRow | Tag::TableCell => "table",
        Tag::Emphasis => "em",
        Tag::Strong => "strong",
        Tag::Strikethrough => "s",
        Tag::Link { .. } => "link",
        Tag::Image { .. } => "image",
        Tag::MetadataBlock(_) => "metadata",
        Tag::DefinitionList | Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
            "definition_list"
        }
        Tag::Superscript | Tag::Subscript => "script",
    }
}

fn collect_alt_text(events: &[Event<'_>]) -> Result<String, String> {
    let mut alt = String::new();
    for ev in events {
        match ev {
            Event::Text(t) | Event::Code(t) => alt.push_str(t.as_ref()),
            Event::SoftBreak => alt.push(' '),
            other => {
                return Err(format!(
                    "markdown {} is not something a release shows",
                    event_name(other)
                ));
            }
        }
    }
    Ok(alt.trim().to_owned())
}

fn try_linked_film(events: &[Event<'_>]) -> Result<Option<ReleaseBlock>, String> {
    let [
        Event::Start(Tag::Link {
            dest_url: stream_url,
            ..
        }),
        Event::Start(Tag::Image {
            dest_url: poster_url,
            ..
        }),
        mid @ ..,
        Event::End(TagEnd::Image),
        Event::End(TagEnd::Link),
    ] = events
    else {
        return Ok(None);
    };

    let stream = stream_url.as_ref();
    let poster = poster_url
        .as_ref()
        .strip_prefix("./")
        .unwrap_or(poster_url.as_ref());
    let alt = collect_alt_text(mid)?;

    if !film_regex().is_match(stream) {
        return Err(format!(
            "a screenshot that links somewhere is a film's poster, and {} is not the https address of an mp4",
            serde_json::to_string(stream).unwrap()
        ));
    }
    if !image_regex().is_match(poster) {
        return Err(format!(
            "poster {} is not a png, jpg or webp beside release.md",
            serde_json::to_string(poster).unwrap()
        ));
    }
    if alt.is_empty() {
        return Err(format!("film {stream} has no alt text"));
    }

    Ok(Some(ReleaseBlock::Film {
        stream: stream.to_owned(),
        poster: poster.to_owned(),
        alt,
        width: None,
        height: None,
    }))
}

fn try_standalone_media(events: &[Event<'_>]) -> Result<Option<ReleaseBlock>, String> {
    let [
        Event::Start(Tag::Image { dest_url, .. }),
        mid @ ..,
        Event::End(TagEnd::Image),
    ] = events
    else {
        return Ok(None);
    };

    let src = dest_url
        .as_ref()
        .strip_prefix("./")
        .unwrap_or(dest_url.as_ref());
    let is_image = image_regex().is_match(src);
    if !is_image && !video_regex().is_match(src) {
        return Err(format!(
            "screenshot {} is not a png, jpg or webp, or a webm clip, beside release.md",
            serde_json::to_string(src).unwrap()
        ));
    }
    let alt = collect_alt_text(mid)?;
    if alt.is_empty() {
        return Err(format!("screenshot {src} has no alt text"));
    }
    if is_image {
        Ok(Some(ReleaseBlock::Image {
            src: src.to_owned(),
            alt,
            width: None,
            height: None,
        }))
    } else {
        Ok(Some(ReleaseBlock::Video {
            src: src.to_owned(),
            fallback: fallback_of(src),
            alt,
            width: None,
            height: None,
        }))
    }
}

fn blocks_of(body: &str) -> Result<(Vec<ReleaseBlock>, Vec<String>), String> {
    let parser = Parser::new_ext(body, Options::empty());
    if parser.reference_definitions().iter().next().is_some() {
        return Err("a reference-style link or screenshot; write each one inline".to_owned());
    }
    let events: Vec<Event<'_>> = parser.collect();

    let mut blocks = Vec::new();
    let mut media = Vec::new();
    let mut index = 0;

    while index < events.len() {
        match &events[index] {
            Event::Start(Tag::Heading { level, .. }) => {
                let numeric_level = match level {
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    other => {
                        let tag = match other {
                            HeadingLevel::H1 => "h1",
                            HeadingLevel::H4 => "h4",
                            HeadingLevel::H5 => "h5",
                            HeadingLevel::H6 => "h6",
                            _ => "h",
                        };
                        return Err(format!("a {tag} heading; a release uses ## and ### only"));
                    }
                };
                let start = index + 1;
                let mut end = start;
                while end < events.len() && !matches!(events[end], Event::End(TagEnd::Heading(_))) {
                    end += 1;
                }
                let spans = spans_of(&events[start..end])?;
                if spans.is_empty() {
                    return Err("an empty heading".to_owned());
                }
                blocks.push(ReleaseBlock::Heading {
                    level: numeric_level,
                    spans,
                });
                index = end + 1;
            }
            Event::Start(Tag::Paragraph) => {
                let start = index + 1;
                let mut end = start;
                while end < events.len() && !matches!(events[end], Event::End(TagEnd::Paragraph)) {
                    end += 1;
                }
                let inner = &events[start..end];
                if let Some(film) = try_linked_film(inner)? {
                    if let ReleaseBlock::Film { ref poster, .. } = film {
                        media.push(poster.clone());
                    }
                    blocks.push(film);
                } else if let Some(single) = try_standalone_media(inner)? {
                    match &single {
                        ReleaseBlock::Image { src, .. } => media.push(src.clone()),
                        ReleaseBlock::Video { src, fallback, .. } => {
                            media.push(src.clone());
                            media.push(fallback.clone());
                        }
                        _ => {}
                    }
                    blocks.push(single);
                } else {
                    let spans = spans_of(inner)?;
                    blocks.push(ReleaseBlock::Paragraph { spans });
                }
                index = end + 1;
            }
            Event::Start(Tag::List(start_num)) => {
                let ordered = start_num.is_some();
                index += 1;
                let mut items = Vec::new();
                while index < events.len() && !matches!(events[index], Event::End(TagEnd::List(_)))
                {
                    if matches!(events[index], Event::Start(Tag::Item)) {
                        index += 1;
                        let mut paragraphs_in_item = 0usize;
                        let mut item_inline = Vec::new();
                        while index < events.len()
                            && !matches!(events[index], Event::End(TagEnd::Item))
                        {
                            match &events[index] {
                                Event::Start(Tag::List(_)) => {
                                    return Err("a list inside a list; a release keeps lists flat"
                                        .to_owned());
                                }
                                Event::Start(Tag::Paragraph) => {
                                    paragraphs_in_item += 1;
                                    if paragraphs_in_item > 1 {
                                        return Err(
                                            "a list item of several paragraphs; keep each to one line"
                                                .to_owned(),
                                        );
                                    }
                                    index += 1;
                                }
                                Event::End(TagEnd::Paragraph) => {
                                    index += 1;
                                }
                                Event::Start(
                                    Tag::Strong
                                    | Tag::Emphasis
                                    | Tag::Link { .. }
                                    | Tag::Image { .. },
                                )
                                | Event::End(
                                    TagEnd::Strong
                                    | TagEnd::Emphasis
                                    | TagEnd::Link
                                    | TagEnd::Image,
                                )
                                | Event::Text(_)
                                | Event::Code(_)
                                | Event::InlineHtml(_)
                                | Event::SoftBreak
                                | Event::HardBreak => {
                                    item_inline.push(events[index].clone());
                                    index += 1;
                                }
                                other => {
                                    return Err(format!(
                                        "markdown {} inside a list item; a list item holds one line",
                                        event_name(other)
                                    ));
                                }
                            }
                        }
                        items.push(spans_of(&item_inline)?);
                        index += 1;
                    } else {
                        index += 1;
                    }
                }
                blocks.push(ReleaseBlock::List { ordered, items });
                index += 1;
            }
            Event::Start(Tag::HtmlBlock) => {
                let start = index + 1;
                let mut end = start;
                let mut raw = String::new();
                while end < events.len() && !matches!(events[end], Event::End(TagEnd::HtmlBlock)) {
                    if let Event::Html(h) | Event::Text(h) = &events[end] {
                        raw.push_str(h.as_ref());
                    }
                    end += 1;
                }
                if html_tag_regex().is_match(&raw) {
                    return Err(format!(
                        "{} is HTML, which a release shows as its raw characters",
                        serde_json::to_string(raw.trim()).unwrap()
                    ));
                }
                return Err("markdown html_block is not something a release shows".to_owned());
            }
            Event::Html(h) => {
                let raw = h.as_ref();
                if html_tag_regex().is_match(raw) {
                    return Err(format!(
                        "{} is HTML, which a release shows as its raw characters",
                        serde_json::to_string(raw.trim()).unwrap()
                    ));
                }
                return Err("markdown html is not something a release shows".to_owned());
            }
            other => {
                return Err(format!(
                    "markdown {} is not something a release shows",
                    event_name(other)
                ));
            }
        }
    }

    Ok((blocks, media))
}

pub fn spans_text(spans: &[ReleaseSpan]) -> String {
    let mut out = String::new();
    for span in spans {
        out.push_str(&span.text);
    }
    out
}

pub fn parse_release(config: &Config, path: &str, text: &str) -> Result<Release, String> {
    let refused = |problem: String| Err(format!("{path}: {problem}"));
    let Some((package, version)) = release_location_of(config, path) else {
        return refused(format!(
            "a release is {}<version>/{RELEASE_FILE_NAME}",
            directory_of(&config.releases)
        ));
    };
    let (front, body) = match parse_source_front_matter(text) {
        Ok(parsed) => parsed,
        Err(problem) => return refused(problem),
    };
    if front.version != version {
        return refused(format!(
            "version must be {version}, the directory it lives in"
        ));
    }
    if !date_regex().is_match(&front.date) {
        return refused("date must be YYYY-MM-DD".to_owned());
    }
    let (blocks, media) = match blocks_of(&body) {
        Ok(parsed) => parsed,
        Err(problem) => return refused(problem),
    };
    if let Some(areas) = &config.release.areas {
        for block in &blocks {
            if let ReleaseBlock::List { items, .. } = block {
                for item in items {
                    let valid = release_area_of(item)
                        .is_some_and(|area| areas.iter().any(|allowed| allowed == area));
                    if !valid {
                        return refused(format!(
                            "a list item opens with its area in bold, one of: {} (got \"{}\")",
                            areas.join(", "),
                            spans_text(item)
                        ));
                    }
                }
            }
        }
    }
    Ok(Release {
        package,
        version: front.version,
        date: front.date,
        title: front.title,
        notes: front.notes,
        body,
        blocks,
        media,
    })
}

pub fn parse_translation(path: &str, text: &str, source: &Release) -> Result<Translation, String> {
    let refused = |problem: String| Err(format!("{path}: {problem}"));
    let (front, body) = match parse_translation_front_matter(text) {
        Ok(parsed) => parsed,
        Err(problem) => return refused(problem),
    };
    if front.version != source.version {
        return refused(format!(
            "version must be {}, the release it translates",
            source.version
        ));
    }
    let (blocks, media) = match blocks_of(&body) {
        Ok(parsed) => parsed,
        Err(problem) => return refused(problem),
    };
    Ok(Translation {
        source: front.source,
        release: Release {
            package: source.package.clone(),
            version: source.version.clone(),
            date: source.date.clone(),
            title: front.title,
            notes: source.notes.clone(),
            body,
            blocks,
            media,
        },
    })
}

pub fn stale_source_problems(
    path: &str,
    source: &Release,
    translation: &Translation,
) -> Vec<String> {
    let current = source_fingerprint_of(source);
    if translation.source == current {
        Vec::new()
    } else {
        vec![format!(
            "{path} translates an earlier English text (source: {}); translate the current {RELEASE_FILE_NAME} again and set source: {current}",
            translation.source
        )]
    }
}

fn links_of(spans: &[ReleaseSpan]) -> String {
    let mut links: Vec<&str> = spans
        .iter()
        .filter_map(|span| span.href.as_deref())
        .collect();
    links.sort_unstable();
    links.join(" ")
}

fn block_outline_of(block: &ReleaseBlock, areas: bool) -> String {
    match block {
        ReleaseBlock::Heading { level, spans } => {
            format!("a level {level} heading linking [{}]", links_of(spans))
        }
        ReleaseBlock::Paragraph { spans } => {
            format!("a paragraph linking [{}]", links_of(spans))
        }
        ReleaseBlock::Image { src, .. } => format!("the screenshot {src}"),
        ReleaseBlock::Video { src, .. } => format!("the clip {src}"),
        ReleaseBlock::Film { stream, poster, .. } => {
            format!("the film {stream} behind the poster {poster}")
        }
        ReleaseBlock::List { ordered, items } => {
            let formatted: Vec<String> = items
                .iter()
                .map(|item| {
                    let area_prefix = if areas && release_area_of(item).is_some() {
                        "an area and "
                    } else {
                        ""
                    };
                    format!("{area_prefix}links [{}]", links_of(item))
                })
                .collect();
            let kind = if *ordered { "an ordered" } else { "a" };
            format!(
                "{kind} list of {} items ({})",
                items.len(),
                formatted.join("; ")
            )
        }
    }
}

pub fn step_problems(
    config: &Config,
    path: &str,
    source: &Release,
    translation: &Release,
) -> Vec<String> {
    let areas = config.release.areas.is_some();
    let mut problems = Vec::new();
    if translation.blocks.len() != source.blocks.len() {
        problems.push(format!(
            "{path}: holds {} blocks where {RELEASE_FILE_NAME} holds {}",
            translation.blocks.len(),
            source.blocks.len()
        ));
    }
    for (idx, block) in source.blocks.iter().enumerate() {
        if let Some(translated) = translation.blocks.get(idx) {
            let expected = block_outline_of(block, areas);
            let found = block_outline_of(translated, areas);
            if expected != found {
                problems.push(format!(
                    "{path}: block {} is {found} where {RELEASE_FILE_NAME} has {expected}",
                    idx + 1
                ));
            }
        }
    }
    problems
}

pub fn translation_problems(
    config: &Config,
    directory: &str,
    source: &Release,
    mut file_at: impl FnMut(&str) -> Option<String>,
    files_beside: &[String],
) -> TranslationCheck {
    let configured: BTreeSet<&str> = config
        .release
        .languages
        .iter()
        .map(|l| l.tag.as_str())
        .collect();
    let mut problems = Vec::new();
    let mut translations = IndexMap::new();

    for tag in languages_due_at(config, &source.version) {
        let name = translation_file_name_of(&tag);
        if !files_beside.iter().any(|f| f == &name) {
            problems.push(format!(
                "{directory}{name} is missing: release {} is written in {tag} too",
                source.version
            ));
        }
    }

    let mut sorted_files = files_beside.to_vec();
    sorted_files.sort();
    for file in sorted_files {
        let Some(tag) = translation_tag_of(&file) else {
            continue;
        };
        let path = format!("{directory}{file}");
        if !configured.contains(tag.as_str()) {
            problems.push(format!(
                "{path}: {tag} is not a language release.languages in kazix.pkl lists"
            ));
            continue;
        }
        let text = file_at(&path).unwrap_or_default();
        match parse_translation(&path, &text, source) {
            Err(problem) => problems.push(problem),
            Ok(parsed) => {
                let mut out_of_step = stale_source_problems(&path, source, &parsed);
                out_of_step.extend(step_problems(config, &path, source, &parsed.release));
                if out_of_step.is_empty() {
                    translations.insert(tag, parsed.release);
                } else {
                    problems.extend(out_of_step);
                }
            }
        }
    }

    TranslationCheck {
        problems,
        release: Some(TranslatedRelease {
            source: source.clone(),
            translations,
        }),
    }
}

pub fn media_problems(path: &str, release: &Release, files_beside: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for file in &release.media {
        if !files_beside.iter().any(|f| f == file) {
            problems.push(format!("{path}: shows {file}, which is not beside it"));
        }
    }
    for file in files_beside {
        if !is_release_document(file) && !release.media.iter().any(|m| m == file) {
            problems.push(format!(
                "{path}: {file} lies beside it but the release never shows it"
            ));
        }
    }
    problems
}

fn normalized_words(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn block_text(block: &ReleaseBlock) -> String {
    match block {
        ReleaseBlock::List { items, .. } => items
            .iter()
            .map(|item| spans_text(item))
            .collect::<Vec<_>>()
            .join(" "),
        ReleaseBlock::Image { alt, .. }
        | ReleaseBlock::Video { alt, .. }
        | ReleaseBlock::Film { alt, .. } => alt.clone(),
        ReleaseBlock::Heading { spans, .. } | ReleaseBlock::Paragraph { spans } => {
            spans_text(spans)
        }
    }
}

pub fn release_problems(
    path: &str,
    release: &Release,
    pending: &[Note],
    expected_version: &str,
    files_beside: &[String],
) -> Vec<String> {
    release_problems_with_options(
        path,
        release,
        pending,
        expected_version,
        files_beside,
        false,
    )
}

pub fn release_problems_with_options(
    path: &str,
    release: &Release,
    pending: &[Note],
    expected_version: &str,
    files_beside: &[String],
    allow_empty_notes: bool,
) -> Vec<String> {
    let mut problems = Vec::new();
    let pending_names: BTreeSet<&str> = pending.iter().map(|n| n.name.as_str()).collect();
    let mut listed = BTreeSet::new();
    let mut duplicate = false;
    for name in &release.notes {
        if !listed.insert(name.as_str()) {
            duplicate = true;
        }
    }
    if duplicate {
        problems.push(format!("{path}: notes names a note twice"));
    }
    for name in &pending_names {
        if !listed.contains(name) {
            problems.push(format!("{path}: notes leaves out the pending note {name}"));
        }
    }
    for name in &listed {
        if !pending_names.contains(name) {
            problems.push(format!(
                "{path}: notes names {name}, which is not a pending note"
            ));
        }
    }
    if !allow_empty_notes && pending_names.is_empty() {
        problems.push(format!("{path}: there are no pending notes to release"));
    }
    if release.version != expected_version {
        problems.push(format!(
            "{path}: the notes make this release {expected_version}, not {}",
            release.version
        ));
    }
    problems.extend(media_problems(path, release, files_beside));

    let written = normalized_words(
        &release
            .blocks
            .iter()
            .map(block_text)
            .collect::<Vec<_>>()
            .join(" "),
    );

    let sentence_split = sentence_splitter();
    for note in pending {
        let mut sentences = vec![note.summary.as_str()];
        if let Some(details) = &note.details {
            sentences.extend(sentence_split.split(details));
        }
        let copied = sentences.into_iter().any(|sentence| {
            let words = normalized_words(sentence);
            !words.is_empty()
                && words.split(' ').count() >= COPIED_SENTENCE_WORDS
                && written.contains(&words)
        });
        if copied {
            problems.push(format!(
                "{path}: copies the note {} word for word; write the release in its own words",
                note.name
            ));
        }
    }

    problems
}

fn sentence_splitter() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[.!?]\s+").unwrap())
}

pub fn github_body_of(release: &Release, asset_url: impl Fn(&str) -> String) -> String {
    let mut body = release.body.clone();
    for file in &release.media {
        let escaped = regex::escape(file);
        if video_regex().is_match(file) {
            let re = Regex::new(&format!(
                r#"!\[([^\]]*)\]\((?:\./)?{escaped}(?:\s+"[^"]*")?\)"#
            ))
            .unwrap();
            let target = asset_url(&fallback_of(file));
            body = re
                .replace_all(&body, |caps: &regex::Captures<'_>| {
                    format!("[▶ {}]({target})", &caps[1])
                })
                .into_owned();
        } else if !file.ends_with(".mp4") {
            let re = Regex::new(&format!(r#"\]\((?:\./)?{escaped}(\s+"[^"]*")?\)"#)).unwrap();
            let target = asset_url(file);
            body = re
                .replace_all(&body, |caps: &regex::Captures<'_>| {
                    let title = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                    format!("]({target}{title})")
                })
                .into_owned();
        }
    }
    format!("{body}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;

    #[test]
    fn render_release_shell_writes_valid_yaml_and_empty_body() {
        let shell = render_release_shell(
            "0.2.0",
            "2026-10-08",
            &["share-a-route".to_owned(), "true".to_owned()],
        )
        .unwrap();
        let (yaml_str, body) = split_front_matter(&shell).unwrap();
        assert!(body.is_empty(), "expected empty body, got: {body:?}");

        let docs = Yaml::load_from_str(yaml_str).unwrap();
        let map = docs[0].as_mapping().unwrap();
        assert_eq!(
            map[&Yaml::value_from_str("version")].as_str(),
            Some("0.2.0")
        );
        assert_eq!(
            map[&Yaml::value_from_str("date")].as_str(),
            Some("2026-10-08")
        );
        assert_eq!(map[&Yaml::value_from_str("title")].as_str(), Some(""));
        let notes = yaml_string_array(&map[&Yaml::value_from_str("notes")]).unwrap();
        assert_eq!(notes, vec!["share-a-route", "true"]);

        let empty_notes_shell = render_release_shell("0.2.0", "2026-10-08", &[]).unwrap();
        let (empty_yaml, empty_body) = split_front_matter(&empty_notes_shell).unwrap();
        assert!(empty_body.is_empty());
        let empty_docs = Yaml::load_from_str(empty_yaml).unwrap();
        let empty_map = empty_docs[0].as_mapping().unwrap();
        assert_eq!(
            yaml_string_array(&empty_map[&Yaml::value_from_str("notes")]).unwrap(),
            Vec::<String>::new()
        );

        assert!(render_release_shell("0.2.0", "2026/10/08", &[]).is_err());

        let cfg = parse_config(
            r#"{
              "packages": {
                "app": {
                  "paths": ["src/**"],
                  "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "package.json", "key": "version" }]
                  }
                }
              },
              "release": { "package": "app" }
            }"#,
        )
        .unwrap();
        assert!(parse_release(&cfg, ".kazix/releases/0.2.0/release.md", &shell).is_err());
    }

    #[test]
    fn render_translation_shell_preserves_numeric_and_exponent_fingerprints() {
        for fingerprint in ["001234567890", "123456e78901", "a1b2c3d4e5f6"] {
            let shell = render_translation_shell("0.2.0", fingerprint).unwrap();
            let (yaml_str, body) = split_front_matter(&shell).unwrap();
            assert!(body.is_empty(), "expected empty body, got: {body:?}");

            let docs = Yaml::load_from_str(yaml_str).unwrap();
            let map = docs[0].as_mapping().unwrap();
            assert_eq!(
                map[&Yaml::value_from_str("version")].as_str(),
                Some("0.2.0")
            );
            assert_eq!(map[&Yaml::value_from_str("title")].as_str(), Some(""));
            assert_eq!(
                map[&Yaml::value_from_str("source")].as_str(),
                Some(fingerprint)
            );
        }
    }
}
