//! Publish authored or deterministic GitHub Releases via the `gh` CLI.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use indexmap::IndexMap;
use kazix_core::app_module::build_holds_release;
use kazix_core::blocks::compare_versions;
use kazix_core::changelog::{extract_changelog_section, latest_changelog_version};
use kazix_core::config::{Config, PackageConfig, Publish, ReleaseMode, directory_of};
use kazix_core::publication::{self, Change, Kind, Publication};
use kazix_core::release::{
    RELEASE_FILE_NAME, Release, github_body_of, parse_release, release_dir_of, release_path_for,
    translation_problems,
};
use kazix_core::repository::Repository;
use kazix_core::versions::{package_version_owned, parse_semver};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublishedRelease {
    pub tag: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub action: String,
    #[serde(default)]
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReleasedPackageSummary {
    pub package: String,
    pub version: String,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GithubReleaseOutput {
    pub publications: Vec<publication::PublicationResult>,
    pub commit: String,
    pub released: bool,
    pub tags: Vec<String>,
    pub packages: Vec<ReleasedPackageSummary>,
    pub published: Vec<PublishedRelease>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ExistingGhRelease {
    #[serde(alias = "databaseId")]
    id: Option<u64>,
    url: Option<String>,
    html_url: Option<String>,
    #[serde(default, alias = "isDraft")]
    draft: bool,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ExistingGhAsset>,
}

#[derive(Debug, Deserialize)]
struct ExistingGhAsset {
    name: String,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Debug, Clone)]
struct PublishTarget {
    package: Option<String>,
    packages: Vec<(String, String)>,
    version: String,
    tag: String,
    title: String,
    body: String,
    target_commit: String,
    asset_files: Vec<String>,
    release_dir: Option<String>,
    release_path: String,
    translations: Vec<String>,
}

pub fn publish_github_releases(
    root: &Path,
    commit: Option<&str>,
    build: Option<&str>,
    draft_override: bool,
    github_output: Option<&str>,
) -> Result<GithubReleaseOutput, Vec<String>> {
    let repo = Repository::open(root).map_err(|e| vec![e])?;
    let commit_ref = commit.unwrap_or("HEAD").to_owned();
    let config = repo.config_at_revision(&commit_ref).map_err(|e| vec![e])?;
    let output_target = github_output.map(str::to_owned).or_else(|| {
        std::env::var("GITHUB_OUTPUT")
            .ok()
            .filter(|v| !v.is_empty())
    });

    let targets = collect_publish_targets(&repo, &config, &commit_ref)?;
    let mut publications = Vec::new();
    let active = targets.iter().any(|(p, _)| p.policy != Publish::None);
    let owner_repo = if active {
        resolve_github_repo(&repo)?
    } else {
        String::new()
    };
    let build_files = if targets.iter().any(|(p, _)| p.policy.writes_release())
        && config.release.modules.is_some()
    {
        let dir = build.ok_or_else(|| {
            vec!["--build <directory> is required when release.modules is configured".to_owned()]
        })?;
        Some((dir.to_owned(), repo.build_files(dir).map_err(|e| vec![e])?))
    } else {
        None
    };
    let mut published = Vec::new();
    let mut skipped = Vec::new();
    let mut tags = Vec::new();
    let mut packages = Vec::new();

    let mut missing = BTreeSet::new();
    for (p, target) in &targets {
        if p.policy != Publish::None && !tag_exists(root, &owner_repo, target)? {
            missing.insert(target.tag.clone());
        }
    }
    for (mut publication, target) in targets {
        if publication.policy == Publish::None {
            publications.push(publication.outcome(&target.target_commit, "skipped"));
            continue;
        }
        let policy = publication.policy.with_draft(draft_override);
        publication.policy = policy;
        let is_draft = policy == Publish::Draft;
        if policy.writes_release()
            && let Some((ref build_dir, ref files)) = build_files
        {
            if !build_holds_release(files, &target.version, None) {
                return Err(vec![format!(
                    "{build_dir} holds no module for {} ({})",
                    target.version, target.release_path
                )]);
            }
            for lang in &target.translations {
                if !build_holds_release(files, &target.version, Some(lang)) {
                    return Err(vec![format!(
                        "{build_dir} holds no {lang} module for {} ({})",
                        target.version, target.release_path
                    )]);
                }
            }
        }

        let staging = if policy.writes_release() {
            materialize_assets(&repo, &commit_ref, &target)?
        } else {
            None
        };
        if missing.contains(&target.tag) {
            run_gh(
                root,
                &[
                    "api",
                    &format!("repos/{owner_repo}/git/refs"),
                    "-f",
                    &format!("ref=refs/tags/{}", target.tag),
                    "-f",
                    &format!("sha={}", target.target_commit),
                ],
            )?;
        }
        sync_local_tag(&repo, &target.tag, &target.target_commit)?;
        let mut outcome = publication.outcome(&target.target_commit, "unchanged");
        let action = if policy.writes_release() {
            sync_release_on_github(root, &owner_repo, &target, &staging, is_draft, &mut outcome)?
        } else if missing.contains(&target.tag) {
            "tagged".into()
        } else {
            "unchanged".into()
        };
        outcome.result = action.clone();
        publications.push(outcome);
        match action.as_str() {
            "unchanged" => skipped.push(target.tag.clone()),
            _ => {
                tags.push(target.tag.clone());
                for (pkg, ver) in &target.packages {
                    packages.push(ReleasedPackageSummary {
                        package: pkg.clone(),
                        version: ver.clone(),
                        tag: target.tag.clone(),
                    });
                }
                published.push(PublishedRelease {
                    tag: target.tag.clone(),
                    version: target.version.clone(),
                    package: target.package.clone(),
                    action,
                    draft: is_draft,
                });
            }
        }
    }

    let out = GithubReleaseOutput {
        publications,
        commit: commit_ref,
        released: !published.is_empty(),
        tags,
        packages,
        published,
        skipped,
    };
    write_github_release_output(output_target.as_deref(), &out)?;
    Ok(out)
}

#[derive(Serialize, JsonSchema)]
pub struct ReleaseNotes {
    #[serde(flatten)]
    publication: Publication,
    sha: String,
    title: String,
    markdown: String,
}

pub fn notes_at_tag(repo: &Repository, tag: &str) -> Result<ReleaseNotes, Vec<String>> {
    let reference = format!("refs/tags/{tag}");
    repo.git(&["check-ref-format", &reference])
        .map_err(|_| vec![format!("invalid tag {tag}")])?;
    let sha = repo
        .git(&["rev-parse", "--verify", &format!("{reference}^{{commit}}")])
        .map_err(|_| vec![format!("missing local tag {tag}")])?
        .trim()
        .to_owned();
    let config = repo.config_at_revision(&sha).map_err(|e| vec![e])?;
    let mut matches = collect_publish_targets(repo, &config, &sha)?
        .into_iter()
        .filter(|(p, _)| p.tag == tag);
    let Some((publication, target)) = matches.next() else {
        return Err(vec![format!("no release notes for tag {tag}")]);
    };
    if matches.next().is_some() {
        return Err(vec![format!("ambiguous release notes for tag {tag}")]);
    }
    if target.body.trim().is_empty() {
        return Err(vec![format!("empty release notes for tag {tag}")]);
    }
    let markdown = format!("{}\n", target.body.trim_end());
    Ok(ReleaseNotes {
        publication,
        sha,
        title: target.title,
        markdown,
    })
}

fn authored_publish_targets(
    repo: &Repository,
    config: &Config,
    commit: &str,
) -> Result<Vec<PublishTarget>, Vec<String>> {
    let authored = read_authored_releases_at(repo, config, commit);
    if !authored.problems.is_empty() {
        return Err(authored.problems);
    }

    let mut authored_items = authored.items;
    authored_items.sort_by(|a, b| compare_versions(&a.source.version, &b.source.version));

    Ok(authored_items
        .into_iter()
        .map(|translated| {
            let src = translated.source;
            let tag = release_tag_for_authored(config, src.package.as_deref(), &src.version);
            let release_path = release_path_for(config, src.package.as_deref(), &src.version);
            let rel_dir = release_dir_of(config, src.package.as_deref(), &src.version);
            let target_commit = added_commit_for(repo, commit, &release_path);
            let asset_files = src.media.clone();
            let resolved_pkg = src
                .package
                .clone()
                .or_else(|| config.release.package.clone());
            let packages = resolved_pkg
                .as_ref()
                .map(|p| vec![(p.clone(), src.version.clone())])
                .unwrap_or_default();
            PublishTarget {
                package: src.package,
                packages,
                version: src.version,
                tag,
                title: src.title,
                body: src.body,
                target_commit,
                asset_files,
                release_dir: Some(rel_dir),
                release_path,
                translations: translated.translations.into_keys().collect(),
            }
        })
        .collect())
}

fn deterministic_package_target(
    repo: &Repository,
    config: &Config,
    commit: &str,
    pkg_name: &str,
    pkg_cfg: &PackageConfig,
) -> Result<Option<PublishTarget>, String> {
    if pkg_cfg.version.is_none()
        || config.effective_release_mode(Some(pkg_name)) != ReleaseMode::Deterministic
    {
        return Ok(None);
    }
    let changelog_path = pkg_cfg
        .changelog
        .clone()
        .unwrap_or_else(|| "CHANGELOG.md".to_owned());
    let Some(changelog_text) = repo.file_at(commit, &changelog_path) else {
        return Ok(None);
    };
    let version = if pkg_cfg.is_tag_only() {
        match latest_changelog_version(&changelog_text) {
            Some(v) => v,
            None => return Ok(None),
        }
    } else {
        match package_version_owned(config, pkg_name, |p| repo.file_at(commit, p))? {
            Some(v) => v,
            None => return Ok(None),
        }
    };
    let Some(section_body) = extract_changelog_section(&changelog_text, &version) else {
        return Ok(None);
    };
    if changelog_text
        .lines()
        .filter(|line| extract_changelog_section(line, &version).is_some())
        .count()
        > 1
    {
        return Err(format!("ambiguous notes for {version} in {changelog_path}"));
    }
    let target_commit = section_commit(repo, commit, &changelog_path, &version)
        .map_err(|mut errs| errs.remove(0))?;
    let tag = config.release_tag_for(pkg_name, &version);
    Ok(Some(PublishTarget {
        package: Some(pkg_name.to_owned()),
        packages: vec![(pkg_name.to_owned(), version.clone())],
        version,
        tag: tag.clone(),
        title: tag,
        body: section_body,
        target_commit,
        asset_files: Vec::new(),
        release_dir: None,
        release_path: changelog_path,
        translations: Vec::new(),
    }))
}

fn change_from_target(
    repo: &Repository,
    config: &Config,
    t: &PublishTarget,
) -> Result<Change, Vec<String>> {
    let package = t
        .packages
        .first()
        .ok_or_else(|| vec![format!("missing package for {}", t.release_path)])?
        .0
        .clone();
    let parent = format!("{}^1", t.target_commit);
    let previous = if config
        .packages
        .get(&package)
        .is_some_and(|p| p.is_tag_only())
    {
        let tags = repo.reachable_tags(&parent);
        config
            .find_latest_package_tag(&package, &tags)
            .and_then(|tag| config.parse_release_tag(&package, tag))
            .map(|v| v.to_string())
    } else {
        package_version_owned(config, &package, |p| repo.file_at(&parent, p))
            .ok()
            .flatten()
    };
    Ok(Change {
        package,
        previous,
        version: t.version.clone(),
        sha: t.target_commit.clone(),
    })
}

fn collect_publish_targets(
    repo: &Repository,
    config: &Config,
    commit: &str,
) -> Result<Vec<(Publication, PublishTarget)>, Vec<String>> {
    let mut targets = authored_publish_targets(repo, config, commit)?;
    let mut problems = Vec::new();

    for (pkg_name, pkg_cfg) in &config.packages {
        match deterministic_package_target(repo, config, commit, pkg_name, pkg_cfg) {
            Ok(Some(target)) => targets.push(target),
            Ok(None) => {}
            Err(err) => problems.push(err),
        }
    }

    if !problems.is_empty() {
        return Err(problems);
    }
    let mut changes = targets
        .iter()
        .map(|t| change_from_target(repo, config, t))
        .collect::<Result<Vec<_>, Vec<String>>>()?;
    let mut historical_configs: IndexMap<String, Option<Config>> = IndexMap::new();
    let commit_sha = if config.groups.values().any(|g| g.tag.is_some()) {
        let sha = repo
            .git(&["rev-parse", "--verify", &format!("{commit}^{{commit}}")])
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| commit.to_owned());
        for change in &changes {
            if change.sha == sha || historical_configs.contains_key(&change.sha) {
                continue;
            }
            if config
                .group_of(&change.package)
                .is_none_or(|(_, g)| g.tag.is_none())
            {
                continue;
            }
            let historical = repo
                .optional_config_at_revision(&change.sha)
                .map_err(|e| vec![format!("failed to load config at {}: {e}", change.sha)])?;
            historical_configs.insert(change.sha.clone(), historical);
        }
        Some(sha)
    } else {
        None
    };
    let mut recovered: BTreeSet<(String, String)> = BTreeSet::new();
    for (sha, historical_cfg) in &historical_configs {
        let Some(historical_cfg) = historical_cfg.as_ref() else {
            continue;
        };
        let mut authored_at_sha: Option<Vec<PublishTarget>> = None;
        for (group_name, group_cfg) in &config.groups {
            if group_cfg.tag.is_none()
                || !changes
                    .iter()
                    .any(|c| c.sha == *sha && group_cfg.packages.contains(&c.package))
            {
                continue;
            }
            let Some(g_at_sha) =
                publication::historical_group(historical_cfg, group_name, group_cfg.tag.as_deref())
            else {
                continue;
            };
            for pkg_name in &g_at_sha.packages {
                if config.packages.contains_key(pkg_name)
                    || !recovered.insert((sha.clone(), pkg_name.clone()))
                {
                    continue;
                }
                let Some(pkg_cfg) = historical_cfg.packages.get(pkg_name) else {
                    continue;
                };
                let recovered_target = match historical_cfg.effective_release_mode(Some(pkg_name)) {
                    ReleaseMode::Deterministic => {
                        deterministic_package_target(repo, historical_cfg, sha, pkg_name, pkg_cfg)
                            .map_err(|e| vec![e])?
                            .filter(|t| t.target_commit == *sha)
                    }
                    ReleaseMode::Authored => {
                        let items = match &authored_at_sha {
                            Some(items) => items,
                            None => {
                                let loaded = authored_publish_targets(repo, historical_cfg, sha)?;
                                authored_at_sha.insert(loaded)
                            }
                        };
                        items
                            .iter()
                            .find(|t| {
                                t.target_commit == *sha
                                    && t.packages.first().is_some_and(|(p, _)| p == pkg_name)
                            })
                            .cloned()
                    }
                };
                if let Some(target) = recovered_target {
                    let change = change_from_target(repo, historical_cfg, &target)?;
                    targets.push(target);
                    changes.push(change);
                }
            }
        }
    }
    let planned = publication::plan_with_configs(config, &changes, |sha| {
        if commit_sha.as_deref() == Some(sha) {
            Some(config)
        } else {
            historical_configs.get(sha).and_then(Option::as_ref)
        }
    })
    .map_err(|e| vec![e])?;
    Ok(planned
        .into_iter()
        .map(|plan| {
            let mut target = targets[plan.members[0]].clone();
            if plan.publication.kind == Kind::Group {
                target.package = None;
                target.title = plan.publication.tag.clone();
                target.body = plan.body(|i| &targets[i].body);
                target.asset_files.clear();
                target.translations.clear();
                target.release_dir = None;
                target.release_path = format!("group:{}", plan.publication.target);
            }
            target.packages = plan.publication.packages.clone();
            target.version = plan.publication.version.clone();
            target.tag = plan.publication.tag.clone();
            (plan.publication, target)
        })
        .collect())
}

#[derive(Default)]
struct AuthoredReadings {
    items: Vec<kazix_core::release::TranslatedRelease>,
    problems: Vec<String>,
}

fn read_authored_releases_at(repo: &Repository, config: &Config, commit: &str) -> AuthoredReadings {
    let mut out = AuthoredReadings::default();
    let dir = directory_of(&config.releases);
    let tree_files = repo
        .git(&["ls-tree", "-r", "--full-tree", "--name-only", commit, &dir])
        .map(|o| Repository::lines(&o))
        .unwrap_or_default();

    let mut release_dirs: IndexMap<String, Vec<String>> = IndexMap::new();
    for path in tree_files {
        let Some(rel) = path.strip_prefix(&dir) else {
            continue;
        };
        if let Some((parent, file)) = rel.rsplit_once('/') {
            release_dirs
                .entry(format!("{dir}{parent}/"))
                .or_default()
                .push(file.to_owned());
        }
    }

    for (rel_dir, beside) in release_dirs {
        let release_path = format!("{rel_dir}{RELEASE_FILE_NAME}");
        let Some(text) = repo.file_at(commit, &release_path) else {
            continue;
        };
        let source = match parse_release(config, &release_path, &text) {
            Ok(rel) => rel,
            Err(problem) => {
                out.problems.push(problem);
                continue;
            }
        };
        let checked = translation_problems(
            config,
            &rel_dir,
            &source,
            |p| repo.file_at(commit, p),
            &beside,
        );
        out.problems.extend(checked.problems);
        if let Some(rel) = checked.release {
            out.items.push(rel);
        }
    }

    out
}

fn release_tag_for_authored(config: &Config, package: Option<&str>, version: &str) -> String {
    if let Some(pkg) = package.or(config.release.package.as_deref())
        && config.packages.contains_key(pkg)
    {
        return config.release_tag_for(pkg, version);
    }
    if let Some(tag) = config.release.tag.as_deref() {
        return tag.replace("{version}", version);
    }
    format!("v{version}")
}

fn section_commit(
    repo: &Repository,
    commit: &str,
    path: &str,
    version: &str,
) -> Result<String, Vec<String>> {
    let history = repo
        .git(&["log", "--first-parent", "--format=%H", commit, "--", path])
        .map_err(|e| vec![e])?;
    for sha in history.lines() {
        if !repo
            .file_at(&format!("{sha}^1"), path)
            .is_some_and(|text| extract_changelog_section(&text, version).is_some())
        {
            if repo
                .git(&["rev-parse", "--is-shallow-repository"])
                .map_err(|e| vec![e])?
                .trim()
                == "true"
                && repo
                    .git(&["rev-parse", "--verify", &format!("{sha}^1")])
                    .is_err()
            {
                return Err(vec![format!(
                    "Fetch full history to resolve {path} {version}"
                )]);
            }
            return Ok(sha.to_owned());
        }
    }
    Err(vec![format!(
        "Cannot resolve release commit for {path} {version}"
    )])
}

fn added_commit_for(repo: &Repository, commit: &str, path: &str) -> String {
    repo.git(&[
        "log",
        "--diff-filter=A",
        "--format=%H",
        "-1",
        commit,
        "--",
        path,
    ])
    .ok()
    .map(|s| s.trim().to_owned())
    .filter(|s| !s.is_empty())
    .or_else(|| {
        repo.git(&["rev-parse", commit])
            .ok()
            .map(|s| s.trim().to_owned())
    })
    .unwrap_or_else(|| commit.to_owned())
}

fn resolve_github_repo(repo: &Repository) -> Result<String, Vec<String>> {
    if let Ok(url) = repo.git(&["remote", "get-url", "origin"])
        && let Some(slug) = parse_github_slug(url.trim())
    {
        return Ok(slug);
    }
    let output = Command::new("gh")
        .args([
            "repo",
            "view",
            "--json",
            "nameWithOwner",
            "--jq",
            ".nameWithOwner",
        ])
        .current_dir(&repo.root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh repo view: {e}")])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(vec![format!(
            "cannot resolve GitHub repository slug from git origin or gh repo view: {stderr}"
        )]);
    }
    let slug = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if slug.is_empty() {
        return Err(vec![
            "gh repo view returned empty repository slug".to_owned(),
        ]);
    }
    Ok(slug)
}

