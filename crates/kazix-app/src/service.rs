//! File-gated webhook Release PR orchestration, stack-aware PR status checks, and Actions OIDC token exchange.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use kazix_core::cascade::{CascadePlan, resolve_bumps};
use kazix_core::changelog::{
    ChangelogMetadata, ReleasePlanOptions, compute_release_prs_full, extract_changelog_section,
    is_unversioned_only_note, latest_changelog_version,
};
use kazix_core::check::{
    ChangeStatus, ChangedFile, base_version_config, level_for, touched_packages,
};
use kazix_core::config::Publish;
use kazix_core::config::{
    AppConfig, BumpLevel, BumpTiming, CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH,
    Config, RELEASE_BRANCH_PREFIX, ReleaseBranchTarget, ReleaseSource, directory_of, matches_glob,
    parse_release_branch, retired_json_config_error, retired_snapshot_config_error,
};
use kazix_core::conventional::resolve_notes_from_commits;
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, is_valid_note_slug, note_name_of, parse_note};
use kazix_core::pkl::{
    PklPrefetchError, eval_pkl_source_with_files, prefetch_relative_pkl_imports,
};
use kazix_core::publication::{self, Change, Kind};
use kazix_core::release::{parse_release, release_path_for};
use kazix_core::versions::{package_version_owned, package_version_with_tags, parse_semver};
use serde::{Deserialize, Serialize};

use crate::crypto::{mint_app_jwt, verify_oidc_jwt, verify_webhook_signature};
use crate::error::AppError;
use crate::github_api::{
    AppEnvConfig, CheckRunConclusion, CheckRunRequest, CompareFile, CreatePrRequest,
    CreateReleaseRequest, GitHubClient, JwksProvider, TreeUpdateEntry, build_package_commit_query,
};

pub const PR_STATUS_COMMENT_MARKER: &str = "<!-- kazix-app:pr-status -->";
pub const PR_CHECK_RUN_NAME: &str = "kazix / release-notes";

