//! `release.accept`: validate authored releases or render deterministic releases, bump versions, sync CHANGELOGs/app modules, and consume notes.

use indexmap::IndexMap;
use serde::Serialize;

use crate::app_module_files::{AppModuleReading, app_module_changes, read_app_modules};
use crate::changelog::{
    compute_deterministic_release, is_unversioned_only_note, plan_release,
    render_authored_changelog_section, upsert_changelog,
};
use crate::config::{BumpTiming, ReleaseMode, directory_of};
use crate::file_commit::{FileChange, commit_files};
use crate::notes::{Note, note_path_of};
use crate::refusals::Refusable;
use crate::release::{
    parse_release, release_dir_of, release_path_for, release_problems_with_options,
    translation_problems,
};
use crate::repository::Repository;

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
    let config = match repo.tree_config() {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let readings = repo.tree_notes(&config);
    if !readings.problems.is_empty() {
        return Refusable::NotesUnreadable(readings.problems);
    }

    let plan = match plan_release(
        &config,
        |p| repo.file_in_tree(p),
        &readings.items,
        mode_override,
    ) {
        Ok(p) => p,
        Err(errs) => return Refusable::Refused(errs),
    };

    if !plan.has_release {
        return Refusable::Refused(vec![
            "there are no versioned package changes to release".to_owned(),
        ]);
    }

    let effective_mode = mode_override.unwrap_or_else(|| config.effective_release_mode(None));
    if effective_mode == ReleaseMode::Deterministic
        && plan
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
        let computed = match compute_deterministic_release(
            &config,
            |p| repo.file_in_tree(p),
            &readings.items,
            release_date,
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

    // Authored (or mixed) mode
    let note_map: IndexMap<&str, &Note> = readings
        .items
        .iter()
        .map(|n| (n.name.as_str(), n))
        .collect();
    let internal_notes: Vec<&Note> = plan
        .internal_notes
        .iter()
        .filter_map(|n| note_map.get(n.as_str()).copied())
        .collect();

    let mut refusals = Vec::new();
    let mut parsed_releases = IndexMap::new();
    for (idx, pkg_plan) in plan.packages.iter().enumerate() {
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
        let expected_notes: Vec<Note> = if config.is_single_release() {
            readings.items.clone()
        } else {
            readings
                .items
                .iter()
                .filter(|n| {
                    n.changes.contains_key(&pkg_plan.package)
                        || (idx == 0 && is_unversioned_only_note(&config, n))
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
        parsed_releases.insert(pkg_plan.package.clone(), (parsed, idx == 0));
    }

    if !refusals.is_empty() {
        return Refusable::Refused(refusals);
    }

    let modules = match read_app_modules(repo, &config) {
        AppModuleReading::Unconfigured => None,
        AppModuleReading::Unreadable(problems) => return Refusable::ReleasesUnreadable(problems),
        AppModuleReading::Read(files) => Some(files),
    };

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

        if let Some(cl_path) = &pkg_plan.changelog_path
            && let Some((parsed, is_first)) = parsed_releases.get(&pkg_plan.package)
        {
            let internals = if *is_first { &internal_notes[..] } else { &[] };
            let section = render_authored_changelog_section(parsed, internals);
            let existing = repo.file_in_tree(cl_path);
            let updated_cl = upsert_changelog(
                existing.as_deref(),
                &pkg_plan.package,
                &pkg_plan.next_version,
                &section,
            );
            changes.push(FileChange::Write {
                path: cl_path.clone(),
                text: updated_cl,
            });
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
