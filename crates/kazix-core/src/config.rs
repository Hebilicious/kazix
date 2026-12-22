//! Canonical Kazix configuration schema, validation, and path ownership rules.

use std::collections::HashSet;
use std::sync::OnceLock;

use indexmap::IndexMap;
use regex::{Regex, RegexSet};
use serde::{Deserialize, Serialize};

use crate::notes::NoteKind;

pub const CONFIG_JSON_PATH: &str = "kazix.json";
pub const CONFIG_PKL_PATH: &str = "kazix.pkl";
pub const CONFIG_SNAPSHOT_PATH: &str = ".kazix/config.json";

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum BumpLevel {
    Patch,
    Minor,
    Major,
}

impl BumpLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Patch => "patch",
            Self::Minor => "minor",
            Self::Major => "major",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BumpTiming {
    Branch,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseMode {
    Authored,
    Deterministic,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum CascadeBump {
    #[default]
    Patch,
    Minor,
    None,
}

impl CascadeBump {
    pub fn as_bump_level(self) -> Option<BumpLevel> {
        match self {
            Self::Patch => Some(BumpLevel::Patch),
            Self::Minor => Some(BumpLevel::Minor),
            Self::None => None,
        }
    }
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseSource {
    #[default]
    Notes,
    Commits,
    NotesOrCommits,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum BreakingChanges {
    #[default]
    Section,
    Inline,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum PrStrategy {
    #[default]
    Combined,
    PerPackage,
}

pub const RELEASE_BRANCH_PREFIX: &str = "kazix-release";

pub fn combined_release_branch(base: &str) -> String {
    format!("{RELEASE_BRANCH_PREFIX}/{base}")
}

pub fn package_release_branch(base: &str, package: &str) -> String {
    format!("{RELEASE_BRANCH_PREFIX}/{base}/{package}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseBranchTarget<'a> {
    Combined,
    Package(&'a str),
}

pub fn parse_release_branch<'a>(head: &'a str, base: &str) -> Option<ReleaseBranchTarget<'a>> {
    let combined = combined_release_branch(base);
    if head == combined {
        return Some(ReleaseBranchTarget::Combined);
    }
    let prefix = format!("{combined}/");
    let pkg = head.strip_prefix(&prefix)?;
    (!pkg.is_empty()).then_some(ReleaseBranchTarget::Package(pkg))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "format", rename_all = "kebab-case", deny_unknown_fields)]
pub enum VersionFile {
    Json {
        path: String,
        key: String,
    },
    Toml {
        path: String,
        table: String,
        key: String,
    },
    CargoLock {
        path: String,
        package: String,
        #[serde(default)]
        optional: bool,
    },
    Yaml {
        path: String,
        key: String,
    },
    Xml {
        path: String,
        xpath: String,
    },
    Pattern {
        path: String,
        pattern: String,
    },
}

impl VersionFile {
    pub fn path(&self) -> &str {
        match self {
            Self::Json { path, .. }
            | Self::Toml { path, .. }
            | Self::CargoLock { path, .. }
            | Self::Yaml { path, .. }
            | Self::Xml { path, .. }
            | Self::Pattern { path, .. } => path,
        }
    }

    pub fn is_optional(&self) -> bool {
        matches!(self, Self::CargoLock { optional: true, .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VersionConfig {
    pub bump: BumpTiming,
    #[serde(default)]
    pub files: Vec<VersionFile>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PreMajorConfig {
    #[serde(default)]
    pub major_as_minor: bool,
    #[serde(default)]
    pub minor_as_patch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PackageConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<VersionConfig>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<Publish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_mode: Option<ReleaseMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_major: Option<PreMajorConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_as: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cascade_bump: Option<CascadeBump>,
}

impl PackageConfig {
    pub fn is_tag_only(&self) -> bool {
        self.version.as_ref().is_some_and(|v| v.files.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseLanguage {
    pub tag: String,
    pub since: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseTemplates {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changelog: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_body: Option<String>,
}

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum CommitBump {
    Major,
    Minor,
    #[default]
    Patch,
    None,
}

impl CommitBump {
    pub fn as_bump_level(self) -> Option<BumpLevel> {
        match self {
            Self::Major => Some(BumpLevel::Major),
            Self::Minor => Some(BumpLevel::Minor),
            Self::Patch => Some(BumpLevel::Patch),
            Self::None => None,
        }
    }
}

fn default_commit_note_kind() -> NoteKind {
    NoteKind::Improvement
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommitTypeRule {
    #[serde(default)]
    pub bump: CommitBump,
    #[serde(default = "default_commit_note_kind")]
    pub kind: NoteKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default)]
    pub hide: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReleaseConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<Publish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ReleaseMode>,
    #[serde(default)]
    pub source: ReleaseSource,
    #[serde(default)]
    pub breaking_changes: BreakingChanges,
    #[serde(default)]
    pub commit_types: IndexMap<String, CommitTypeRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bootstrap_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modules: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub areas: Option<Vec<String>>,
    #[serde(default)]
    pub languages: Vec<ReleaseLanguage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_version_command: Option<String>,
    #[serde(default)]
    pub pre_major: PreMajorConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prerelease: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_as: Option<String>,
    #[serde(default)]
    pub cascade_bump: CascadeBump,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<bool>,
    #[serde(default)]
    pub pr_strategy: PrStrategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub templates: Option<ReleaseTemplates>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchCheckConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub skip_unversioned_only: bool,
    #[serde(default)]
    pub skip_branches: Vec<String>,
    #[serde(default)]
    pub skip_authors: Vec<String>,
    #[serde(default)]
    pub pr_comment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub webhook_release_pr: bool,
    #[serde(default = "default_true")]
    pub oidc_token: bool,
    #[serde(default)]
    pub release_branches: Vec<String>,
    #[serde(default)]
    pub allowed_refs: Vec<String>,
    #[serde(default)]
    pub allowed_workflows: Vec<String>,
}

impl AppConfig {
    pub fn is_release_branch(&self, branch: &str, default_branch: &str) -> bool {
        if self.release_branches.is_empty() {
            return branch == default_branch;
        }
        self.release_branches
            .iter()
            .any(|pat| pat == branch || matches_glob(branch, pat))
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            webhook_release_pr: true,
            oidc_token: true,
            release_branches: Vec::new(),
            allowed_refs: Vec::new(),
            allowed_workflows: Vec::new(),
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum VersionGroupMode {
    #[default]
    Fixed,
    Linked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VersionGroupConfig {
    #[serde(default)]
    pub mode: VersionGroupMode,
    pub packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<Publish>,
    #[serde(default)]
    pub replace_package_tags: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_base")]
    pub base: String,
    #[serde(default = "default_notes")]
    pub notes: String,
    #[serde(default = "default_releases")]
    pub releases: String,
    pub packages: IndexMap<String, PackageConfig>,
    #[serde(default)]
    pub groups: IndexMap<String, VersionGroupConfig>,
    #[serde(default)]
    pub derived: Vec<String>,
    #[serde(default)]
    pub release: ReleaseConfig,
    #[serde(default)]
    pub branch_check: BranchCheckConfig,
    #[serde(default)]
    pub app: AppConfig,
}

pub fn config_serialize_json_schema() -> serde_json::Value {
    let schema = schemars::generate::SchemaSettings::draft2020_12()
        .for_serialize()
        .into_generator()
        .into_root_schema_for::<Config>();
    serde_json::to_value(schema).expect("Config JSON schema serializes")
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Publish {
    None,
    Tag,
    Draft,
    Release,
}

impl Publish {
    pub fn with_draft(self, draft: bool) -> Self {
        if draft && self == Self::Release {
            Self::Draft
        } else {
            self
        }
    }
    pub fn writes_release(self) -> bool {
        matches!(self, Self::Draft | Self::Release)
    }
}

impl Config {
    pub fn default_publish(&self) -> Publish {
        self.release
            .publish
            .unwrap_or_else(|| Publish::Release.with_draft(self.release.draft.unwrap_or_default()))
    }
    pub fn package_publish(&self, name: &str) -> Publish {
        self.packages[name]
            .publish
            .unwrap_or_else(|| self.default_publish())
    }
    pub fn group_publish(&self, name: &str) -> Publish {
        let g = &self.groups[name];
        if g.tag.is_none() {
            Publish::None
        } else {
            g.publish.unwrap_or_else(|| self.default_publish())
        }
    }
    pub fn baseline_group(&self, name: &str) -> Option<&str> {
        self.group_of(name).and_then(|(key, g)| {
            (g.replace_package_tags
                || (g.mode == VersionGroupMode::Fixed
                    && self.package_publish(name) == Publish::None
                    && self.group_publish(key) != Publish::None))
                .then_some(key)
        })
    }
}

fn default_base() -> String {
    "origin/main".to_owned()
}

fn default_notes() -> String {
    ".kazix/notes".to_owned()
}

fn default_releases() -> String {
    ".kazix/releases".to_owned()
}

fn language_tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z]{2,3}(?:-[A-Za-z0-9]{2,8})*$").unwrap())
}

fn semver_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$").unwrap()
    })
}

fn git_sha_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[0-9a-fA-F]{7,40}$").unwrap())
}

pub fn retired_json_config_error(location: &str) -> String {
    format!(
        "{location}: {CONFIG_JSON_PATH} is no longer supported; migrate to {CONFIG_PKL_PATH} (Kazix evaluates {CONFIG_PKL_PATH} natively without an external pkl binary) and remove {CONFIG_JSON_PATH}"
    )
}

pub fn retired_snapshot_config_error(location: &str) -> String {
    format!(
        "{location}: {CONFIG_SNAPSHOT_PATH} snapshots are no longer supported; Kazix evaluates {CONFIG_PKL_PATH} natively without snapshots — delete {CONFIG_SNAPSHOT_PATH}"
    )
}

pub fn parse_config(text: &str) -> Result<Config, String> {
    parse_config_named(CONFIG_PKL_PATH, text)
}

pub fn parse_config_named(source_name: &str, text: &str) -> Result<Config, String> {
    let config: Config =
        serde_json::from_str(text).map_err(|err| format!("{source_name}: {err}"))?;
    validate_config(source_name, &config)?;
    Ok(config)
}

pub fn validate_config(source_name: &str, config: &Config) -> Result<(), String> {
    if config.base.trim().is_empty() {
        return Err(format!("{source_name}: base must not be empty"));
    }
    if config.notes.trim().is_empty() {
        return Err(format!("{source_name}: notes must not be empty"));
    }
    if config.releases.trim().is_empty() {
        return Err(format!("{source_name}: releases must not be empty"));
    }
    if config.packages.is_empty() {
        return Err(format!(
            "{source_name}: packages must name at least one package"
        ));
    }

    for (name, pkg) in &config.packages {
        if name.trim().is_empty() {
            return Err(format!("{source_name}: package name must not be empty"));
        }
        if let Some(display_name) = &pkg.display_name
            && display_name.trim().is_empty()
        {
            return Err(format!(
                "{source_name}: packages.{name}.displayName must not be empty"
            ));
        }
        if pkg.paths.is_empty() || pkg.paths.iter().any(|p| p.trim().is_empty()) {
            return Err(format!(
                "{source_name}: packages.{name}.paths must contain non-empty globs"
            ));
        }
        for dep in &pkg.depends_on {
            if dep == name {
                return Err(format!(
                    "{source_name}: packages.{name}.dependsOn cannot reference itself"
                ));
            }
            if !config.packages.contains_key(dep) {
                return Err(format!(
                    "{source_name}: packages.{name}.dependsOn references unknown package {dep}"
                ));
            }
        }
        if let Some(tag) = &pkg.tag
            && !tag.contains("{version}")
        {
            return Err(format!(
                "{source_name}: packages.{name}.tag must contain {{version}}"
            ));
        }
        if let Some(changelog) = &pkg.changelog
            && changelog.trim().is_empty()
        {
            return Err(format!(
                "{source_name}: packages.{name}.changelog must not be empty"
            ));
        }
        if let Some(channel) = &pkg.prerelease {
            crate::versions::validate_prerelease_channel(channel)
                .map_err(|err| format!("{source_name}: packages.{name}.prerelease: {err}"))?;
        }
        if let Some(release_as) = &pkg.release_as {
            crate::versions::parse_semver(release_as)
                .map_err(|err| format!("{source_name}: packages.{name}.releaseAs: {err}"))?;
        }
        if let Some(version) = &pkg.version {
            if !version.files.is_empty() && version.files.iter().all(VersionFile::is_optional) {
                return Err(format!(
                    "{source_name}: packages.{name}.version.files must contain at least one non-optional version file"
                ));
            }
            let mut seen_files = HashSet::new();
            for file in &version.files {
                validate_version_file(source_name, name, file)?;
                if !seen_files.insert(version_file_identity(file)) {
                    return Err(format!(
                        "{source_name}: packages.{name}.version.files contains duplicate version file entry for {:?}; omit the preset's default file when amending version.files, use version.extraFiles, or replace with version.files = new {{ ... }}",
                        file.path()
                    ));
                }
            }
        }
    }

    validate_groups(source_name, config)?;
    if config.release.publish.is_some() && config.release.draft.is_some() {
        return Err(format!(
            "{source_name}: choose release.publish or legacy release.draft"
        ));
    }
    for (name, pkg) in &config.packages {
        if pkg.version.is_none() {
            continue;
        }
        let policy = config.baseline_group(name).map_or_else(
            || config.package_publish(name),
            |key| config.group_publish(key),
        );
        if policy == Publish::None
            && (pkg.is_tag_only() || config.release.source != ReleaseSource::Notes)
        {
            return Err(format!(
                "{source_name}: {name} needs a published tag for version discovery or commit cutoff"
            ));
        }
    }

    if let Some(release_pkg_name) = &config.release.package {
        let Some(release_pkg) = config.packages.get(release_pkg_name) else {
            return Err(format!(
                "{source_name}: release.package must name a package whose version is bumped at \"release\""
            ));
        };
        if release_pkg
            .version
            .as_ref()
            .is_none_or(|v| v.bump != BumpTiming::Release)
        {
            return Err(format!(
                "{source_name}: release.package must name a package whose version is bumped at \"release\""
            ));
        }
        let tag = config.release.tag.as_deref().unwrap_or("v{version}");
        if !tag.contains("{version}") {
            return Err(format!(
                "{source_name}: release.tag must contain {{version}}"
            ));
        }
    } else if let Some(tag) = &config.release.tag
        && !tag.contains("{version}")
    {
        return Err(format!(
            "{source_name}: release.tag must contain {{version}}"
        ));
    }

    if let Some(channel) = &config.release.prerelease {
        crate::versions::validate_prerelease_channel(channel)
            .map_err(|err| format!("{source_name}: release.prerelease: {err}"))?;
    }
    if let Some(release_as) = &config.release.release_as {
        crate::versions::parse_semver(release_as)
            .map_err(|err| format!("{source_name}: release.releaseAs: {err}"))?;
    }

    let mut seen_commit_types = HashSet::new();
    for (commit_type, rule) in &config.release.commit_types {
        if commit_type.is_empty() || !commit_type.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!(
                "{source_name}: release.commitTypes key {commit_type:?} must be non-empty ASCII letters"
            ));
        }
        let lower = commit_type.to_ascii_lowercase();
        if !seen_commit_types.insert(lower) {
            return Err(format!(
                "{source_name}: release.commitTypes names commit type {commit_type:?} twice"
            ));
        }
        if let Some(section) = &rule.section
            && section.trim().is_empty()
        {
            return Err(format!(
                "{source_name}: release.commitTypes.{commit_type}.section must not be empty"
            ));
        }
    }

    if let Some(areas) = &config.release.areas
        && (areas.is_empty() || areas.iter().any(|a| a.trim().is_empty()))
    {
        return Err(format!(
            "{source_name}: release.areas must contain non-empty area names"
        ));
    }

    let mut seen_langs = HashSet::new();
    for lang in &config.release.languages {
        if !language_tag_regex().is_match(&lang.tag) {
            return Err(format!(
                "{source_name}: release.languages tag {:?} is not a valid BCP-47 tag",
                lang.tag
            ));
        }
        if !semver_regex().is_match(&lang.since) {
            return Err(format!(
                "{source_name}: release.languages.{}.since must be major.minor.patch",
                lang.tag
            ));
        }
        if !seen_langs.insert(&lang.tag) {
            return Err(format!(
                "{source_name}: release.languages names a language twice"
            ));
        }
    }

    if let Some(sha) = &config.release.bootstrap_sha
        && !git_sha_regex().is_match(sha)
    {
        return Err(format!(
            "{source_name}: release.bootstrapSha {sha:?} must be a 7-40 character hex commit SHA"
        ));
    }

    if let Some(templates) = &config.release.templates {
        if let Some(changelog) = &templates.changelog {
            crate::changelog::validate_changelog_template(changelog)
                .map_err(|err| format!("{source_name}: release.templates.changelog: {err}"))?;
        }
        if let Some(pr_title) = &templates.pr_title {
            crate::changelog::validate_pr_title_template(pr_title)
                .map_err(|err| format!("{source_name}: release.templates.prTitle: {err}"))?;
        }
        if let Some(pr_body) = &templates.pr_body {
            crate::changelog::validate_pr_body_template(pr_body)
                .map_err(|err| format!("{source_name}: release.templates.prBody: {err}"))?;
        }
    }

    if config
        .app
        .release_branches
        .iter()
        .any(|branch| branch.trim().is_empty())
    {
        return Err(format!(
            "{source_name}: app.releaseBranches must contain non-empty branch names or globs"
        ));
    }

    Ok(())
}

pub fn validate_groups(source_name: &str, config: &Config) -> Result<(), String> {
    let mut assigned: HashSet<&str> = HashSet::new();
    for (group_name, group) in &config.groups {
        if group_name.trim().is_empty() {
            return Err(format!("{source_name}: group name must not be empty"));
        }
        if group.packages.is_empty() {
            return Err(format!(
                "{source_name}: groups.{group_name}.packages must name at least one package"
            ));
        }
        let mut seen_in_group: HashSet<&str> = HashSet::new();
        for member in &group.packages {
            if member.trim().is_empty() {
                return Err(format!(
                    "{source_name}: groups.{group_name}.packages must not contain empty names"
                ));
            }
            let Some(pkg) = config.packages.get(member) else {
                return Err(format!(
                    "{source_name}: groups.{group_name}.packages references unknown package {member}"
                ));
            };
            if pkg.version.is_none() {
                return Err(format!(
                    "{source_name}: groups.{group_name}.packages references unversioned package {member}"
                ));
            }
            if !seen_in_group.insert(member.as_str()) {
                return Err(format!(
                    "{source_name}: groups.{group_name}.packages names {member} twice"
                ));
            }
            if !assigned.insert(member.as_str()) {
                return Err(format!(
                    "{source_name}: package {member} belongs to more than one version group"
                ));
            }
        }
        if group.tag.is_none() && group.publish.is_some_and(|p| p != Publish::None) {
            return Err(format!(
                "{source_name}: groups.{group_name}.publish requires a tag"
            ));
        }
        if let Some(tag) = &group.tag {
            if config.release.pr_strategy == PrStrategy::PerPackage {
                return Err(format!(
                    "{source_name}: groups.{group_name}.tag requires combined release PRs"
                ));
            }
            if group.replace_package_tags && group.mode == VersionGroupMode::Linked {
                return Err(format!(
                    "{source_name}: groups.{group_name}.replacePackageTags requires fixed versions"
                ));
            }
            if !tag.contains("{version}") {
                return Err(format!(
                    "{source_name}: groups.{group_name}.tag must contain {{version}}"
                ));
            }
        } else if group.replace_package_tags {
            return Err(format!(
                "{source_name}: groups.{group_name}.replacePackageTags requires groups.{group_name}.tag"
            ));
        }
    }
    Ok(())
}

fn normalize_version_file_path(path: &str) -> String {
    let normalized_sep = path.trim().replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in normalized_sep.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if matches!(parts.last(), None | Some(&"..")) {
                    parts.push("..");
                } else {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn version_file_identity(file: &VersionFile) -> (&'static str, String, &str, &str) {
    match file {
        VersionFile::Json { path, key } => {
            ("json", normalize_version_file_path(path), key.as_str(), "")
        }
        VersionFile::Toml { path, table, key } => (
            "toml",
            normalize_version_file_path(path),
            table.as_str(),
            key.as_str(),
        ),
        VersionFile::CargoLock { path, package, .. } => (
            "cargo-lock",
            normalize_version_file_path(path),
            package.as_str(),
            "",
        ),
        VersionFile::Yaml { path, key } => {
            ("yaml", normalize_version_file_path(path), key.as_str(), "")
        }
        VersionFile::Xml { path, xpath } => (
            "xml",
            normalize_version_file_path(path),
            xpath.trim_start_matches('/'),
            "",
        ),
        VersionFile::Pattern { path, pattern } => (
            "pattern",
            normalize_version_file_path(path),
            pattern.as_str(),
            "",
        ),
    }
}

fn validate_version_file(
    source_name: &str,
    pkg_name: &str,
    file: &VersionFile,
) -> Result<(), String> {
    match file {
        VersionFile::Json { path, key } => {
            if path.trim().is_empty() || key.trim().is_empty() {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file json requires non-empty path and key"
                ));
            }
        }
        VersionFile::Toml { path, table, key } => {
            if path.trim().is_empty() || table.trim().is_empty() || key.trim().is_empty() {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file toml requires non-empty path, table, and key"
                ));
            }
        }
        VersionFile::CargoLock { path, package, .. } => {
            if path.trim().is_empty() || package.trim().is_empty() {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file cargo-lock requires non-empty path and package"
                ));
            }
        }
        VersionFile::Yaml { path, key } => {
            if path.trim().is_empty()
                || key.trim().is_empty()
                || key.split('.').any(|seg| seg.trim().is_empty())
            {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file yaml requires non-empty path and dot-separated key"
                ));
            }
        }
        VersionFile::Xml { path, xpath } => {
            let trimmed_xpath = xpath.trim();
            let stripped = trimmed_xpath.strip_prefix('/').unwrap_or(trimmed_xpath);
            let segments: Vec<&str> = stripped.split('/').collect();
            let valid_xpath = !stripped.is_empty()
                && segments.iter().enumerate().all(|(idx, seg)| {
                    if let Some(attr) = seg.strip_prefix('@') {
                        idx > 0 && idx + 1 == segments.len() && !attr.trim().is_empty()
                    } else {
                        !seg.trim().is_empty()
                    }
                });
            if path.trim().is_empty() || !valid_xpath {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file xml requires non-empty path and valid xpath"
                ));
            }
        }
        VersionFile::Pattern { path, pattern } => {
            if path.trim().is_empty() || pattern.trim().is_empty() {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version file pattern requires non-empty path and pattern"
                ));
            }
            let compiled = Regex::new(pattern).map_err(|err| {
                format!(
                    "{source_name}: packages.{pkg_name}.version pattern {pattern:?} is invalid: {err}"
                )
            })?;
            if !compiled.capture_names().any(|name| name == Some("version")) {
                return Err(format!(
                    "{source_name}: packages.{pkg_name}.version pattern {pattern:?} must include named capture group (?<version>...)"
                ));
            }
        }
    }
    Ok(())
}

