//! Release planning, deterministic CHANGELOG generation, authored-to-CHANGELOG sync, and Internal folding.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::blocks::compare_versions;
use crate::cascade::{DependencyUpdate, ResolveOptions, resolve_bumps_with};
use crate::config::{
    BreakingChanges, BumpLevel, BumpTiming, Config, PrStrategy, ReleaseMode, VersionFile,
    VersionGroupMode, combined_release_branch, package_release_branch,
};
use crate::conventional::{breaking_descriptions, is_virtual_note_name};
use crate::file_commit::FileChange;
use crate::notes::{Note, NoteDocument, NoteKind, note_path_of, serialize_note_doc};
use crate::release::{Release, release_path_for};
use crate::template::{CompiledTemplate, TemplateContext, TemplateSchema};
use crate::versions::{
    manifest_dependency_updates, manifest_package_names, package_version_with_tags, parse_semver,
    rewrite_manifest_dependencies, write_version,
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleasePlanOptions {
    pub mode_override: Option<ReleaseMode>,
    pub prerelease: Option<String>,
    pub graduate: bool,
    pub snapshot: Option<(String, String)>,
    pub version_overrides: IndexMap<String, String>,
    pub tags: Vec<String>,
}

pub fn collect_note_release_as(notes: &[Note]) -> Result<IndexMap<String, String>, Vec<String>> {
    let mut overrides: IndexMap<String, String> = IndexMap::new();
    let mut problems = Vec::new();
    for note in notes {
        for (pkg, ver) in &note.release_as {
            if let Some(existing) = overrides.get(pkg) {
                if existing != ver {
                    problems.push(format!(
                        "conflicting releaseAs overrides for {pkg}: {existing} vs {ver} (note {})",
                        note.name
                    ));
                }
            } else {
                overrides.insert(pkg.clone(), ver.clone());
            }
        }
    }
    if problems.is_empty() {
        Ok(overrides)
    } else {
        Err(problems)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPackageRelease {
    pub package: String,
    pub current_version: String,
    pub next_version: String,
    pub bump: BumpLevel,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub mode: ReleaseMode,
    pub release_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog_path: Option<String>,
    pub notes: Vec<String>,
    pub updated_dependencies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedGroupRelease {
    pub group: String,
    pub mode: VersionGroupMode,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub packages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePlan {
    pub has_release: bool,
    pub packages: Vec<PlannedPackageRelease>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<PlannedGroupRelease>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub internal_notes: Vec<String>,
    pub consumed_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedRelease {
    pub plan: ReleasePlan,
    pub changes: Vec<FileChange>,
    pub pr_title: String,
    pub pr_body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedReleasePr {
    pub package: Option<String>,
    pub branch: String,
    pub release: ComputedRelease,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_breaking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangelogMetadata {
    pub repository_url: Option<String>,
    pub note_metadata: IndexMap<String, NoteMetadata>,
    pub previous_tags: IndexMap<String, String>,
}

pub struct DeterministicSectionInput<'a> {
    pub package: &'a str,
    pub display_name: &'a str,
    pub version: &'a str,
    pub previous_version: Option<&'a str>,
    pub date: &'a str,
    pub tag: Option<&'a str>,
    pub notes: &'a [&'a Note],
    pub internal_notes: &'a [&'a Note],
    pub updated_dependencies: &'a [DependencyUpdate],
    pub display_names: &'a IndexMap<String, String>,
    pub metadata: &'a ChangelogMetadata,
    pub template: Option<&'a str>,
}

const NOTE_ITEM_SCHEMA: TemplateSchema = TemplateSchema {
    scalars: &[
        "name",
        "kind",
        "summary",
        "details",
        "commit",
        "commit_short",
        "commit_url",
        "pr",
        "pr_url",
        "links",
        "entry",
    ],
    flags: &["breaking"],
    lists: &[],
};

const DEPENDENCY_ITEM_SCHEMA: TemplateSchema = TemplateSchema {
    scalars: &["package", "display_name", "version"],
    flags: &[],
    lists: &[],
};

const CHANGELOG_TEMPLATE_SCHEMA: TemplateSchema = TemplateSchema {
    scalars: &[
        "package",
        "display_name",
        "version",
        "previous_version",
        "date",
        "tag",
        "previous_tag",
        "compare_url",
        "repository_url",
        "default_sections",
    ],
    flags: &[
        "has_features",
        "has_improvements",
        "has_fixes",
        "has_internals",
        "has_updated_dependencies",
        "has_notes",
    ],
    lists: &[
        ("features", &NOTE_ITEM_SCHEMA),
        ("improvements", &NOTE_ITEM_SCHEMA),
        ("fixes", &NOTE_ITEM_SCHEMA),
        ("internals", &NOTE_ITEM_SCHEMA),
        ("notes", &NOTE_ITEM_SCHEMA),
        ("updated_dependencies", &DEPENDENCY_ITEM_SCHEMA),
    ],
};

const PR_PACKAGE_ITEM_SCHEMA: TemplateSchema = TemplateSchema {
    scalars: &[
        "package",
        "display_name",
        "current_version",
        "version",
        "bump",
        "tag",
        "previous_tag",
        "compare_url",
        "section",
    ],
    flags: &[],
    lists: &[],
};

const PR_BODY_TEMPLATE_SCHEMA: TemplateSchema = TemplateSchema {
    scalars: &["date", "repository_url", "pr_title", "package_count"],
    flags: &[],
    lists: &[("packages", &PR_PACKAGE_ITEM_SCHEMA)],
};

pub fn validate_changelog_template(source: &str) -> Result<CompiledTemplate, String> {
    CompiledTemplate::compile(source, &CHANGELOG_TEMPLATE_SCHEMA)
}

pub fn validate_pr_title_template(source: &str) -> Result<CompiledTemplate, String> {
    if source.trim().is_empty() || source.contains(['\r', '\n']) {
        return Err("expected a non-empty, single-line title".to_owned());
    }
    CompiledTemplate::compile(
        source,
        &TemplateSchema {
            scalars: &["package_summary"],
            flags: &[],
            lists: &[],
        },
    )
}

pub fn validate_pr_body_template(source: &str) -> Result<CompiledTemplate, String> {
    CompiledTemplate::compile(source, &PR_BODY_TEMPLATE_SCHEMA)
}

pub fn normalize_repository_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let cleaned = trimmed.strip_suffix(".git").unwrap_or(trimmed);
    if let Some(rest) = cleaned.strip_prefix("git@github.com:") {
        let slug = rest.trim_matches('/');
        if is_owner_repo_slug(slug) {
            return Some(format!("https://github.com/{slug}"));
        }
        return None;
    }
    if let Some(rest) = cleaned.strip_prefix("ssh://git@github.com/") {
        let slug = rest.trim_matches('/');
        if is_owner_repo_slug(slug) {
            return Some(format!("https://github.com/{slug}"));
        }
        return None;
    }
    if cleaned.starts_with("https://") || cleaned.starts_with("http://") {
        let without_creds = strip_url_credentials(cleaned);
        return Some(without_creds);
    }
    if is_owner_repo_slug(cleaned) {
        return Some(format!("https://github.com/{cleaned}"));
    }
    None
}

fn is_owner_repo_slug(slug: &str) -> bool {
    let Some((owner, repo)) = slug.split_once('/') else {
        return false;
    };
    !owner.is_empty()
        && !repo.is_empty()
        && !repo.contains('/')
        && !slug.chars().any(char::is_whitespace)
}

fn strip_url_credentials(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if let Some((_, host)) = authority.rsplit_once('@') {
        format!("{scheme}://{host}{}", &rest[authority_end..])
    } else {
        url.to_owned()
    }
}

pub fn extract_pr_number(subject: &str) -> Option<u64> {
    static SQUASH_PR_RE: OnceLock<Regex> = OnceLock::new();
    let squash_re = SQUASH_PR_RE.get_or_init(|| Regex::new(r"\(#(\d+)\)").unwrap());
    if let Some(caps) = squash_re.captures(subject)
        && let Some(num) = caps.get(1).and_then(|m| m.as_str().parse::<u64>().ok())
    {
        return Some(num);
    }
    static MERGE_PR_RE: OnceLock<Regex> = OnceLock::new();
    let merge_re = MERGE_PR_RE.get_or_init(|| Regex::new(r"Merge pull request #(\d+)\b").unwrap());
    merge_re
        .captures(subject)
        .and_then(|caps| caps.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
}

fn manifest_package_name<F>(file: &VersionFile, read_file: &mut F) -> Option<String>
where
    F: FnMut(&str) -> Option<String>,
{
    match file {
        VersionFile::Json { path, .. } => {
            let text = read_file(path)?;
            let doc: serde_json::Value = serde_json::from_str(&text).ok()?;
            doc.get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        }
        VersionFile::Toml { path, table, .. }
            if matches!(table.as_str(), "package" | "project" | "tool.poetry") =>
        {
            let text = read_file(path)?;
            let doc: toml_edit::DocumentMut = text.parse().ok()?;
            let mut item = doc.as_item();
            for segment in table.split('.') {
                item = item.get(segment)?;
            }
            item.get("name")?
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        }
        _ => None,
    }
}

pub fn package_display_name<F>(config: &Config, package: &str, read_file: &mut F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    if let Some(pkg) = config.packages.get(package) {
        if let Some(explicit) = pkg.display_name.as_deref() {
            return explicit.to_owned();
        }
        if let Some(version) = &pkg.version {
            for vf in &version.files {
                if let Some(name) = manifest_package_name(vf, read_file) {
                    return name;
                }
            }
        }
    }
    package.to_owned()
}

pub fn resolve_display_names<F>(config: &Config, read_file: &mut F) -> IndexMap<String, String>
where
    F: FnMut(&str) -> Option<String>,
{
    config
        .packages
        .keys()
        .map(|key| (key.clone(), package_display_name(config, key, read_file)))
        .collect()
}

pub fn internal_notes_carrier<'a>(
    config: &'a Config,
    released_packages: &BTreeSet<&str>,
) -> Option<&'a str> {
    config
        .packages
        .keys()
        .map(String::as_str)
        .find(|pkg| released_packages.contains(pkg))
}

pub fn is_unversioned_only_note(config: &Config, note: &Note) -> bool {
    let mut keys = note.changes.keys().chain(note.release_as.keys()).peekable();
    keys.peek().is_some()
        && keys.all(|pkg| {
            config
                .packages
                .get(pkg)
                .is_some_and(|p| p.version.is_none())
        })
}

pub fn plan_release<F>(
    config: &Config,
    read_file: F,
    pending_notes: &[Note],
    mode_override: Option<ReleaseMode>,
) -> Result<ReleasePlan, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    plan_release_with(
        config,
        read_file,
        pending_notes,
        &ReleasePlanOptions {
            mode_override,
            ..Default::default()
        },
    )
}

pub fn plan_release_with<F>(
    config: &Config,
    mut read_file: F,
    pending_notes: &[Note],
    options: &ReleasePlanOptions,
) -> Result<ReleasePlan, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    let mut base_versions = IndexMap::new();
    let mut problems = Vec::new();
    for (name, pkg) in &config.packages {
        if pkg.version.is_none() {
            continue;
        }
        match package_version_with_tags(config, name, &mut read_file, &options.tags) {
            Ok(Some(ver)) => {
                base_versions.insert(name.clone(), ver);
            }
            Ok(None) => {}
            Err(err) => problems.push(err),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }

    let mut versioned_notes = Vec::new();
    let mut internal_notes = Vec::new();
    for note in pending_notes {
        if is_unversioned_only_note(config, note) {
            internal_notes.push(note.clone());
        } else {
            versioned_notes.push(note.clone());
        }
    }

    let mut version_overrides = collect_note_release_as(pending_notes)?;
    for (pkg, ver) in &options.version_overrides {
        version_overrides.insert(pkg.clone(), ver.clone());
    }

    let internal_names: Vec<String> = internal_notes.iter().map(|n| n.name.clone()).collect();
    if versioned_notes.is_empty() && options.version_overrides.is_empty() {
        return Ok(ReleasePlan {
            has_release: false,
            packages: Vec::new(),
            groups: Vec::new(),
            tags: Vec::new(),
            internal_notes: internal_names,
            consumed_notes: Vec::new(),
        });
    }

    let mut direct: IndexMap<String, BumpLevel> = IndexMap::new();
    if let Some(primary) = &config.release.package {
        let mut level = None;
        for note in pending_notes {
            if let Some(&asked) = note.changes.get(primary) {
                level = Some(crate::versions::stronger_level(level, asked));
            }
        }
        direct.insert(primary.clone(), level.unwrap_or(BumpLevel::Patch));
    } else {
        for (name, pkg) in &config.packages {
            if pkg
                .version
                .as_ref()
                .is_none_or(|v| v.bump != BumpTiming::Release)
            {
                continue;
            }
            let mut level = None;
            for note in &versioned_notes {
                if let Some(&asked) = note.changes.get(name) {
                    level = Some(crate::versions::stronger_level(level, asked));
                } else if note.release_as.contains_key(name) {
                    level = Some(crate::versions::stronger_level(level, BumpLevel::Patch));
                }
            }
            if let Some(lvl) = level {
                direct.insert(name.clone(), lvl);
            }
        }
    }

    if direct.is_empty() && version_overrides.is_empty() {
        return Ok(ReleasePlan {
            has_release: false,
            packages: Vec::new(),
            groups: Vec::new(),
            tags: Vec::new(),
            internal_notes: internal_names,
            consumed_notes: Vec::new(),
        });
    }

    let resolve_opts = ResolveOptions {
        prerelease: options.prerelease.clone(),
        graduate: options.graduate,
        snapshot: options.snapshot.clone(),
        version_overrides,
    };
    let cascade = resolve_bumps_with(
        config,
        &direct,
        Some(BumpTiming::Release),
        &base_versions,
        &resolve_opts,
    )
    .map_err(|err| vec![err])?;

    let released_set: BTreeSet<&str> = cascade.next_versions.keys().map(String::as_str).collect();
    let mut packages = Vec::with_capacity(cascade.next_versions.len());
    for (pkg_name, next_ver) in &cascade.next_versions {
        let current_ver = base_versions[pkg_name].clone();
        let bump = cascade.levels[pkg_name];
        let mode = options
            .mode_override
            .unwrap_or_else(|| config.effective_release_mode(Some(pkg_name)));
        let tag = config.release_tag_for(pkg_name, next_ver);
        let release_path = release_path_for(config, Some(pkg_name), next_ver);
        let changelog_path = config.packages[pkg_name].changelog.clone();

        let pkg_notes: Vec<String> = if config.release.package.as_deref() == Some(pkg_name.as_str())
        {
            versioned_notes.iter().map(|n| n.name.clone()).collect()
        } else {
            versioned_notes
                .iter()
                .filter(|n| n.changes.contains_key(pkg_name) || n.release_as.contains_key(pkg_name))
                .map(|n| n.name.clone())
                .collect()
        };

        let updated_dependencies = cascade
            .updated_dependencies
            .get(pkg_name)
            .map(|deps| {
                deps.iter()
                    .map(|d| format!("{}@{}", d.package, d.version))
                    .collect()
            })
            .unwrap_or_default();

        let group = config.group_of(pkg_name).map(|(g, _)| g.to_owned());

        packages.push(PlannedPackageRelease {
            package: pkg_name.clone(),
            current_version: current_ver,
            next_version: next_ver.clone(),
            bump,
            tag,
            group,
            mode,
            release_path,
            changelog_path,
            notes: pkg_notes,
            updated_dependencies,
        });
    }

    let mut groups = Vec::new();
    for (group_name, group_cfg) in &config.groups {
        let released_members: Vec<String> = group_cfg
            .packages
            .iter()
            .filter(|member| cascade.next_versions.contains_key(*member))
            .cloned()
            .collect();
        if released_members.is_empty() {
            continue;
        }
        let mut group_version = cascade.next_versions[&released_members[0]].clone();
        for member in released_members.iter().skip(1) {
            let member_ver = &cascade.next_versions[member];
            if compare_versions(member_ver, &group_version).is_gt() {
                group_version = member_ver.clone();
            }
        }
        let group_tag = config.group_tag_for(group_name, &group_version);
        groups.push(PlannedGroupRelease {
            group: group_name.clone(),
            mode: group_cfg.mode,
            version: group_version,
            tag: group_tag,
            packages: released_members,
        });
    }

    let tags = crate::publication::preview(config, &packages)?
        .into_iter()
        .filter(|p| p.policy != crate::config::Publish::None)
        .map(|p| p.tag)
        .collect();

    let consumed_notes: Vec<String> = pending_notes
        .iter()
        .filter(|note| {
            !is_virtual_note_name(&note.name)
                && (config.is_single_release()
                    || is_unversioned_only_note(config, note)
                    || note
                        .changes
                        .keys()
                        .chain(note.release_as.keys())
                        .any(|pkg| released_set.contains(pkg.as_str())))
        })
        .map(|note| note.name.clone())
        .collect();

    Ok(ReleasePlan {
        has_release: true,
        packages,
        groups,
        tags,
        internal_notes: internal_names,
        consumed_notes,
    })
}

struct RenderedNoteParts {
    entry: String,
    details: Option<String>,
    commit: Option<String>,
    commit_short: Option<String>,
    commit_url: Option<String>,
    pr: Option<String>,
    pr_url: Option<String>,
    links: Option<String>,
}

fn note_bullet(summary: &str, links: Option<&str>, details: Option<&str>) -> String {
    let mut entry = match links {
        Some(links) => format!("- {summary} ({links})"),
        None => format!("- {summary}"),
    };
    if let Some(body) = details {
        entry.push('\n');
        append_indented(&mut entry, body);
    }
    entry
}

fn append_indented(entry: &mut String, body: &str) {
    for line in body.lines() {
        entry.push('\n');
        if !line.trim().is_empty() {
            entry.push_str("  ");
            entry.push_str(line);
        }
    }
}

fn format_note_parts(
    note: &Note,
    meta: Option<&NoteMetadata>,
    repo_url: Option<&str>,
    breaking: bool,
) -> RenderedNoteParts {
    let commit = meta
        .and_then(|m| m.commit.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let commit_short = commit
        .as_deref()
        .map(|sha| sha.chars().take(7).collect::<String>());
    let commit_url = match (repo_url, commit.as_deref()) {
        (Some(repo), Some(sha)) => Some(format!("{repo}/commit/{sha}")),
        _ => None,
    };

    let pr = meta.and_then(|m| m.pr).map(|n| n.to_string());
    let pr_url = meta
        .and_then(|m| m.pr_url.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| match (repo_url, pr.as_deref()) {
            (Some(repo), Some(num)) => Some(format!("{repo}/pull/{num}")),
            _ => None,
        });

    let mut link_parts = Vec::new();
    if let Some(num) = pr.as_deref() {
        match pr_url.as_deref() {
            Some(url) => link_parts.push(format!("[#{num}]({url})")),
            None => link_parts.push(format!("#{num}")),
        }
    } else if let Some(url) = pr_url.as_deref() {
        link_parts.push(format!("[PR]({url})"));
    }
    if let Some(short) = commit_short.as_deref() {
        match commit_url.as_deref() {
            Some(url) => link_parts.push(format!("[`{short}`]({url})")),
            None => link_parts.push(format!("`{short}`")),
        }
    }
    let links = (!link_parts.is_empty()).then(|| link_parts.join(", "));

    let details = note
        .details
        .as_deref()
        .map(|d| d.replace("\r\n", "\n"))
        .map(|d| d.trim().to_owned())
        .filter(|d| !d.is_empty());
    let marker = if breaking { "**Breaking** · " } else { "" };
    let summary = format!("{marker}{}", note.summary.trim());
    let entry = note_bullet(&summary, links.as_deref(), details.as_deref());

    RenderedNoteParts {
        entry,
        details,
        commit,
        commit_short,
        commit_url,
        pr,
        pr_url,
        links,
    }
}

fn note_item_context(note: &Note, parts: &RenderedNoteParts) -> TemplateContext {
    TemplateContext::new()
        .text("name", &note.name)
        .text("kind", note.kind.as_str())
        .text("summary", note.summary.trim())
        .opt_text("details", parts.details.clone())
        .opt_text("commit", parts.commit.clone())
        .opt_text("commit_short", parts.commit_short.clone())
        .opt_text("commit_url", parts.commit_url.clone())
        .opt_text("pr", parts.pr.clone())
        .opt_text("pr_url", parts.pr_url.clone())
        .opt_text("links", parts.links.clone())
        .text("entry", &parts.entry)
}

fn join_note_entries(entries: &[(String, bool)]) -> String {
    let mut out = String::new();
    for (idx, (entry, has_details)) in entries.iter().enumerate() {
        if idx > 0 {
            let prev_has_details = entries[idx - 1].1;
            if prev_has_details || *has_details {
                out.push_str("\n\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str(entry);
    }
    out
}

pub fn render_deterministic_section(
    version: &str,
    date: &str,
    notes: &[&Note],
    internal_notes: &[&Note],
    updated_dependencies: &[DependencyUpdate],
) -> String {
    let empty_names = IndexMap::new();
    let empty_meta = ChangelogMetadata::default();
    render_deterministic_section_with_options(&DeterministicSectionInput {
        package: "",
        display_name: "",
        version,
        previous_version: None,
        date,
        tag: None,
        notes,
        internal_notes,
        updated_dependencies,
        display_names: &empty_names,
        metadata: &empty_meta,
        template: None,
    })
    .expect("default deterministic section template is infallible")
}

pub fn render_deterministic_section_with_options(
    input: &DeterministicSectionInput<'_>,
) -> Result<String, String> {
    render_section(input, None)
}

pub(crate) fn render_section(
    input: &DeterministicSectionInput<'_>,
    config: Option<&Config>,
) -> Result<String, String> {
    let includes_package = |package: &str| match config {
        Some(cfg) if cfg.release.package.as_deref() == Some(input.package) => cfg
            .packages
            .get(package)
            .is_some_and(|p| p.version.is_some()),
        _ => input.package.is_empty() || package == input.package,
    };
    let repo_url = input
        .metadata
        .repository_url
        .as_deref()
        .and_then(normalize_repository_url);
    let previous_tag = input
        .metadata
        .previous_tags
        .get(input.package)
        .map(String::as_str);
    let compare_url = match (repo_url.as_deref(), previous_tag, input.tag) {
        (Some(repo), Some(prev), Some(curr)) if prev != curr => {
            Some(format!("{repo}/compare/{prev}...{curr}"))
        }
        _ => None,
    };

    let layout = config
        .map(|cfg| cfg.release.breaking_changes)
        .unwrap_or_default();
    let mut breaking_entries = Vec::new();
    let mut feature_entries = Vec::new();
    let mut improvement_entries = Vec::new();
    let mut fix_entries = Vec::new();
    let mut custom_sections: IndexMap<String, Vec<(String, bool)>> = IndexMap::new();
    let mut internal_entries = Vec::new();

    let mut feature_ctxs = Vec::new();
    let mut improvement_ctxs = Vec::new();
    let mut fix_ctxs = Vec::new();
    let mut internal_ctxs = Vec::new();
    let mut all_note_ctxs = Vec::new();

    for note in input.notes {
        let meta = input.metadata.note_metadata.get(&note.name);
        if meta.is_some_and(|m| m.hidden) {
            continue;
        }
        let breaking = meta.and_then(|m| m.commit_breaking).unwrap_or_else(|| {
            note.changes
                .iter()
                .any(|(package, level)| *level == BumpLevel::Major && includes_package(package))
        });
        let parts = format_note_parts(note, meta, repo_url.as_deref(), breaking);
        let ctx = note_item_context(note, &parts).flag("breaking", breaking);
        let pair = if breaking && layout == BreakingChanges::Section {
            let links = parts.links.as_deref();
            let summary = note.summary.trim();
            let descriptions = parts
                .details
                .as_deref()
                .filter(|_| meta.is_some_and(|m| m.commit_breaking == Some(true)))
                .map(breaking_descriptions)
                .unwrap_or_default();
            if descriptions.is_empty() {
                breaking_entries.push((note_bullet(summary, links, None), false));
                (
                    note_bullet(summary, links, parts.details.as_deref()),
                    parts.details.is_some(),
                )
            } else {
                for description in descriptions {
                    let text = description.trim_end();
                    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
                    if first.is_empty() {
                        breaking_entries.push((note_bullet(summary, links, Some(rest)), true));
                        continue;
                    }
                    let mut warning = note_bullet(first, links, None);
                    append_indented(&mut warning, rest);
                    breaking_entries.push((warning, !rest.is_empty()));
                }
                (note_bullet(summary, links, None), false)
            }
        } else {
            (parts.entry, parts.details.is_some())
        };
        all_note_ctxs.push(ctx.clone());
        let custom_section = meta.and_then(|m| m.section.as_deref());
        if let Some(section) = custom_section {
            custom_sections
                .entry(section.to_owned())
                .or_default()
                .push(pair.clone());
        }
        match note.kind {
            NoteKind::Feature => {
                if custom_section.is_none() {
                    feature_entries.push(pair);
                }
                feature_ctxs.push(ctx);
            }
            NoteKind::Improvement => {
                if custom_section.is_none() {
                    improvement_entries.push(pair);
                }
                improvement_ctxs.push(ctx);
            }
            NoteKind::Fix => {
                if custom_section.is_none() {
                    fix_entries.push(pair);
                }
                fix_ctxs.push(ctx);
            }
            NoteKind::Internal => {
                if custom_section.is_none() {
                    internal_entries.push(pair);
                }
                internal_ctxs.push(ctx);
            }
        }
    }
    for note in input.internal_notes {
        let meta = input.metadata.note_metadata.get(&note.name);
        let parts = format_note_parts(note, meta, repo_url.as_deref(), false);
        let ctx = note_item_context(note, &parts);
        internal_entries.push((parts.entry, parts.details.is_some()));
        internal_ctxs.push(ctx);
    }

    let mut dep_lines = Vec::with_capacity(input.updated_dependencies.len());
    let mut dep_ctxs = Vec::with_capacity(input.updated_dependencies.len());
    for dep in input.updated_dependencies {
        let dep_display = input
            .display_names
            .get(&dep.package)
            .map(String::as_str)
            .unwrap_or(&dep.package);
        dep_lines.push(format!(
            "- Updated dependency `{dep_display}@{}`",
            dep.version
        ));
        dep_ctxs.push(
            TemplateContext::new()
                .text("package", &dep.package)
                .text("display_name", dep_display)
                .text("version", &dep.version),
        );
    }

    let mut body_sections = Vec::new();
    if !breaking_entries.is_empty() {
        body_sections.push(format!(
            "### ⚠ BREAKING CHANGES\n\n{}",
            join_note_entries(&breaking_entries)
        ));
    }
    if !feature_entries.is_empty() {
        body_sections.push(format!(
            "### Features\n\n{}",
            join_note_entries(&feature_entries)
        ));
    }
    if !improvement_entries.is_empty() {
        body_sections.push(format!(
            "### Improvements\n\n{}",
            join_note_entries(&improvement_entries)
        ));
    }
    if !fix_entries.is_empty() {
        body_sections.push(format!("### Fixes\n\n{}", join_note_entries(&fix_entries)));
    }
    for (section, entries) in &custom_sections {
        if !entries.is_empty() {
            body_sections.push(format!("### {section}\n\n{}", join_note_entries(entries)));
        }
    }
    if !dep_lines.is_empty() {
        body_sections.push(format!(
            "### Updated dependencies\n\n{}",
            dep_lines.join("\n")
        ));
    }
    if !internal_entries.is_empty() {
        body_sections.push(format!(
            "### Internal\n\n{}",
            join_note_entries(&internal_entries)
        ));
    }
    let default_sections = body_sections.join("\n\n");

    if let Some(tpl_src) = input.template {
        let compiled = validate_changelog_template(tpl_src)?;
        let ctx = TemplateContext::new()
            .text("package", input.package)
            .text("display_name", input.display_name)
            .text("version", input.version)
            .opt_text(
                "previous_version",
                input.previous_version.map(str::to_owned),
            )
            .text("date", input.date)
            .opt_text("tag", input.tag.map(str::to_owned))
            .opt_text("previous_tag", previous_tag.map(str::to_owned))
            .opt_text("compare_url", compare_url)
            .opt_text("repository_url", repo_url)
            .text("default_sections", default_sections)
            .flag("has_features", !feature_ctxs.is_empty())
            .flag("has_improvements", !improvement_ctxs.is_empty())
            .flag("has_fixes", !fix_ctxs.is_empty())
            .flag("has_internals", !internal_ctxs.is_empty())
            .flag("has_updated_dependencies", !dep_ctxs.is_empty())
            .flag("has_notes", !all_note_ctxs.is_empty())
            .list("features", feature_ctxs)
            .list("improvements", improvement_ctxs)
            .list("fixes", fix_ctxs)
            .list("internals", internal_ctxs)
            .list("notes", all_note_ctxs)
            .list("updated_dependencies", dep_ctxs);
        return Ok(compiled.render(&ctx).trim().to_owned());
    }

    let heading = match compare_url {
        Some(url) => format!("## [{}]({url}) ({})", input.version, input.date),
        None => format!("## {} ({})", input.version, input.date),
    };
    if default_sections.is_empty() {
        Ok(heading)
    } else {
        Ok(format!("{heading}\n\n{default_sections}"))
    }
}

pub fn render_authored_changelog_section(release: &Release, internal_notes: &[&Note]) -> String {
    let mut out = format!(
        "## {} ({}) — {}\n\n{}",
        release.version,
        release.date,
        release.title,
        release.body.trim()
    );
    if !internal_notes.is_empty() && !release.body.contains("### Internal") {
        let entries: Vec<(String, bool)> = internal_notes
            .iter()
            .map(|n| {
                let parts = format_note_parts(n, None, None, false);
                (parts.entry, parts.details.is_some())
            })
            .collect();
        out.push_str(&format!(
            "\n\n### Internal\n\n{}",
            join_note_entries(&entries)
        ));
    }
    out
}

pub fn upsert_changelog(
    existing: Option<&str>,
    package_title: &str,
    version: &str,
    section: &str,
) -> String {
    let trimmed_section = section.trim();
    let Some(raw) = existing else {
        return format!("# {package_title}\n\n{trimmed_section}\n");
    };
    let normalized = raw.replace("\r\n", "\n");
    if normalized.trim().is_empty() {
        return format!("# {package_title}\n\n{trimmed_section}\n");
    }

    let version_prefix_space = format!("## {version} ");
    let version_prefix_paren = format!("## {version}(");
    let version_prefix_bracket = format!("## [{version}]");
    let version_exact = format!("## {version}");

    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut heading_indices = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if line.starts_with("## ") {
            heading_indices.push(idx);
        }
    }

    for (pos, &start_idx) in heading_indices.iter().enumerate() {
        let line = lines[start_idx].trim_end();
        if line == version_exact
            || line.starts_with(&version_prefix_space)
            || line.starts_with(&version_prefix_paren)
            || line
                .strip_prefix(&version_prefix_bracket)
                .is_some_and(|rest| {
                    rest.is_empty() || rest.starts_with('(') || rest.starts_with(' ')
                })
        {
            let end_idx = heading_indices.get(pos + 1).copied().unwrap_or(lines.len());
            let before = lines[..start_idx].join("\n");
            let after = lines[end_idx..].join("\n");
            let mut result = String::new();
            if !before.trim_end().is_empty() {
                result.push_str(before.trim_end());
                result.push_str("\n\n");
            }
            result.push_str(trimmed_section);
            if !after.trim().is_empty() {
                result.push_str("\n\n");
                result.push_str(after.trim_start_matches('\n').trim_end());
            }
            result.push('\n');
            return result;
        }
    }

    if let Some(&first_heading) = heading_indices.first() {
        let header = lines[..first_heading].join("\n");
        let rest = lines[first_heading..].join("\n");
        let mut result = String::new();
        if !header.trim_end().is_empty() {
            result.push_str(header.trim_end());
            result.push_str("\n\n");
        }
        result.push_str(trimmed_section);
        if !rest.trim().is_empty() {
            result.push_str("\n\n");
            result.push_str(rest.trim_end());
        }
        result.push('\n');
        return result;
    }

    format!("{}\n\n{}\n", normalized.trim_end(), trimmed_section)
}

pub fn compute_deterministic_release<F>(
    config: &Config,
    read_file: F,
    pending_notes: &[Note],
    date: &str,
) -> Result<ComputedRelease, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    compute_deterministic_release_full(
        config,
        read_file,
        pending_notes,
        date,
        &ReleasePlanOptions::default(),
        &ChangelogMetadata::default(),
    )
}

pub fn compute_deterministic_release_with<F>(
    config: &Config,
    read_file: F,
    pending_notes: &[Note],
    date: &str,
    options: &ReleasePlanOptions,
) -> Result<ComputedRelease, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    compute_deterministic_release_full(
        config,
        read_file,
        pending_notes,
        date,
        options,
        &ChangelogMetadata::default(),
    )
}

pub fn compute_deterministic_release_with_metadata<F>(
    config: &Config,
    read_file: F,
    pending_notes: &[Note],
    date: &str,
    metadata: &ChangelogMetadata,
) -> Result<ComputedRelease, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    compute_deterministic_release_full(
        config,
        read_file,
        pending_notes,
        date,
        &ReleasePlanOptions::default(),
        metadata,
    )
}

struct StagePackageContext<'a> {
    config: &'a Config,
    display_names: &'a IndexMap<String, String>,
    note_map: &'a IndexMap<&'a str, &'a Note>,
    internal_refs: &'a [&'a Note],
    date: &'a str,
    repo_url: Option<&'a str>,
    metadata: &'a ChangelogMetadata,
    changelog_template: Option<&'a str>,
}

