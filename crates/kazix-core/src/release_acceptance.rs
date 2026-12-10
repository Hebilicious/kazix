//! `release.accept`: validate authored releases or render deterministic releases, bump versions, sync CHANGELOGs/app modules, and consume notes.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use serde::Serialize;

use crate::app_module_files::{AppModuleReading, app_module_changes, read_app_modules};
use crate::cascade::DependencyUpdate;
use crate::changelog::{
    DeterministicSectionInput, ReleasePlanOptions, compute_deterministic_release_full,
    internal_notes_carrier, is_unversioned_only_note, plan_release_with,
    render_authored_changelog_section, render_deterministic_section_with_options,
    resolve_display_names, upsert_changelog,
};
use crate::config::{BumpTiming, ReleaseMode, ReleaseSource, directory_of};
use crate::file_commit::{FileChange, commit_files};
use crate::notes::{Note, note_path_of};
use crate::refusals::Refusable;
use crate::release::{
    parse_release, release_dir_of, release_path_for, release_problems_with_options,
    translation_problems,
};
use crate::repository::Repository;
use crate::versions::manifest_dependency_updates;

fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dt = time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(secs);
    let d = dt.date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModulesSummary {
    pub directory: String,
    pub written: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedRelease {
    pub version: String,
    pub versions: IndexMap<String, String>,
    pub consumed: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<ModulesSummary>,
}

pub fn accept_release(
    repo: &Repository,
    mode_override: Option<ReleaseMode>,
    date: Option<&str>,
) -> Refusable<AcceptedRelease> {
    accept_release_with(
        repo,
        &ReleasePlanOptions {
            mode_override,
            ..Default::default()
        },
        date,
    )
}

pub fn accept_release_with(
    repo: &Repository,
    options: &ReleasePlanOptions,
    date: Option<&str>,
) -> Refusable<AcceptedRelease> {
    let config = match repo.tree_config() {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let (resolved, metadata) = if config.release.source == ReleaseSource::Notes {
        let readings = repo.tree_notes(&config);
        if !readings.problems.is_empty() {
            return Refusable::NotesUnreadable(readings.problems);
        }
        let metadata = repo.changelog_metadata(&config, &readings.items);
        (
            crate::conventional::ResolvedReleaseNotes {
                notes: readings.items,
                note_metadata: IndexMap::new(),
            },
            metadata,
        )
    } else {
        if config.release.source == ReleaseSource::NotesOrCommits {
            let readings = repo.tree_notes(&config);
            if !readings.problems.is_empty() {
                return Refusable::NotesUnreadable(readings.problems);
            }
        }
        match repo.resolve_release_notes(&config, "HEAD") {
            Ok(pair) => pair,
            Err(errs) => return Refusable::Refused(errs),
        }
    };

    let mut effective_options = options.clone();
    if effective_options.tags.is_empty() {
        effective_options.tags = repo.reachable_tags("HEAD");
    }

    let plan = match plan_release_with(
        &config,
        |p| repo.file_in_tree(p),
        &resolved.notes,
        &effective_options,
    ) {
        Ok(p) => p,
        Err(errs) => return Refusable::Refused(errs),
    };

    if !plan.has_release {
        return Refusable::Refused(vec![
            "there are no versioned package changes to release".to_owned(),
        ]);
    }

    if plan
        .packages
        .iter()
        .all(|p| p.mode == ReleaseMode::Deterministic)
    {
        let owned_today;
        let release_date = match date {
            Some(d) => d,
            None => {
                owned_today = today_utc();
                &owned_today
            }
        };
        let computed = match compute_deterministic_release_full(
            &config,
            |p| repo.file_in_tree(p),
            &resolved.notes,
            release_date,
            &effective_options,
            &metadata,
        ) {
            Ok(c) => c,
            Err(errs) => return Refusable::Refused(errs),
        };
        if let Err(err) = commit_files(&repo.root, &computed.changes) {
            return Refusable::Refused(vec![err]);
        }
        let versions: IndexMap<String, String> = computed
            .plan
            .packages
            .iter()
            .map(|p| (p.package.clone(), p.next_version.clone()))
            .collect();
        let primary_version = config
            .release
            .package
            .as_ref()
            .and_then(|p| versions.get(p).cloned())
            .or_else(|| versions.values().next().cloned())
            .unwrap_or_default();
        return Refusable::Done(AcceptedRelease {
            version: primary_version,
            versions,
            consumed: computed.plan.consumed_notes,
            modules: None,
        });
    }

    let note_map: IndexMap<&str, &Note> = resolved
        .notes
        .iter()
        .map(|n| (n.name.as_str(), n))
        .collect();
    let internal_notes: Vec<&Note> = plan
        .internal_notes
        .iter()
        .filter_map(|n| note_map.get(n.as_str()).copied())
        .collect();

    let released_set: BTreeSet<&str> = plan.packages.iter().map(|p| p.package.as_str()).collect();
    let carrier = internal_notes_carrier(&config, &released_set);

    let owned_today;
    let release_date = match date {
        Some(d) => d,
        None => {
            owned_today = today_utc();
            &owned_today
        }
    };

    let mut refusals = Vec::new();
    let mut parsed_releases = IndexMap::new();
    for pkg_plan in &plan.packages {
        if pkg_plan.mode != ReleaseMode::Authored {
            continue;
        }
        let pkg_scope = if config.is_single_release() {
            None
        } else {
            Some(pkg_plan.package.as_str())
        };
        let path = release_path_for(&config, pkg_scope, &pkg_plan.next_version);
        let Some(text) = repo.file_in_tree(&path) else {
            refusals.push(format!(
                "write the {} release at {path} first",
                pkg_plan.next_version
            ));
            continue;
        };
        let parsed = match parse_release(&config, &path, &text) {
            Ok(rel) => rel,
            Err(err) => {
                refusals.push(err);
                continue;
            }
        };
        let dir = release_dir_of(&config, pkg_scope, &pkg_plan.next_version);
        let beside = repo.files_beside(&dir);
        let is_carrier = carrier == Some(pkg_plan.package.as_str());
        let expected_notes: Vec<Note> = if config.is_single_release() {
            resolved.notes.clone()
        } else {
            resolved
                .notes
                .iter()
                .filter(|n| {
                    n.changes.contains_key(&pkg_plan.package)
                        || (is_carrier && is_unversioned_only_note(&config, n))
                })
                .cloned()
                .collect()
        };

        refusals.extend(release_problems_with_options(
            &path,
            &parsed,
            &expected_notes,
            &pkg_plan.next_version,
            &beside,
            !pkg_plan.updated_dependencies.is_empty(),
        ));
        refusals.extend(
            translation_problems(&config, &dir, &parsed, |p| repo.file_in_tree(p), &beside)
                .problems,
        );
        parsed_releases.insert(pkg_plan.package.clone(), (parsed, is_carrier));
    }

    if !refusals.is_empty() {
        return Refusable::Refused(refusals);
    }

    let modules = match read_app_modules(repo, &config) {
        AppModuleReading::Unconfigured => None,
        AppModuleReading::Unreadable(problems) => return Refusable::ReleasesUnreadable(problems),
        AppModuleReading::Read(files) => Some(files),
    };

    let display_names = resolve_display_names(&config, &mut |p| repo.file_in_tree(p));
    let changelog_template = config
        .release
        .templates
        .as_ref()
        .and_then(|t| t.changelog.as_deref());

    let mut changes: Vec<FileChange> = Vec::new();
    let mut versions = IndexMap::new();
    for pkg_plan in &plan.packages {
        if config.packages[&pkg_plan.package]
            .version
            .as_ref()
            .is_some_and(|v| v.bump == BumpTiming::Release)
        {
            match repo.version_changes(&config, &pkg_plan.package, &pkg_plan.next_version, &changes)
            {
                Ok(next_changes) => {
                    changes = next_changes;
                }
                Err(errs) => return Refusable::Refused(errs),
            }
        }
        versions.insert(pkg_plan.package.clone(), pkg_plan.next_version.clone());

        if let Some(cl_path) = &pkg_plan.changelog_path {
            let display_name = display_names
                .get(&pkg_plan.package)
                .map(String::as_str)
                .unwrap_or(&pkg_plan.package);
            let is_carrier = carrier == Some(pkg_plan.package.as_str());
            let internals = if is_carrier { &internal_notes[..] } else { &[] };
            let section = if let Some((parsed, _)) = parsed_releases.get(&pkg_plan.package) {
                render_authored_changelog_section(parsed, internals)
            } else {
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
                match render_deterministic_section_with_options(&DeterministicSectionInput {
                    package: &pkg_plan.package,
                    display_name,
                    version: &pkg_plan.next_version,
                    previous_version: Some(&pkg_plan.current_version),
                    date: release_date,
                    tag: Some(&pkg_plan.tag),
                    notes: &pkg_notes,
                    internal_notes: internals,
                    updated_dependencies: &dep_updates,
                    display_names: &display_names,
                    metadata: &metadata,
                    template: changelog_template,
                }) {
                    Ok(rendered) => rendered,
                    Err(err) => return Refusable::Refused(vec![err]),
                }
            };
            let staged_idx = changes.iter().position(|c| c.path() == cl_path);
            let existing = match staged_idx.and_then(|i| match &changes[i] {
                FileChange::Write { text, .. } => Some(text.clone()),
                FileChange::Remove { .. } => None,
            }) {
                Some(text) => Some(text),
                None => repo.file_in_tree(cl_path),
            };
            let updated_cl = upsert_changelog(
                existing.as_deref(),
                display_name,
                &pkg_plan.next_version,
                &section,
            );
            let entry = FileChange::Write {
                path: cl_path.clone(),
                text: updated_cl,
            };
            if let Some(idx) = staged_idx {
                changes[idx] = entry;
            } else {
                changes.push(entry);
            }
        }
    }

    let dep_manifest_rewrites = match manifest_dependency_updates(&config, &versions, |path| {
        changes
            .iter()
            .find(|c| c.path() == path)
            .and_then(|c| match c {
                FileChange::Write { text, .. } => Some(text.clone()),
                FileChange::Remove { .. } => None,
            })
            .or_else(|| repo.file_in_tree(path))
    }) {
        Ok(rewrites) => rewrites,
        Err(errs) => return Refusable::Refused(errs),
    };
    for (path, text) in dep_manifest_rewrites {
        let entry = FileChange::Write {
            path: path.clone(),
            text,
        };
        if let Some(idx) = changes.iter().position(|c| c.path() == path) {
            changes[idx] = entry;
        } else {
            changes.push(entry);
        }
    }

    for note_name in &plan.consumed_notes {
        changes.push(FileChange::Remove {
            path: note_path_of(&config, note_name),
        });
    }

    let modules_summary = if let Some(ref mod_files) = modules {
        changes.extend(app_module_changes(mod_files));
        Some(ModulesSummary {
            directory: directory_of(&mod_files.directory),
            written: mod_files.expected.len(),
        })
    } else {
        None
    };

    if let Err(err) = commit_files(&repo.root, &changes) {
        return Refusable::Refused(vec![err]);
    }

    let primary_version = config
        .release
        .package
        .as_ref()
        .and_then(|p| versions.get(p).cloned())
        .or_else(|| versions.values().next().cloned())
        .unwrap_or_default();

    Refusable::Done(AcceptedRelease {
        version: primary_version,
        versions,
        consumed: plan.consumed_notes,
        modules: modules_summary,
    })
}
