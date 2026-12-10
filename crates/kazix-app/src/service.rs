//! File-gated webhook Release PR orchestration, stack-aware PR status checks, and Actions OIDC token exchange.

use std::collections::{BTreeMap, BTreeSet};

use indexmap::IndexMap;
use kazix_core::cascade::{CascadePlan, resolve_bumps};
use kazix_core::changelog::{compute_deterministic_release, is_unversioned_only_note};
use kazix_core::check::{ChangeStatus, ChangedFile, touched_packages};
use kazix_core::config::{
    AppConfig, BumpLevel, BumpTiming, Config, directory_of, matches_glob, parse_config,
};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, is_valid_note_slug, note_name_of, parse_note};
use kazix_core::versions::{package_version_owned, stronger_level};
use serde::{Deserialize, Serialize};

use crate::crypto::{mint_app_jwt, verify_oidc_jwt, verify_webhook_signature};
use crate::error::AppError;
use crate::github_api::{
    AppEnvConfig, CheckRunConclusion, CheckRunRequest, CompareFile, CreatePrRequest, GitHubClient,
    JwksProvider, TreeUpdateEntry,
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
    #[serde(default)]
    pub number: Option<u64>,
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
    pub title: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub user: Option<WebhookOwner>,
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
pub struct WebhookResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bumped_packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check_conclusion: Option<CheckRunConclusion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_action: Option<String>,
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
    PklWithoutJson,
    Parsed(Box<Config>),
}

