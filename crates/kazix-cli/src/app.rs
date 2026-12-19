//! AcidCat application wiring, schemas, capability handlers, and CLI aliases.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use acid_cat_core::cli::Aliased;
use acid_cat_core::{App, Application, Capability, RunError, Target};
use indexmap::IndexMap;
use kazix_core::app_module::build_holds_release;
use kazix_core::app_module_files::{
    AppModuleReading, app_module_changes, differing_app_modules, read_app_modules,
};
use kazix_core::branch_version::write_versions;
use kazix_core::changelog::{ReleasePlanOptions, plan_release_with};
use kazix_core::check::BranchCheckOutcome;
use kazix_core::config::{BumpLevel, Config, ReleaseMode, VersionGroupMode};
use kazix_core::file_commit::commit_files;
use kazix_core::note_add::{AddNoteInput, add_note};
use kazix_core::note_drop::drop_note;
use kazix_core::notes::{Note, NoteKind};
use kazix_core::refusals::Refusable;
use kazix_core::release::{parse_release, release_path_for, source_fingerprint_of};
use kazix_core::repository::Repository;
use kazix_core::versions::{check_versions_with_tags, parse_semver};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ci_release_pr::{CiReleasePrOutput, run_ci_release_pr};
use crate::github_release::{
    GithubReleaseOutput, ReleaseNotes, notes_at_tag, publish_github_releases,
};
use crate::init::{InitOptions, InitOutput, InitPreset, run_init};
use crate::release_init::{ReleaseInitOptions, ReleaseInitOutput, run_release_init};
use crate::workspace::{
    WorkspaceCheckOutput, WorkspaceSyncOptions, WorkspaceSyncOutput, run_workspace_check,
    run_workspace_sync,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "_tag", rename_all = "camelCase")]