pub fn directory_of(path: &str) -> String {
    if path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}/")
    }
}

fn glob_to_regex_pattern(glob: &str) -> String {
    let chars: Vec<char> = glob.chars().collect();
    let mut pattern = String::with_capacity(glob.len() * 2 + 2);
    pattern.push('^');
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '*' && chars.get(index + 1) == Some(&'*') {
            if chars.get(index + 2) == Some(&'/') {
                pattern.push_str("(?:.*/)?");
                index += 3;
            } else {
                pattern.push_str(".*");
                index += 2;
            }
        } else if ch == '*' {
            pattern.push_str("[^/]*");
            index += 1;
        } else if ch == '?' {
            pattern.push_str("[^/]");
            index += 1;
        } else {
            if matches!(
                ch,
                '.' | '+' | '^' | '$' | '{' | '}' | '(' | ')' | '|' | '[' | ']' | '\\'
            ) {
                pattern.push('\\');
            }
            pattern.push(ch);
            index += 1;
        }
    }
    pattern.push('$');
    pattern
}

pub fn glob_to_regex(glob: &str) -> Result<Regex, String> {
    let pattern = glob_to_regex_pattern(glob);
    Regex::new(&pattern).map_err(|err| format!("invalid glob {glob:?}: {err}"))
}

pub fn matches_glob(path: &str, glob: &str) -> bool {
    glob_to_regex(glob).is_ok_and(|re| re.is_match(path))
}