struct StagedPackageRelease {
    section: String,
    dep_updates: Vec<DependencyUpdate>,
    pr_ctx: TemplateContext,
}

fn stage_package_release_writes<F>(
    ctx: &StagePackageContext<'_>,
    pkg_plan: &PlannedPackageRelease,
    is_carrier: bool,
    read_file: &mut F,
    changes_by_path: &mut IndexMap<String, FileChange>,
    problems: &mut Vec<String>,
) -> Option<StagedPackageRelease>
where
    F: FnMut(&str) -> Option<String>,
{
    let pkg_cfg = &ctx.config.packages[&pkg_plan.package];
    let display_name = ctx
        .display_names
        .get(&pkg_plan.package)
        .map(String::as_str)
        .unwrap_or(&pkg_plan.package);

    if let Some(version_cfg) = &pkg_cfg.version {
        for vf in &version_cfg.files {
            let current_text = match changes_by_path.get(vf.path()) {
                Some(FileChange::Write { text, .. }) => Some(text.clone()),
                Some(FileChange::Remove { .. }) => None,
                None => read_file(vf.path()),
            };
            let Some(text) = current_text else {
                if vf.is_optional() {
                    continue;
                }
                problems.push(format!("{} does not exist", vf.path()));
                continue;
            };
            match write_version(vf, &text, &pkg_plan.next_version) {
                Ok(updated) => {
                    changes_by_path.insert(
                        vf.path().to_owned(),
                        FileChange::Write {
                            path: vf.path().to_owned(),
                            text: updated,
                        },
                    );
                }
                Err(err) => problems.push(err),
            }
        }
    }

    let pkg_notes: Vec<&Note> = pkg_plan
        .notes
        .iter()
        .filter_map(|name| ctx.note_map.get(name.as_str()).copied())
        .collect();
    let dep_updates: Vec<DependencyUpdate> = pkg_plan
        .updated_dependencies
        .iter()
        .filter_map(|s| {
            s.rsplit_once('@').map(|(p, v)| DependencyUpdate {
                package: p.to_owned(),
                version: v.to_owned(),
            })
        })
        .collect();
    let pkg_internals = if is_carrier { ctx.internal_refs } else { &[] };

    let input = DeterministicSectionInput {
        package: &pkg_plan.package,
        display_name,
        version: &pkg_plan.next_version,
        previous_version: Some(&pkg_plan.current_version),
        date: ctx.date,
        tag: Some(&pkg_plan.tag),
        notes: &pkg_notes,
        internal_notes: pkg_internals,
        updated_dependencies: &dep_updates,
        display_names: ctx.display_names,
        metadata: ctx.metadata,
        template: ctx.changelog_template,
    };
    let section = match render_section(&input, Some(ctx.config)) {
        Ok(rendered) => rendered,
        Err(err) => {
            problems.push(format!("release.templates.changelog: {err}"));
            return None;
        }
    };

    if let Some(cl_path) = pkg_plan.changelog_path.as_deref() {
        let existing = match changes_by_path.get(cl_path) {
            Some(FileChange::Write { text, .. }) => Some(text.clone()),
            _ => read_file(cl_path),
        };
        let updated_cl = upsert_changelog(
            existing.as_deref(),
            display_name,
            &pkg_plan.next_version,
            &section,
        );
        changes_by_path.insert(
            cl_path.to_owned(),
            FileChange::Write {
                path: cl_path.to_owned(),
                text: updated_cl,
            },
        );
    }

    let previous_tag = ctx.metadata.previous_tags.get(&pkg_plan.package).cloned();
    let compare_url = match (ctx.repo_url, previous_tag.as_deref()) {
        (Some(repo), Some(prev)) if prev != pkg_plan.tag => {
            Some(format!("{repo}/compare/{prev}...{}", pkg_plan.tag))
        }
        _ => None,
    };
    let pr_ctx = TemplateContext::new()
        .text("package", &pkg_plan.package)
        .text("display_name", display_name)
        .text("current_version", &pkg_plan.current_version)
        .text("version", &pkg_plan.next_version)
        .text("bump", pkg_plan.bump.as_str())
        .text("tag", &pkg_plan.tag)
        .opt_text("previous_tag", previous_tag)
        .opt_text("compare_url", compare_url)
        .text("section", &section);

    Some(StagedPackageRelease {
        section,
        dep_updates,
        pr_ctx,
    })
}

