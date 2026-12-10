//! Format-preserving semantic version reading and rewriting across JSON, TOML, Cargo.lock, and regex patterns.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use regex::RegexBuilder;
use semver::{Prerelease, Version};

use crate::config::{BumpLevel, Config, PreMajorConfig, VersionFile};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VersionTarget {
    #[default]
    Stable,
    Prerelease(String),
    Snapshot {
        tag: String,
        id: String,
    },
    Explicit(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BumpOptions {
    pub pre_major: PreMajorConfig,
    pub target: VersionTarget,
}

pub fn stronger_level(left: Option<BumpLevel>, right: BumpLevel) -> BumpLevel {
    match left {
        None => right,
        Some(existing) if right > existing => right,
        Some(existing) => existing,
    }
}

pub fn validate_prerelease_channel(channel: &str) -> Result<(), String> {
    if channel.is_empty()
        || !channel
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !channel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(format!(
            "{channel:?} is not a valid prerelease channel (use letters, digits, and hyphens starting with a letter)"
        ));
    }
    Prerelease::new(channel)
        .map(|_| ())
        .map_err(|_| format!("{channel:?} is not a valid semver prerelease identifier"))
}

pub fn parse_semver(version: &str) -> Result<Version, String> {
    let parsed = Version::parse(version)
        .map_err(|_| format!("{version} is not a valid semantic version"))?;
    if !parsed.build.is_empty() {
        return Err(format!("{version} must not include build metadata"));
    }
    Ok(parsed)
}

pub fn parse_plain_semver(version: &str) -> Result<Version, String> {
    parse_semver(version)
}

fn effective_bump_level(major: u64, level: BumpLevel, pre_major: PreMajorConfig) -> BumpLevel {
    if major != 0 {
        return level;
    }
    match level {
        BumpLevel::Major if pre_major.major_as_minor => BumpLevel::Minor,
        BumpLevel::Minor if pre_major.minor_as_patch => BumpLevel::Patch,
        other => other,
    }
}

fn apply_bump_core(major: u64, minor: u64, patch: u64, effective: BumpLevel) -> (u64, u64, u64) {
    match effective {
        BumpLevel::Major => (major + 1, 0, 0),
        BumpLevel::Minor => (major, minor + 1, 0),
        BumpLevel::Patch => (major, minor, patch + 1),
    }
}

fn prerelease_core_satisfies(parsed: &Version, effective: BumpLevel) -> bool {
    match effective {
        BumpLevel::Patch => true,
        BumpLevel::Minor => parsed.patch == 0,
        BumpLevel::Major => parsed.minor == 0 && parsed.patch == 0,
    }
}

fn next_prerelease_tag(current_pre: &Prerelease, channel: &str) -> Result<String, String> {
    let current = current_pre.as_str();
    if current == channel {
        return Ok(format!("{channel}.1"));
    }
    if let Some(rest) = current
        .strip_prefix(channel)
        .and_then(|s| s.strip_prefix('.'))
        && let Ok(counter) = rest.parse::<u64>()
    {
        return Ok(format!("{channel}.{}", counter + 1));
    }
    let next_tag = format!("{channel}.0");
    let next_pre = Prerelease::new(&next_tag)
        .map_err(|_| format!("{channel:?} is not a valid semver prerelease identifier"))?;
    if next_pre <= *current_pre {
        return Err(format!(
            "cannot move prerelease {current} to lower channel {channel}"
        ));
    }
    Ok(next_tag)
}

pub fn graduate_version(version: &str) -> Result<String, String> {
    let parsed = parse_semver(version)?;
    Ok(format!(
        "{}.{}.{}",
        parsed.major, parsed.minor, parsed.patch
    ))
}

pub fn format_snapshot_version(
    version: &str,
    level: Option<BumpLevel>,
    pre_major: PreMajorConfig,
    tag: &str,
    id: &str,
) -> Result<String, String> {
    validate_prerelease_channel(tag)?;
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return Err(format!(
            "{id:?} is not a valid snapshot identifier (use ASCII letters, digits, dots, or hyphens)"
        ));
    }
    let parsed = parse_semver(version)?;
    let (major, minor, patch) = match level {
        None => (parsed.major, parsed.minor, parsed.patch),
        Some(lvl) => {
            let eff = effective_bump_level(parsed.major, lvl, pre_major);
            if !parsed.pre.is_empty() && prerelease_core_satisfies(&parsed, eff) {
                (parsed.major, parsed.minor, parsed.patch)
            } else {
                apply_bump_core(parsed.major, parsed.minor, parsed.patch, eff)
            }
        }
    };
    let candidate = format!("{major}.{minor}.{patch}-{tag}.{id}");
    parse_semver(&candidate)?;
    Ok(candidate)
}

