//! Package ownership analysis, expected version calculation, and branch checking.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use crate::cascade::resolve_bumps;
use crate::config::{BumpLevel, BumpTiming, Config, directory_of, matches_glob};
use crate::notes::{Note, note_name_of, note_path_of, parse_note};
use crate::versions::{package_version_owned, read_version, stronger_level, write_version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: ChangeStatus,
    pub path: String,
}

pub type FileReader<'a> = Box<dyn Fn(&str) -> Option<String> + 'a>;
pub type DirLister<'a> = Box<dyn Fn(&str) -> Vec<String> + 'a>;

pub struct BranchView<'a> {
    pub config: &'a Config,
    pub changed: Vec<ChangedFile>,
    pub at_base: FileReader<'a>,
    pub at_head: FileReader<'a>,
    pub notes_at_base: Vec<String>,
    pub files_at_head: DirLister<'a>,
    pub branch_name: Option<String>,
    pub author: Option<String>,
    pub strict: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchCheckOutcome {
    Accepted,
    Skipped { reason: String },
    Refused { problems: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TouchedPackages {
    pub packages: BTreeSet<String>,
    pub unowned: Vec<String>,
}

pub fn level_for(notes: &[Note], name: &str) -> Option<BumpLevel> {
    let mut level = None;
    for note in notes {
        if let Some(&asked) = note.changes.get(name) {
            level = Some(stronger_level(level, asked));
        }
    }
    level
}

pub fn changes_only_its_version<F1, F2>(
    config: &Config,
    path: &str,
    at_base: &mut F1,
    at_head: &mut F2,
) -> bool
where
    F1: FnMut(&str) -> Option<String>,
    F2: FnMut(&str) -> Option<String>,
{
    let Some(base) = at_base(path) else {
        return false;
    };
    let Some(head) = at_head(path) else {
        return false;
    };
    config.version_files_at(path).into_iter().any(|file| {
        let Ok(version) = read_version(file, &head) else {
            return false;
        };
        matches!(write_version(file, &base, &version), Ok(rewritten) if rewritten == head)
    })
}

pub fn touched_packages<F1, F2>(
    config: &Config,
    changed: &[ChangedFile],
    mut at_base: F1,
    mut at_head: F2,
) -> TouchedPackages
where
    F1: FnMut(&str) -> Option<String>,
    F2: FnMut(&str) -> Option<String>,
{
    let mut packages = BTreeSet::new();
    let mut unowned = Vec::new();
    for file in changed {
        if config.is_kazix_file(&file.path)
            || changes_only_its_version(config, &file.path, &mut at_base, &mut at_head)
        {
            continue;
        }
        match config.package_of(&file.path) {
            None => unowned.push(file.path.clone()),
            Some(name) => {
                packages.insert(name.to_owned());
            }
        }
    }
    TouchedPackages { packages, unowned }
}

pub fn expected_versions<F>(
    config: &Config,
    mut at_base: F,
    added: &[Note],
    consumed: Option<&[Note]>,
    problems: &mut Vec<String>,
) -> IndexMap<String, String>
where
    F: FnMut(&str) -> Option<String>,
{
    let mut base_versions = IndexMap::new();
    for (name, definition) in &config.packages {
        if definition.version.is_none() {
            continue;
        }
        match package_version_owned(config, name, &mut at_base) {
            Ok(Some(version)) => {
                base_versions.insert(name.clone(), version);
            }
            Ok(None) => {}
            Err(problem) => problems.push(problem),
        }
    }

    let mut direct_branch = IndexMap::new();
    for (name, definition) in &config.packages {
        if definition
            .version
            .as_ref()
            .is_some_and(|v| v.bump == BumpTiming::Branch)
            && let Some(level) = level_for(added, name)
        {
            direct_branch.insert(name.clone(), level);
        }
    }

    let branch_plan = match resolve_bumps(
        config,
        &direct_branch,
        Some(BumpTiming::Branch),
        &base_versions,
    ) {
        Ok(plan) => plan,
        Err(err) => {
            problems.push(err);
            return IndexMap::new();
        }
    };

    let mut direct_release = IndexMap::new();
    if let Some(consumed_notes) = consumed {
        for (name, definition) in &config.packages {
            if definition
                .version
                .as_ref()
                .is_some_and(|v| v.bump == BumpTiming::Release)
            {
                let fallback = if config.release.package.as_deref() == Some(name.as_str()) {
                    Some(BumpLevel::Patch)
                } else {
                    None
                };
                if let Some(level) = level_for(consumed_notes, name).or(fallback) {
                    direct_release.insert(name.clone(), level);
                }
            }
        }
    }

    let release_plan = match resolve_bumps(
        config,
        &direct_release,
        Some(BumpTiming::Release),
        &base_versions,
    ) {
        Ok(plan) => plan,
        Err(err) => {
            problems.push(err);
            return IndexMap::new();
        }
    };

    let mut expected = IndexMap::new();
    for (name, definition) in &config.packages {
        let Some(ver_cfg) = &definition.version else {
            continue;
        };
        let Some(base_ver) = base_versions.get(name) else {
            continue;
        };
        let next = match ver_cfg.bump {
            BumpTiming::Branch => branch_plan
                .next_versions
                .get(name)
                .cloned()
                .unwrap_or_else(|| base_ver.clone()),
            BumpTiming::Release => release_plan
                .next_versions
                .get(name)
                .cloned()
                .unwrap_or_else(|| base_ver.clone()),
        };
        expected.insert(name.clone(), next);
    }
    expected
}

const VERSION_COMMAND_HINT: &str = "kazix version (in a stack: --base <branch below>)";

pub fn check_branch(view: &BranchView<'_>) -> BranchCheckOutcome {
    let config = view.config;
    if !view.strict {
        if config.branch_check.enabled == Some(false) {
            return BranchCheckOutcome::Skipped {
                reason: "branchCheck is disabled in config".to_owned(),
            };
        }
        if let Some(branch) = &view.branch_name
            && config
                .branch_check
                .skip_branches
                .iter()
                .any(|glob| matches_glob(branch, glob))
        {
            return BranchCheckOutcome::Skipped {
                reason: format!("branch {branch} matches branchCheck.skipBranches"),
            };
        }
        if let Some(author) = &view.author
            && config
                .branch_check
                .skip_authors
                .iter()
                .any(|pat| pat == author || matches_glob(author, pat))
        {
            return BranchCheckOutcome::Skipped {
                reason: format!("author {author} matches branchCheck.skipAuthors"),
            };
        }
    }

    let mut problems = Vec::new();
    let mut added = Vec::new();
    let mut has_note_parse_problem = false;
    let mut deleted_notes = Vec::new();

    for file in &view.changed {
        let Some(name) = note_name_of(config, &file.path) else {
            continue;
        };
        if file.status == ChangeStatus::Deleted {
            deleted_notes.push(name.to_owned());
            continue;
        }
        let head_text = (view.at_head)(&file.path).unwrap_or_default();
        match parse_note(&file.path, name, &head_text, Some(config)) {
            Ok(note) => {
                if file.status == ChangeStatus::Added {
                    added.push(note);
                }
            }
            Err(problem) => {
                has_note_parse_problem = true;
                problems.push(problem);
            }
        }
    }

    let dropped_names: BTreeSet<String> = added
        .iter()
        .flat_map(|note| note.drops.iter().cloned())
        .collect();

    for name in &deleted_notes {
        if !dropped_names.contains(name) {
            let path = note_path_of(config, name);
            problems.push(format!(
                "{path}: the branch removes a pending note that no release consumes and no note it adds drops; remove it with kazix drop --note {name}"
            ));
        }
    }

    for name in &dropped_names {
        let path = note_path_of(config, name);
        if (view.at_base)(&path).is_none() || (view.at_head)(&path).is_some() {
            problems.push(format!(
                "a note this branch adds drops {name}, which is not a pending note the branch removes"
            ));
        }
    }

    let touched = touched_packages(
        config,
        &view.changed,
        |p| (view.at_base)(p),
        |p| (view.at_head)(p),
    );

    if !view.strict
        && config.branch_check.skip_unversioned_only
        && added.is_empty()
        && !has_note_parse_problem
        && deleted_notes.is_empty()
        && touched.unowned.is_empty()
        && touched.packages.iter().all(|pkg| {
            config
                .packages
                .get(pkg)
                .is_some_and(|p| p.version.is_none())
        })
    {
        let releases_touched = view
            .changed
            .iter()
            .any(|f| f.path.starts_with(&directory_of(&config.releases)));
        if !releases_touched {
            let mut version_problems = Vec::new();
            let expected = expected_versions(
                config,
                |p| (view.at_base)(p),
                &added,
                None,
                &mut version_problems,
            );
            let version_moved = expected.iter().any(|(name, exp)| {
                package_version_owned(config, name, |p| (view.at_head)(p))
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some(exp.as_str())
            });
            if version_problems.is_empty() && !version_moved {
                return BranchCheckOutcome::Skipped {
                    reason: "branch touches only unversioned packages".to_owned(),
                };
            }
        }
    }

    for path in &touched.unowned {
        problems.push(format!("{path} belongs to no package in config"));
    }

    if added.is_empty() {
        problems.push(format!(
            "the branch adds no note: write {}<name>.json saying what changed, then run {VERSION_COMMAND_HINT}",
            directory_of(&config.notes)
        ));
    } else {
        let covered: BTreeSet<&str> = added
            .iter()
            .flat_map(|note| note.changes.keys().map(String::as_str))
            .collect();
        let uncovered: Vec<&str> = touched
            .packages
            .iter()
            .filter(|name| !covered.contains(name.as_str()))
            .map(String::as_str)
            .collect();
        if !uncovered.is_empty() {
            problems.push(format!(
                "the branch changes {}, which no note it adds names in changes: run {VERSION_COMMAND_HINT}",
                uncovered.join(", ")
            ));
        }
    }

    let expected = expected_versions(config, |p| (view.at_base)(p), &added, None, &mut problems);
    for (name, expected_version) in &expected {
        match package_version_owned(config, name, |p| (view.at_head)(p)) {
            Err(problem) => problems.push(problem),
            Ok(Some(head_version)) if &head_version != expected_version => {
                let bump = config.packages[name].version.as_ref().map(|v| v.bump);
                if bump == Some(BumpTiming::Release) {
                    problems.push(format!(
                        "{name} moves only when a release consumes the notes, so it stays at {expected_version}, not {head_version}"
                    ));
                } else {
                    problems.push(format!(
                        "{name} must be {expected_version} for the notes it answers to, not {head_version}: run {VERSION_COMMAND_HINT}"
                    ));
                }
            }
            Ok(None) => {
                problems.push(format!("{name} holds no version"));
            }
            Ok(Some(_)) => {}
        }
    }

    if problems.is_empty() {
        BranchCheckOutcome::Accepted
    } else {
        BranchCheckOutcome::Refused { problems }
    }
}
