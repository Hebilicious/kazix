//! Package ownership analysis, expected version calculation, release checking, and branch checking.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use crate::cascade::{ResolveOptions, resolve_bumps_with};
use crate::changelog::{collect_note_release_as, internal_notes_carrier, is_unversioned_only_note};
use crate::config::{BumpLevel, BumpTiming, Config, ReleaseMode, directory_of, matches_glob};
use crate::notes::{Note, note_name_of, note_path_of, parse_note};
use crate::release::{
    RELEASE_FILE_NAME, Release, media_problems, parse_release, release_dir_of, release_location_of,
    release_problems_with_options, translation_problems,
};
use crate::versions::{
    manifest_package_names, package_version_owned, package_version_with_tags, read_version,
    rewrite_manifest_dependencies, stronger_level, write_version,
};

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
    pub base_config: Option<&'a Config>,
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
    let version_files = config.version_files_at(path);
    if version_files.is_empty() {
        return false;
    }
    let Some(base) = at_base(path) else {
        return false;
    };
    let Some(head) = at_head(path) else {
        return false;
    };
    version_files.into_iter().any(|file| {
        let Ok(version) = read_version(file, &head) else {
            return false;
        };
        matches!(write_version(file, &base, &version), Ok(rewritten) if rewritten == head)
    })
}

fn is_package_changelog(config: &Config, path: &str) -> bool {
    config
        .packages
        .values()
        .any(|p| p.changelog.as_deref() == Some(path))
}

fn is_dependency_manifest(path: &str) -> bool {
    let file_name = path.rsplit('/').next().unwrap_or(path);
    matches!(file_name, "package.json" | "jsr.json" | "Cargo.toml")
}

pub fn touched_packages<F1, F2>(
    config: &Config,
    base_config: Option<&Config>,
    changed: &[ChangedFile],
    mut at_base: F1,
    mut at_head: F2,
) -> TouchedPackages
where
    F1: FnMut(&str) -> Option<String>,
    F2: FnMut(&str) -> Option<String>,
{
    touched_packages_inner(
        config,
        base_config,
        changed,
        false,
        &mut at_base,
        &mut at_head,
    )
}

fn changes_only_release_manifest<F1, F2>(
    config: &Config,
    path: &str,
    head_dep_updates: &IndexMap<String, String>,
    at_base: &mut F1,
    at_head: &mut F2,
) -> bool
where
    F1: FnMut(&str) -> Option<String>,
    F2: FnMut(&str) -> Option<String>,
{
    let version_files = config.version_files_at(path);
    if version_files.is_empty() && !is_dependency_manifest(path) {
        return false;
    }
    let Some(base) = at_base(path) else {
        return false;
    };
    let Some(head) = at_head(path) else {
        return false;
    };
    let mut candidate = base;
    for file in version_files {
        if let Ok(version) = read_version(file, &head)
            && let Ok(rewritten) = write_version(file, &candidate, &version)
        {
            candidate = rewritten;
        }
    }
    if let Ok(Some(rewritten)) = rewrite_manifest_dependencies(path, &candidate, head_dep_updates) {
        candidate = rewritten;
    }
    candidate == head
}

fn head_dependency_updates<F>(config: &Config, at_head: &mut F) -> IndexMap<String, String>
where
    F: FnMut(&str) -> Option<String>,
{
    let mut updates = IndexMap::new();
    for (name, pkg) in &config.packages {
        if pkg.version.is_none() {
            continue;
        }
        if let Ok(Some(ver)) = package_version_owned(config, name, |p| at_head(p)) {
            for alias in manifest_package_names(config, name, at_head) {
                updates.insert(alias, ver.clone());
            }
        }
    }
    updates
}