pub fn bumped_version_with(
    version: &str,
    level: Option<BumpLevel>,
    options: &BumpOptions,
) -> Result<String, String> {
    let parsed = parse_semver(version)?;
    match &options.target {
        VersionTarget::Explicit(explicit) => {
            parse_semver(explicit)?;
            Ok(explicit.clone())
        }
        VersionTarget::Snapshot { tag, id } => {
            format_snapshot_version(version, level, options.pre_major, tag, id)
        }
        VersionTarget::Stable => {
            let Some(lvl) = level else {
                return Ok(version.to_owned());
            };
            let eff = effective_bump_level(parsed.major, lvl, options.pre_major);
            let (major, minor, patch) =
                if !parsed.pre.is_empty() && prerelease_core_satisfies(&parsed, eff) {
                    (parsed.major, parsed.minor, parsed.patch)
                } else {
                    apply_bump_core(parsed.major, parsed.minor, parsed.patch, eff)
                };
            Ok(format!("{major}.{minor}.{patch}"))
        }
        VersionTarget::Prerelease(channel) => {
            validate_prerelease_channel(channel)?;
            let Some(lvl) = level else {
                return Ok(version.to_owned());
            };
            let eff = effective_bump_level(parsed.major, lvl, options.pre_major);
            if parsed.pre.is_empty() {
                let (major, minor, patch) =
                    apply_bump_core(parsed.major, parsed.minor, parsed.patch, eff);
                return Ok(format!("{major}.{minor}.{patch}-{channel}.0"));
            }
            if prerelease_core_satisfies(&parsed, eff) {
                let next_pre = next_prerelease_tag(&parsed.pre, channel)?;
                Ok(format!(
                    "{}.{}.{}-{next_pre}",
                    parsed.major, parsed.minor, parsed.patch
                ))
            } else {
                let (major, minor, patch) =
                    apply_bump_core(parsed.major, parsed.minor, parsed.patch, eff);
                Ok(format!("{major}.{minor}.{patch}-{channel}.0"))
            }
        }
    }
}

pub fn bumped_version(version: &str, level: Option<BumpLevel>) -> Result<String, String> {
    bumped_version_with(version, level, &BumpOptions::default())
}

struct LineMatch {
    line_index: usize,
    version: String,
    key: String,
}

fn find_line_version(file: &VersionFile, text: &str) -> Option<LineMatch> {
    let (is_toml, table_target, key_target, package_target) = match file {
        VersionFile::Toml { table, key, .. } => (true, table.as_str(), key.as_str(), ""),
        VersionFile::CargoLock { package, .. } => (false, "", "version", package.as_str()),
        _ => return None,
    };

    let mut in_table = false;
    let mut package_name: Option<String> = None;

    for (line_index, raw_line) in text.split('\n').enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('[') {
            if is_toml {
                in_table = trimmed == format!("[{table_target}]");
            } else {
                in_table = trimmed == "[[package]]";
                package_name = None;
            }
            continue;
        }
        if !is_toml
            && in_table
            && let Some(rest) = trimmed.strip_prefix("name")
            && let Some(rhs) = rest.trim_start().strip_prefix('=')
            && let Some(val) = parse_toml_quoted_string(rhs.trim())
        {
            package_name = Some(val.to_owned());
        }

        let in_entry = if is_toml {
            in_table
        } else {
            in_table && package_name.as_deref() == Some(package_target)
        };
        if in_entry
            && let Some(rest) = trimmed.strip_prefix(key_target)
            && let Some(rhs) = rest.trim_start().strip_prefix('=')
            && let Some(val) = parse_toml_quoted_string(rhs.trim())
        {
            return Some(LineMatch {
                line_index,
                version: val.to_owned(),
                key: key_target.to_owned(),
            });
        }
    }

    None
}

fn parse_toml_quoted_string(s: &str) -> Option<&str> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    if inner.contains('"') {
        return None;
    }
    Some(inner)
}