pub struct PackageMatcher<'a> {
    config: &'a Config,
    compiled: Option<(RegexSet, Vec<&'a str>)>,
}

impl<'a> PackageMatcher<'a> {
    pub fn package_of(&self, path: &str) -> Option<&'a str> {
        if let Some((set, owners)) = &self.compiled {
            set.matches(path).into_iter().next().map(|idx| owners[idx])
        } else {
            self.config.package_of(path)
        }
    }
}

impl Config {
    pub fn is_single_release(&self) -> bool {
        self.release.package.is_some()
    }

    pub fn has_tag_only_packages(&self) -> bool {
        self.packages.values().any(PackageConfig::is_tag_only)
    }

    pub fn effective_release_mode(&self, package: Option<&str>) -> ReleaseMode {
        if let Some(pkg_name) = package
            && let Some(pkg) = self.packages.get(pkg_name)
            && let Some(mode) = pkg.release_mode
        {
            return mode;
        }
        if let Some(mode) = self.release.mode {
            return mode;
        }
        if self.is_single_release() {
            ReleaseMode::Authored
        } else {
            ReleaseMode::Deterministic
        }
    }

    pub fn effective_pre_major(&self, package: &str) -> PreMajorConfig {
        self.packages
            .get(package)
            .and_then(|p| p.pre_major)
            .unwrap_or(self.release.pre_major)
    }

