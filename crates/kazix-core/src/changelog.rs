//! Release planning, deterministic CHANGELOG generation, authored-to-CHANGELOG sync, and Internal folding.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use serde::Serialize;

use crate::blocks::compare_versions;
use crate::cascade::{DependencyUpdate, ResolveOptions, resolve_bumps_with};
use crate::config::{BumpLevel, BumpTiming, Config, ReleaseMode, VersionGroupMode};
use crate::file_commit::FileChange;
use crate::notes::{Note, NoteKind, note_path_of};
use crate::release::{Release, release_path_for};
use crate::versions::{manifest_dependency_updates, package_version_owned, write_version};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReleasePlanOptions {
    pub mode_override: Option<ReleaseMode>,
    pub prerelease: Option<String>,
    pub graduate: bool,
    pub snapshot: Option<(String, String)>,
    pub version_overrides: IndexMap<String, String>,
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
        match package_version_owned(config, name, &mut read_file) {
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

    let mut tags = Vec::new();
    for pkg_plan in &packages {
        let suppressed_by_group = pkg_plan
            .group
            .as_deref()
            .and_then(|g| config.groups.get(g))
            .is_some_and(|grp| grp.replace_package_tags && grp.tag.is_some());
        if !suppressed_by_group && !tags.contains(&pkg_plan.tag) {
            tags.push(pkg_plan.tag.clone());
        }
    }
    for grp_plan in &groups {
        if let Some(tag) = &grp_plan.tag
            && !tags.contains(tag)
        {
            tags.push(tag.clone());
        }
    }

    let consumed_notes: Vec<String> = pending_notes
        .iter()
        .filter(|note| {
            config.is_single_release()
                || is_unversioned_only_note(config, note)
                || note
                    .changes
                    .keys()
                    .chain(note.release_as.keys())
                    .any(|pkg| released_set.contains(pkg.as_str()))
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

pub fn render_deterministic_section(
    version: &str,
    date: &str,
    notes: &[&Note],
    internal_notes: &[&Note],
    updated_dependencies: &[DependencyUpdate],
) -> String {
    let mut features = Vec::new();
    let mut improvements = Vec::new();
    let mut fixes = Vec::new();
    let mut internals = Vec::new();

    for note in notes {
        let line = format!("- {}", note.summary.trim());
        match note.kind {
            NoteKind::Feature => features.push(line),
            NoteKind::Improvement => improvements.push(line),
            NoteKind::Fix => fixes.push(line),
            NoteKind::Internal => internals.push(line),
        }
    }
    for note in internal_notes {
        internals.push(format!("- {}", note.summary.trim()));
    }

    let mut parts = vec![format!("## {version} ({date})")];
    if !features.is_empty() {
        parts.push(format!("### Features\n\n{}", features.join("\n")));
    }
    if !improvements.is_empty() {
        parts.push(format!("### Improvements\n\n{}", improvements.join("\n")));
    }
    if !fixes.is_empty() {
        parts.push(format!("### Fixes\n\n{}", fixes.join("\n")));
    }
    if !updated_dependencies.is_empty() {
        let dep_lines: Vec<String> = updated_dependencies
            .iter()
            .map(|d| format!("- Updated dependency `{}@{}`", d.package, d.version))
            .collect();
        parts.push(format!(
            "### Updated dependencies\n\n{}",
            dep_lines.join("\n")
        ));
    }
    if !internals.is_empty() {
        parts.push(format!("### Internal\n\n{}", internals.join("\n")));
    }
    parts.join("\n\n")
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
        let lines: Vec<String> = internal_notes
            .iter()
            .map(|n| format!("- {}", n.summary.trim()))
            .collect();
        out.push_str(&format!("\n\n### Internal\n\n{}", lines.join("\n")));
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
    compute_deterministic_release_with(
        config,
        read_file,
        pending_notes,
        date,
        &ReleasePlanOptions::default(),
    )
}

pub fn compute_deterministic_release_with<F>(
    config: &Config,
    mut read_file: F,
    pending_notes: &[Note],
    date: &str,
    options: &ReleasePlanOptions,
) -> Result<ComputedRelease, Vec<String>>
where
    F: FnMut(&str) -> Option<String>,
{
    let plan_opts = ReleasePlanOptions {
        mode_override: Some(ReleaseMode::Deterministic),
        prerelease: options.prerelease.clone(),
        graduate: options.graduate,
        snapshot: options.snapshot.clone(),
        version_overrides: options.version_overrides.clone(),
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
    let mut problems = Vec::new();

    for pkg_plan in &plan.packages {
        let pkg_cfg = &config.packages[&pkg_plan.package];
        if let Some(version_cfg) = &pkg_cfg.version {
            for vf in &version_cfg.files {
                let current_text = match changes_by_path.get(vf.path()) {
                    Some(FileChange::Write { text, .. }) => Some(text.clone()),
                    Some(FileChange::Remove { .. }) => None,
                    None => read_file(vf.path()),
                };
                let Some(text) = current_text else {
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
            .filter_map(|name| note_map.get(name.as_str()).copied())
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
        let pkg_internals = if carrier == Some(pkg_plan.package.as_str()) {
            &internal_refs[..]
        } else {
            &[]
        };
        let section = render_deterministic_section(
            &pkg_plan.next_version,
            date,
            &pkg_notes,
            pkg_internals,
            &dep_updates,
        );

        let cl_path = pkg_plan.changelog_path.as_deref().unwrap_or("CHANGELOG.md");
        if pkg_plan.changelog_path.is_some() {
            let existing = match changes_by_path.get(cl_path) {
                Some(FileChange::Write { text, .. }) => Some(text.clone()),
                _ => read_file(cl_path),
            };
            let updated_cl = upsert_changelog(
                existing.as_deref(),
                &pkg_plan.package,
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

        pr_sections.push(format!(
            "### {} ({})\n\n{}",
            pkg_plan.package, pkg_plan.tag, section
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

    let pr_title = if plan.packages.len() == 1 {
        format!(
            "Release {} {}",
            plan.packages[0].package, plan.packages[0].next_version
        )
    } else {
        let summary: Vec<String> = plan
            .packages
            .iter()
            .map(|p| format!("{}@{}", p.package, p.next_version))
            .collect();
        format!("Release {}", summary.join(", "))
    };
    let pr_body = format!("## Releases\n\n{}\n", pr_sections.join("\n\n"));

    Ok(ComputedRelease {
        plan,
        changes: changes_by_path.into_values().collect(),
        pr_title,
        pr_body,
    })
}