fn render_pr_title(
    config: &Config,
    packages: &[PlannedPackageRelease],
    display_names: &IndexMap<String, String>,
) -> Result<String, Vec<String>> {
    let template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.pr_title.as_deref());
    let Some(source) = template else {
        let separator = if packages.len() == 1 { " " } else { "@" };
        let entries = packages
            .iter()
            .map(|pkg| {
                let name = display_names.get(&pkg.package).unwrap_or(&pkg.package);
                format!("{name}{separator}{}", pkg.next_version)
            })
            .collect::<Vec<_>>();
        return Ok(format!("Release {}", entries.join(", ")));
    };

    let compiled = validate_pr_title_template(source)
        .map_err(|err| vec![format!("release.templates.prTitle: {err}")])?;
    let mut entries = packages
        .iter()
        .map(|pkg| format!("{} {}", pkg.package, pkg.next_version))
        .collect::<Vec<_>>();
    let summary = match entries.pop() {
        Some(last) if !entries.is_empty() => format!("{} and {last}", entries.join(", ")),
        Some(only) => only,
        None => String::new(),
    };
    Ok(compiled
        .render(&TemplateContext::new().text("package_summary", summary))
        .trim()
        .to_owned())
}

fn render_pr_body_with_template(
    pr_body_template: Option<&str>,
    date: &str,
    repo_url: Option<String>,
    pr_title: &str,
    pr_package_ctxs: Vec<TemplateContext>,
    fallback: String,
) -> Result<String, Vec<String>> {
    let Some(tpl_src) = pr_body_template else {
        return Ok(fallback);
    };
    let compiled = validate_pr_body_template(tpl_src)
        .map_err(|err| vec![format!("release.templates.prBody: {err}")])?;
    let ctx = TemplateContext::new()
        .text("date", date)
        .opt_text("repository_url", repo_url)
        .text("pr_title", pr_title)
        .text("package_count", pr_package_ctxs.len().to_string())
        .list("packages", pr_package_ctxs);
    let rendered = compiled.render(&ctx);
    Ok(if rendered.ends_with('\n') {
        rendered
    } else {
        format!("{rendered}\n")
    })
}