fn json_string_at(text: &str, key_path: &[&str]) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut idx = 0;

    let skip_ws = |idx: &mut usize| {
        while *idx < bytes.len() && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };

    let read_str = |idx: &mut usize| -> Option<(usize, usize, String)> {
        if bytes.get(*idx) != Some(&b'"') {
            return None;
        }
        let start = *idx;
        *idx += 1;
        while *idx < bytes.len() {
            match bytes[*idx] {
                b'\\' => {
                    *idx += 2;
                }
                b'"' => {
                    *idx += 1;
                    let end = *idx;
                    let raw = &text[start..end];
                    let decoded: String = serde_json::from_str(raw).ok()?;
                    return Some((start, end, decoded));
                }
                _ => {
                    *idx += 1;
                }
            }
        }
        None
    };

    fn scan_value(
        bytes: &[u8],
        idx: &mut usize,
        rest: Option<&[&str]>,
        skip_ws: &impl Fn(&mut usize),
        read_str: &impl Fn(&mut usize) -> Option<(usize, usize, String)>,
    ) -> Option<(usize, usize)> {
        skip_ws(idx);
        let opening = *bytes.get(*idx)?;
        if opening == b'"' {
            let (start, end, _) = read_str(idx)?;
            return match rest {
                Some([]) => Some((start, end)),
                _ => None,
            };
        }
        if opening == b'{' || opening == b'[' {
            let closing = if opening == b'{' { b'}' } else { b']' };
            let mut found = None;
            *idx += 1;
            skip_ws(idx);
            while *idx < bytes.len() && bytes[*idx] != closing {
                let next_rest = if opening == b'{' {
                    let (_, _, key) = read_str(idx)?;
                    skip_ws(idx);
                    if bytes.get(*idx) != Some(&b':') {
                        return None;
                    }
                    *idx += 1;
                    match rest {
                        Some([head, tail @ ..]) if *head == key => Some(tail),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(hit) = scan_value(bytes, idx, next_rest, skip_ws, read_str) {
                    found = Some(hit);
                }
                skip_ws(idx);
                if bytes.get(*idx) == Some(&b',') {
                    *idx += 1;
                }
                skip_ws(idx);
            }
            if bytes.get(*idx) == Some(&closing) {
                *idx += 1;
            }
            return found;
        }
        while *idx < bytes.len()
            && !matches!(bytes[*idx], b',' | b'}' | b']')
            && !bytes[*idx].is_ascii_whitespace()
        {
            *idx += 1;
        }
        None
    }

    scan_value(bytes, &mut idx, Some(key_path), &skip_ws, &read_str)
}

fn read_toml_via_edit(table_path: &str, key: &str, text: &str) -> Option<String> {
    let doc: toml_edit::DocumentMut = text.parse().ok()?;
    let mut item = doc.as_item();
    for segment in table_path.split('.') {
        item = item.get(segment)?;
    }
    item.get(key)?.as_str().map(str::to_owned)
}

fn write_toml_via_edit(table_path: &str, key: &str, text: &str, version: &str) -> Option<String> {
    let mut doc: toml_edit::DocumentMut = text.parse().ok()?;
    let mut item = doc.as_item_mut();
    for segment in table_path.split('.') {
        item = item.get_mut(segment)?;
    }
    let target = item.get_mut(key)?;
    let value = target.as_value_mut()?;
    let existing = match value {
        toml_edit::Value::String(formatted) => formatted,
        _ => return None,
    };
    let mut updated = toml_edit::Formatted::new(version.to_owned());
    *updated.decor_mut() = existing.decor().clone();
    *existing = updated;
    let mut out = doc.to_string();
    if !text.ends_with('\n')
        && let Some(stripped) = out.strip_suffix('\n')
    {
        out = stripped.to_owned();
    }
    Some(out)
}

pub fn read_version(file: &VersionFile, text: &str) -> Result<String, String> {
    let missing = || format!("{} holds no version where config says it does", file.path());
    match file {
        VersionFile::Json { path, key } => {
            let value: serde_json::Value =
                serde_json::from_str(text).map_err(|_| format!("{path} is not JSON"))?;
            let mut cursor = &value;
            for segment in key.split('.') {
                match cursor.get(segment) {
                    Some(next) => cursor = next,
                    None => return Err(missing()),
                }
            }
            cursor.as_str().map(str::to_owned).ok_or_else(missing)
        }
        VersionFile::Pattern { pattern, .. } => {
            let re = RegexBuilder::new(pattern)
                .multi_line(true)
                .build()
                .map_err(|err| format!("invalid pattern {pattern:?}: {err}"))?;
            re.captures(text)
                .and_then(|caps| caps.name("version"))
                .map(|m| m.as_str().to_owned())
                .ok_or_else(missing)
        }
        VersionFile::Toml { table, key, .. } => {
            read_toml_via_edit(table, key, text).ok_or_else(missing)
        }
        VersionFile::CargoLock { .. } => find_line_version(file, text)
            .map(|m| m.version)
            .ok_or_else(missing),
    }
}

pub fn write_version(file: &VersionFile, text: &str, version: &str) -> Result<String, String> {
    read_version(file, text)?;
    match file {
        VersionFile::Json { path, key } => {
            let segments: Vec<&str> = key.split('.').collect();
            let (start, end) = json_string_at(text, &segments)
                .ok_or_else(|| format!("{path}: cannot find {key} to rewrite"))?;
            let encoded = serde_json::to_string(version)
                .map_err(|err| format!("{path}: failed to encode version {version:?}: {err}"))?;
            Ok(format!("{}{}{}", &text[..start], encoded, &text[end..]))
        }
        VersionFile::Pattern { path, pattern } => {
            let re = RegexBuilder::new(pattern)
                .multi_line(true)
                .build()
                .map_err(|err| format!("invalid pattern {pattern:?}: {err}"))?;
            let range = re
                .captures(text)
                .and_then(|caps| caps.name("version"))
                .map(|m| m.range())
                .ok_or_else(|| format!("{path}: cannot find the version group to rewrite"))?;
            Ok(format!(
                "{}{}{}",
                &text[..range.start],
                version,
                &text[range.end..]
            ))
        }
        VersionFile::Toml { path, table, key } => write_toml_via_edit(table, key, text, version)
            .ok_or_else(|| format!("{path} holds no version where config says it does")),
        VersionFile::CargoLock { path, .. } => {
            let line_match = find_line_version(file, text)
                .ok_or_else(|| format!("{path} holds no version where config says it does"))?;
            let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
            let original = &lines[line_match.line_index];
            let has_cr = original.ends_with('\r');
            let without_cr = original.strip_suffix('\r').unwrap_or(original);
            let indent_len = without_cr.len() - without_cr.trim_start().len();
            let indent = &without_cr[..indent_len];
            let suffix = if has_cr { "\r" } else { "" };
            lines[line_match.line_index] =
                format!("{indent}{} = \"{version}\"{suffix}", line_match.key);
            Ok(lines.join("\n"))
        }
    }
}

pub fn package_version<'a, F>(
    config: &Config,
    name: &str,
    read: &mut F,
) -> Result<Option<String>, String>
where
    F: FnMut(&str) -> Option<&'a str>,
{
    let Some(definition) = config.packages.get(name).and_then(|p| p.version.as_ref()) else {
        return Ok(None);
    };
    let mut versions = BTreeSet::new();
    for file in &definition.files {
        let Some(text) = read(file.path()) else {
            return Err(format!("{} does not exist", file.path()));
        };
        let version = read_version(file, text)?;
        versions.insert(version);
    }
    if versions.len() > 1 {
        let paths: Vec<&str> = definition.files.iter().map(VersionFile::path).collect();
        let found: Vec<&str> = versions.iter().map(String::as_str).collect();
        return Err(format!(
            "{name}'s version files disagree: {} hold {}",
            paths.join(", "),
            found.join(", ")
        ));
    }
    Ok(versions.into_iter().next())
}