    pub fn effective_prerelease(&self, package: &str) -> Option<&str> {
        self.packages
            .get(package)
            .and_then(|p| p.prerelease.as_deref())
            .or(self.release.prerelease.as_deref())
    }

    pub fn effective_release_as(&self, package: &str) -> Option<&str> {
        self.packages
            .get(package)
            .and_then(|p| p.release_as.as_deref())
            .or_else(|| {
                if self.release.package.as_deref() == Some(package) {
                    self.release.release_as.as_deref()
                } else {
                    None
                }
            })
    }

    pub fn effective_cascade_bump(&self, package: &str) -> CascadeBump {
        self.packages
            .get(package)
            .and_then(|p| p.cascade_bump)
            .unwrap_or(self.release.cascade_bump)
    }

    pub fn group_of(&self, package: &str) -> Option<(&str, &VersionGroupConfig)> {
        self.groups
            .iter()
            .find(|(_, grp)| grp.packages.iter().any(|p| p == package))
            .map(|(name, grp)| (name.as_str(), grp))
    }

    pub fn group_tag_for(&self, group_name: &str, version: &str) -> Option<String> {
        let group = self.groups.get(group_name)?;
        let template = group.tag.as_deref()?;
        Some(
            template
                .replace("{group}", group_name)
                .replace("{version}", version),
        )
    }

