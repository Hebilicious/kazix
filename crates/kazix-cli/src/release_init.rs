//! `kazix release init`: scaffold empty-body authored `release.md` and `release.<tag>.md` shells.

use std::collections::BTreeSet;

use kazix_core::changelog::{
    PlannedPackageRelease, ReleasePlan, ReleasePlanOptions, internal_notes_carrier,
    plan_release_with,
};
use kazix_core::config::{Config, ReleaseMode, ReleaseSource};
use kazix_core::file_commit::{FileChange, commit_files};
use kazix_core::notes::Note;
use kazix_core::release::{
    expected_authored_notes, is_valid_release_date, languages_due_at, parse_release,
    release_dir_of, release_path_for, render_release_shell, render_translation_shell,
    source_fingerprint_of, translation_file_name_of,
};
use kazix_core::release_acceptance::today_utc;
use kazix_core::repository::Repository;
use kazix_core::versions::parse_semver;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default)]
pub struct ReleaseInitOptions {
    pub package: Option<String>,
    pub release: Option<String>,
    pub date: Option<String>,
    pub translations: bool,
    pub force: bool,
    pub plan_options: ReleasePlanOptions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializedTranslation {
    pub language: String,
    pub path: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitializedRelease {
    pub package: String,
    pub version: String,
    pub release_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translations: Vec<InitializedTranslation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseInitOutput {
    pub created: Vec<String>,
    pub releases: Vec<InitializedRelease>,
}

fn resolve_notes(repo: &Repository, config: &Config) -> Result<Vec<Note>, Vec<String>> {
    if config.release.source == ReleaseSource::Notes {
        let readings = repo.tree_notes(config);
        if !readings.problems.is_empty() {
            return Err(readings.problems);
        }
        Ok(readings.items)
    } else {
        if config.release.source == ReleaseSource::NotesOrCommits {
            let readings = repo.tree_notes(config);
            if !readings.problems.is_empty() {
                return Err(readings.problems);
            }
        }
        repo.resolve_release_notes(config, "HEAD")
            .map(|(resolved, _)| resolved.notes)
    }
}

fn validate_package_filter<'a>(
    config: &Config,
    raw: Option<&'a str>,
) -> Result<Option<&'a str>, Vec<String>> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(vec!["--package must not be empty".to_owned()]);
    }
    if !config.packages.contains_key(trimmed) {
        return Err(vec![format!("unknown package {trimmed}")]);
    }
    Ok(Some(trimmed))
}

fn select_authored_packages<'a>(
    plan: &'a ReleasePlan,
    package_filter: Option<&str>,
) -> Result<Vec<&'a PlannedPackageRelease>, Vec<String>> {
    if !plan.has_release {
        return Err(vec![
            "there are no versioned package changes to release".to_owned(),
        ]);
    }
    if let Some(pkg) = package_filter {
        let Some(pkg_plan) = plan.packages.iter().find(|p| p.package == pkg) else {
            return Err(vec![format!("package {pkg} has no planned release")]);
        };
        if pkg_plan.mode != ReleaseMode::Authored {
            return Err(vec![format!(
                "package {pkg} uses deterministic releases, not authored releases"
            )]);
        }
        return Ok(vec![pkg_plan]);
    }

    let authored: Vec<&PlannedPackageRelease> = plan
        .packages
        .iter()
        .filter(|p| p.mode == ReleaseMode::Authored)
        .collect();
    if authored.is_empty() {
        return Err(vec![
            "there are no authored package releases to initialize".to_owned(),
        ]);
    }
    Ok(authored)
}

fn ensure_no_overwrites(
    repo: &Repository,
    changes: &[FileChange],
    force: bool,
) -> Result<(), Vec<String>> {
    if force {
        return Ok(());
    }
    let existing: Vec<String> = changes
        .iter()
        .filter(|change| repo.root.join(change.path()).exists())
        .map(|change| {
            format!(
                "{} already exists; pass --force to overwrite",
                change.path()
            )
        })
        .collect();
    if existing.is_empty() {
        Ok(())
    } else {
        Err(existing)
    }
}

pub fn run_release_init(
    repo: &Repository,
    options: ReleaseInitOptions,
) -> Result<ReleaseInitOutput, Vec<String>> {
    let config = repo.tree_config().map_err(|err| vec![err])?;
    let package_filter = validate_package_filter(&config, options.package.as_deref())?;

    if options.translations {
        return init_translations(repo, &config, package_filter, &options);
    }

    if options.release.is_some() {
        return Err(vec![
            "--release is only valid with --translations; pass --set-version to override a planned release version"
                .to_owned(),
        ]);
    }

    let release_date = match options.date.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if !is_valid_release_date(trimmed) {
                return Err(vec!["date must be YYYY-MM-DD".to_owned()]);
            }
            trimmed.to_owned()
        }
        None => today_utc(),
    };

    let notes = resolve_notes(repo, &config)?;
    let plan = plan_release_with(
        &config,
        |p| repo.file_in_tree(p),
        &notes,
        &options.plan_options,
    )?;
    let authored = select_authored_packages(&plan, package_filter)?;

    let released_set: BTreeSet<&str> = plan.packages.iter().map(|p| p.package.as_str()).collect();
    let carrier = internal_notes_carrier(&config, &released_set);

    let mut changes = Vec::with_capacity(authored.len());
    let mut releases = Vec::with_capacity(authored.len());
    for pkg_plan in authored {
        let pkg_scope = if config.is_single_release() {
            None
        } else {
            Some(pkg_plan.package.as_str())
        };
        let release_path = release_path_for(&config, pkg_scope, &pkg_plan.next_version);
        let is_carrier = carrier == Some(pkg_plan.package.as_str());
        let note_names: Vec<String> =
            expected_authored_notes(&config, &notes, &pkg_plan.package, is_carrier)
                .into_iter()
                .map(|n| n.name.clone())
                .collect();
        let shell = render_release_shell(&pkg_plan.next_version, &release_date, &note_names)
            .map_err(|err| vec![err])?;
        changes.push(FileChange::Write {
            path: release_path.clone(),
            text: shell,
        });
        releases.push(InitializedRelease {
            package: pkg_plan.package.clone(),
            version: pkg_plan.next_version.clone(),
            release_path,
            date: Some(release_date.clone()),
            notes: note_names,
            source: None,
            translations: Vec::new(),
        });
    }

    ensure_no_overwrites(repo, &changes, options.force)?;
    commit_files(&repo.root, &changes).map_err(|err| vec![err])?;

    let created = changes.iter().map(|c| c.path().to_owned()).collect();
    Ok(ReleaseInitOutput { created, releases })
}