pub struct AppRuntime<'a> {
    pub env: AppEnvConfig,
    pub github: &'a dyn GitHubClient,
    pub jwks: &'a dyn JwksProvider,
    pub now_secs: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PushWebhookPayload {
    #[serde(rename = "ref")]
    pub git_ref: String,
    #[serde(default)]
    pub deleted: bool,
    pub after: String,
    pub repository: WebhookRepo,
    #[serde(default)]
    pub installation: Option<WebhookInstallation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookRepo {
    pub name: String,
    pub owner: WebhookOwner,
    pub default_branch: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookOwner {
    pub login: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookInstallation {
    pub id: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PullRequestWebhookPayload {
    pub action: String,
    pub pull_request: WebhookPullRequest,
    pub repository: WebhookRepo,
    #[serde(default)]
    pub installation: Option<WebhookInstallation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookPullRequest {
    pub number: u64,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub user: Option<WebhookOwner>,
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub merge_commit_sha: Option<String>,
    pub head: WebhookPullRef,
    pub base: WebhookPullRef,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WebhookPullRef {
    #[serde(rename = "ref")]
    pub ref_name: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasedPackageOutput {
    pub package: String,
    pub version: String,
    pub tag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleasePrSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub branch: String,
    pub pr_url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bumped_packages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookResponse {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub publications: Vec<publication::PublicationResult>,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bumped_packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<ReleasePrSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_conclusion: Option<CheckRunConclusion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub released: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<ReleasedPackageOutput>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct TokenExchangeRequest {
    #[serde(default)]
    pub repository: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenExchangeResponse {
    pub token: String,
    pub expires_at: String,
    pub repository: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
}

enum RepoConfigState {
    Absent,
    Parsed(Box<Config>),
}

fn skipped_webhook(status: &str, reason: &str) -> WebhookResponse {
    WebhookResponse {
        status: status.to_owned(),
        reason: Some(reason.to_owned()),
        pr_url: None,
        branch: None,
        bumped_packages: Vec::new(),
        prs: Vec::new(),
        check_conclusion: None,
        comment_action: None,
        released: None,
        tags: Vec::new(),
        publications: Vec::new(),
        packages: Vec::new(),
    }
}

fn format_utc_date(now_secs: u64) -> String {
    let dt = time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(now_secs as i64);
    let d = dt.date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

fn split_repo_slug(slug: &str) -> Result<(&str, &str), AppError> {
    let (owner, repo) = slug
        .split_once('/')
        .ok_or_else(|| AppError::Unauthorized(format!("invalid repository slug `{slug}`")))?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return Err(AppError::Unauthorized(format!(
            "invalid repository slug `{slug}`"
        )));
    }
    Ok((owner, repo))
}

async fn load_repo_config(
    github: &dyn GitHubClient,
    token: &str,
    owner: &str,
    repo: &str,
    git_ref: &str,
) -> Result<RepoConfigState, AppError> {
    let location = format!("{owner}/{repo}@{git_ref}");
    if github
        .get_file(token, owner, repo, git_ref, CONFIG_JSON_PATH)
        .await?
        .is_some()
    {
        return Err(AppError::BadRequest(retired_json_config_error(&location)));
    }
    if github
        .get_file(token, owner, repo, git_ref, CONFIG_SNAPSHOT_PATH)
        .await?
        .is_some()
    {
        return Err(AppError::BadRequest(retired_snapshot_config_error(
            &location,
        )));
    }
    let Some(pkl_text) = github
        .get_file(token, owner, repo, git_ref, CONFIG_PKL_PATH)
        .await?
    else {
        return Ok(RepoConfigState::Absent);
    };
    let files = prefetch_relative_pkl_imports(&pkl_text, |rel| async move {
        github.get_file(token, owner, repo, git_ref, &rel).await
    })
    .await
    .map_err(|err| match err {
        PklPrefetchError::Fetch(e) => e,
        PklPrefetchError::LimitExceeded(limit) => AppError::BadRequest(format!(
            "{CONFIG_PKL_PATH}: exceeds maximum of {limit} relative Pkl imports"
        )),
    })?;
    let cfg = eval_pkl_source_with_files(&pkl_text, files)
        .map_err(|e| AppError::BadRequest(format!("invalid {CONFIG_PKL_PATH}: {e}")))?;
    Ok(RepoConfigState::Parsed(Box::new(cfg)))
}

pub async fn handle_webhook(
    rt: &AppRuntime<'_>,
    event: &str,
    signature_header: &str,
    raw_body: &[u8],
) -> Result<WebhookResponse, AppError> {
    verify_webhook_signature(&rt.env.webhook_secret, signature_header, raw_body)?;
    match event {
        "push" => handle_push_payload(rt, raw_body).await,
        "pull_request" => handle_pull_request_payload(rt, raw_body).await,
        _ => Ok(skipped_webhook(
            "ignored",
            &format!("event {event} is not handled"),
        )),
    }
}

async fn handle_push_payload(
    rt: &AppRuntime<'_>,
    raw_body: &[u8],
) -> Result<WebhookResponse, AppError> {
    let payload: PushWebhookPayload = serde_json::from_slice(raw_body)
        .map_err(|e| AppError::BadRequest(format!("invalid push webhook JSON: {e}")))?;

    if payload.deleted {
        return Ok(skipped_webhook("ignored", "branch deletion ignored"));
    }

    let Some(pushed_branch) = payload.git_ref.strip_prefix("refs/heads/") else {
        return Ok(skipped_webhook(
            "ignored",
            &format!("push to {} is not a branch ref", payload.git_ref),
        ));
    };

    if pushed_branch.starts_with(&format!("{RELEASE_BRANCH_PREFIX}/")) {
        return Ok(skipped_webhook(
            "ignored",
            "push to kazix release branch ignored",
        ));
    }

    let owner = &payload.repository.owner.login;
    let repo = &payload.repository.name;
    let app_jwt = mint_app_jwt(&rt.env.app_id, &rt.env.private_key_pem, rt.now_secs)?;
    let installation_id = match &payload.installation {
        Some(inst) => inst.id,
        None => {
            rt.github
                .get_installation_for_repo(&app_jwt, owner, repo)
                .await?
        }
    };

    let (read_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "read" }),
        )
        .await?;

    let is_default_branch = pushed_branch == payload.repository.default_branch;
    let policy_ref = if is_default_branch {
        payload.after.as_str()
    } else {
        payload.repository.default_branch.as_str()
    };
    let policy_cfg = match load_repo_config(rt.github, &read_token, owner, repo, policy_ref).await?
    {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::Parsed(c) => c,
    };
    if !policy_cfg.app.enabled || !policy_cfg.app.webhook_release_pr {
        return Ok(skipped_webhook(
            "ignored",
            "app webhook automation is disabled",
        ));
    }
    if !policy_cfg
        .app
        .is_release_branch(pushed_branch, &payload.repository.default_branch)
    {
        return Ok(skipped_webhook(
            "ignored",
            &format!(
                "push to {} is not a configured release branch (default: {})",
                payload.git_ref, payload.repository.default_branch
            ),
        ));
    }
    let cfg = if is_default_branch {
        policy_cfg
    } else {
        let branch_cfg =
            match load_repo_config(rt.github, &read_token, owner, repo, &payload.after).await? {
                RepoConfigState::Absent => {
                    return Ok(skipped_webhook(
                        "ignored",
                        "release branch has no kazix config",
                    ));
                }
                RepoConfigState::Parsed(c) => c,
            };
        if !branch_cfg.app.enabled || !branch_cfg.app.webhook_release_pr {
            return Ok(skipped_webhook(
                "ignored",
                "app webhook automation is disabled",
            ));
        }
        branch_cfg
    };

    let Some(base_commit) = rt
        .github
        .get_ref_commit(&read_token, owner, repo, &format!("heads/{pushed_branch}"))
        .await?
    else {
        return Err(AppError::NotFound(format!(
            "release branch ref heads/{pushed_branch} not found"
        )));
    };

    let mut explicit_notes = Vec::new();
    if cfg.release.source != ReleaseSource::Commits {
        let tree_entries = rt
            .github
            .list_tree(&read_token, owner, repo, &base_commit.tree_sha)
            .await?;
        let notes_dir = directory_of(&cfg.notes);
        for entry in &tree_entries {
            if !entry.path.starts_with(&notes_dir) {
                continue;
            }
            let Some(name) = note_name_of(&cfg, &entry.path) else {
                continue;
            };
            let Some(text) = rt
                .github
                .get_file(&read_token, owner, repo, &payload.after, &entry.path)
                .await?
            else {
                continue;
            };
            let parsed = parse_note(&entry.path, name, &text, None).map_err(|e| {
                AppError::BadRequest(format!("unreadable note {}: {e}", entry.path))
            })?;
            explicit_notes.push(parsed);
        }
    }

    let mut metadata = ChangelogMetadata {
        repository_url: Some(format!("https://github.com/{owner}/{repo}")),
        ..Default::default()
    };

    let (notes, repo_tags) = if cfg.release.source == ReleaseSource::Notes {
        if explicit_notes.is_empty() {
            return Ok(skipped_webhook("noop", "no pending kazix notes"));
        }
        let tags = if cfg.has_tag_only_packages() {
            let fetched = rt.github.list_tags(&read_token, owner, repo).await?;
            for (pkg_name, pkg_cfg) in &cfg.packages {
                if pkg_cfg.version.is_none() {
                    continue;
                }
                if let Some(tag) = cfg.find_latest_package_tag(pkg_name, &fetched) {
                    metadata
                        .previous_tags
                        .insert(pkg_name.clone(), tag.to_owned());
                }
            }
            fetched
        } else {
            Vec::new()
        };
        (explicit_notes, tags)
    } else {
        let tags = rt.github.list_tags(&read_token, owner, repo).await?;
        let covered_packages: BTreeSet<&str> =
            if cfg.release.source == ReleaseSource::NotesOrCommits {
                explicit_notes
                    .iter()
                    .flat_map(|n| n.changes.keys().map(String::as_str))
                    .collect()
            } else {
                BTreeSet::new()
            };
        let skip_all_commits = cfg.release.source == ReleaseSource::NotesOrCommits
            && cfg.is_single_release()
            && explicit_notes
                .iter()
                .any(|n| !is_unversioned_only_note(&cfg, n));

        let mut commit_queries = Vec::new();

        for (pkg_name, pkg_cfg) in &cfg.packages {
            if pkg_cfg.version.is_none() {
                continue;
            }
            let latest_tag = cfg.find_latest_package_tag(pkg_name, &tags);
            if let Some(tag) = latest_tag {
                metadata
                    .previous_tags
                    .insert(pkg_name.clone(), tag.to_owned());
            }
            if skip_all_commits || covered_packages.contains(pkg_name.as_str()) {
                continue;
            }
            let cutoff = latest_tag
                .map(str::to_owned)
                .or_else(|| cfg.release.bootstrap_sha.clone());
            commit_queries.push(build_package_commit_query(&cfg, pkg_name, cutoff));
        }

        let commits_by_package = rt
            .github
            .list_package_commits(
                &read_token,
                owner,
                repo,
                &payload.after,
                &commit_queries,
                &cfg.release.commit_types,
            )
            .await?;

        let resolved = resolve_notes_from_commits(&cfg, &explicit_notes, &commits_by_package);
        metadata.note_metadata = resolved.note_metadata;
        if resolved.notes.is_empty() {
            return Ok(skipped_webhook(
                "noop",
                "no pending kazix notes or conventional commits",
            ));
        }
        (resolved.notes, tags)
    };

    let mut needed_paths: Vec<String> = Vec::new();
    let mut has_cargo = false;
    for pkg in cfg.packages.values() {
        if let Some(ver) = &pkg.version {
            for vf in &ver.files {
                if vf.path().ends_with("Cargo.toml") {
                    has_cargo = true;
                }
                if !needed_paths.contains(&vf.path().to_owned()) {
                    needed_paths.push(vf.path().to_owned());
                }
            }
        }
        if let Some(ch) = &pkg.changelog
            && !needed_paths.contains(ch)
        {
            needed_paths.push(ch.clone());
        }
    }
    if has_cargo && !needed_paths.iter().any(|p| p == "Cargo.toml") {
        needed_paths.push("Cargo.toml".to_owned());
    }

    let mut file_cache: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in needed_paths {
        let contents = rt
            .github
            .get_file(&read_token, owner, repo, &payload.after, &path)
            .await?;
        file_cache.insert(path, contents);
    }

    let today = format_utc_date(rt.now_secs);
    let plan_options = ReleasePlanOptions {
        tags: repo_tags,
        ..Default::default()
    };
    let release_prs = compute_release_prs_full(
        &cfg,
        pushed_branch,
        |p| file_cache.get(p).cloned().flatten(),
        &notes,
        &today,
        &plan_options,
        &metadata,
    )
    .map_err(|errs| AppError::BadRequest(errs.join("; ")))?;

    if release_prs.is_empty() {
        return Ok(skipped_webhook("noop", "no versioned package bumps due"));
    }

    let (token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "write", "pull_requests": "write" }),
        )
        .await?;

    let mut summaries = Vec::with_capacity(release_prs.len());
    let mut bumped_packages = Vec::new();
    for pr_plan in release_prs {
        let release_branch = pr_plan.branch;
        let computed = pr_plan.release;
        let existing_release_ref = rt
            .github
            .get_ref_commit(&token, owner, repo, &format!("heads/{release_branch}"))
            .await?;

        let mut tree_updates = Vec::with_capacity(computed.changes.len());
        for change in &computed.changes {
            match change {
                FileChange::Write { path, text } => {
                    let blob_sha = rt.github.create_blob(&token, owner, repo, text).await?;
                    tree_updates.push(TreeUpdateEntry {
                        path: path.clone(),
                        mode: "100644".to_owned(),
                        kind: "blob".to_owned(),
                        sha: Some(blob_sha),
                    });
                }
                FileChange::Remove { path } => {
                    tree_updates.push(TreeUpdateEntry {
                        path: path.clone(),
                        mode: "100644".to_owned(),
                        kind: "blob".to_owned(),
                        sha: None,
                    });
                }
            }
        }

        let new_tree = rt
            .github
            .create_tree(&token, owner, repo, &base_commit.tree_sha, tree_updates)
            .await?;
        let new_commit = rt
            .github
            .create_commit(
                &token,
                owner,
                repo,
                &computed.pr_title,
                &new_tree,
                vec![base_commit.sha.clone()],
            )
            .await?;

        rt.github
            .upsert_branch_ref(
                &token,
                owner,
                repo,
                &release_branch,
                &new_commit,
                existing_release_ref.is_some(),
            )
            .await?;

        let pr = match rt
            .github
            .find_open_pr(&token, owner, repo, owner, &release_branch, pushed_branch)
            .await?
        {
            Some(existing) => {
                rt.github
                    .update_pr(
                        &token,
                        owner,
                        repo,
                        existing.number,
                        &computed.pr_title,
                        &computed.pr_body,
                    )
                    .await?
            }
            None => {
                rt.github
                    .create_pr(
                        &token,
                        owner,
                        repo,
                        CreatePrRequest {
                            head: &release_branch,
                            base: pushed_branch,
                            title: &computed.pr_title,
                            body: &computed.pr_body,
                        },
                    )
                    .await?
            }
        };

        let pr_bumped: Vec<String> = computed
            .plan
            .packages
            .into_iter()
            .map(|p| p.package)
            .collect();
        bumped_packages.extend(pr_bumped.iter().cloned());
        summaries.push(ReleasePrSummary {
            package: pr_plan.package,
            branch: release_branch,
            pr_url: pr.url,
            bumped_packages: pr_bumped,
        });
    }

    let first_pr_url = summaries.first().map(|p| p.pr_url.clone());
    let first_branch = summaries.first().map(|p| p.branch.clone());

    Ok(WebhookResponse {
        status: "updated".to_owned(),
        reason: None,
        pr_url: first_pr_url,
        branch: first_branch,
        bumped_packages,
        prs: summaries,
        check_conclusion: None,
        comment_action: None,
        released: None,
        tags: Vec::new(),
        publications: Vec::new(),
        packages: Vec::new(),
    })
}

struct PrEvaluation {
    conclusion: CheckRunConclusion,
    check_title: String,
    summary_markdown: String,
    post_comment_if_absent: bool,
    bumped_packages: Vec<String>,
    skip_reason: Option<String>,
}

async fn handle_pull_request_payload(
    rt: &AppRuntime<'_>,
    raw_body: &[u8],
) -> Result<WebhookResponse, AppError> {
    let payload: PullRequestWebhookPayload = serde_json::from_slice(raw_body)
        .map_err(|e| AppError::BadRequest(format!("invalid pull_request webhook JSON: {e}")))?;

    if payload.action == "closed" {
        let pr = &payload.pull_request;
        if !pr.merged {
            return Ok(skipped_webhook(
                "ignored",
                "closed pull request was not merged",
            ));
        }
        let Some(release_target) = parse_release_branch(&pr.head.ref_name, &pr.base.ref_name)
        else {
            return Ok(skipped_webhook(
                "ignored",
                "merged pull request is not a kazix release PR",
            ));
        };
        return handle_merged_release_pr(rt, &payload, release_target).await;
    }

    if !matches!(
        payload.action.as_str(),
        "opened" | "synchronize" | "reopened" | "edited"
    ) {
        return Ok(skipped_webhook(
            "ignored",
            &format!("pull_request action {} is not handled", payload.action),
        ));
    }

    let owner = &payload.repository.owner.login;
    let repo = &payload.repository.name;
    let pr = &payload.pull_request;

    let app_jwt = mint_app_jwt(&rt.env.app_id, &rt.env.private_key_pem, rt.now_secs)?;
    let installation_id = match &payload.installation {
        Some(inst) => inst.id,
        None => {
            rt.github
                .get_installation_for_repo(&app_jwt, owner, repo)
                .await?
        }
    };

    let (read_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "read" }),
        )
        .await?;

    let cfg = match load_repo_config(rt.github, &read_token, owner, repo, &pr.base.sha).await? {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::Parsed(c) => c,
    };

    if !cfg.app.enabled {
        return Ok(skipped_webhook("ignored", "app automation is disabled"));
    }

    let want_comment = cfg.branch_check.pr_comment;
    let want_check_run = cfg.branch_check.enabled == Some(true);
    if !want_comment && !want_check_run {
        return Ok(skipped_webhook(
            "ignored",
            "branchCheck.prComment and branchCheck.enabled are disabled",
        ));
    }

    let eval = evaluate_pull_request(rt.github, &read_token, &cfg, &payload).await?;

    let mut permissions = serde_json::Map::new();
    if want_comment {
        permissions.insert("pull_requests".to_owned(), serde_json::json!("write"));
    }
    if want_check_run {
        permissions.insert("checks".to_owned(), serde_json::json!("write"));
    }

    let (write_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::Value::Object(permissions),
        )
        .await?;

    let comment_action = if want_comment {
        let existing_comments = rt
            .github
            .list_issue_comments(&write_token, owner, repo, pr.number)
            .await?;
        let sticky = existing_comments
            .into_iter()
            .find(|c| c.is_bot && c.body.starts_with(PR_STATUS_COMMENT_MARKER));
        let comment_body = format!("{PR_STATUS_COMMENT_MARKER}\n{}", eval.summary_markdown);
        match sticky {
            Some(comment) => {
                rt.github
                    .update_issue_comment(&write_token, owner, repo, comment.id, &comment_body)
                    .await?;
                Some("updated".to_owned())
            }
            None if eval.post_comment_if_absent => {
                rt.github
                    .create_issue_comment(&write_token, owner, repo, pr.number, &comment_body)
                    .await?;
                Some("created".to_owned())
            }
            None => Some("quiet".to_owned()),
        }
    } else {
        None
    };

    let check_conclusion = if want_check_run {
        rt.github
            .create_check_run(
                &write_token,
                owner,
                repo,
                CheckRunRequest {
                    name: PR_CHECK_RUN_NAME,
                    head_sha: &pr.head.sha,
                    conclusion: eval.conclusion,
                    title: &eval.check_title,
                    summary: &eval.summary_markdown,
                },
            )
            .await?;
        Some(eval.conclusion)
    } else {
        None
    };

    Ok(WebhookResponse {
        status: "checked".to_owned(),
        reason: eval.skip_reason,
        pr_url: pr.html_url.clone(),
        branch: Some(pr.head.ref_name.clone()),
        bumped_packages: eval.bumped_packages,
        prs: Vec::new(),
        check_conclusion,
        comment_action,
        released: None,
        tags: Vec::new(),
        publications: Vec::new(),
        packages: Vec::new(),
    })
}

async fn handle_merged_release_pr(
    rt: &AppRuntime<'_>,
    payload: &PullRequestWebhookPayload,
    release_target: ReleaseBranchTarget<'_>,
) -> Result<WebhookResponse, AppError> {
    let owner = &payload.repository.owner.login;
    let repo = &payload.repository.name;
    let pr = &payload.pull_request;
    let target_sha = pr
        .merge_commit_sha
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::BadRequest("merged release PR has no merge commit SHA".into()))?;

    let app_jwt = mint_app_jwt(&rt.env.app_id, &rt.env.private_key_pem, rt.now_secs)?;
    let installation_id = match &payload.installation {
        Some(inst) => inst.id,
        None => {
            rt.github
                .get_installation_for_repo(&app_jwt, owner, repo)
                .await?
        }
    };

    let (read_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "read" }),
        )
        .await?;

    let cfg = match load_repo_config(rt.github, &read_token, owner, repo, target_sha).await? {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::Parsed(c) => c,
    };

    if !cfg.app.enabled || !cfg.app.webhook_release_pr {
        return Ok(skipped_webhook(
            "ignored",
            "app webhook automation is disabled",
        ));
    }

    if let ReleaseBranchTarget::Package(target_pkg) = release_target
        && !cfg.packages.contains_key(target_pkg)
    {
        return Ok(skipped_webhook(
            "ignored",
            &format!("merged pull request branch does not match configured package {target_pkg}"),
        ));
    }

    let mut version_file_paths: BTreeSet<String> = BTreeSet::new();
    for (name, pkg) in &cfg.packages {
        if let ReleaseBranchTarget::Package(target_pkg) = release_target
            && name != target_pkg
        {
            continue;
        }
        if let Some(ver) = &pkg.version {
            for vf in &ver.files {
                version_file_paths.insert(vf.path().to_owned());
            }
            if ver.files.is_empty() {
                let cl_path = pkg.changelog.as_deref().unwrap_or("CHANGELOG.md");
                version_file_paths.insert(cl_path.to_owned());
            }
        }
    }

    let mut base_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut merged_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in version_file_paths {
        let base_text = rt
            .github
            .get_file(&read_token, owner, repo, &pr.base.sha, &path)
            .await?;
        let merged_text = rt
            .github
            .get_file(&read_token, owner, repo, target_sha, &path)
            .await?;
        base_files.insert(path.clone(), base_text);
        merged_files.insert(path, merged_text);
    }

    let mut previous = IndexMap::new();
    let mut bumped: IndexMap<String, String> = IndexMap::new();
    for (name, pkg) in &cfg.packages {
        if let ReleaseBranchTarget::Package(target_pkg) = release_target
            && name != target_pkg
        {
            continue;
        }
        if pkg.version.is_none() {
            continue;
        }
        if pkg.is_tag_only() {
            let cl_path = pkg.changelog.as_deref().unwrap_or("CHANGELOG.md");
            let base_ver = base_files
                .get(cl_path)
                .and_then(Option::as_deref)
                .and_then(latest_changelog_version);
            let merged_ver = merged_files
                .get(cl_path)
                .and_then(Option::as_deref)
                .and_then(latest_changelog_version);
            if let Some(next_ver) = merged_ver
                && base_ver.as_deref() != Some(next_ver.as_str())
            {
                previous.insert(name.clone(), base_ver);
                bumped.insert(name.clone(), next_ver);
            }
            continue;
        }
        let base_ver = package_version_owned(&cfg, name, |p| base_files.get(p).cloned().flatten())
            .ok()
            .flatten();
        let merged_ver =
            package_version_owned(&cfg, name, |p| merged_files.get(p).cloned().flatten())
                .map_err(AppError::BadRequest)?;
        if let Some(next_ver) = merged_ver
            && base_ver.as_deref() != Some(next_ver.as_str())
        {
            previous.insert(name.clone(), base_ver);
            bumped.insert(name.clone(), next_ver);
        }
    }

    if bumped.is_empty() {
        return Ok(skipped_webhook(
            "noop",
            "merged release PR changed no package versions",
        ));
    }

    let mut pkg_notes: IndexMap<String, (String, String)> = IndexMap::new();
    for (pkg_name, next_ver) in &bumped {
        let pkg_cfg = &cfg.packages[pkg_name];
        let pkg_scope = if cfg.is_single_release() {
            None
        } else {
            Some(pkg_name.as_str())
        };
        let rel_path = release_path_for(&cfg, pkg_scope, next_ver);
        let authored = match rt
            .github
            .get_file(&read_token, owner, repo, target_sha, &rel_path)
            .await?
        {
            Some(text) => {
                Some(parse_release(&cfg, &rel_path, &text).map_err(AppError::BadRequest)?)
            }
            None => None,
        };
        if let Some(rel) = authored {
            pkg_notes.insert(pkg_name.clone(), (rel.title, rel.body));
            continue;
        }
        let cl_path = pkg_cfg.changelog.as_deref().unwrap_or("CHANGELOG.md");
        let body = rt
            .github
            .get_file(&read_token, owner, repo, target_sha, cl_path)
            .await?
            .and_then(|text| extract_changelog_section(&text, next_ver))
            .ok_or_else(|| {
                AppError::BadRequest(format!("missing release notes for {pkg_name} {next_ver}"))
            })?;
        let tag = cfg.release_tag_for(pkg_name, next_ver);
        pkg_notes.insert(pkg_name.clone(), (tag, body));
    }

    let changes = bumped
        .iter()
        .map(|(name, v)| Change {
            package: name.clone(),
            version: v.clone(),
            previous: previous[name].clone(),
            sha: target_sha.to_owned(),
        })
        .collect::<Vec<_>>();
    let targets = publication::plan(&cfg, &changes).map_err(AppError::BadRequest)?;
    if targets
        .iter()
        .all(|t| t.publication.policy == Publish::None)
    {
        let mut response = skipped_webhook("noop", "publication disabled");
        response.publications = targets
            .iter()
            .map(|t| t.publication.outcome(target_sha, "skipped"))
            .collect();
        response.released = Some(false);
        response.bumped_packages = bumped.keys().cloned().collect();
        return Ok(response);
    }

    let (write_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "write" }),
        )
        .await?;

    let mut publications = Vec::new();
    let mut created_tags = Vec::new();
    let mut released_packages = Vec::new();
    let mut missing = BTreeSet::new();
    for plan in &targets {
        let target = &plan.publication;
        if target.policy == Publish::None {
            continue;
        }
        let existing = rt
            .github
            .get_ref_commit(&write_token, owner, repo, &format!("tags/{}", target.tag))
            .await?;
        match existing {
            Some(c) if c.sha != target_sha => {
                return Err(AppError::BadRequest(format!(
                    "tag {} points to {}, expected {target_sha}",
                    target.tag, c.sha
                )));
            }
            None => {
                missing.insert(&target.tag);
            }
            _ => {}
        }
    }
    for plan in &targets {
        let target = &plan.publication;
        if target.policy == Publish::None {
            publications.push(target.outcome(target_sha, "skipped"));
            continue;
        }
        let mut created = false;
        if missing.contains(&target.tag) {
            created = rt
                .github
                .create_tag_ref(&write_token, owner, repo, &target.tag, target_sha)
                .await?;
            if !created
                && !rt
                    .github
                    .get_ref_commit(&write_token, owner, repo, &format!("tags/{}", target.tag))
                    .await?
                    .is_some_and(|c| c.sha == target_sha)
            {
                return Err(AppError::Upstream(format!(
                    "cannot verify concurrent creation of {}",
                    target.tag
                )));
            }
        }
        let mut outcome = target.outcome(target_sha, if created { "tagged" } else { "unchanged" });
        if target.policy.writes_release() {
            let mut release = rt
                .github
                .get_release_by_tag(&write_token, owner, repo, &target.tag)
                .await?;
            if release.is_none() {
                let title = if target.kind == Kind::Group {
                    &target.tag
                } else {
                    &pkg_notes[&target.target].0
                };
                let body = plan.body(|i| &pkg_notes[&changes[i].package].1);
                release = rt
                    .github
                    .create_release(
                        &write_token,
                        owner,
                        repo,
                        CreateReleaseRequest {
                            tag_name: &target.tag,
                            target_commitish: target_sha,
                            name: title,
                            body: &body,
                            draft: target.policy == Publish::Draft,
                            prerelease: parse_semver(&target.version)
                                .is_ok_and(|v| !v.pre.is_empty()),
                        },
                    )
                    .await?;
                if release.is_some() {
                    created = true;
                    outcome.result = "created".into();
                } else {
                    release = rt
                        .github
                        .get_release_by_tag(&write_token, owner, repo, &target.tag)
                        .await?;
                }
            }
            let info = release.ok_or_else(|| {
                AppError::Upstream(format!("cannot verify release {}", target.tag))
            })?;
            outcome.release_id = Some(info.id);
            outcome.release_url = info.html_url;
        }
        publications.push(outcome);
        if created {
            created_tags.push(target.tag.clone());
            for (pkg, ver) in &target.packages {
                released_packages.push(ReleasedPackageOutput {
                    package: pkg.clone(),
                    version: ver.clone(),
                    tag: target.tag.clone(),
                });
            }
        }
    }

    let is_noop = created_tags.is_empty();
    Ok(WebhookResponse {
        status: if is_noop { "noop" } else { "released" }.to_owned(),
        reason: is_noop.then(|| "all tags and releases already exist".to_owned()),
        pr_url: pr.html_url.clone(),
        branch: Some(pr.head.ref_name.clone()),
        bumped_packages: bumped.keys().cloned().collect(),
        prs: Vec::new(),
        check_conclusion: None,
        comment_action: None,
        released: Some(!is_noop),
        tags: created_tags,
        publications,
        packages: released_packages,
    })
}