pub(crate) fn parse_github_slug(url: &str) -> Option<String> {
    let cleaned = url.trim().trim_end_matches(".git");
    if let Some(rest) = cleaned.strip_prefix("git@github.com:") {
        return Some(rest.to_owned());
    }
    if let Some(idx) = cleaned.find("github.com/") {
        return Some(cleaned[idx + "github.com/".len()..].to_owned());
    }
    None
}

struct StagedAsset {
    name: String,
    path: std::path::PathBuf,
    digest: String,
}

struct StagedAssets {
    _dir: TempDir,
    files: Vec<StagedAsset>,
}

fn materialize_assets(
    repo: &Repository,
    commit: &str,
    target: &PublishTarget,
) -> Result<Option<StagedAssets>, Vec<String>> {
    if target.asset_files.is_empty() {
        return Ok(None);
    }
    let Some(rel_dir) = target.release_dir.as_deref() else {
        return Ok(None);
    };
    let dir = tempfile::tempdir().map_err(|e| vec![format!("failed to create temp dir: {e}")])?;
    let mut files = Vec::with_capacity(target.asset_files.len());
    for file in &target.asset_files {
        let repo_path = format!("{rel_dir}{file}");
        let bytes = repo
            .file_bytes_at(commit, &repo_path)
            .map_err(|e| vec![e])?;
        let digest = format!("sha256:{}", hex::encode(Sha256::digest(&bytes)));
        let dest = dir.path().join(file);
        std::fs::write(&dest, bytes)
            .map_err(|e| vec![format!("failed to write staged asset {file}: {e}")])?;
        files.push(StagedAsset {
            name: file.clone(),
            path: dest,
            digest,
        });
    }
    Ok(Some(StagedAssets { _dir: dir, files }))
}