fn skipped_webhook(status: &str, reason: &str) -> WebhookResponse {
    WebhookResponse {
        status: status.to_owned(),
        reason: Some(reason.to_owned()),
        pr_url: None,
        branch: None,
        bumped_packages: Vec::new(),
        check_conclusion: None,
        comment_action: None,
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
    if let Some(json_text) = github
        .get_file(token, owner, repo, git_ref, "kazix.json")
        .await?
    {
        let cfg = parse_config(&json_text)
            .map_err(|e| AppError::BadRequest(format!("invalid kazix.json: {e}")))?;
        return Ok(RepoConfigState::Parsed(Box::new(cfg)));
    }
    if github
        .get_file(token, owner, repo, git_ref, "kazix.pkl")
        .await?
        .is_some()
    {
        if let Some(fallback_json) = github
            .get_file(token, owner, repo, git_ref, ".kazix/config.json")
            .await?
        {
            let cfg = parse_config(&fallback_json)
                .map_err(|e| AppError::BadRequest(format!("invalid .kazix/config.json: {e}")))?;
            return Ok(RepoConfigState::Parsed(Box::new(cfg)));
        }
        return Ok(RepoConfigState::PklWithoutJson);
    }
    Ok(RepoConfigState::Absent)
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

pub async fn handle_push_webhook(
    rt: &AppRuntime<'_>,
    event: &str,
    signature_header: &str,
    raw_body: &[u8],
) -> Result<WebhookResponse, AppError> {
    verify_webhook_signature(&rt.env.webhook_secret, signature_header, raw_body)?;

    if event != "push" {
        return Ok(skipped_webhook(
            "ignored",
            &format!("event {event} is not handled"),
        ));
    }

    handle_push_payload(rt, raw_body).await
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

    let default_ref = format!("refs/heads/{}", payload.repository.default_branch);
    if payload.git_ref != default_ref {
        return Ok(skipped_webhook(
            "ignored",
            &format!(
                "push to {} is not default branch {}",
                payload.git_ref, payload.repository.default_branch
            ),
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

    let cfg = match load_repo_config(rt.github, &read_token, owner, repo, &payload.after).await? {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::PklWithoutJson => {
            return Ok(skipped_webhook(
                "skipped",
                "kazix.pkl without kazix.json requires Action/CLI release-pr evaluation",
            ));
        }
        RepoConfigState::Parsed(c) => c,
    };

    if !cfg.app.enabled || !cfg.app.webhook_release_pr {
        return Ok(skipped_webhook(
            "ignored",
            "app webhook automation is disabled",
        ));
    }

    let Some(base_commit) = rt
        .github
        .get_ref_commit(
            &read_token,
            owner,
            repo,
            &format!("heads/{}", payload.repository.default_branch),
        )
        .await?
    else {
        return Err(AppError::NotFound(
            "default branch ref not found".to_owned(),
        ));
    };

    let tree_entries = rt
        .github
        .list_tree(&read_token, owner, repo, &base_commit.tree_sha)
        .await?;
    let notes_dir = directory_of(&cfg.notes);
    let mut notes = Vec::new();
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
        let parsed = parse_note(&entry.path, name, &text, None)
            .map_err(|e| AppError::BadRequest(format!("unreadable note {}: {e}", entry.path)))?;
        notes.push(parsed);
    }

    if notes.is_empty() {
        return Ok(skipped_webhook("noop", "no pending kazix notes"));
    }

    let mut needed_paths: Vec<String> = Vec::new();
    for pkg in cfg.packages.values() {
        if let Some(ver) = &pkg.version {
            for vf in &ver.files {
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

    let mut file_cache: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in needed_paths {
        let contents = rt
            .github
            .get_file(&read_token, owner, repo, &payload.after, &path)
            .await?;
        file_cache.insert(path, contents);
    }

    let today = format_utc_date(rt.now_secs);
    let computed = compute_deterministic_release(
        &cfg,
        |p| file_cache.get(p).cloned().flatten(),
        &notes,
        &today,
    )
    .map_err(|errs| AppError::BadRequest(errs.join("; ")))?;

    if !computed.plan.has_release {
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

    let release_branch = format!("kazix-release/{}", payload.repository.default_branch);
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
            vec![base_commit.sha],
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
        .find_open_pr(
            &token,
            owner,
            repo,
            owner,
            &release_branch,
            &payload.repository.default_branch,
        )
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
                        base: &payload.repository.default_branch,
                        title: &computed.pr_title,
                        body: &computed.pr_body,
                    },
                )
                .await?
        }
    };

    let bumped_packages = computed
        .plan
        .packages
        .into_iter()
        .map(|p| p.package)
        .collect();

    Ok(WebhookResponse {
        status: "updated".to_owned(),
        reason: None,
        pr_url: Some(pr.url),
        branch: Some(release_branch),
        bumped_packages,
        check_conclusion: None,
        comment_action: None,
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

    let cfg = match load_repo_config(rt.github, &read_token, owner, repo, &pr.head.sha).await? {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::PklWithoutJson => {
            return Ok(skipped_webhook(
                "skipped",
                "kazix.pkl without .kazix/config.json requires Action/CLI evaluation",
            ));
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
            .find(|c| c.body.contains(PR_STATUS_COMMENT_MARKER));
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
        check_conclusion,
        comment_action,
    })
}

async fn evaluate_pull_request(
    github: &dyn GitHubClient,
    read_token: &str,
    cfg: &Config,
    payload: &PullRequestWebhookPayload,
) -> Result<PrEvaluation, AppError> {
    let owner = &payload.repository.owner.login;
    let repo = &payload.repository.name;
    let pr = &payload.pull_request;
    let is_stacked = pr.base.ref_name != payload.repository.default_branch;

    if cfg
        .branch_check
        .skip_branches
        .iter()
        .any(|glob| matches_glob(&pr.head.ref_name, glob))
    {
        let reason = format!(
            "branch `{}` matches `branchCheck.skipBranches`",
            pr.head.ref_name
        );
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Neutral,
            check_title: "Skipped by branchCheck.skipBranches".to_owned(),
            summary_markdown: format!(
                "### Kazix release notes: skipped\n\nThis pull request is skipped because {reason}."
            ),
            post_comment_if_absent: false,
            bumped_packages: Vec::new(),
            skip_reason: Some(reason),
        });
    }

    if let Some(user) = &pr.user
        && cfg
            .branch_check
            .skip_authors
            .iter()
            .any(|pat| pat == &user.login || matches_glob(&user.login, pat))
    {
        let reason = format!("author `{}` matches `branchCheck.skipAuthors`", user.login);
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Neutral,
            check_title: "Skipped by branchCheck.skipAuthors".to_owned(),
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
    let changed = convert_compare_files(&compare_files);
    let changed_paths: BTreeSet<&str> = changed.iter().map(|f| f.path.as_str()).collect();

    let mut version_file_paths: BTreeSet<String> = BTreeSet::new();
    for pkg in cfg.packages.values() {
        if let Some(ver) = &pkg.version {
            for vf in &ver.files {
                version_file_paths.insert(vf.path().to_owned());
            }
        }
    }

    let mut base_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut head_files: BTreeMap<String, Option<String>> = BTreeMap::new();
    for path in version_file_paths {
        let base_text = github
            .get_file(read_token, owner, repo, &pr.base.sha, &path)
            .await?;
        let head_text = if changed_paths.contains(path.as_str()) {
            github
                .get_file(read_token, owner, repo, &pr.head.sha, &path)
                .await?
        } else {
            base_text.clone()
        };
        base_files.insert(path.clone(), base_text);
        head_files.insert(path, head_text);
    }

    let mut added_notes: Vec<Note> = Vec::new();
    let mut deleted_note_names: Vec<String> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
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
    let adds_release_file = changed
        .iter()
        .any(|f| f.status != ChangeStatus::Deleted && f.path.starts_with(&releases_dir));
    let touches_changelog = changed.iter().any(|f| {
        cfg.packages
            .values()
            .any(|p| p.changelog.as_deref() == Some(f.path.as_str()))
    });
    let is_release_pr = adds_release_file || (!deleted_note_names.is_empty() && touches_changelog);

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

    let mut base_versions: IndexMap<String, String> = IndexMap::new();
    for (name, pkg) in &cfg.packages {
        if pkg.version.is_none() {
            continue;
        }
        match package_version_owned(cfg, name, |p| base_files.get(p).cloned().flatten()) {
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
            if ver_cfg.bump != BumpTiming::Branch {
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
    let stack_note = if is_stacked {
        let short_sha = &pr.base.sha[..pr.base.sha.len().min(7)];
        Some(format!(
            "> Stacked PR: diffed against base `{}` (`{short_sha}`), not `{}`.",
            pr.base.ref_name, payload.repository.default_branch
        ))
    } else {
        None
    };

    let ctx = PrRenderContext {
        cfg,
        pr,
        is_stacked,
        stack_note: stack_note.as_deref(),
        touched_versioned: &touched_versioned,
        touched_unversioned: &touched_unversioned,
        uncovered_versioned: &uncovered_versioned,
        added_notes: &added_notes,
        base_versions: &base_versions,
        cascade: &cascade,
        problems: &problems,
    };

    if !problems.is_empty() {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Failure,
            check_title: "Release note validation failed".to_owned(),
            summary_markdown: render_pr_summary(&ctx, PrSummaryState::Problems),
            post_comment_if_absent: true,
            bumped_packages,
            skip_reason: None,
        });
    }

    if is_release_pr && touched_versioned.is_empty() {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Success,
            check_title: "Release PR verified".to_owned(),
            summary_markdown: render_pr_summary(&ctx, PrSummaryState::ReleasePr),
            post_comment_if_absent: false,
            bumped_packages,
            skip_reason: None,
        });
    }

    if !uncovered_versioned.is_empty() {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Failure,
            check_title: format!(
                "Missing release note for: {}",
                uncovered_versioned.join(", ")
            ),
            summary_markdown: render_pr_summary(&ctx, PrSummaryState::Uncovered),
            post_comment_if_absent: true,
            bumped_packages,
            skip_reason: None,
        });
    }

    if !added_notes.is_empty() {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Success,
            check_title: "Release notes cover all touched versioned packages".to_owned(),
            summary_markdown: render_pr_summary(&ctx, PrSummaryState::Covered),
            post_comment_if_absent: true,
            bumped_packages,
            skip_reason: None,
        });
    }

    if !touched_unversioned.is_empty() {
        return Ok(PrEvaluation {
            conclusion: CheckRunConclusion::Neutral,
            check_title: "No release note required (unversioned packages only)".to_owned(),
            summary_markdown: render_pr_summary(&ctx, PrSummaryState::UnversionedOnly),
            post_comment_if_absent: false,
            bumped_packages,
            skip_reason: None,
        });
    }

    Ok(PrEvaluation {
        conclusion: CheckRunConclusion::Neutral,
        check_title: "No versioned packages changed".to_owned(),
        summary_markdown: render_pr_summary(&ctx, PrSummaryState::NoPackageChanges),
        post_comment_if_absent: false,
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
    if added_notes.is_empty() {
        return CascadePlan::default();
    }

    let versioned_notes: Vec<&Note> = added_notes
        .iter()
        .filter(|n| !is_unversioned_only_note(cfg, n))
        .collect();
    if versioned_notes.is_empty() {
        return CascadePlan::default();
    }

    let mut direct: IndexMap<String, BumpLevel> = IndexMap::new();
    if let Some(primary) = &cfg.release.package {
        let mut level = None;
        for note in added_notes {
            if let Some(&asked) = note.changes.get(primary) {
                level = Some(stronger_level(level, asked));
            }
        }
        direct.insert(primary.clone(), level.unwrap_or(BumpLevel::Patch));
    } else {
        for (name, pkg) in &cfg.packages {
            if pkg.version.is_none() {
                continue;
            }
            let mut level = None;
            for note in &versioned_notes {
                if let Some(&asked) = note.changes.get(name) {
                    level = Some(stronger_level(level, asked));
                }
            }
            if let Some(lvl) = level {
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

#[derive(Clone, Copy)]
enum PrSummaryState {
    Problems,
    ReleasePr,
    Uncovered,
    Covered,
    UnversionedOnly,
    NoPackageChanges,
}

struct PrRenderContext<'a> {
    cfg: &'a Config,
    pr: &'a WebhookPullRequest,
    is_stacked: bool,
    stack_note: Option<&'a str>,
    touched_versioned: &'a [String],
    touched_unversioned: &'a [String],
    uncovered_versioned: &'a [String],
    added_notes: &'a [Note],
    base_versions: &'a IndexMap<String, String>,
    cascade: &'a CascadePlan,
    problems: &'a [String],
}

fn render_pr_summary(ctx: &PrRenderContext<'_>, state: PrSummaryState) -> String {
    let mut parts: Vec<String> = Vec::new();
    match state {
        PrSummaryState::Problems => {
            parts.push("### Kazix release notes: validation failed".to_owned());
            let bullets = ctx
                .problems
                .iter()
                .map(|p| format!("- {p}"))
                .collect::<Vec<_>>()
                .join("\n");
            parts.push(bullets);
        }
        PrSummaryState::ReleasePr => {
            parts.push("### Kazix release notes: release PR".to_owned());
            parts.push("Release PR consumes pending notes and updates versions.".to_owned());
        }
        PrSummaryState::Uncovered => {
            parts.push("### Kazix release notes: action required".to_owned());
            let list = ctx
                .uncovered_versioned
                .iter()
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "Missing release note coverage for versioned packages: {list}."
            ));
        }
        PrSummaryState::Covered => {
            parts.push("### Kazix release notes: ready".to_owned());
            parts.push(
                "All touched versioned packages are covered by release notes in this PR."
                    .to_owned(),
            );
        }
        PrSummaryState::UnversionedOnly => {
            parts.push("### Kazix release notes: not required".to_owned());
            let list = ctx
                .touched_unversioned
                .iter()
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!(
                "Only unversioned packages changed ({list}); no release note is required."
            ));
        }
        PrSummaryState::NoPackageChanges => {
            parts.push("### Kazix release notes: not required".to_owned());
            parts.push("No versioned packages changed in this pull request.".to_owned());
        }
    }

    if let Some(note) = ctx.stack_note {
        parts.push(note.to_owned());
    }

    let table_rows = build_package_table_rows(ctx);
    if !table_rows.is_empty() {
        let mut table = String::from(
            "| Package | Versioned | Coverage | Expected bump |\n| --- | --- | --- | --- |",
        );
        for row in table_rows {
            table.push('\n');
            table.push_str(&row);
        }
        parts.push(table);
    }

    if !ctx.added_notes.is_empty() {
        let mut section = String::from("#### Notes in this PR");
        for note in ctx.added_notes {
            section.push_str(&format!(
                "\n- `{}` (`{}`): {}",
                note.name,
                note.kind.as_str(),
                note.summary.trim()
            ));
        }
        parts.push(section);
    }

    if !ctx.uncovered_versioned.is_empty() {
        let slug = suggested_note_slug(&ctx.pr.head.ref_name, &ctx.pr.title);
        let changes_arg = ctx
            .uncovered_versioned
            .iter()
            .map(|p| format!("{p}:patch"))
            .collect::<Vec<_>>()
            .join(",");
        let base_flag = if ctx.is_stacked {
            format!(" --base {}", ctx.pr.base.ref_name)
        } else {
            String::new()
        };
        parts.push(format!(
            "Add a release note for the uncovered versioned packages:\n\n```sh\nkazix note add --name {slug} --kind fix --summary \"Describe the change.\"{base_flag} --changes {changes_arg}\n```"
        ));
    }

    parts.join("\n\n")
}

fn build_package_table_rows(ctx: &PrRenderContext<'_>) -> Vec<String> {
    let mut pkg_names: BTreeSet<&str> = BTreeSet::new();
    for p in ctx.touched_versioned {
        pkg_names.insert(p.as_str());
    }
    for p in ctx.touched_unversioned {
        pkg_names.insert(p.as_str());
    }
    for p in ctx.cascade.next_versions.keys() {
        pkg_names.insert(p.as_str());
    }
    for note in ctx.added_notes {
        for p in note.changes.keys() {
            pkg_names.insert(p.as_str());
        }
    }

    let covered: BTreeSet<&str> = ctx
        .added_notes
        .iter()
        .flat_map(|n| n.changes.keys().map(String::as_str))
        .collect();

    let mut rows = Vec::with_capacity(pkg_names.len());
    for name in pkg_names {
        let versioned = ctx
            .cfg
            .packages
            .get(name)
            .is_some_and(|p| p.version.is_some());
        let is_touched = ctx.touched_versioned.iter().any(|p| p == name)
            || ctx.touched_unversioned.iter().any(|p| p == name);
        let coverage = if !versioned {
            if covered.contains(name) {
                "noted (internal)".to_owned()
            } else {
                "optional".to_owned()
            }
        } else if covered.contains(name) {
            "covered".to_owned()
        } else if let Some(deps) = ctx.cascade.updated_dependencies.get(name) {
            let via = deps
                .iter()
                .map(|d| format!("`{}@{}`", d.package, d.version))
                .collect::<Vec<_>>()
                .join(", ");
            format!("cascade ({via})")
        } else if is_touched {
            "missing".to_owned()
        } else {
            "untouched".to_owned()
        };

        let expected_bump = if !versioned {
            if covered.contains(name) {
                "folds into `### Internal`".to_owned()
            } else {
                "none".to_owned()
            }
        } else if let (Some(base), Some(next), Some(level)) = (
            ctx.base_versions.get(name),
            ctx.cascade.next_versions.get(name),
            ctx.cascade.levels.get(name),
        ) {
            format!("`{base}` -> `{next}` (`{}`)", level.as_str())
        } else {
            "—".to_owned()
        };

        rows.push(format!(
            "| `{name}` | {} | {coverage} | {expected_bump} |",
            if versioned { "yes" } else { "no" }
        ));
    }
    rows
}

fn suggested_note_slug(head_ref: &str, pr_title: &str) -> String {
    let raw = head_ref
        .rsplit('/')
        .next()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(pr_title);
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_owned();
    if is_valid_note_slug(&trimmed) {
        trimmed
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
    let app_policy = match load_repo_config(
        rt.github,
        &read_token,
        owner,
        repo,
        &meta.default_branch,
    )
    .await?
    {
        RepoConfigState::Absent => {
            return Err(AppError::Forbidden(format!(
                "{} has no kazix.json or kazix.pkl on {}",
                claims.repository, meta.default_branch
            )));
        }
        RepoConfigState::PklWithoutJson => {
            return Err(AppError::Forbidden(format!(
                "{} uses kazix.pkl without .kazix/config.json; commit canonical .kazix/config.json policy for OIDC token exchange",
                claims.repository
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
