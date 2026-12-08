//! File-gated webhook Release PR orchestration and Actions OIDC token exchange.

use std::collections::BTreeMap;

use kazix_core::changelog::compute_deterministic_release;
use kazix_core::config::{AppConfig, Config, directory_of, matches_glob, parse_config};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{note_name_of, parse_note};
use serde::{Deserialize, Serialize};

use crate::crypto::{mint_app_jwt, verify_oidc_jwt, verify_webhook_signature};
use crate::error::AppError;
use crate::github_api::{
    AppEnvConfig, CreatePrRequest, GitHubClient, JwksProvider, TreeUpdateEntry,
};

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
    PklOnly { app: AppConfig },
    Parsed(Box<Config>),
}

fn skipped_webhook(status: &str, reason: &str) -> WebhookResponse {
    WebhookResponse {
        status: status.to_owned(),
        reason: Some(reason.to_owned()),
        pr_url: None,
        branch: None,
        bumped_packages: Vec::new(),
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
    if let Some(pkl_text) = github
        .get_file(token, owner, repo, git_ref, "kazix.pkl")
        .await?
    {
        if let Some(fallback_json) = github
            .get_file(token, owner, repo, git_ref, ".kazix/config.json")
            .await?
        {
            let cfg = parse_config(&fallback_json)
                .map_err(|e| AppError::BadRequest(format!("invalid .kazix/config.json: {e}")))?;
            return Ok(RepoConfigState::Parsed(Box::new(cfg)));
        }
        return Ok(RepoConfigState::PklOnly {
            app: parse_pkl_app_policy(&pkl_text),
        });
    }
    Ok(RepoConfigState::Absent)
}

fn parse_pkl_app_policy(pkl_text: &str) -> AppConfig {
    let mut app = AppConfig::default();
    let mut in_app_block = false;
    for raw in pkl_text.lines() {
        let line = raw.trim();
        if line.starts_with("app") && line.contains('{') {
            in_app_block = true;
            continue;
        }
        if in_app_block && line == "}" {
            in_app_block = false;
            continue;
        }
        if !in_app_block {
            continue;
        }
        if let Some(val) = line
            .strip_prefix("enabled")
            .and_then(|r| r.trim().strip_prefix('='))
        {
            if val.trim() == "false" {
                app.enabled = false;
            }
        } else if let Some(val) = line
            .strip_prefix("oidcToken")
            .and_then(|r| r.trim().strip_prefix('='))
        {
            if val.trim() == "false" {
                app.oidc_token = false;
            }
        } else if let Some(val) = line
            .strip_prefix("webhookReleasePr")
            .and_then(|r| r.trim().strip_prefix('='))
            && val.trim() == "false"
        {
            app.webhook_release_pr = false;
        }
    }
    app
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
    let installation_id = match payload.installation {
        Some(inst) => inst.id,
        None => {
            rt.github
                .get_installation_for_repo(&app_jwt, owner, repo)
                .await?
        }
    };

    let (token, _) = rt
        .github
        .create_installation_token(
            &app_jwt,
            installation_id,
            repo,
            serde_json::json!({ "contents": "write", "pull_requests": "write" }),
        )
        .await?;

    let cfg = match load_repo_config(rt.github, &token, owner, repo, &payload.after).await? {
        RepoConfigState::Absent => {
            return Ok(skipped_webhook("ignored", "repository has no kazix config"));
        }
        RepoConfigState::PklOnly { app } => {
            if !app.enabled || !app.webhook_release_pr {
                return Ok(skipped_webhook("ignored", "app automation is disabled"));
            }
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
            &token,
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
        .list_tree(&token, owner, repo, &base_commit.tree_sha)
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
            .get_file(&token, owner, repo, &payload.after, &entry.path)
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
            .get_file(&token, owner, repo, &payload.after, &path)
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
    })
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

    // Mint a short-lived read token first to inspect default-branch policy safely.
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
                    "{} has no kazix.json or kazix.pkl on {}",
                    claims.repository, meta.default_branch
                )));
            }
            RepoConfigState::PklOnly { app } => app,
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
        return git_ref == format!("refs/heads/{default_branch}")
            || matches_glob(git_ref, "refs/tags/v*");
    }
    app.allowed_refs
        .iter()
        .any(|pat| matches_glob(git_ref, pat))
}