fn touched_packages_inner<F1, F2>(
    config: &Config,
    base_config: Option<&Config>,
    changed: &[ChangedFile],
    allow_changelog_edits: bool,
    at_base: &mut F1,
    at_head: &mut F2,
) -> TouchedPackages
where
    F1: FnMut(&str) -> Option<String>,
    F2: FnMut(&str) -> Option<String>,
{
    let head_deps = if allow_changelog_edits {
        Some(head_dependency_updates(config, at_head))
    } else {
        None
    };
    let head_matcher = config.package_matcher();
    let base_matcher = base_config.map(Config::package_matcher);
    let mut packages = BTreeSet::new();
    let mut unowned = Vec::new();
    for file in changed {
        if config.is_kazix_file(&file.path)
            || (file.status == ChangeStatus::Deleted
                && base_config.is_some_and(|bc| bc.is_kazix_file(&file.path)))
            || (allow_changelog_edits
                && (is_package_changelog(config, &file.path)
                    || (file.status == ChangeStatus::Deleted
                        && base_config.is_some_and(|bc| is_package_changelog(bc, &file.path)))))
            || (file.status == ChangeStatus::Modified
                && (changes_only_its_version(config, &file.path, at_base, at_head)
                    || head_deps.as_ref().is_some_and(|deps| {
                        changes_only_release_manifest(config, &file.path, deps, at_base, at_head)
                    })))
        {
            continue;
        }
        if file.status == ChangeStatus::Deleted
            && let Some(base_pkg) = base_matcher
                .as_ref()
                .and_then(|matcher| matcher.package_of(&file.path))
        {
            if config.packages.contains_key(base_pkg) {
                packages.insert(base_pkg.to_owned());
            }
            continue;
        }
        match head_matcher.package_of(&file.path) {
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
    at_base: F,
    added: &[Note],
    consumed: Option<&[Note]>,
    problems: &mut Vec<String>,
) -> IndexMap<String, String>
where
    F: FnMut(&str) -> Option<String>,
{
    expected_versions_with_tags(config, None, at_base, &[], added, consumed, problems)
}

pub fn base_version_config<'a>(
    head_config: &'a Config,
    base_config: Option<&'a Config>,
    package: &str,
) -> &'a Config {
    base_config
        .filter(|bc| {
            bc.packages
                .get(package)
                .is_some_and(|pkg| pkg.version.is_some())
        })
        .unwrap_or(head_config)
}