fn pr_skip_reason(cfg: &Config, pr: &WebhookPullRequest) -> Option<String> {
    if cfg
        .branch_check
        .skip_branches
        .iter()
        .any(|glob| matches_glob(&pr.head.ref_name, glob))
    {
        return Some(format!(
            "branch `{}` matches `branchCheck.skipBranches`",
            pr.head.ref_name
        ));
    }
    if let Some(user) = &pr.user
        && cfg
            .branch_check
            .skip_authors
            .iter()
            .any(|pat| pat == &user.login || matches_glob(&user.login, pat))
    {
        return Some(format!(
            "author `{}` matches `branchCheck.skipAuthors`",
            user.login
        ));
    }
    None
}

async fn evaluate_pull_request(
    github: &dyn GitHubClient,
    read_token: &str,
    base_cfg: &Config,
    payload: &PullRequestWebhookPayload,
) -> Result<PrEvaluation, AppError> {
    let owner = &payload.repository.owner.login;
    let repo = &payload.repository.name;
    let pr = &payload.pull_request;

    if let Some(reason) = pr_skip_reason(base_cfg, pr) {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Neutral,
            check_title: "Skipped by branchCheck config".to_owned(),
            summary_markdown: format!(
                "### Kazix release notes: skipped\n\nThis pull request is skipped because {reason}."
            ),
            post_comment_if_absent: false,
            bumped_packages: Vec::new(),
            skip_reason: Some(reason),
        });
    }

    let compare_files = github
        .compare_commits(read_token, owner, repo, &pr.base.sha, &pr.head.sha)
        .await?;
    let compare_may_be_truncated = compare_files.len() >= 300;
    let changed = convert_compare_files(&compare_files);
    let changed_paths: BTreeSet<&str> = changed.iter().map(|f| f.path.as_str()).collect();

    let mut problems: Vec<String> = Vec::new();
    let head_cfg = match load_repo_config(github, read_token, owner, repo, &pr.head.sha).await {
        Ok(RepoConfigState::Parsed(c)) => Some(c),
        Ok(RepoConfigState::Absent) => None,
        Err(AppError::BadRequest(err)) => {
            problems.push(err);
            None
        }
        Err(err) => return Err(err),
    };
    let cfg = head_cfg.as_deref().unwrap_or(base_cfg);

    let mut base_version_file_paths: BTreeSet<String> = BTreeSet::new();
    let mut head_version_file_paths: BTreeSet<String> = BTreeSet::new();
    for (name, pkg) in &cfg.packages {
        if let Some(ver) = &pkg.version {
            for vf in &ver.files {
                head_version_file_paths.insert(vf.path().to_owned());
            }
            let base_ver = base_version_config(cfg, Some(base_cfg), name).packages[name]
                .version
                .as_ref()
                .unwrap_or(ver);
            for vf in &base_ver.files {
                base_version_file_paths.insert(vf.path().to_owned());
            }
        }
    }

    let mut base_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in base_version_file_paths {
        let base_text = github
            .get_file(read_token, owner, repo, &pr.base.sha, &path)
            .await?;
        base_files.insert(path, base_text);
    }
    let mut head_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in head_version_file_paths {
        let head_text = if !compare_may_be_truncated
            && !changed_paths.contains(path.as_str())
            && let Some(cached) = base_files.get(&path)
        {
            cached.clone()
        } else {
            github
                .get_file(read_token, owner, repo, &pr.head.sha, &path)
                .await?
        };
        head_files.insert(path, head_text);
    }

    let mut added_notes: Vec<Note> = Vec::new();
    let mut deleted_note_names: Vec<String> = Vec::new();
    for file in &changed {
        let Some(name) = note_name_of(cfg, &file.path) else {
            continue;
        };
        if file.status == ChangeStatus::Deleted {
            deleted_note_names.push(name.to_owned());
            continue;
        }
        let text = github
            .get_file(read_token, owner, repo, &pr.head.sha, &file.path)
            .await?
            .unwrap_or_default();
        match parse_note(&file.path, name, &text, Some(cfg)) {
            Ok(note) => {
                if file.status == ChangeStatus::Added {
                    added_notes.push(note);
                }
            }
            Err(err) => problems.push(err),
        }
    }

    let releases_dir = directory_of(&cfg.releases);
    let is_kazix_release_branch = match parse_release_branch(&pr.head.ref_name, &pr.base.ref_name) {
        Some(ReleaseBranchTarget::Combined) => true,
        Some(ReleaseBranchTarget::Package(pkg)) => cfg.packages.contains_key(pkg),
        None => false,
    };
    let adds_release_file = changed
        .iter()
        .any(|f| f.status != ChangeStatus::Deleted && f.path.starts_with(&releases_dir));
    let touches_changelog = changed.iter().any(|f| {
        cfg.packages
            .values()
            .any(|p| p.changelog.as_deref() == Some(f.path.as_str()))
    });
    let is_release_pr = is_kazix_release_branch
        || adds_release_file
        || (!deleted_note_names.is_empty() && touches_changelog);

    let changed_for_touched: Vec<ChangedFile> = if is_release_pr {
        changed
            .iter()
            .filter(|f| {
                !cfg.packages
                    .values()
                    .any(|p| p.changelog.as_deref() == Some(f.path.as_str()))
            })
            .cloned()
            .collect()
    } else {
        changed.clone()
    };

    let touched = touched_packages(
        cfg,
        Some(base_cfg),
        &changed_for_touched,
        |p| base_files.get(p).cloned().flatten(),
        |p| head_files.get(p).cloned().flatten(),
    );

    let mut touched_versioned = Vec::new();
    let mut touched_unversioned = Vec::new();
    for pkg in &touched.packages {
        if cfg.packages.get(pkg).is_some_and(|p| p.version.is_some()) {
            touched_versioned.push(pkg.clone());
        } else {
            touched_unversioned.push(pkg.clone());
        }
    }

    let covered_by_notes: BTreeSet<&str> = added_notes
        .iter()
        .flat_map(|n| n.changes.keys().map(String::as_str))
        .collect();
    let uncovered_versioned: Vec<String> = touched_versioned
        .iter()
        .filter(|pkg| !covered_by_notes.contains(pkg.as_str()))
        .cloned()
        .collect();

    let repo_tags = if cfg.has_tag_only_packages() || base_cfg.has_tag_only_packages() {
        github.list_tags(read_token, owner, repo).await?
    } else {
        Vec::new()
    };

    let mut base_versions: IndexMap<String, String> = IndexMap::new();
    for (name, pkg) in &cfg.packages {
        if pkg.version.is_none() {
            continue;
        }
        let version_cfg = base_version_config(cfg, Some(base_cfg), name);
        match package_version_with_tags(
            version_cfg,
            name,
            |p| base_files.get(p).cloned().flatten(),
            &repo_tags,
        ) {
            Ok(Some(ver)) => {
                base_versions.insert(name.clone(), ver);
            }
            Ok(None) => {}
            Err(err) => problems.push(err),
        }
    }

    let cascade = compute_pr_cascade(cfg, &added_notes, &base_versions, &mut problems);

    if !is_release_pr {
        for (name, pkg) in &cfg.packages {
            let Some(ver_cfg) = &pkg.version else {
                continue;
            };
            if ver_cfg.bump != BumpTiming::Branch || ver_cfg.files.is_empty() {
                continue;
            }
            let Some(expected) = cascade
                .next_versions
                .get(name)
                .or_else(|| base_versions.get(name))
            else {
                continue;
            };
            match package_version_owned(cfg, name, |p| head_files.get(p).cloned().flatten()) {
                Ok(Some(head_ver)) if &head_ver != expected => {
                    problems.push(format!(
                        "`{name}` must be `{expected}` for branch-timed notes (found `{head_ver}`); run `kazix version`"
                    ));
                }
                Ok(None) => problems.push(format!("`{name}` holds no version at head")),
                Err(err) => problems.push(err),
                Ok(Some(_)) => {}
            }
        }
    }

    let bumped_packages: Vec<String> = cascade.next_versions.keys().cloned().collect();
    let pkg_groups = (
        touched_versioned.as_slice(),
        touched_unversioned.as_slice(),
        uncovered_versioned.as_slice(),
    );
    let version_ctx = (&base_versions, &cascade);

    let (conclusion, check_title, heading, lead, post_comment_if_absent) = if !problems.is_empty() {
        let bullets = problems
            .iter()
            .map(|p| format!("- {p}"))
            .collect::<Vec<_>>()
            .join("\n");
        (
            CheckRunConclusion::Failure,
            "Release note validation failed".to_owned(),
            "validation failed",
            bullets,
            true,
        )
    } else if is_release_pr && (is_kazix_release_branch || touched_versioned.is_empty()) {
        (
            CheckRunConclusion::Success,
            "Release PR verified".to_owned(),
            "release PR",
            "Release PR consumes pending notes and updates versions.".to_owned(),
            false,
        )
    } else if !uncovered_versioned.is_empty() {
        let list = uncovered_versioned
            .iter()
            .map(|p| format!("`{p}`"))
            .collect::<Vec<_>>()
            .join(", ");
        (
            CheckRunConclusion::Failure,
            format!(
                "Missing release note for: {}",
                uncovered_versioned.join(", ")
            ),
            "action required",
            format!("Missing release note coverage for versioned packages: {list}."),
            true,
        )
    } else if !added_notes.is_empty() {
        (
            CheckRunConclusion::Success,
            "Release notes cover all touched versioned packages".to_owned(),
            "ready",
            "All touched versioned packages are covered by release notes in this PR.".to_owned(),
            true,
        )
    } else if !touched_unversioned.is_empty() {
        let list = touched_unversioned
            .iter()
            .map(|p| format!("`{p}`"))
            .collect::<Vec<_>>()
            .join(", ");
        (
            CheckRunConclusion::Neutral,
            "No release note required (unversioned packages only)".to_owned(),
            "not required",
            format!("Only unversioned packages changed ({list}); no release note is required."),
            false,
        )
    } else {
        (
            CheckRunConclusion::Neutral,
            "No versioned packages changed".to_owned(),
            "not required",
            "No versioned packages changed in this pull request.".to_owned(),
            false,
        )
    };

    Ok(PrEvaluation {
        conclusion,
        check_title,
        summary_markdown: render_pr_summary(
            cfg,
            pr,
            &payload.repository.default_branch,
            (heading, &lead),
            pkg_groups,
            &added_notes,
            version_ctx,
        ),
        post_comment_if_absent,
        bumped_packages,
        skip_reason: None,
    })
}