pub fn compute_deterministic_release_full<F>(
    config: &Config,
    mut read_file: F,
    pending_notes: &[Note],
    date: &str,
    options: &ReleasePlanOptions,
    metadata: &ChangelogMetadata,
) -> Result<ComputedRelease, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    let effective_tags = if !options.tags.is_empty() {
        options.tags.clone()
    } else {
        metadata.previous_tags.values().cloned().collect()
    };
    let plan_opts = ReleasePlanOptions {
        mode_override: Some(ReleaseMode::Deterministic),
        prerelease: options.prerelease.clone(),
        graduate: options.graduate,
        snapshot: options.snapshot.clone(),
        version_overrides: options.version_overrides.clone(),
        tags: effective_tags,
    };
    let plan = plan_release_with(config, &mut read_file, pending_notes, &plan_opts)?;
    if !plan.has_release {
        return Ok(ComputedRelease {
            plan,
            changes: Vec::new(),
            pr_title: String::new(),
            pr_body: String::new(),
        });
    }

    let display_names = resolve_display_names(config, &mut read_file);
    let changelog_template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.changelog.as_deref());
    let pr_body_template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.pr_body.as_deref());
    let repo_url = metadata
        .repository_url
        .as_deref()
        .and_then(normalize_repository_url);

    let note_map: IndexMap<&str, &Note> =
        pending_notes.iter().map(|n| (n.name.as_str(), n)).collect();
    let internal_refs: Vec<&Note> = plan
        .internal_notes
        .iter()
        .filter_map(|name| note_map.get(name.as_str()).copied())
        .collect();

    let released_set: BTreeSet<&str> = plan.packages.iter().map(|p| p.package.as_str()).collect();
    let carrier = internal_notes_carrier(config, &released_set);

    let mut changes_by_path: IndexMap<String, FileChange> = IndexMap::new();
    let mut pr_sections = Vec::new();
    let mut pr_package_ctxs = Vec::new();
    let mut problems = Vec::new();

    let stage_ctx = StagePackageContext {
        config,
        display_names: &display_names,
        note_map: &note_map,
        internal_refs: &internal_refs,
        date,
        repo_url: repo_url.as_deref(),
        metadata,
        changelog_template,
    };

    for pkg_plan in &plan.packages {
        let display_name = display_names
            .get(&pkg_plan.package)
            .map(String::as_str)
            .unwrap_or(&pkg_plan.package);
        let Some(staged) = stage_package_release_writes(
            &stage_ctx,
            pkg_plan,
            carrier == Some(pkg_plan.package.as_str()),
            &mut read_file,
            &mut changes_by_path,
            &mut problems,
        ) else {
            continue;
        };
        pr_package_ctxs.push(staged.pr_ctx);
        pr_sections.push(format!(
            "### {} ({})\n\n{}",
            display_name, pkg_plan.tag, staged.section
        ));
    }

    if !problems.is_empty() {
        return Err(problems);
    }

    let bumped_versions: IndexMap<String, String> = plan
        .packages
        .iter()
        .map(|p| (p.package.clone(), p.next_version.clone()))
        .collect();
    let dep_manifest_rewrites = manifest_dependency_updates(config, &bumped_versions, |path| {
        match changes_by_path.get(path) {
            Some(FileChange::Write { text, .. }) => Some(text.clone()),
            Some(FileChange::Remove { .. }) => None,
            None => read_file(path),
        }
    })?;
    for (path, text) in dep_manifest_rewrites {
        changes_by_path.insert(path.clone(), FileChange::Write { path, text });
    }

    for note_name in &plan.consumed_notes {
        let path = note_path_of(config, note_name);
        changes_by_path.insert(path.clone(), FileChange::Remove { path });
    }

    let pr_title = render_pr_title(config, &plan.packages, &display_names)?;
    let pr_body = render_pr_body_with_template(
        pr_body_template,
        date,
        repo_url,
        &pr_title,
        pr_package_ctxs,
        format!("## Releases\n\n{}\n", pr_sections.join("\n\n")),
    )?;

    Ok(ComputedRelease {
        plan,
        changes: changes_by_path.into_values().collect(),
        pr_title,
        pr_body,
    })
}