fn init_translations(
    repo: &Repository,
    config: &Config,
    package_filter: Option<&str>,
    options: &ReleaseInitOptions,
) -> Result<ReleaseInitOutput, Vec<String>> {
    let targets: Vec<(String, Option<String>, String)> = if let Some(raw_release) =
        options.release.as_deref()
    {
        let version = raw_release.trim();
        parse_semver(version).map_err(|err| vec![format!("invalid --release version: {err}")])?;
        if let Some(primary) = config.release.package.as_deref() {
            if let Some(pkg) = package_filter
                && pkg != primary
            {
                return Err(vec![format!(
                    "package {pkg} is not the configured release.package ({primary})"
                )]);
            }
            vec![(primary.to_owned(), None, version.to_owned())]
        } else if let Some(pkg) = package_filter {
            let mode = options
                .plan_options
                .mode_override
                .unwrap_or_else(|| config.effective_release_mode(Some(pkg)));
            if mode != ReleaseMode::Authored {
                return Err(vec![format!(
                    "package {pkg} uses deterministic releases, not authored releases"
                )]);
            }
            vec![(pkg.to_owned(), Some(pkg.to_owned()), version.to_owned())]
        } else {
            let authored_pkgs: Vec<&String> = config
                .packages
                .iter()
                .filter(|(name, cfg)| {
                    cfg.version.is_some()
                        && options
                            .plan_options
                            .mode_override
                            .unwrap_or_else(|| config.effective_release_mode(Some(name)))
                            == ReleaseMode::Authored
                })
                .map(|(name, _)| name)
                .collect();
            match authored_pkgs.as_slice() {
                [only] => vec![((*only).clone(), Some((*only).clone()), version.to_owned())],
                [] => {
                    return Err(vec!["there are no authored packages configured".to_owned()]);
                }
                _ => {
                    return Err(vec![
                        "--package is required with --release in a multi-package repository"
                            .to_owned(),
                    ]);
                }
            }
        }
    } else {
        let notes = resolve_notes(repo, config)?;
        let plan = plan_release_with(
            config,
            |p| repo.file_in_tree(p),
            &notes,
            &options.plan_options,
        )?;
        let authored = select_authored_packages(&plan, package_filter)?;
        authored
            .into_iter()
            .map(|pkg_plan| {
                let pkg_scope = if config.is_single_release() {
                    None
                } else {
                    Some(pkg_plan.package.clone())
                };
                (
                    pkg_plan.package.clone(),
                    pkg_scope,
                    pkg_plan.next_version.clone(),
                )
            })
            .collect()
    };

    let mut problems = Vec::new();
    let mut changes = Vec::new();
    let mut releases = Vec::with_capacity(targets.len());

    for (package, pkg_scope, version) in targets {
        let release_path = release_path_for(config, pkg_scope.as_deref(), &version);
        let Some(text) = repo.file_in_tree(&release_path) else {
            problems.push(format!(
                "write the {version} release at {release_path} first before initializing translations"
            ));
            continue;
        };
        let parsed = match parse_release(config, &release_path, &text) {
            Ok(rel) => rel,
            Err(err) => {
                problems.push(err);
                continue;
            }
        };
        let fingerprint = source_fingerprint_of(&parsed);
        let dir = release_dir_of(config, pkg_scope.as_deref(), &version);
        let due = languages_due_at(config, &version);
        let mut translations = Vec::with_capacity(due.len());
        for tag in due {
            let path = format!("{dir}{}", translation_file_name_of(&tag));
            let shell = match render_translation_shell(&version, &fingerprint) {
                Ok(s) => s,
                Err(err) => {
                    problems.push(err);
                    continue;
                }
            };
            changes.push(FileChange::Write {
                path: path.clone(),
                text: shell,
            });
            translations.push(InitializedTranslation {
                language: tag,
                path,
                source: fingerprint.clone(),
            });
        }
        releases.push(InitializedRelease {
            package,
            version,
            release_path,
            date: None,
            notes: Vec::new(),
            source: Some(fingerprint),
            translations,
        });
    }

    if !problems.is_empty() {
        return Err(problems);
    }
    if changes.is_empty() {
        let described: Vec<String> = releases
            .iter()
            .map(|r| format!("{}@{}", r.package, r.version))
            .collect();
        return Err(vec![format!(
            "no release languages are due for {}; configure release.languages in kazix.pkl",
            described.join(", ")
        )]);
    }

    ensure_no_overwrites(repo, &changes, options.force)?;
    commit_files(&repo.root, &changes).map_err(|err| vec![err])?;

    let created = changes.iter().map(|c| c.path().to_owned()).collect();
    Ok(ReleaseInitOutput { created, releases })
}