fn convert_compare_files(files: &[CompareFile]) -> Vec<ChangedFile> {
    let mut changed = Vec::with_capacity(files.len());
    for file in files {
        match file.status.as_str() {
            "added" | "copied" => changed.push(ChangedFile {
                status: ChangeStatus::Added,
                path: file.filename.clone(),
            }),
            "removed" => changed.push(ChangedFile {
                status: ChangeStatus::Deleted,
                path: file.filename.clone(),
            }),
            "renamed" => {
                if let Some(prev) = &file.previous_filename {
                    changed.push(ChangedFile {
                        status: ChangeStatus::Deleted,
                        path: prev.clone(),
                    });
                }
                changed.push(ChangedFile {
                    status: ChangeStatus::Added,
                    path: file.filename.clone(),
                });
            }
            "unchanged" => {}
            _ => changed.push(ChangedFile {
                status: ChangeStatus::Modified,
                path: file.filename.clone(),
            }),
        }
    }
    changed
}

fn compute_pr_cascade(
    cfg: &Config,
    added_notes: &[Note],
    base_versions: &IndexMap<String, String>,
    problems: &mut Vec<String>,
) -> CascadePlan {
    if !added_notes
        .iter()
        .any(|n| !is_unversioned_only_note(cfg, n))
    {
        return CascadePlan::default();
    }

    let mut direct: IndexMap<String, BumpLevel> = IndexMap::new();
    if let Some(primary) = &cfg.release.package {
        direct.insert(
            primary.clone(),
            level_for(added_notes, primary).unwrap_or(BumpLevel::Patch),
        );
    } else {
        for (name, pkg) in &cfg.packages {
            if pkg.version.is_some()
                && let Some(lvl) = level_for(added_notes, name)
            {
                direct.insert(name.clone(), lvl);
            }
        }
    }

    if direct.is_empty() {
        return CascadePlan::default();
    }

    match resolve_bumps(cfg, &direct, None, base_versions) {
        Ok(plan) => plan,
        Err(err) => {
            problems.push(err);
            CascadePlan::default()
        }
    }
}