fn render_release_body(owner_repo: &str, target: &PublishTarget) -> String {
    if target.asset_files.is_empty() {
        return format!("{}\n", target.body.trim_end());
    }
    let synthetic = Release {
        package: target.package.clone(),
        version: target.version.clone(),
        date: String::new(),
        title: target.title.clone(),
        notes: Vec::new(),
        body: target.body.clone(),
        blocks: Vec::new(),
        media: target.asset_files.clone(),
    };
    github_body_of(&synthetic, |file| {
        format!(
            "https://github.com/{owner_repo}/releases/download/{}/{}",
            target.tag,
            urlencoding::encode(file)
        )
    })
}

fn sync_local_tag(repo: &Repository, tag: &str, target_commit: &str) -> Result<(), Vec<String>> {
    let reference = format!("refs/tags/{tag}");
    let expected = repo
        .git(&[
            "rev-parse",
            "--verify",
            &format!("{target_commit}^{{commit}}"),
        ])
        .map_err(|e| vec![e])?
        .trim()
        .to_owned();
    if let Ok(local) = repo.git(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{reference}^{{commit}}"),
    ]) && local.trim() == expected
    {
        return Ok(());
    }
    repo.git(&["update-ref", &reference, &expected])
        .map_err(|e| vec![e])?;
    Ok(())
}