pub fn compute_release_prs<F>(
    config: &Config,
    base_branch: &str,
    read_file: F,
    pending_notes: &[Note],
    date: &str,
) -> Result<Vec<ComputedReleasePr>, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    compute_release_prs_full(
        config,
        base_branch,
        read_file,
        pending_notes,
        date,
        &ReleasePlanOptions::default(),
        &ChangelogMetadata::default(),
    )
}

pub fn compute_release_prs_full<F>(
    config: &Config,
    base_branch: &str,
    mut read_file: F,
    pending_notes: &[Note],
    date: &str,
    options: &ReleasePlanOptions,
    metadata: &ChangelogMetadata,
) -> Result<Vec<ComputedReleasePr>, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    if config.release.pr_strategy == PrStrategy::Combined {
        let computed = compute_deterministic_release_full(
            config,
            read_file,
            pending_notes,
            date,
            options,
            metadata,
        )?;
        if !computed.plan.has_release {
            return Ok(Vec::new());
        }
        return Ok(vec![ComputedReleasePr {
            package: None,
            branch: combined_release_branch(base_branch),
            release: computed,
        }]);
    }

    let effective_tags = if !options.tags.is_empty() {
        options.tags.clone()
    } else {
        metadata.previous_tags.values().cloned().collect()
    };
    let plan_opts = ReleasePlanOptions {
        mode_override: Some(ReleaseMode::Deterministic),
        prerelease: options.prerelease.clone(),
        graduate: options.graduate,
        snapshot: options.snapshot.clone(),
        version_overrides: options.version_overrides.clone(),
        tags: effective_tags,
    };
    let full_plan = plan_release_with(config, &mut read_file, pending_notes, &plan_opts)?;
    if !full_plan.has_release {
        return Ok(Vec::new());
    }

    let display_names = resolve_display_names(config, &mut read_file);
    let changelog_template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.changelog.as_deref());
    let pr_body_template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.pr_body.as_deref());
    let repo_url = metadata
        .repository_url
        .as_deref()
        .and_then(normalize_repository_url);

    let note_map: IndexMap<&str, &Note> =
        pending_notes.iter().map(|n| (n.name.as_str(), n)).collect();
    let internal_refs: Vec<&Note> = full_plan
        .internal_notes
        .iter()
        .filter_map(|name| note_map.get(name.as_str()).copied())
        .collect();
    let released_set: BTreeSet<&str> = full_plan
        .packages
        .iter()
        .map(|p| p.package.as_str())
        .collect();
    let carrier = internal_notes_carrier(config, &released_set);

    let mut prs = Vec::with_capacity(full_plan.packages.len());
    let mut problems = Vec::new();

    let stage_ctx = StagePackageContext {
        config,
        display_names: &display_names,
        note_map: &note_map,
        internal_refs: &internal_refs,
        date,
        repo_url: repo_url.as_deref(),
        metadata,
        changelog_template,
    };

    for pkg_plan in &full_plan.packages {
        let pkg_cfg = &config.packages[&pkg_plan.package];
        let display_name = display_names
            .get(&pkg_plan.package)
            .map(String::as_str)
            .unwrap_or(&pkg_plan.package);
        let is_carrier = carrier == Some(pkg_plan.package.as_str());

        let mut changes_by_path: IndexMap<String, FileChange> = IndexMap::new();
        let Some(staged) = stage_package_release_writes(
            &stage_ctx,
            pkg_plan,
            is_carrier,
            &mut read_file,
            &mut changes_by_path,
            &mut problems,
        ) else {
            continue;
        };
        let StagedPackageRelease {
            section,
            dep_updates,
            pr_ctx: pkg_ctx,
        } = staged;

        if !dep_updates.is_empty()
            && let Some(version_cfg) = &pkg_cfg.version
        {
            let mut dep_aliases: IndexMap<String, String> = IndexMap::new();
            for dep in &dep_updates {
                for alias in manifest_package_names(config, &dep.package, &mut read_file) {
                    dep_aliases.insert(alias, dep.version.clone());
                }
            }
            for vf in &version_cfg.files {
                let path = vf.path();
                let current_text = match changes_by_path.get(path) {
                    Some(FileChange::Write { text, .. }) => Some(text.clone()),
                    Some(FileChange::Remove { .. }) => None,
                    None => read_file(path),
                };
                if let Some(text) = current_text {
                    match rewrite_manifest_dependencies(path, &text, &dep_aliases) {
                        Ok(Some(updated)) => {
                            changes_by_path.insert(
                                path.to_owned(),
                                FileChange::Write {
                                    path: path.to_owned(),
                                    text: updated,
                                },
                            );
                        }
                        Ok(None) => {}
                        Err(err) => problems.push(format!("{path}: {err}")),
                    }
                }
            }
        }

        let mut pkg_consumed_notes = Vec::new();
        for note in pending_notes {
            if is_virtual_note_name(&note.name) {
                continue;
            }
            if is_unversioned_only_note(config, note) {
                if is_carrier {
                    let path = note_path_of(config, &note.name);
                    changes_by_path.insert(path.clone(), FileChange::Remove { path });
                    pkg_consumed_notes.push(note.name.clone());
                }
                continue;
            }
            let touches_pkg = note.changes.contains_key(&pkg_plan.package)
                || note.release_as.contains_key(&pkg_plan.package);
            if !touches_pkg {
                continue;
            }
            let remaining_changes: IndexMap<String, BumpLevel> = note
                .changes
                .iter()
                .filter(|(k, _)| k.as_str() != pkg_plan.package)
                .map(|(k, v)| (k.clone(), *v))
                .collect();
            let remaining_release_as: IndexMap<String, String> = note
                .release_as
                .iter()
                .filter(|(k, _)| k.as_str() != pkg_plan.package)
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let other_versioned_remains = remaining_changes
                .keys()
                .chain(remaining_release_as.keys())
                .any(|other| {
                    config
                        .packages
                        .get(other)
                        .is_some_and(|p| p.version.is_some())
                });
            let path = note_path_of(config, &note.name);
            if other_versioned_remains {
                let updated_doc = NoteDocument {
                    summary: note.summary.clone(),
                    details: note.details.clone(),
                    kind: note.kind,
                    changes: remaining_changes,
                    drops: note.drops.clone(),
                    release_as: remaining_release_as,
                };
                match serialize_note_doc(&updated_doc) {
                    Ok(text) => {
                        changes_by_path.insert(path.clone(), FileChange::Write { path, text });
                    }
                    Err(err) => problems.push(err),
                }
            } else {
                changes_by_path.insert(path.clone(), FileChange::Remove { path });
                pkg_consumed_notes.push(note.name.clone());
            }
        }

        let pkg_groups: Vec<PlannedGroupRelease> = full_plan
            .groups
            .iter()
            .filter(|g| g.packages.contains(&pkg_plan.package))
            .map(|g| PlannedGroupRelease {
                group: g.group.clone(),
                mode: g.mode,
                version: pkg_plan.next_version.clone(),
                tag: config.group_tag_for(&g.group, &pkg_plan.next_version),
                packages: vec![pkg_plan.package.clone()],
            })
            .collect();

        let pkg_tags = crate::publication::preview(config, std::slice::from_ref(pkg_plan))?
            .into_iter()
            .filter(|p| p.policy != crate::config::Publish::None)
            .map(|p| p.tag)
            .collect();

        let pr_title = render_pr_title(config, std::slice::from_ref(pkg_plan), &display_names)?;
        let pr_body = render_pr_body_with_template(
            pr_body_template,
            date,
            repo_url.clone(),
            &pr_title,
            vec![pkg_ctx],
            format!(
                "## Releases\n\n### {} ({})\n\n{}\n",
                display_name, pkg_plan.tag, section
            ),
        )?;

        let pkg_release_plan = ReleasePlan {
            has_release: true,
            packages: vec![pkg_plan.clone()],
            groups: pkg_groups,
            tags: pkg_tags,
            internal_notes: if is_carrier {
                full_plan.internal_notes.clone()
            } else {
                Vec::new()
            },
            consumed_notes: pkg_consumed_notes,
        };

        prs.push(ComputedReleasePr {
            package: Some(pkg_plan.package.clone()),
            branch: package_release_branch(base_branch, &pkg_plan.package),
            release: ComputedRelease {
                plan: pkg_release_plan,
                changes: changes_by_path.into_values().collect(),
                pr_title,
                pr_body,
            },
        });
    }

    if !problems.is_empty() {
        return Err(problems);
    }

    Ok(prs)
}