pub fn expected_versions_with_tags<F>(
    config: &Config,
    base_config: Option<&Config>,
    mut at_base: F,
    tags_at_base: &[String],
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
        let base_cfg = base_version_config(config, base_config, name);
        match package_version_with_tags(base_cfg, name, &mut at_base, tags_at_base) {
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

    let branch_overrides = match collect_note_release_as(added) {
        Ok(overrides) => overrides
            .into_iter()
            .filter(|(pkg, _)| {
                config
                    .packages
                    .get(pkg)
                    .and_then(|p| p.version.as_ref())
                    .is_some_and(|v| v.bump == BumpTiming::Branch)
            })
            .collect(),
        Err(errs) => {
            problems.extend(errs);
            return IndexMap::new();
        }
    };

    let branch_plan = match resolve_bumps_with(
        config,
        &direct_branch,
        Some(BumpTiming::Branch),
        &base_versions,
        &ResolveOptions {
            version_overrides: branch_overrides,
            ..Default::default()
        },
    ) {
        Ok(plan) => plan,
        Err(err) => {
            problems.push(err);
            return IndexMap::new();
        }
    };

    let mut direct_release = IndexMap::new();
    let mut release_overrides = IndexMap::new();
    if let Some(consumed_notes) = consumed {
        match collect_note_release_as(consumed_notes) {
            Ok(overrides) => {
                release_overrides = overrides
                    .into_iter()
                    .filter(|(pkg, _)| {
                        config
                            .packages
                            .get(pkg)
                            .and_then(|p| p.version.as_ref())
                            .is_some_and(|v| v.bump == BumpTiming::Release)
                    })
                    .collect();
            }
            Err(errs) => {
                problems.extend(errs);
                return IndexMap::new();
            }
        }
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

    let release_plan = match resolve_bumps_with(
        config,
        &direct_release,
        Some(BumpTiming::Release),
        &base_versions,
        &ResolveOptions {
            version_overrides: release_overrides,
            ..Default::default()
        },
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

fn correction_problems(view: &BranchView<'_>, path: &str) -> Vec<String> {
    let head_text = (view.at_head)(path).unwrap_or_default();
    let head = match parse_release(view.config, path, &head_text) {
        Ok(rel) => rel,
        Err(err) => return vec![err],
    };
    let mut problems = Vec::new();
    if let Some(base_text) = (view.at_base)(path)
        && let Ok(base) = parse_release(view.config, path, &base_text)
    {
        let mut base_notes = base.notes.clone();
        base_notes.sort();
        let mut head_notes = head.notes.clone();
        head_notes.sort();
        if head_notes != base_notes {
            problems.push(format!(
                "{path}: a merged release keeps the notes it consumed, {}",
                base_notes.join(", ")
            ));
        }
    }

    let dir = path.strip_suffix(RELEASE_FILE_NAME).unwrap_or(path);
    let beside = (view.files_at_head)(dir);
    problems.extend(media_problems(path, &head, &beside));
    problems.extend(
        translation_problems(view.config, dir, &head, |p| (view.at_head)(p), &beside).problems,
    );
    problems
}

struct BranchReleases {
    added: Vec<Release>,
    corrected: Vec<String>,
}

fn releases_of(view: &BranchView<'_>, problems: &mut Vec<String>) -> BranchReleases {
    let releases_dir = directory_of(&view.config.releases);
    let mut added = Vec::new();
    let mut corrected = BTreeSet::new();

    for file in &view.changed {
        if !file.path.starts_with(&releases_dir) {
            continue;
        }
        let is_markdown = release_location_of(view.config, &file.path).is_some();
        let markdown = if is_markdown {
            file.path.clone()
        } else {
            let dir_end = file.path.rfind('/').map(|i| i + 1).unwrap_or(0);
            format!("{}{RELEASE_FILE_NAME}", &file.path[..dir_end])
        };

        if is_markdown && file.status == ChangeStatus::Deleted {
            problems.push(format!(
                "{}: the branch removes a merged release",
                file.path
            ));
        } else if (view.at_base)(&markdown).is_some() {
            corrected.insert(markdown);
        } else if is_markdown {
            let head_text = (view.at_head)(&file.path).unwrap_or_default();
            match parse_release(view.config, &file.path, &head_text) {
                Ok(rel) => added.push(rel),
                Err(err) => problems.push(err),
            }
        }
    }

    if view.config.is_single_release() && added.len() > 1 {
        problems.push("the branch adds more than one release".to_owned());
    }
    for path in &corrected {
        problems.extend(correction_problems(view, path));
    }

    BranchReleases {
        added,
        corrected: corrected.into_iter().collect(),
    }
}

const VERSION_COMMAND_HINT: &str = "kazix version (in a stack: --base <branch below>)";

pub fn check_branch(view: &BranchView<'_>) -> BranchCheckOutcome {
    check_branch_with_tags(view, &[])
}

pub fn check_branch_with_tags(
    view: &BranchView<'_>,
    tags_at_base: &[String],
) -> BranchCheckOutcome {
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
    let releases = releases_of(view, &mut problems);

    let is_deterministic_release_branch = releases.added.is_empty()
        && releases.corrected.is_empty()
        && config.packages.iter().any(|(name, pkg)| {
            pkg.version.is_some()
                && config.effective_release_mode(Some(name)) == ReleaseMode::Deterministic
        })
        && view
            .changed
            .iter()
            .any(|f| f.status == ChangeStatus::Deleted && note_name_of(config, &f.path).is_some())
        && view
            .changed
            .iter()
            .any(|f| is_package_changelog(config, &f.path));

    let has_authored_release = !releases.added.is_empty();
    let has_release = has_authored_release || is_deterministic_release_branch;

    let mut consumed_names: BTreeSet<String> = releases
        .added
        .iter()
        .flat_map(|r| r.notes.iter().cloned())
        .collect();
    if is_deterministic_release_branch {
        for f in &view.changed {
            if f.status == ChangeStatus::Deleted
                && let Some(name) = note_name_of(config, &f.path)
            {
                consumed_names.insert(name.to_owned());
            }
        }
    }

    let mut pending = Vec::new();
    if has_release {
        for path in &view.notes_at_base {
            let Some(name) = note_name_of(config, path) else {
                continue;
            };
            let text = (view.at_base)(path).unwrap_or_default();
            match parse_note(path, name, &text, None) {
                Ok(note) => pending.push(note),
                Err(err) => problems.push(err),
            }
        }
    }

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
        if !consumed_names.contains(name) && !dropped_names.contains(name) {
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

    for name in &consumed_names {
        let path = note_path_of(config, name);
        if (view.at_head)(&path).is_some() {
            problems.push(format!(
                "{path}: the release consumes this note, so the branch removes it"
            ));
        }
    }

    let touched = touched_packages_inner(
        config,
        view.base_config,
        &view.changed,
        has_release,
        &mut |p| (view.at_base)(p),
        &mut |p| (view.at_head)(p),
    );

    if !view.strict
        && config.branch_check.skip_unversioned_only
        && added.is_empty()
        && !has_note_parse_problem
        && deleted_notes.is_empty()
        && releases.added.is_empty()
        && releases.corrected.is_empty()
        && touched.unowned.is_empty()
        && touched.packages.iter().all(|pkg| {
            config
                .packages
                .get(pkg)
                .is_some_and(|p| p.version.is_none())
        })
    {
        let mut version_problems = Vec::new();
        let expected = expected_versions_with_tags(
            config,
            view.base_config,
            |p| (view.at_base)(p),
            tags_at_base,
            &added,
            None,
            &mut version_problems,
        );
        let version_moved = expected.iter().any(|(name, exp)| {
            if config.packages[name].is_tag_only() {
                return false;
            }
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

    for path in &touched.unowned {
        problems.push(format!("{path} belongs to no package in config"));
    }

    let release_only =
        (has_release || !releases.corrected.is_empty()) && touched.packages.is_empty();
    if added.is_empty() && !release_only {
        problems.push(format!(
            "the branch adds no note: write {}<name>.json saying what changed, then run {VERSION_COMMAND_HINT}",
            directory_of(&config.notes)
        ));
    } else if !added.is_empty() {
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

    let consumed: Option<Vec<Note>> = if has_release {
        Some(
            pending
                .iter()
                .filter(|n| consumed_names.contains(&n.name))
                .cloned()
                .collect(),
        )
    } else {
        None
    };

    let expected = expected_versions_with_tags(
        config,
        view.base_config,
        |p| (view.at_base)(p),
        tags_at_base,
        &added,
        consumed.as_deref(),
        &mut problems,
    );
    for (name, expected_version) in &expected {
        if config.packages[name].is_tag_only() {
            continue;
        }
        match package_version_owned(config, name, |p| (view.at_head)(p)) {
            Err(problem) => problems.push(problem),
            Ok(Some(head_version)) if &head_version != expected_version => {
                let bump = config.packages[name].version.as_ref().map(|v| v.bump);
                if bump == Some(BumpTiming::Release) && !has_release {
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

    let released_set: BTreeSet<&str> = releases
        .added
        .iter()
        .filter_map(|r| r.package.as_deref().or(config.release.package.as_deref()))
        .collect();
    let carrier = internal_notes_carrier(config, &released_set);

    for release in &releases.added {
        let pkg_scope = release.package.as_deref();
        let dir = release_dir_of(config, pkg_scope, &release.version);
        let path = format!("{dir}{RELEASE_FILE_NAME}");
        let target_pkg = pkg_scope.or(config.release.package.as_deref());
        let expected_version = target_pkg
            .and_then(|p| expected.get(p).cloned())
            .unwrap_or_else(|| release.version.clone());
        let beside = (view.files_at_head)(&dir);
        let is_carrier = carrier.is_some() && target_pkg == carrier;

        let expected_pending: Vec<Note> = if config.is_single_release() {
            pending.clone()
        } else {
            pending
                .iter()
                .filter(|n| {
                    target_pkg.is_some_and(|p| n.changes.contains_key(p))
                        || (is_carrier && is_unversioned_only_note(config, n))
                })
                .cloned()
                .collect()
        };

        let allow_empty_notes = !config.is_single_release() && release.notes.is_empty();
        problems.extend(release_problems_with_options(
            &path,
            release,
            &expected_pending,
            &expected_version,
            &beside,
            allow_empty_notes,
        ));
        problems.extend(
            translation_problems(config, &dir, release, |p| (view.at_head)(p), &beside).problems,
        );
    }

    if problems.is_empty() {
        BranchCheckOutcome::Accepted
    } else {
        BranchCheckOutcome::Refused { problems }
    }
}
