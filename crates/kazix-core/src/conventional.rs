//! Pure-Rust, WASM-safe Conventional Commits parser and virtual release note synthesizer.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::changelog::{NoteMetadata, extract_pr_number, is_unversioned_only_note};
use crate::config::{BumpLevel, CommitTypeRule, Config, ReleaseSource};
use crate::notes::{Note, NoteKind};
use crate::versions::stronger_level;

pub const VIRTUAL_NOTE_PREFIX: &str = "commit:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitRecord {
    pub sha: String,
    pub message: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedConventionalCommit {
    pub commit_type: String,
    pub scope: Option<String>,
    pub breaking: bool,
    pub summary: String,
    pub details: Option<String>,
    pub kind: NoteKind,
    pub bump: BumpLevel,
    pub pr: Option<u64>,
    pub section: Option<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolvedReleaseNotes {
    pub notes: Vec<Note>,
    pub note_metadata: IndexMap<String, NoteMetadata>,
}

pub fn is_virtual_note_name(name: &str) -> bool {
    name.starts_with(VIRTUAL_NOTE_PREFIX)
}

fn header_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^(?<type>[a-zA-Z]+)(?:\((?<scope>[^)\r\n]+)\))?(?<breaking>!)?:\s*(?<desc>.+)$",
        )
        .unwrap()
    })
}

fn trailing_pr_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*\(#\d+\)\s*$").unwrap())
}

fn strip_breaking_footer_prefix(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    trimmed
        .strip_prefix("BREAKING CHANGE:")
        .or_else(|| trimmed.strip_prefix("BREAKING-CHANGE:"))
}

pub(crate) fn breaking_descriptions(details: &str) -> Vec<String> {
    let mut descriptions: Vec<String> = Vec::new();
    for line in details.lines() {
        if let Some(text) = strip_breaking_footer_prefix(line) {
            descriptions.push(text.trim_start().to_owned());
        } else if let Some(current) = descriptions.last_mut() {
            current.push('\n');
            current.push_str(line);
        }
    }
    descriptions
}

fn is_git_trailer(line: &str) -> bool {
    if !line.bytes().next().is_some_and(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let token_len = line
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    let rest = &line[token_len..];
    if let Some(after_colon) = rest.strip_prefix(':') {
        return !after_colon.starts_with("//") && !after_colon.starts_with(':');
    }
    if rest.starts_with(char::is_whitespace) {
        let trimmed = rest.trim_start();
        return trimmed.starts_with('#')
            && trimmed
                .as_bytes()
                .get(1)
                .is_some_and(|b| !b.is_ascii_whitespace());
    }
    false
}

fn extract_breaking_change_details(body_lines: &[&str]) -> Option<String> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut flush = |lines: &mut Vec<&str>| {
        if let Some((&first, rest)) = lines.split_first() {
            let has_value = !strip_breaking_footer_prefix(first)
                .unwrap_or("")
                .trim()
                .is_empty()
                || rest.iter().any(|l| !l.trim().is_empty());
            if has_value {
                blocks.push(
                    lines
                        .iter()
                        .map(|l| l.trim_end())
                        .collect::<Vec<_>>()
                        .join("\n")
                        .trim()
                        .to_owned(),
                );
            }
            lines.clear();
        }
    };

    for &line in body_lines {
        if strip_breaking_footer_prefix(line).is_some() {
            flush(&mut current);
            current.push(line.trim_start());
        } else if !current.is_empty() {
            if is_git_trailer(line) {
                flush(&mut current);
            } else {
                current.push(line);
            }
        }
    }
    flush(&mut current);

    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

pub fn parse_conventional_commit(message: &str) -> Option<ParsedConventionalCommit> {
    parse_conventional_commit_with_rules(message, &IndexMap::new())
}

pub fn parse_conventional_commit_with_rules(
    message: &str,
    rules: &IndexMap<String, CommitTypeRule>,
) -> Option<ParsedConventionalCommit> {
    let normalized = message.replace("\r\n", "\n");
    let mut lines = normalized.lines();
    let header = lines.find(|line| !line.trim().is_empty())?.trim();
    let caps = header_regex().captures(header)?;

    let raw_type = caps.name("type")?.as_str().to_ascii_lowercase();
    let scope = caps
        .name("scope")
        .map(|m| m.as_str().trim().to_owned())
        .filter(|s| !s.is_empty());
    let header_breaking = caps.name("breaking").is_some();
    let raw_desc = caps.name("desc")?.as_str().trim();
    if raw_desc.is_empty() {
        return None;
    }

    let body_lines: Vec<&str> = lines.collect();
    let footer_breaking = body_lines
        .iter()
        .any(|line| strip_breaking_footer_prefix(line).is_some());
    let breaking = header_breaking || footer_breaking;

    let custom_rule = rules
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&raw_type))
        .map(|(_, rule)| rule);

    let (kind, base_bump, section, hidden) = if let Some(rule) = custom_rule {
        match rule.bump.as_bump_level() {
            Some(level) => (rule.kind, level, rule.section.clone(), rule.hide),
            None if breaking => (rule.kind, BumpLevel::Major, rule.section.clone(), rule.hide),
            None => return None,
        }
    } else {
        match raw_type.as_str() {
            "feat" => (NoteKind::Feature, BumpLevel::Minor, None, false),
            "fix" => (NoteKind::Fix, BumpLevel::Patch, None, false),
            "perf" => (NoteKind::Improvement, BumpLevel::Patch, None, false),
            "revert" => (NoteKind::Fix, BumpLevel::Patch, None, false),
            _ if breaking => (NoteKind::Improvement, BumpLevel::Major, None, false),
            _ => return None,
        }
    };
    let bump = if breaking {
        BumpLevel::Major
    } else {
        base_bump
    };

    let pr = extract_pr_number(header);
    let cleaned_desc = if pr.is_some() {
        trailing_pr_regex().replace(raw_desc, "").trim().to_owned()
    } else {
        raw_desc.to_owned()
    };
    let summary = if cleaned_desc.is_empty() {
        raw_desc.to_owned()
    } else {
        cleaned_desc
    };

    let details = extract_breaking_change_details(&body_lines);

    Some(ParsedConventionalCommit {
        commit_type: raw_type,
        scope,
        breaking,
        summary,
        details,
        kind,
        bump,
        pr,
        section,
        hidden,
    })
}