/// Extract the body of a `## [<version>]` or `## <version>` section from a changelog.
pub fn extract_changelog_section(changelog: &str, version: &str) -> Option<String> {
    let bracket_prefix = format!("## [{version}]");
    let plain_prefix = format!("## {version}");
    let mut in_section = false;
    let mut body = Vec::new();

    for line in changelog.lines() {
        if line.starts_with("## ") {
            if in_section {
                break;
            }
            if line.strip_prefix(&bracket_prefix).is_some_and(|rest| {
                rest.is_empty() || rest.starts_with('(') || rest.starts_with(' ')
            }) || line == plain_prefix
                || line.starts_with(&format!("{plain_prefix} "))
                || line.starts_with(&format!("{plain_prefix}("))
            {
                in_section = true;
            }
            continue;
        }
        if in_section {
            body.push(line);
        }
    }

    if !in_section {
        return None;
    }
    Some(body.join("\n").trim().to_owned())
}

/// Extract the latest (topmost) semantic version heading from a changelog.
pub fn latest_changelog_version(changelog: &str) -> Option<String> {
    for line in changelog.lines() {
        let Some(rest) = line.strip_prefix("## ") else {
            continue;
        };
        let rest = rest.trim_start();
        let candidate = if let Some(after_open) = rest.strip_prefix('[') {
            after_open.split(']').next()?
        } else {
            rest.split(|c: char| c.is_whitespace() || c == '(').next()?
        };
        if parse_semver(candidate).is_ok() {
            return Some(candidate.to_owned());
        }
    }
    None
}