fn tag_exists(root: &Path, slug: &str, target: &PublishTarget) -> Result<bool, Vec<String>> {
    let name = format!("refs/tags/{}", target.tag);
    let path = format!(
        "repos/{slug}/git/matching-refs/tags/{}",
        urlencoding::encode(&target.tag)
    );
    let refs = run_gh(
        root,
        &["api", &path, "--jq", ".[] | [.ref,.object.sha] | @tsv"],
    )?;
    for line in refs.lines() {
        if let Some((reference, sha)) = line.split_once('\t')
            && reference == name
        {
            if sha != target.target_commit {
                return Err(vec![format!(
                    "tag {} points to {sha}, expected {}",
                    target.tag, target.target_commit
                )]);
            }
            return Ok(true);
        }
    }
    Ok(false)
}

fn sync_release_on_github(
    root: &Path,
    owner_repo: &str,
    target: &PublishTarget,
    staging: &Option<StagedAssets>,
    draft: bool,
    outcome: &mut publication::PublicationResult,
) -> Result<String, Vec<String>> {
    let marker = format!("<!-- kazix:{} -->", target.target_commit);
    let body = format!("{}\n{marker}\n", render_release_body(owner_repo, target));
    let notes_dir =
        tempfile::tempdir().map_err(|e| vec![format!("failed to create temp dir: {e}")])?;
    let notes_file = notes_dir.path().join("notes.md");
    std::fs::write(&notes_file, &body)
        .map_err(|e| vec![format!("failed to write release notes file: {e}")])?;

    let existing = view_existing_release(root, owner_repo, &target.tag)?;
    let expected_assets: BTreeSet<String> = target.asset_files.iter().cloned().collect();

    if let Some(existing) = existing {
        outcome.release_id = existing.id;
        outcome.release_url = existing.html_url.or(existing.url);
        if !existing
            .body
            .as_deref()
            .unwrap_or_default()
            .trim_end()
            .ends_with(&marker)
        {
            return Ok("unchanged".into());
        }
        let mut changed = false;
        if target.release_dir.is_some() {
            let stale: Vec<String> = existing
                .assets
                .iter()
                .map(|a| a.name.clone())
                .filter(|name| !expected_assets.contains(name))
                .collect();
            for asset in stale {
                run_gh(
                    root,
                    &["release", "delete-asset", &target.tag, &asset, "--yes"],
                )?;
                changed = true;
            }
        }

        let current_digests: IndexMap<String, Option<String>> = existing
            .assets
            .into_iter()
            .map(|a| (a.name, a.digest))
            .collect();
        if let Some(staged) = staging {
            let to_upload: Vec<String> = staged
                .files
                .iter()
                .filter(|asset| match current_digests.get(&asset.name) {
                    None => true,
                    Some(Some(remote_digest)) => remote_digest != &asset.digest,
                    Some(None) => false,
                })
                .filter_map(|asset| asset.path.to_str().map(str::to_owned))
                .collect();
            if !to_upload.is_empty() {
                let mut args = vec![
                    "release".to_owned(),
                    "upload".to_owned(),
                    target.tag.clone(),
                    "--clobber".to_owned(),
                ];
                args.extend(to_upload);
                let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
                run_gh(root, &arg_refs)?;
                changed = true;
            }
        }

        if existing.name.as_ref() != Some(&target.title)
            || existing.body.as_deref().unwrap_or_default().trim_end() != body.trim_end()
        {
            let notes_str = notes_file
                .to_str()
                .ok_or_else(|| vec!["invalid temporary notes path".to_owned()])?;
            run_gh(
                root,
                &[
                    "release",
                    "edit",
                    &target.tag,
                    "--title",
                    &target.title,
                    "--notes-file",
                    notes_str,
                ],
            )?;
            changed = true;
        }

        if existing.draft && !draft {
            run_gh(
                root,
                &[
                    "release",
                    "edit",
                    &target.tag,
                    "--draft=false",
                    "--verify-tag",
                ],
            )?;
            changed = true;
        }
        return Ok(if changed {
            "updated".to_owned()
        } else {
            "unchanged".to_owned()
        });
    }

    let notes_str = notes_file
        .to_str()
        .ok_or_else(|| vec!["invalid temporary notes path".to_owned()])?;
    let mut args = vec![
        "release".to_owned(),
        "create".to_owned(),
        target.tag.clone(),
        "--verify-tag".to_owned(),
        "--target".to_owned(),
        target.target_commit.clone(),
        "--title".to_owned(),
        target.title.clone(),
        "--notes-file".to_owned(),
        notes_str.to_owned(),
    ];
    if draft {
        args.push("--draft".to_owned());
    }
    if parse_semver(&target.version).is_ok_and(|v| !v.pre.is_empty()) {
        args.push("--prerelease".to_owned());
    }
    if let Some(staged) = staging {
        for asset in &staged.files {
            if let Some(p) = asset.path.to_str() {
                args.push(p.to_owned());
            }
        }
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let url = run_gh(root, &arg_refs)?;
    if url.starts_with("https://") {
        outcome.release_url = Some(url);
    }
    Ok("created".to_owned())
}

fn write_github_release_output(
    path: Option<&str>,
    result: &GithubReleaseOutput,
) -> Result<(), Vec<String>> {
    let Some(path) = path else {
        return Ok(());
    };
    let tags_json = serde_json::to_string(&result.tags)
        .map_err(|e| vec![format!("failed to serialize tags: {e}")])?;
    let packages_json = serde_json::to_string(&result.packages)
        .map_err(|e| vec![format!("failed to serialize packages: {e}")])?;
    let publications =
        serde_json::to_string(&result.publications).map_err(|e| vec![e.to_string()])?;
    let lines = format!(
        "publications={publications}\nreleased={}\ntags={tags_json}\npackages={packages_json}\n",
        result.released
    );
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let updated = if existing.is_empty() || existing.ends_with('\n') {
        format!("{existing}{lines}")
    } else {
        format!("{existing}\n{lines}")
    };
    std::fs::write(path, updated)
        .map_err(|e| vec![format!("failed to write GITHUB_OUTPUT {path}: {e}")])?;
    Ok(())
}

fn view_existing_release(
    root: &Path,
    slug: &str,
    tag: &str,
) -> Result<Option<ExistingGhRelease>, Vec<String>> {
    let output = Command::new("gh")
        .args([
            "release",
            "view",
            tag,
            "--json",
            "name,body,assets,databaseId,url,isDraft",
        ])
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh release view: {e}")])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.to_ascii_lowercase().contains("release not found") {
            let pages = run_gh(
                root,
                &[
                    "api",
                    &format!("repos/{slug}/releases?per_page=100"),
                    "--paginate",
                    "--slurp",
                ],
            )?;
            let releases: Vec<Vec<serde_json::Value>> = serde_json::from_str(&pages)
                .map_err(|e| vec![format!("cannot list drafts: {e}")])?;
            return releases
                .into_iter()
                .flatten()
                .find(|r| r["tag_name"] == tag)
                .map(serde_json::from_value)
                .transpose()
                .map_err(|e| vec![format!("cannot read draft: {e}")]);
        }
        return Err(vec![format!(
            "gh release view {tag} failed: {}",
            stderr.trim()
        )]);
    }
    let parsed: ExistingGhRelease = serde_json::from_slice(&output.stdout).map_err(|e| {
        vec![format!(
            "failed to parse gh release view JSON for {tag}: {e}"
        )]
    })?;
    Ok(Some(parsed))
}