pub fn sha_matches(full_or_short: &str, target: &str) -> bool {
    let a = full_or_short.trim();
    let b = target.trim();
    if a.len() < 7 || b.len() < 7 {
        return false;
    }
    if !a.bytes().all(|c| c.is_ascii_hexdigit()) || !b.bytes().all(|c| c.is_ascii_hexdigit()) {
        return false;
    }
    let a_low = a.to_ascii_lowercase();
    let b_low = b.to_ascii_lowercase();
    a_low == b_low || a_low.starts_with(&b_low) || b_low.starts_with(&a_low)
}

pub fn slice_commits_since<'a>(
    commits_newest_first: &'a [CommitRecord],
    cutoff_sha: Option<&str>,
) -> Option<&'a [CommitRecord]> {
    let Some(cutoff) = cutoff_sha else {
        return Some(commits_newest_first);
    };
    let pos = commits_newest_first
        .iter()
        .position(|commit| sha_matches(&commit.sha, cutoff))?;
    Some(&commits_newest_first[..pos])
}

pub fn commit_affects_package(config: &Config, commit: &CommitRecord, package: &str) -> bool {
    let changelog_path = config
        .packages
        .get(package)
        .and_then(|p| p.changelog.as_deref());
    commit.files.iter().any(|path| {
        if config.is_kazix_file(path) || changelog_path == Some(path.as_str()) {
            return false;
        }
        config.package_of(path) == Some(package)
    })
}

pub fn virtual_note_name(sha: &str, existing: &BTreeSet<String>) -> String {
    let trimmed = sha.trim();
    let short: String = trimmed.chars().take(7).collect();
    let candidate = format!("{VIRTUAL_NOTE_PREFIX}{short}");
    if !existing.contains(&candidate) {
        return candidate;
    }
    format!("{VIRTUAL_NOTE_PREFIX}{trimmed}")
}