pub fn package_version_owned<F>(
    config: &Config,
    name: &str,
    mut read: F,
) -> Result<Option<String>, String>
where
    F: FnMut(&str) -> Option<String>,
{
    let Some(definition) = config.packages.get(name).and_then(|p| p.version.as_ref()) else {
        return Ok(None);
    };
    let mut versions = BTreeSet::new();
    for file in &definition.files {
        let Some(text) = read(file.path()) else {
            return Err(format!("{} does not exist", file.path()));
        };
        let version = read_version(file, &text)?;
        versions.insert(version);
    }
    if versions.len() > 1 {
        let paths: Vec<&str> = definition.files.iter().map(VersionFile::path).collect();
        let found: Vec<&str> = versions.iter().map(String::as_str).collect();
        return Err(format!(
            "{name}'s version files disagree: {} hold {}",
            paths.join(", "),
            found.join(", ")
        ));
    }
    Ok(versions.into_iter().next())
}

pub fn check_versions<F>(
    config: &Config,
    mut read: F,
) -> Result<IndexMap<String, Option<String>>, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    let mut versions = IndexMap::new();
    let mut problems = Vec::new();
    for name in config.packages.keys() {
        match package_version_owned(config, name, &mut read) {
            Ok(version) => {
                versions.insert(name.clone(), version);
            }
            Err(problem) => problems.push(problem),
        }
    }
    if problems.is_empty() {
        Ok(versions)
    } else {
        Err(problems)
    }
}