fn run_gh(root: &Path, args: &[&str]) -> Result<String, Vec<String>> {
    let output = Command::new("gh")
        .args(args)
        .env("GH_DEBUG", "api")
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh {}: {e}", args.join(" "))])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = format_gh_failure(&stderr, &stdout);
        return Err(vec![format!("gh {} failed: {detail}", args.join(" "))]);
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

const SAFE_GH_DIAGNOSTIC_HEADERS: &[&str] = &[
    "x-accepted-github-permissions:",
    "x-accepted-oauth-scopes:",
    "x-oauth-scopes:",
    "x-github-request-id:",
];

pub(crate) fn format_gh_failure(stderr: &str, stdout: &str) -> String {
    let trimmed_err = stderr.trim();
    if trimmed_err.is_empty() {
        return stdout.trim().to_owned();
    }

    let last_request_start = ["* Request at ", "* Request to "]
        .iter()
        .filter_map(|marker| {
            let prefixed = format!("\n{marker}");
            stderr
                .rfind(&prefixed)
                .map(|i| i + 1)
                .or_else(|| stderr.starts_with(marker).then_some(0))
        })
        .max();

    let Some(start) = last_request_start else {
        return trimmed_err.to_owned();
    };

    let last_block = &stderr[start..];
    let mut headers = Vec::new();
    for line in last_block.lines() {
        let Some(rest) = line.strip_prefix("< ") else {
            continue;
        };
        let lower = rest.to_ascii_lowercase();
        if SAFE_GH_DIAGNOSTIC_HEADERS
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        {
            headers.push(rest.trim().to_owned());
        }
    }

    let trailing = last_block
        .rfind("* Request took ")
        .and_then(|idx| {
            last_block[idx..]
                .find('\n')
                .map(|nl| &last_block[idx + nl + 1..])
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let message = match trailing {
        Some(msg) => msg.to_owned(),
        None => {
            let out = stdout.trim();
            if out.is_empty() {
                "gh command failed".to_owned()
            } else {
                out.to_owned()
            }
        }
    };

    if headers.is_empty() {
        message
    } else {
        format!("{message} [{}]", headers.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::format_gh_failure;

    #[test]
    fn format_gh_failure_extracts_final_request_headers_without_leaking_auth() {
        let stderr = "\
* Request at 2026-12-20 04:08:49 +0700
* Request to https://api.github.com/graphql
> POST /graphql HTTP/1.1
> Authorization: token ghs_secret_1
< HTTP/2.0 200 OK
< X-Github-Request-Id: GQL-REQ-1
* Request took 11ms
* Request at 2026-12-20 04:08:49 +0700
* Request to https://api.github.com/repos/owner/repo/releases
> POST /repos/owner/repo/releases HTTP/1.1
> Authorization: token ghs_secret_2
< HTTP/2.0 403 Forbidden
< X-Accepted-Github-Permissions: contents=write
< X-Github-Request-Id: REST-REQ-403
* Request took 3ms
HTTP 403: Resource not accessible by integration (https://api.github.com/repos/owner/repo/releases)
";
        let formatted = format_gh_failure(stderr, "");
        assert_eq!(
            formatted,
            "HTTP 403: Resource not accessible by integration (https://api.github.com/repos/owner/repo/releases) [X-Accepted-Github-Permissions: contents=write; X-Github-Request-Id: REST-REQ-403]"
        );
        assert!(!formatted.contains("ghs_secret"));
        assert!(!formatted.contains("GQL-REQ-1"));
    }

    #[test]
    fn format_gh_failure_preserves_plain_stderr_and_stdout_fallback() {
        assert_eq!(
            format_gh_failure("HTTP 403: forbidden\n", ""),
            "HTTP 403: forbidden"
        );
        assert_eq!(format_gh_failure("   ", "stdout detail\n"), "stdout detail");
    }

    #[test]
    fn format_gh_failure_strips_trace_on_transport_error() {
        let stderr = "\
* Request at 2026-12-20 04:08:49 +0700
> POST /api/graphql HTTP/1.1
> Authorization: token ghs_secret
* tls: first record does not look like a TLS handshake
* Request took 1ms
Post \"https://api.github.com/graphql\": tls: handshake failed
";
        assert_eq!(
            format_gh_failure(stderr, ""),
            "Post \"https://api.github.com/graphql\": tls: handshake failed"
        );
    }

    #[test]
    fn format_gh_failure_never_leaks_request_body_on_truncated_trace() {
        let stderr = "\
* Request to https://api.github.com/repos/owner/repo/releases
> POST /repos/owner/repo/releases HTTP/1.1
> Authorization: token ghs_secret

{\"body\":\"sensitive-request-payload\"}
< HTTP/2.0 403 Forbidden
< X-Github-Request-Id: REQ-TRUNC
";
        let formatted = format_gh_failure(stderr, "");
        assert_eq!(
            formatted,
            "gh command failed [X-Github-Request-Id: REQ-TRUNC]"
        );
        assert!(!formatted.contains("sensitive-request-payload"));
        assert!(!formatted.contains("ghs_secret"));
    }
}