fn render_pr_summary(
    cfg: &Config,
    pr: &WebhookPullRequest,
    default_branch: &str,
    (heading, lead): (&str, &str),
    (touched_versioned, touched_unversioned, uncovered_versioned): (
        &[String],
        &[String],
        &[String],
    ),
    added_notes: &[Note],
    (base_versions, cascade): (&IndexMap<String, String>, &CascadePlan),
) -> String {
    let mut parts = vec![
        format!("### Kazix release notes: {heading}"),
        lead.to_owned(),
    ];
    let is_stacked = pr.base.ref_name != default_branch;
    if is_stacked {
        let short_sha: String = pr.base.sha.chars().take(7).collect();
        parts.push(format!(
            "> Stacked PR: diffed against base `{}` (`{short_sha}`), not `{default_branch}`.",
            pr.base.ref_name
        ));
    }

    let covered: BTreeSet<&str> = added_notes
        .iter()
        .flat_map(|n| n.changes.keys().map(String::as_str))
        .collect();
    let pkg_names: BTreeSet<&str> = touched_versioned
        .iter()
        .chain(touched_unversioned.iter())
        .chain(cascade.next_versions.keys())
        .chain(added_notes.iter().flat_map(|n| n.changes.keys()))
        .map(String::as_str)
        .collect();
    if !pkg_names.is_empty() {
        let mut table = String::from(
            "| Package | Versioned | Coverage | Expected bump |\n| --- | --- | --- | --- |",
        );
        for name in pkg_names {
            let versioned = cfg.packages.get(name).is_some_and(|p| p.version.is_some());
            let touched = touched_versioned.iter().any(|p| p == name)
                || touched_unversioned.iter().any(|p| p == name);
            let coverage = match (versioned, covered.contains(name)) {
                (false, true) => "noted (internal)".to_owned(),
                (false, false) => "optional".to_owned(),
                (true, true) => "covered".to_owned(),
                (true, false) if cascade.updated_dependencies.contains_key(name) => {
                    "cascade".to_owned()
                }
                (true, false) if cascade.next_versions.contains_key(name) => cfg
                    .group_of(name)
                    .map(|(g, _)| format!("group ({g})"))
                    .unwrap_or_else(|| "cascade".to_owned()),
                (true, false) if touched => "missing".to_owned(),
                (true, false) => "untouched".to_owned(),
            };
            let bump = match (versioned, covered.contains(name)) {
                (false, true) => "folds into `### Internal`".to_owned(),
                (false, false) => "none".to_owned(),
                (true, _) => match (
                    base_versions.get(name),
                    cascade.next_versions.get(name),
                    cascade.levels.get(name),
                ) {
                    (Some(b), Some(n), Some(l)) => format!("`{b}` -> `{n}` (`{}`)", l.as_str()),
                    _ => "—".to_owned(),
                },
            };
            table.push_str(&format!(
                "\n| `{name}` | {} | {coverage} | {bump} |",
                if versioned { "yes" } else { "no" }
            ));
        }
        parts.push(table);
    }

    if !added_notes.is_empty() {
        let mut section = String::from("#### Notes in this PR");
        for note in added_notes {
            section.push_str(&format!(
                "\n- `{}` (`{}`): {}",
                note.name,
                note.kind.as_str(),
                note.summary.trim()
            ));
        }
        parts.push(section);
    }

    if !uncovered_versioned.is_empty() {
        let slug = suggested_note_slug(&pr.head.ref_name);
        let changes_arg = uncovered_versioned
            .iter()
            .map(|p| format!("{p}:patch"))
            .collect::<Vec<_>>()
            .join(",");
        let base_flag = if is_stacked {
            format!(" --base {}", pr.base.ref_name)
        } else {
            String::new()
        };
        parts.push(format!(
            "Add a release note for the uncovered versioned packages:\n\n```sh\nkazix note add --name {slug} --kind fix --summary \"Describe the change.\"{base_flag} --changes {changes_arg}\n```"
        ));
    }

    parts.join("\n\n")
}