pub enum KazixFailure {
    Refused { problems: Vec<String> },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BumpLevelSchema {
    Patch,
    Minor,
    Major,
}

impl From<BumpLevel> for BumpLevelSchema {
    fn from(value: BumpLevel) -> Self {
        match value {
            BumpLevel::Patch => Self::Patch,
            BumpLevel::Minor => Self::Minor,
            BumpLevel::Major => Self::Major,
        }
    }
}

impl From<BumpLevelSchema> for BumpLevel {
    fn from(value: BumpLevelSchema) -> Self {
        match value {
            BumpLevelSchema::Patch => Self::Patch,
            BumpLevelSchema::Minor => Self::Minor,
            BumpLevelSchema::Major => Self::Major,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteKindSchema {
    Feature,
    Improvement,
    Fix,
    Internal,
}

impl From<NoteKind> for NoteKindSchema {
    fn from(value: NoteKind) -> Self {
        match value {
            NoteKind::Feature => Self::Feature,
            NoteKind::Improvement => Self::Improvement,
            NoteKind::Fix => Self::Fix,
            NoteKind::Internal => Self::Internal,
        }
    }
}

impl From<NoteKindSchema> for NoteKind {
    fn from(value: NoteKindSchema) -> Self {
        match value {
            NoteKindSchema::Feature => Self::Feature,
            NoteKindSchema::Improvement => Self::Improvement,
            NoteKindSchema::Fix => Self::Fix,
            NoteKindSchema::Internal => Self::Internal,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseModeSchema {
    Authored,
    Deterministic,
}

impl From<ReleaseMode> for ReleaseModeSchema {
    fn from(value: ReleaseMode) -> Self {
        match value {
            ReleaseMode::Authored => Self::Authored,
            ReleaseMode::Deterministic => Self::Deterministic,
        }
    }
}

impl From<ReleaseModeSchema> for ReleaseMode {
    fn from(value: ReleaseModeSchema) -> Self {
        match value {
            ReleaseModeSchema::Authored => Self::Authored,
            ReleaseModeSchema::Deterministic => Self::Deterministic,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NoteSchema {
    pub name: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub kind: NoteKindSchema,
    pub changes: BTreeMap<String, BumpLevelSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drops: Vec<String>,
    #[serde(
        default,
        rename = "releaseAs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub release_as: BTreeMap<String, String>,
}

impl From<Note> for NoteSchema {
    fn from(note: Note) -> Self {
        Self {
            name: note.name,
            summary: note.summary,
            details: note.details,
            kind: note.kind.into(),
            changes: note
                .changes
                .into_iter()
                .map(|(k, v)| (k, v.into()))
                .collect(),
            drops: note.drops,
            release_as: note.release_as.into_iter().collect(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct BranchCheckInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    pub strict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BranchCheckOutput {
    pub range: String,
    pub fork_point: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct NoteAddInput {
    pub name: String,
    pub kind: NoteKindSchema,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    #[serde(default, rename = "release-as", skip_serializing_if = "Vec::is_empty")]
    pub release_as: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteAddOutput {
    pub path: String,
    pub note: NoteSchema,
    pub fork_point: String,
    pub filled: Vec<String>,
    pub raised: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PendingNotesOutput {
    pub notes: Vec<NoteSchema>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct NotesDropInput {
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NotesDropOutput {
    pub removed: String,
    pub recorder: String,
    pub drops: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SchemaShowOutput {
    pub version: String,
    pub package_uri: String,
    pub pkl: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionsCheckOutput {
    pub versions: BTreeMap<String, String>,
    pub unversioned: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct VersionsWriteInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionsWriteOutput {
    pub fork_point: String,
    pub raised: BTreeMap<String, String>,
    pub filled: BTreeMap<String, Vec<String>>,
    pub untouched: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ReleasePlanInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReleaseModeSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    pub graduate: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(rename = "set-version", default, skip_serializing_if = "Vec::is_empty")]
    pub set_version: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VersionGroupModeSchema {
    Fixed,
    Linked,
}

impl From<VersionGroupMode> for VersionGroupModeSchema {
    fn from(value: VersionGroupMode) -> Self {
        match value {
            VersionGroupMode::Fixed => Self::Fixed,
            VersionGroupMode::Linked => Self::Linked,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlannedPackageReleaseSchema {
    pub package: String,
    pub current_version: String,
    pub next_version: String,
    pub bump: BumpLevelSchema,
    pub tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub mode: ReleaseModeSchema,
    pub release_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog_path: Option<String>,
    pub notes: Vec<String>,
    pub updated_dependencies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PlannedGroupReleaseSchema {
    pub group: String,
    pub mode: VersionGroupModeSchema,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub packages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePlanOutput {
    pub publications: Vec<kazix_core::publication::Publication>,
    pub has_release: bool,
    pub packages: Vec<PlannedPackageReleaseSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<PlannedGroupReleaseSchema>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub internal_notes: Vec<String>,
    pub consumed_notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ReleaseInitInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub translations: bool,
    pub force: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReleaseModeSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    pub graduate: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(rename = "set-version", default, skip_serializing_if = "Vec::is_empty")]
    pub set_version: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ReleaseAcceptInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReleaseModeSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    pub graduate: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(rename = "set-version", default, skip_serializing_if = "Vec::is_empty")]
    pub set_version: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModulesSummarySchema {
    pub directory: String,
    pub written: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseAcceptOutput {
    pub version: String,
    pub versions: BTreeMap<String, String>,
    pub consumed: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<ModulesSummarySchema>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReleaseSourceShowInput {
    pub release: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseSourceShowOutput {
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AppModulesWriteOutput {
    pub directory: String,
    pub written: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AppModulesCheckOutput {
    pub configured: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory: Option<String>,
    pub modules: usize,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReleaseNotesInput {
    pub tag: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct BuildCheckInput {
    pub build: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BuildCheckOutput {
    pub checked: usize,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GithubReleaseInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    pub draft: bool,
    #[serde(rename = "github-output", skip_serializing_if = "Option::is_none")]
    pub github_output: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CiReleasePrInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(
        rename = "post-version-command",
        skip_serializing_if = "Option::is_none"
    )]
    pub post_version_command: Option<String>,
    #[serde(rename = "dry-run")]
    pub dry_run: bool,
    #[serde(rename = "github-output", skip_serializing_if = "Option::is_none")]
    pub github_output: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct RepoInitInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset: Option<InitPreset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReleaseModeSchema>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(rename = "skip-workflow")]
    pub skip_workflow: bool,
    #[serde(rename = "install-skill")]
    pub install_skill: bool,
    pub force: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkspaceSyncInput {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(rename = "dry-run")]
    pub dry_run: bool,
}

pub fn build_app() -> Arc<Application<PathBuf>> {
    let branch_check = Capability::<PathBuf>::new(
        "branch.check",
        "Check whether a branch satisfies Kazix note and version policy.",
    )
    .audience(["cli"])
    .read_only()
    .input::<BranchCheckInput>()
    .output::<BranchCheckOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let base = input.base.as_deref().unwrap_or(&config.base);
        let head = input.head.as_deref().unwrap_or("HEAD");
        let (range, fork_point, outcome) = repo
            .run_branch_check(base, head, input.strict)
            .map_err(|e| refusal(vec![e]))?;
        match outcome {
            BranchCheckOutcome::Accepted => Ok(BranchCheckOutput {
                range,
                fork_point,
                status: "accepted".to_owned(),
                reason: None,
            }),
            BranchCheckOutcome::Skipped { reason } => Ok(BranchCheckOutput {
                range,
                fork_point,
                status: "skipped".to_owned(),
                reason: Some(reason),
            }),
            BranchCheckOutcome::Refused { problems } => Err(refusal(problems)),
        }
    });

    let note_add = Capability::<PathBuf>::new(
        "note.add",
        "Create a structured release note and update touched package versions.",
    )
    .audience(["cli"])
    .input::<NoteAddInput>()
    .output::<NoteAddOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let changes = parse_changes_specs(&input.changes).map_err(|e| refusal(vec![e]))?;
        let release_as = parse_version_override_specs(&config, &input.release_as, "--release-as")
            .map_err(|e| refusal(vec![e]))?;
        let added = from_refusable(add_note(
            &repo,
            AddNoteInput {
                name: input.name,
                kind: input.kind.into(),
                summary: input.summary,
                details: input.details,
                base: input.base,
                changes,
                release_as,
            },
        ))?;
        Ok(NoteAddOutput {
            path: added.path,
            note: added.note.into(),
            fork_point: added.fork_point,
            filled: added.filled,
            raised: added.raised.into_iter().collect(),
        })
    });

    let notes_pending = Capability::<PathBuf>::new(
        "notes.pending",
        "List all pending release notes in the working tree.",
    )
    .audience(["cli"])
    .read_only()
    .output::<PendingNotesOutput>()
    .failures::<KazixFailure>()
    .run(|(), call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let readings = repo.tree_notes(&config);
        if !readings.problems.is_empty() {
            return Err(refusal(readings.problems));
        }
        Ok(PendingNotesOutput {
            notes: readings.items.into_iter().map(Into::into).collect(),
        })
    });

    let notes_drop = Capability::<PathBuf>::new(
        "notes.drop",
        "Remove a pending note and record it in a branch note's drops.",
    )
    .audience(["cli"])
    .input::<NotesDropInput>()
    .output::<NotesDropOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let dropped = from_refusable(drop_note(&repo, &input.note, input.into.as_deref()))?;
        Ok(NotesDropOutput {
            removed: dropped.removed,
            recorder: dropped.recorder,
            drops: dropped.drops,
        })
    });

    let versions_check = Capability::<PathBuf>::new(
        "versions.check",
        "Check that every package's configured version files agree.",
    )
    .audience(["cli"])
    .read_only()
    .output::<VersionsCheckOutput>()
    .failures::<KazixFailure>()
    .run(|(), call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        repo.check_optional_version_files_readable(&config)
            .map_err(refusal)?;
        let tags = repo.reachable_tags("HEAD");
        let raw =
            check_versions_with_tags(&config, |p| repo.file_in_tree(p), &tags).map_err(refusal)?;
        let mut versions = BTreeMap::new();
        let mut unversioned = Vec::new();
        for (pkg, ver) in raw {
            match ver {
                Some(v) => {
                    versions.insert(pkg, v);
                }
                None => unversioned.push(pkg),
            }
        }
        Ok(VersionsCheckOutput {
            versions,
            unversioned,
        })
    });

    let versions_write = Capability::<PathBuf>::new(
        "versions.write",
        "Fill branch notes from touched files and raise branch-bumped versions.",
    )
    .audience(["cli"])
    .input::<VersionsWriteInput>()
    .output::<VersionsWriteOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let base = input.from.as_deref().or(input.base.as_deref());
        let raised = from_refusable(write_versions(&repo, base))?;
        Ok(VersionsWriteOutput {
            fork_point: raised.fork_point,
            raised: raised.raised.into_iter().collect(),
            filled: raised.filled.into_iter().collect(),
            untouched: raised.untouched.into_iter().collect(),
        })
    });

    let release_plan = Capability::<PathBuf>::new(
        "release.plan",
        "Preview upcoming package bumps, tags, modes, and Internal folding.",
    )
    .audience(["cli"])
    .read_only()
    .input::<ReleasePlanInput>()
    .output::<ReleasePlanOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        repo.check_optional_version_files_readable(&config)
            .map_err(refusal)?;
        let (resolved, _) = repo
            .resolve_release_notes(&config, "HEAD")
            .map_err(refusal)?;
        let mut options = build_release_plan_options(
            &config,
            input.mode.map(Into::into),
            input.prerelease,
            input.graduate,
            input.snapshot,
            &input.set_version,
        )
        .map_err(|e| refusal(vec![e]))?;
        options.tags = repo.reachable_tags("HEAD");
        let plan = plan_release_with(&config, |p| repo.file_in_tree(p), &resolved.notes, &options)
            .map_err(refusal)?;
        Ok(ReleasePlanOutput {
            publications: kazix_core::publication::preview(&config, &plan.packages)
                .map_err(refusal)?,
            has_release: plan.has_release,
            packages: plan
                .packages
                .into_iter()
                .map(|p| PlannedPackageReleaseSchema {
                    package: p.package,
                    current_version: p.current_version,
                    next_version: p.next_version,
                    bump: p.bump.into(),
                    tag: p.tag,
                    group: p.group,
                    mode: p.mode.into(),
                    release_path: p.release_path,
                    changelog_path: p.changelog_path,
                    notes: p.notes,
                    updated_dependencies: p.updated_dependencies,
                })
                .collect(),
            groups: plan
                .groups
                .into_iter()
                .map(|g| PlannedGroupReleaseSchema {
                    group: g.group,
                    mode: g.mode.into(),
                    version: g.version,
                    tag: g.tag,
                    packages: g.packages,
                })
                .collect(),
            tags: plan.tags,
            internal_notes: plan.internal_notes,
            consumed_notes: plan.consumed_notes,
        })
    });

    let release_init = Capability::<PathBuf>::new(
        "release.init",
        "Write empty-body YAML front matter shells for authored releases and optional translation shells.",
    )
    .audience(["cli"])
    .input::<ReleaseInitInput>()
    .output::<ReleaseInitOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let plan_options = build_release_plan_options(
            &config,
            input.mode.map(Into::into),
            input.prerelease,
            input.graduate,
            input.snapshot,
            &input.set_version,
        )
        .map_err(|e| refusal(vec![e]))?;
        run_release_init(
            &repo,
            ReleaseInitOptions {
                package: input.package,
                release: input.release,
                date: input.date,
                translations: input.translations,
                force: input.force,
                plan_options,
            },
        )
        .map_err(refusal)
    });

    let release_accept = Capability::<PathBuf>::new(
        "release.accept",
        "Accept releases, bump versions, sync changelogs/modules, and consume pending notes.",
    )
    .audience(["cli"])
    .input::<ReleaseAcceptInput>()
    .output::<ReleaseAcceptOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let mut options = build_release_plan_options(
            &config,
            input.mode.map(Into::into),
            input.prerelease,
            input.graduate,
            input.snapshot,
            &input.set_version,
        )
        .map_err(|e| refusal(vec![e]))?;
        options.tags = repo.reachable_tags("HEAD");
        let accepted = from_refusable(kazix_core::release_acceptance::accept_release_with(
            &repo,
            &options,
            input.date.as_deref(),
        ))?;
        Ok(ReleaseAcceptOutput {
            version: accepted.version,
            versions: accepted.versions.into_iter().collect(),
            consumed: accepted.consumed,
            modules: accepted.modules.map(|m| ModulesSummarySchema {
                directory: m.directory,
                written: m.written,
            }),
        })
    });

    let release_source_show = Capability::<PathBuf>::new(
        "release-source.show",
        "Compute the translation source fingerprint for an authored release.",
    )
    .audience(["cli"])
    .read_only()
    .input::<ReleaseSourceShowInput>()
    .output::<ReleaseSourceShowOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let path = release_path_for(&config, input.package.as_deref(), &input.release);
        let text = repo
            .file_in_tree(&path)
            .ok_or_else(|| refusal(vec![format!("{path} does not exist")]))?;
        let release = parse_release(&config, &path, &text).map_err(|e| refusal(vec![e]))?;
        Ok(ReleaseSourceShowOutput {
            source: source_fingerprint_of(&release),
        })
    });

    let app_modules_write = Capability::<PathBuf>::new(
        "app-modules.write",
        "Write generated application TypeScript release modules.",
    )
    .audience(["cli"])
    .output::<AppModulesWriteOutput>()
    .failures::<KazixFailure>()
    .run(|(), call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let files = match read_app_modules(&repo, &config) {
            AppModuleReading::Unconfigured => {
                return Err(refusal(vec![
                    "release.modules is not configured in kazix config".to_owned(),
                ]));
            }
            AppModuleReading::Unreadable(problems) => return Err(refusal(problems)),
            AppModuleReading::Read(files) => files,
        };
        let changes = app_module_changes(&files);
        commit_files(&repo.root, &changes).map_err(|e| refusal(vec![e]))?;
        Ok(AppModulesWriteOutput {
            directory: files.directory,
            written: files.expected.len(),
        })
    });

    let app_modules_check = Capability::<PathBuf>::new(
        "app-modules.check",
        "Verify generated application release modules match disk.",
    )
    .audience(["cli"])
    .read_only()
    .output::<AppModulesCheckOutput>()
    .failures::<KazixFailure>()
    .run(|(), call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        match read_app_modules(&repo, &config) {
            AppModuleReading::Unconfigured => Ok(AppModulesCheckOutput {
                configured: false,
                directory: None,
                modules: 0,
            }),
            AppModuleReading::Unreadable(problems) => Err(refusal(problems)),
            AppModuleReading::Read(files) => {
                let diff = differing_app_modules(&repo, &files);
                if !diff.is_empty() {
                    let problems = diff
                        .into_iter()
                        .map(|p| format!("{p} is out of date: run kazix app-modules write"))
                        .collect();
                    return Err(refusal(problems));
                }
                Ok(AppModulesCheckOutput {
                    configured: true,
                    directory: Some(files.directory),
                    modules: files.expected.len(),
                })
            }
        }
    });

    let build_check = Capability::<PathBuf>::new(
        "build.check",
        "Verify a deployed build directory contains every release module.",
    )
    .audience(["cli"])
    .read_only()
    .input::<BuildCheckInput>()
    .output::<BuildCheckOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        let config = repo.tree_config().map_err(|e| refusal(vec![e]))?;
        let readings = repo.tree_releases(&config);
        if !readings.problems.is_empty() {
            return Err(refusal(readings.problems));
        }
        let files = repo
            .build_files(&input.build)
            .map_err(|e| refusal(vec![e]))?;
        let mut checked = 0;
        let mut problems = Vec::new();
        for translated in &readings.items {
            checked += 1;
            let ver = &translated.source.version;
            if !build_holds_release(&files, ver, None) {
                problems.push(format!("{} holds no module for {ver}", input.build));
            }
            for lang in translated.translations.keys() {
                if !build_holds_release(&files, ver, Some(lang)) {
                    problems.push(format!("{} holds no {lang} module for {ver}", input.build));
                }
            }
        }
        if !problems.is_empty() {
            return Err(refusal(problems));
        }
        Ok(BuildCheckOutput { checked })
    });

    let schema_show = Capability::<PathBuf>::new(
        "schema.show",
        "Print the bundled Kazix.pkl schema (default) or use --json for schema metadata.",
    )
    .audience(["cli"])
    .read_only()
    .output::<SchemaShowOutput>()
    .views(serde_json::json!({
        "pkl": {"select": "/pkl", "contentMediaType": "text/plain"}
    }))
    .failures::<KazixFailure>()
    .run(|(), _call| async move {
        let version = kazix_core::crate_version().to_owned();
        Ok(SchemaShowOutput {
            package_uri: format!(
                "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@{version}#/Kazix.pkl"
            ),
            version,
            pkl: kazix_core::pkl::BUNDLED_KAZIX_SCHEMA.to_owned(),
        })
    });

    let release_notes = Capability::<PathBuf>::new(
        "release.notes",
        "Read notes at a local tag as Markdown (default) or use --json for the full release.",
    )
    .audience(["cli"])
    .read_only()
    .input::<ReleaseNotesInput>()
    .output::<ReleaseNotes>()
    .views(serde_json::json!({
        "markdown": {"select": "/markdown", "contentMediaType": "text/markdown"}
    }))
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let repo = open_repo(call.context())?;
        notes_at_tag(&repo, &input.tag).map_err(refusal)
    });

    let github_release = Capability::<PathBuf>::new(
        "github.release",
        "Create or synchronize GitHub Releases for authored and deterministic packages.",
    )
    .audience(["cli"])
    .input::<GithubReleaseInput>()
    .output::<GithubReleaseOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let published = publish_github_releases(
            call.context(),
            input.commit.as_deref(),
            input.build.as_deref(),
            input.draft,
            input.github_output.as_deref(),
        )
        .map_err(refusal)?;
        Ok(published)
    });

    let ci_release_pr = Capability::<PathBuf>::new(
        "ci.release-pr",
        "Create or update a kazix-release/<base> pull request from pending notes.",
    )
    .audience(["cli"])
    .input::<CiReleasePrInput>()
    .output::<CiReleasePrOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let out = run_ci_release_pr(
            call.context(),
            input.base.as_deref(),
            input.date.as_deref(),
            input.post_version_command.as_deref(),
            input.dry_run,
            input.github_output.as_deref(),
        )
        .map_err(refusal)?;
        Ok(out)
    });

    let repo_init = Capability::<PathBuf>::new(
        "repo.init",
        "Scaffold kazix.pkl, a starter GitHub Actions workflow, and optional repo-local Kazix skill.",
    )
    .audience(["cli"])
    .input::<RepoInitInput>()
    .output::<InitOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let out = run_init(
            call.context(),
            InitOptions {
                preset: input.preset.unwrap_or_default(),
                mode: input.mode.map(Into::into).unwrap_or(ReleaseMode::Deterministic),
                package: input.package,
                base: input.base,
                skip_workflow: input.skip_workflow,
                install_skill: input.install_skill,
                force: input.force,
            },
        )
        .map_err(refusal)?;
        Ok(out)
    });

    let workspace_sync = Capability::<PathBuf>::new(
        "workspace.sync",
        "Discover pnpm, npm, yarn, and Cargo workspace packages and dependsOn edges into kazix.pkl.",
    )
    .audience(["cli"])
    .input::<WorkspaceSyncInput>()
    .output::<WorkspaceSyncOutput>()
    .failures::<KazixFailure>()
    .run(|input, call| async move {
        let out = run_workspace_sync(
            call.context(),
            WorkspaceSyncOptions {
                base: input.base,
                dry_run: input.dry_run,
            },
        )
        .map_err(refusal)?;
        Ok(out)
    });

    let workspace_check = Capability::<PathBuf>::new(
        "workspace.check",
        "Check whether workspace manifests match packages and dependsOn in kazix.pkl.",
    )
    .audience(["cli"])
    .read_only()
    .output::<WorkspaceCheckOutput>()
    .failures::<KazixFailure>()
    .run(|(), call| async move {
        let out = run_workspace_check(call.context()).map_err(refusal)?;
        Ok(out)
    });

    let cli = serde_json::json!({
        "aliases": {
            "init": {"capability": repo_init.alias_of().1},
            "schema": {"capability": schema_show.alias_of().1},
            "check": {"capability": branch_check.alias_of().1},
            "pending": {"capability": notes_pending.alias_of().1},
            "drop": {"capability": notes_drop.alias_of().1},
            "version": {"capability": versions_write.alias_of().1},
            "release": {"capability": release_accept.alias_of().1},
            "github-release": {"capability": github_release.alias_of().1}
        },
        "preferredViews": {
            "release.notes": ["markdown"],
            "schema.show": ["pkl"]
        }
    });

    App::new()
        .title("Kazix")
        .description("Release management, version choreography, and changelog automation.")
        .target_with(
            "cli",
            Target {
                surfaces: vec!["cli".into()],
                options: Some(serde_json::json!({"cli": cli})),
                ..Target::default()
            },
        )
        .capability(repo_init)
        .capability(schema_show)
        .capability(workspace_sync)
        .capability(workspace_check)
        .capability(branch_check)
        .capability(note_add)
        .capability(notes_pending)
        .capability(notes_drop)
        .capability(versions_check)
        .capability(versions_write)
        .capability(release_notes)
        .capability(release_plan)
        .capability(release_init)
        .capability(release_accept)
        .capability(release_source_show)
        .capability(app_modules_write)
        .capability(app_modules_check)
        .capability(build_check)
        .capability(github_release)
        .capability(ci_release_pr)
        .build()
        .expect("valid Kazix AcidCat application")
}

fn open_repo(root: &Path) -> Result<Repository, RunError<KazixFailure>> {
    Repository::open(root).map_err(|e| refusal(vec![e]))
}

fn refusal(problems: Vec<String>) -> RunError<KazixFailure> {
    RunError::Failure(KazixFailure::Refused { problems })
}

fn from_refusable<T>(value: Refusable<T>) -> Result<T, RunError<KazixFailure>> {
    value.into_result().map_err(refusal)
}

fn parse_changes_specs(specs: &[String]) -> Result<IndexMap<String, BumpLevel>, String> {
    let mut map = IndexMap::new();
    for raw in specs {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{') {
            let parsed: IndexMap<String, BumpLevel> = serde_json::from_str(trimmed)
                .map_err(|e| format!("invalid --changes JSON `{trimmed}`: {e}"))?;
            map.extend(parsed);
            continue;
        }
        for part in trimmed.split(',') {
            let entry = part.trim();
            if entry.is_empty() {
                continue;
            }
            let (pkg, level_str) = entry
                .split_once(':')
                .or_else(|| entry.split_once('='))
                .or_else(|| entry.split_once(' '))
                .ok_or_else(|| {
                    format!(
                        "invalid change entry `{entry}`: expected `<package>:<patch|minor|major>`"
                    )
                })?;
            let level = match level_str.trim().to_ascii_lowercase().as_str() {
                "patch" => BumpLevel::Patch,
                "minor" => BumpLevel::Minor,
                "major" => BumpLevel::Major,
                other => {
                    return Err(format!(
                        "invalid bump level `{other}` for `{}`: expected patch, minor, or major",
                        pkg.trim()
                    ));
                }
            };
            map.insert(pkg.trim().to_owned(), level);
        }
    }
    Ok(map)
}

fn default_override_package(config: &Config) -> Option<&str> {
    if let Some(pkg) = config.release.package.as_deref() {
        return Some(pkg);
    }
    let mut versioned = config
        .packages
        .iter()
        .filter(|(_, pkg)| pkg.version.is_some())
        .map(|(name, _)| name.as_str());
    let first = versioned.next()?;
    if versioned.next().is_none() {
        Some(first)
    } else {
        None
    }
}

fn parse_version_override_specs(
    config: &Config,
    specs: &[String],
    flag_name: &str,
) -> Result<IndexMap<String, String>, String> {
    let mut map = IndexMap::new();
    for raw in specs {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        for part in trimmed.split(',') {
            let entry = part.trim();
            if entry.is_empty() {
                continue;
            }
            let (pkg, ver) = match entry.split_once('=').or_else(|| entry.split_once(':')) {
                Some((p, v)) => (p.trim().to_owned(), v.trim().to_owned()),
                None => {
                    let Some(default_pkg) = default_override_package(config) else {
                        return Err(format!(
                            "invalid {flag_name} entry `{entry}`: expected `<package>=<version>` in a multi-package repository"
                        ));
                    };
                    (default_pkg.to_owned(), entry.to_owned())
                }
            };
            parse_semver(&ver)
                .map_err(|err| format!("invalid {flag_name} version for `{pkg}`: {err}"))?;
            map.insert(pkg, ver);
        }
    }
    Ok(map)
}

fn utc_compact_timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dt = time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(secs);
    format!(
        "{:04}{:02}{:02}{:02}{:02}{:02}",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

fn build_release_plan_options(
    config: &Config,
    mode_override: Option<ReleaseMode>,
    prerelease: Option<String>,
    graduate: bool,
    snapshot: Option<String>,
    set_version: &[String],
) -> Result<ReleasePlanOptions, String> {
    if graduate && prerelease.is_some() {
        return Err("--graduate and --prerelease cannot be combined".to_owned());
    }
    if graduate && snapshot.is_some() {
        return Err("--graduate and --snapshot cannot be combined".to_owned());
    }
    if prerelease.is_some() && snapshot.is_some() {
        return Err("--prerelease and --snapshot cannot be combined".to_owned());
    }
    let parsed_snapshot = snapshot.map(|raw| match raw.split_once(':') {
        Some((tag, id)) => (tag.trim().to_owned(), id.trim().to_owned()),
        None => (raw.trim().to_owned(), utc_compact_timestamp()),
    });
    let version_overrides = parse_version_override_specs(config, set_version, "--set-version")?;
    Ok(ReleasePlanOptions {
        mode_override,
        prerelease,
        graduate,
        snapshot: parsed_snapshot,
        version_overrides,
        tags: Vec::new(),
    })
}