pub fn resolve_notes_from_commits(
    config: &Config,
    explicit_notes: &[Note],
    commits_by_package: &IndexMap<String, Vec<CommitRecord>>,
) -> ResolvedReleaseNotes {
    if config.release.source == ReleaseSource::Notes {
        return ResolvedReleaseNotes {
            notes: explicit_notes.to_vec(),
            note_metadata: IndexMap::new(),
        };
    }

    let mut notes = Vec::new();
    let mut covered_packages: BTreeSet<String> = BTreeSet::new();

    if config.release.source == ReleaseSource::NotesOrCommits {
        notes.extend(explicit_notes.iter().cloned());
        let has_versioned_explicit = explicit_notes
            .iter()
            .any(|n| !is_unversioned_only_note(config, n));
        if has_versioned_explicit && config.is_single_release() {
            return ResolvedReleaseNotes {
                notes,
                note_metadata: IndexMap::new(),
            };
        }
        for note in explicit_notes {
            for pkg in note.changes.keys() {
                covered_packages.insert(pkg.clone());
            }
        }
    }

    let mut used_names: BTreeSet<String> = notes.iter().map(|n| n.name.clone()).collect();
    let mut virtual_by_sha: IndexMap<String, (Note, NoteMetadata)> = IndexMap::new();

    for (pkg_name, pkg_cfg) in &config.packages {
        if pkg_cfg.version.is_none() || covered_packages.contains(pkg_name) {
            continue;
        }
        let Some(pkg_commits) = commits_by_package.get(pkg_name) else {
            continue;
        };
        for commit in pkg_commits {
            if !commit_affects_package(config, commit, pkg_name) {
                continue;
            }
            let Some(parsed) =
                parse_conventional_commit_with_rules(&commit.message, &config.release.commit_types)
            else {
                continue;
            };
            if let Some((existing_note, _)) = virtual_by_sha.get_mut(&commit.sha) {
                let next_level =
                    stronger_level(existing_note.changes.get(pkg_name).copied(), parsed.bump);
                existing_note.changes.insert(pkg_name.clone(), next_level);
            } else {
                let name = virtual_note_name(&commit.sha, &used_names);
                used_names.insert(name.clone());
                let mut changes = IndexMap::new();
                changes.insert(pkg_name.clone(), parsed.bump);
                let note = Note {
                    name,
                    summary: parsed.summary,
                    details: parsed.details,
                    kind: parsed.kind,
                    changes,
                    drops: Vec::new(),
                    release_as: IndexMap::new(),
                };
                let meta = NoteMetadata {
                    commit: Some(commit.sha.clone()),
                    commit_breaking: Some(parsed.breaking),
                    pr: parsed.pr,
                    pr_url: None,
                    section: parsed.section,
                    hidden: parsed.hidden,
                };
                virtual_by_sha.insert(commit.sha.clone(), (note, meta));
            }
        }
    }

    let mut note_metadata = IndexMap::new();
    for (_, (note, meta)) in virtual_by_sha {
        note_metadata.insert(note.name.clone(), meta);
        notes.push(note);
    }

    ResolvedReleaseNotes {
        notes,
        note_metadata,
    }
}

pub fn resolve_notes_from_history(
    config: &Config,
    explicit_notes: &[Note],
    commits_newest_first: &[CommitRecord],
    package_tag_shas: &IndexMap<String, String>,
) -> Result<ResolvedReleaseNotes, String> {
    if config.release.source == ReleaseSource::Notes {
        return Ok(ResolvedReleaseNotes {
            notes: explicit_notes.to_vec(),
            note_metadata: IndexMap::new(),
        });
    }

    let mut commits_by_package: IndexMap<String, Vec<CommitRecord>> = IndexMap::new();
    for (pkg_name, pkg_cfg) in &config.packages {
        if pkg_cfg.version.is_none() {
            continue;
        }
        let cutoff = package_tag_shas
            .get(pkg_name)
            .map(String::as_str)
            .or(config.release.bootstrap_sha.as_deref());
        let slice = slice_commits_since(commits_newest_first, cutoff).ok_or_else(|| {
            format!(
                "cutoff commit `{}` for package `{pkg_name}` was not found in commit history \
                 (ensure full git history is fetched, e.g. `fetch-depth: 0`, or set `release.bootstrapSha`)",
                cutoff.unwrap_or_default()
            )
        })?;
        commits_by_package.insert(pkg_name.clone(), slice.to_vec());
    }

    Ok(resolve_notes_from_commits(
        config,
        explicit_notes,
        &commits_by_package,
    ))
}