fn suggested_note_slug(head_ref: &str) -> String {
    let raw = head_ref.rsplit('/').next().unwrap_or("");
    let slug: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(40)
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if is_valid_note_slug(&slug) {
        slug
    } else {
        "describe-change".to_owned()
    }
}

pub async fn handle_oidc_token_exchange(
    rt: &AppRuntime<'_>,
    authorization_header: &str,
    body_bytes: &[u8],
) -> Result<TokenExchangeResponse, AppError> {
    let bearer = authorization_header
        .trim()
        .strip_prefix("Bearer ")
        .or_else(|| authorization_header.trim().strip_prefix("bearer "))
        .ok_or_else(|| AppError::Unauthorized("missing Bearer OIDC token".to_owned()))?;

    let req: TokenExchangeRequest = if body_bytes.is_empty() {
        TokenExchangeRequest::default()
    } else {
        serde_json::from_slice(body_bytes)
            .map_err(|e| AppError::BadRequest(format!("invalid /token JSON body: {e}")))?
    };

    let keys = rt.jwks.fetch_jwks(&rt.env.jwks_url).await?;
    let claims = verify_oidc_jwt(bearer, &rt.env.oidc_audience, &keys, rt.now_secs)?;

    if let Some(requested_repo) = req.repository.as_deref()
        && requested_repo != claims.repository
    {
        return Err(AppError::Forbidden(format!(
            "requested repository {requested_repo} does not match OIDC claim {}",
            claims.repository
        )));
    }

    let (owner, repo) = split_repo_slug(&claims.repository)?;
    let app_jwt = mint_app_jwt(&rt.env.app_id, &rt.env.private_key_pem, rt.now_secs)?;
    let installation_id = rt
        .github
        .get_installation_for_repo(&app_jwt, owner, repo)
        .await?;

    let (read_token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "read" }),
        )
        .await?;

    let meta = rt
        .github
        .get_repo_metadata(&read_token, owner, repo)
        .await?;
    let app_policy =
        match load_repo_config(rt.github, &read_token, owner, repo, &meta.default_branch).await? {
            RepoConfigState::Absent => {
                return Err(AppError::Forbidden(format!(
                    "{} has no {CONFIG_PKL_PATH} on {}",
                    claims.repository, meta.default_branch
                )));
            }
            RepoConfigState::Parsed(cfg) => cfg.app,
        };

    if !app_policy.enabled || !app_policy.oidc_token {
        return Err(AppError::Forbidden(format!(
            "kazix-app OIDC token exchange is disabled in {}",
            claims.repository
        )));
    }

    if !ref_is_allowed(&app_policy, &claims.git_ref, &meta.default_branch) {
        return Err(AppError::Forbidden(format!(
            "ref `{}` is not permitted for OIDC token minting in {}",
            claims.git_ref, claims.repository
        )));
    }

    if !app_policy.allowed_workflows.is_empty() {
        let wf = claims
            .job_workflow_ref
            .as_deref()
            .or(claims.workflow_ref.as_deref())
            .ok_or_else(|| {
                AppError::Forbidden("OIDC token missing workflow_ref claim".to_owned())
            })?;
        let wf_without_ref = wf.split('@').next().unwrap_or(wf);
        let matched = app_policy.allowed_workflows.iter().any(|pat| {
            matches_glob(wf, pat)
                || matches_glob(wf_without_ref, pat)
                || wf_without_ref
                    .strip_prefix(&format!("{}/", claims.repository))
                    .is_some_and(|rel| matches_glob(rel, pat))
        });
        if !matched {
            return Err(AppError::Forbidden(format!(
                "workflow `{wf}` is not in app.allowedWorkflows"
            )));
        }
    }

    let (scoped_token, expires_at) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "write", "pull_requests": "write" }),
        )
        .await?;

    Ok(TokenExchangeResponse {
        token: scoped_token,
        expires_at,
        repository: claims.repository,
        git_ref: claims.git_ref,
    })
}

fn ref_is_allowed(app: &AppConfig, git_ref: &str, default_branch: &str) -> bool {
    if app.allowed_refs.is_empty() {
        return git_ref == format!("refs/heads/{default_branch}");
    }
    app.allowed_refs
        .iter()
        .any(|pat| matches_glob(git_ref, pat))
}