    pub fn parse_group_tag(&self, group_name: &str, tag: &str) -> Option<semver::Version> {
        let template = self.groups.get(group_name)?.tag.as_deref()?;
        let resolved_template = template.replace("{group}", group_name);
        let (prefix, suffix) = resolved_template.split_once("{version}")?;
        let rest = tag.strip_prefix(prefix)?.strip_suffix(suffix)?;
        if rest.contains("{version}") {
            return None;
        }
        semver::Version::parse(rest).ok()
    }

    pub fn find_latest_group_tag<'a>(
        &self,
        group_name: &str,
        tags: &'a [String],
    ) -> Option<&'a str> {
        let mut best: Option<(semver::Version, &'a str)> = None;
        for tag in tags {
            if let Some(ver) = self.parse_group_tag(group_name, tag) {
                let replace = match &best {
                    None => true,
                    Some((best_ver, _)) => ver > *best_ver,
                };
                if replace {
                    best = Some((ver, tag.as_str()));
                }
            }
        }
        best.map(|(_, tag)| tag)
    }

    pub fn release_tag_template(&self, package: &str) -> &str {
        if let Some(pkg_tag) = self.packages.get(package).and_then(|p| p.tag.as_deref()) {
            return pkg_tag;
        }
        if let Some(tag) = self.release.tag.as_deref() {
            return tag;
        }
        if self.is_single_release() {
            "v{version}"
        } else {
            "{package}@{version}"
        }
    }

    pub fn package_tag_for(&self, package: &str, version: &str) -> String {
        self.release_tag_template(package)
            .replace("{package}", package)
            .replace("{version}", version)
    }

    pub fn release_tag_for(&self, package: &str, version: &str) -> String {
        if let Some(name) = self.baseline_group(package)
            && let Some(tag) = self.group_tag_for(name, version)
        {
            return tag;
        }
        self.package_tag_for(package, version)
    }

    pub fn parse_release_tag(&self, package: &str, tag: &str) -> Option<semver::Version> {
        if let Some(name) = self.baseline_group(package) {
            return self.parse_group_tag(name, tag);
        }
        let resolved_template = self
            .release_tag_template(package)
            .replace("{package}", package);
        let (prefix, suffix) = resolved_template.split_once("{version}")?;
        let rest = tag.strip_prefix(prefix)?.strip_suffix(suffix)?;
        if rest.contains("{version}") {
            return None;
        }
        semver::Version::parse(rest).ok()
    }

    pub fn find_latest_package_tag<'a>(
        &self,
        package: &str,
        tags: &'a [String],
    ) -> Option<&'a str> {
        let mut best: Option<(semver::Version, &'a str)> = None;
        for tag in tags {
            if let Some(ver) = self.parse_release_tag(package, tag) {
                let replace = match &best {
                    None => true,
                    Some((best_ver, _)) => ver > *best_ver,
                };
                if replace {
                    best = Some((ver, tag.as_str()));
                }
            }
        }
        best.map(|(_, tag)| tag)
    }

    pub fn package_matcher(&self) -> PackageMatcher<'_> {
        let mut patterns = Vec::new();
        let mut owners = Vec::new();
        for (name, definition) in &self.packages {
            for glob in &definition.paths {
                patterns.push(glob_to_regex_pattern(glob));
                owners.push(name.as_str());
            }
        }
        let compiled = RegexSet::new(&patterns).ok().map(|set| (set, owners));
        PackageMatcher {
            config: self,
            compiled,
        }
    }

    pub fn package_of(&self, path: &str) -> Option<&str> {
        for (name, definition) in &self.packages {
            if definition.paths.iter().any(|glob| matches_glob(path, glob)) {
                return Some(name.as_str());
            }
        }
        None
    }

    pub fn is_kazix_file(&self, path: &str) -> bool {
        if path == CONFIG_PKL_PATH {
            return true;
        }
        if path.starts_with(&directory_of(&self.notes)) {
            return true;
        }
        if path.starts_with(&directory_of(&self.releases)) {
            return true;
        }
        if let Some(modules) = &self.release.modules
            && path.starts_with(&directory_of(modules))
        {
            return true;
        }
        self.derived.iter().any(|derived| {
            if derived.ends_with('/') {
                path.starts_with(derived.as_str())
            } else {
                path == derived
            }
        })
    }

    pub fn version_files_at(&self, path: &str) -> Vec<&VersionFile> {
        self.packages
            .values()
            .filter_map(|pkg| pkg.version.as_ref())
            .flat_map(|v| v.files.iter())
            .filter(|file| file.path() == path)
            .collect()
    }
}
