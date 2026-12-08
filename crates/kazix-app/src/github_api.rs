//! Async GitHub REST/Git Data API and JWKS client traits plus Cloudflare Worker `Fetch` implementation.

use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::crypto::JwkKey;
use crate::error::AppError;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + 'a>>;

pub const GITHUB_JWKS_URL: &str = "https://token.actions.githubusercontent.com/.well-known/jwks";

#[derive(Debug, Clone)]
pub struct AppEnvConfig {
    pub app_id: String,
    pub webhook_secret: String,
    pub private_key_pem: String,
    pub oidc_audience: String,
    pub jwks_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoTreeEntry {
    pub path: String,
    pub mode: String,
    pub sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitInfo {
    pub sha: String,
    pub tree_sha: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeUpdateEntry {
    pub path: String,
    pub mode: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub number: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoMetadata {
    pub default_branch: String,
}

#[derive(Debug, Clone)]
pub struct CreatePrRequest<'a> {
    pub head: &'a str,
    pub base: &'a str,
    pub title: &'a str,
    pub body: &'a str,
}

pub trait JwksProvider {
    fn fetch_jwks(&self, url: &str) -> BoxFuture<'_, Vec<JwkKey>>;
}

pub trait GitHubClient {
    fn get_installation_for_repo(
        &self,
        app_jwt: &str,
        owner: &str,
        repo: &str,
    ) -> BoxFuture<'_, u64>;

    fn create_installation_token(
        &self,
        app_jwt: &str,
        installation_id: u64,
        repo_name: &str,
        permissions: serde_json::Value,
    ) -> BoxFuture<'_, (String, String)>;

    fn get_repo_metadata(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
    ) -> BoxFuture<'_, RepoMetadata>;

    fn get_file(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        git_ref: &str,
        path: &str,
    ) -> BoxFuture<'_, Option<String>>;

    fn list_tree(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tree_sha: &str,
    ) -> BoxFuture<'_, Vec<RepoTreeEntry>>;

    fn get_ref_commit(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        git_ref: &str,
    ) -> BoxFuture<'_, Option<GitCommitInfo>>;

    fn create_blob(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        content: &str,
    ) -> BoxFuture<'_, String>;

    fn create_tree(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        base_tree: &str,
        entries: Vec<TreeUpdateEntry>,
    ) -> BoxFuture<'_, String>;

    fn create_commit(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        message: &str,
        tree_sha: &str,
        parents: Vec<String>,
    ) -> BoxFuture<'_, String>;

    fn upsert_branch_ref(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        branch: &str,
        sha: &str,
        exists: bool,
    ) -> BoxFuture<'_, ()>;

    fn find_open_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Option<PullRequestInfo>>;

    fn create_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        pr: CreatePrRequest<'_>,
    ) -> BoxFuture<'_, PullRequestInfo>;

    fn update_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        number: u64,
        title: &str,
        body: &str,
    ) -> BoxFuture<'_, PullRequestInfo>;
}

#[cfg(target_arch = "wasm32")]
pub struct WorkerHttpClient {
    api_base: String,
}

#[cfg(target_arch = "wasm32")]
impl Default for WorkerHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_arch = "wasm32")]
impl WorkerHttpClient {
    pub fn new() -> Self {
        Self {
            api_base: "https://api.github.com".to_owned(),
        }
    }

    async fn github_request<B: Serialize, R: for<'de> Deserialize<'de>>(
        &self,
        method: worker::Method,
        path: &str,
        bearer: Option<&str>,
        accept: &str,
        body: Option<&B>,
    ) -> Result<(u16, Option<R>), AppError> {
        let headers = worker::Headers::new();
        headers
            .set("User-Agent", "kazix-app/0.1")
            .map_err(|e| AppError::Internal(e.to_string()))?;
        headers
            .set("Accept", accept)
            .map_err(|e| AppError::Internal(e.to_string()))?;
        headers
            .set("X-GitHub-Api-Version", "2022-11-28")
            .map_err(|e| AppError::Internal(e.to_string()))?;
        if let Some(tok) = bearer {
            headers
                .set("Authorization", &format!("Bearer {tok}"))
                .map_err(|e| AppError::Internal(e.to_string()))?;
        }
        let mut init = worker::RequestInit::new();
        init.with_method(method).with_headers(headers);
        if let Some(payload) = body {
            let serialized = serde_json::to_string(payload)
                .map_err(|e| AppError::Internal(format!("JSON encode error: {e}")))?;
            init.headers
                .set("Content-Type", "application/json")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            init.with_body(Some(worker::wasm_bindgen::JsValue::from_str(&serialized)));
        }

        let url = if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else {
            format!("{}{path}", self.api_base)
        };
        let req = worker::Request::new_with_init(&url, &init)
            .map_err(|e| AppError::Internal(format!("request build failed: {e}")))?;
        let mut resp = worker::Fetch::Request(req)
            .send()
            .await
            .map_err(|e| AppError::Upstream(format!("fetch failed: {e}")))?;
        let status = resp.status_code();
        if status == 404 {
            return Ok((status, None));
        }
        let text = resp
            .text()
            .await
            .map_err(|e| AppError::Upstream(format!("failed reading response body: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(AppError::Upstream(format!(
                "GitHub API {path} returned {status}: {text}"
            )));
        }
        let parsed: R = serde_json::from_str(&text).map_err(|e| {
            AppError::Upstream(format!("failed decoding response JSON for {path}: {e}"))
        })?;
        Ok((status, Some(parsed)))
    }
}

#[cfg(target_arch = "wasm32")]
impl JwksProvider for WorkerHttpClient {
    fn fetch_jwks(&self, url: &str) -> BoxFuture<'_, Vec<JwkKey>> {
        let target = url.to_owned();
        Box::pin(async move {
            #[derive(Deserialize)]
            struct JwksDoc {
                keys: Vec<JwkKey>,
            }
            let (_, doc): (u16, Option<JwksDoc>) = self
                .github_request::<(), JwksDoc>(
                    worker::Method::Get,
                    &target,
                    None,
                    "application/json",
                    None,
                )
                .await?;
            Ok(doc.map(|d| d.keys).unwrap_or_default())
        })
    }
}

#[cfg(target_arch = "wasm32")]
impl GitHubClient for WorkerHttpClient {
    fn get_installation_for_repo(
        &self,
        app_jwt: &str,
        owner: &str,
        repo: &str,
    ) -> BoxFuture<'_, u64> {
        let jwt = app_jwt.to_owned();
        let path = format!("/repos/{owner}/{repo}/installation");
        Box::pin(async move {
            #[derive(Deserialize)]
            struct Inst {
                id: u64,
            }
            let (_, parsed): (u16, Option<Inst>) = self
                .github_request::<(), Inst>(
                    worker::Method::Get,
                    &path,
                    Some(&jwt),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            parsed.map(|i| i.id).ok_or_else(|| {
                AppError::Forbidden(format!("GitHub App is not installed on {path}"))
            })
        })
    }

    fn create_installation_token(
        &self,
        app_jwt: &str,
        installation_id: u64,
        repo_name: &str,
        permissions: serde_json::Value,
    ) -> BoxFuture<'_, (String, String)> {
        let jwt = app_jwt.to_owned();
        let path = format!("/app/installations/{installation_id}/access_tokens");
        let payload = serde_json::json!({
            "repositories": [repo_name],
            "permissions": permissions,
        });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct TokenResp {
                token: String,
                expires_at: String,
            }
            let (_, parsed): (u16, Option<TokenResp>) = self
                .github_request(
                    worker::Method::Post,
                    &path,
                    Some(&jwt),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            let tok = parsed.ok_or_else(|| {
                AppError::Upstream("empty installation token response".to_owned())
            })?;
            Ok((tok.token, tok.expires_at))
        })
    }

    fn get_repo_metadata(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
    ) -> BoxFuture<'_, RepoMetadata> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}");
        Box::pin(async move {
            let (_, parsed): (u16, Option<RepoMetadata>) = self
                .github_request::<(), RepoMetadata>(
                    worker::Method::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            parsed.ok_or_else(|| AppError::NotFound(format!("repository {path} not found")))
        })
    }

    fn get_file(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        git_ref: &str,
        file_path: &str,
    ) -> BoxFuture<'_, Option<String>> {
        let tok = token.to_owned();
        let encoded_path: String = file_path
            .split('/')
            .map(|seg| urlencoding::encode(seg).into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let encoded_ref = urlencoding::encode(git_ref);
        let path = format!("/repos/{owner}/{repo}/contents/{encoded_path}?ref={encoded_ref}");
        Box::pin(async move {
            let headers = worker::Headers::new();
            headers
                .set("User-Agent", "kazix-app/0.1")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            headers
                .set("Accept", "application/vnd.github.raw+json")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            headers
                .set("X-GitHub-Api-Version", "2022-11-28")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            headers
                .set("Authorization", &format!("Bearer {tok}"))
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let mut init = worker::RequestInit::new();
            init.with_method(worker::Method::Get).with_headers(headers);
            let url = format!("{}{path}", self.api_base);
            let req = worker::Request::new_with_init(&url, &init)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            let mut resp = worker::Fetch::Request(req)
                .send()
                .await
                .map_err(|e| AppError::Upstream(e.to_string()))?;
            let status = resp.status_code();
            if status == 404 {
                return Ok(None);
            }
            let text = resp
                .text()
                .await
                .map_err(|e| AppError::Upstream(e.to_string()))?;
            if !(200..300).contains(&status) {
                return Err(AppError::Upstream(format!(
                    "GitHub API {path} returned {status}: {text}"
                )));
            }
            Ok(Some(text))
        })
    }

    fn list_tree(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tree_sha: &str,
    ) -> BoxFuture<'_, Vec<RepoTreeEntry>> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/trees/{tree_sha}?recursive=1");
        Box::pin(async move {
            #[derive(Deserialize)]
            struct TreeResp {
                tree: Vec<TreeItem>,
                #[serde(default)]
                truncated: bool,
            }
            #[derive(Deserialize)]
            struct TreeItem {
                path: String,
                mode: String,
                sha: String,
                #[serde(rename = "type")]
                kind: String,
            }
            let (_, parsed): (u16, Option<TreeResp>) = self
                .github_request::<(), TreeResp>(
                    worker::Method::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            if parsed.as_ref().is_some_and(|t| t.truncated) {
                return Err(AppError::Upstream(
                    "repository git tree response was truncated".to_owned(),
                ));
            }
            Ok(parsed
                .map(|t| {
                    t.tree
                        .into_iter()
                        .filter(|e| e.kind == "blob")
                        .map(|e| RepoTreeEntry {
                            path: e.path,
                            mode: e.mode,
                            sha: e.sha,
                        })
                        .collect()
                })
                .unwrap_or_default())
        })
    }

    fn get_ref_commit(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        git_ref: &str,
    ) -> BoxFuture<'_, Option<GitCommitInfo>> {
        let tok = token.to_owned();
        let ref_path = format!("/repos/{owner}/{repo}/git/ref/{git_ref}");
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        Box::pin(async move {
            #[derive(Deserialize)]
            struct RefObj {
                object: GitObj,
            }
            #[derive(Deserialize)]
            struct GitObj {
                sha: String,
            }
            #[derive(Deserialize)]
            struct CommitObj {
                sha: String,
                tree: TreeRef,
            }
            #[derive(Deserialize)]
            struct TreeRef {
                sha: String,
            }
            let (_, ref_resp): (u16, Option<RefObj>) = self
                .github_request::<(), RefObj>(
                    worker::Method::Get,
                    &ref_path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            let Some(ref_obj) = ref_resp else {
                return Ok(None);
            };
            let commit_path = format!("/repos/{owner}/{repo}/git/commits/{}", ref_obj.object.sha);
            let (_, commit): (u16, Option<CommitObj>) = self
                .github_request::<(), CommitObj>(
                    worker::Method::Get,
                    &commit_path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            Ok(commit.map(|c| GitCommitInfo {
                sha: c.sha,
                tree_sha: c.tree.sha,
            }))
        })
    }

    fn create_blob(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        content: &str,
    ) -> BoxFuture<'_, String> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/blobs");
        let payload = serde_json::json!({ "content": content, "encoding": "utf-8" });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct ShaResp {
                sha: String,
            }
            let (_, resp): (u16, Option<ShaResp>) = self
                .github_request(
                    worker::Method::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            resp.map(|r| r.sha)
                .ok_or_else(|| AppError::Upstream("create blob returned empty".to_owned()))
        })
    }

    fn create_tree(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        base_tree: &str,
        entries: Vec<TreeUpdateEntry>,
    ) -> BoxFuture<'_, String> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/trees");
        let payload = serde_json::json!({ "base_tree": base_tree, "tree": entries });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct ShaResp {
                sha: String,
            }
            let (_, resp): (u16, Option<ShaResp>) = self
                .github_request(
                    worker::Method::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            resp.map(|r| r.sha)
                .ok_or_else(|| AppError::Upstream("create tree returned empty".to_owned()))
        })
    }

    fn create_commit(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        message: &str,
        tree_sha: &str,
        parents: Vec<String>,
    ) -> BoxFuture<'_, String> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/commits");
        let payload = serde_json::json!({
            "message": message,
            "tree": tree_sha,
            "parents": parents,
        });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct ShaResp {
                sha: String,
            }
            let (_, resp): (u16, Option<ShaResp>) = self
                .github_request(
                    worker::Method::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            resp.map(|r| r.sha)
                .ok_or_else(|| AppError::Upstream("create commit returned empty".to_owned()))
        })
    }

    fn upsert_branch_ref(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        branch: &str,
        sha: &str,
        exists: bool,
    ) -> BoxFuture<'_, ()> {
        let tok = token.to_owned();
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        let branch = branch.to_owned();
        let sha = sha.to_owned();
        Box::pin(async move {
            if exists {
                let path = format!("/repos/{owner}/{repo}/git/refs/heads/{branch}");
                let payload = serde_json::json!({ "sha": sha, "force": true });
                let _: (u16, Option<serde_json::Value>) = self
                    .github_request(
                        worker::Method::Patch,
                        &path,
                        Some(&tok),
                        "application/vnd.github+json",
                        Some(&payload),
                    )
                    .await?;
            } else {
                let path = format!("/repos/{owner}/{repo}/git/refs");
                let payload = serde_json::json!({
                    "ref": format!("refs/heads/{branch}"),
                    "sha": sha,
                });
                let _: (u16, Option<serde_json::Value>) = self
                    .github_request(
                        worker::Method::Post,
                        &path,
                        Some(&tok),
                        "application/vnd.github+json",
                        Some(&payload),
                    )
                    .await?;
            }
            Ok(())
        })
    }

    fn find_open_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Option<PullRequestInfo>> {
        let tok = token.to_owned();
        let path = format!(
            "/repos/{owner}/{repo}/pulls?state=open&head={head_owner}:{head_branch}&base={base}"
        );
        Box::pin(async move {
            #[derive(Deserialize)]
            struct PrItem {
                number: u64,
                html_url: String,
            }
            let (_, parsed): (u16, Option<Vec<PrItem>>) = self
                .github_request::<(), Vec<PrItem>>(
                    worker::Method::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            Ok(parsed.and_then(|v| {
                v.into_iter().next().map(|p| PullRequestInfo {
                    number: p.number,
                    url: p.html_url,
                })
            }))
        })
    }

    fn create_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        pr: CreatePrRequest<'_>,
    ) -> BoxFuture<'_, PullRequestInfo> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/pulls");
        let payload = serde_json::json!({
            "head": pr.head,
            "base": pr.base,
            "title": pr.title,
            "body": pr.body,
        });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct PrItem {
                number: u64,
                html_url: String,
            }
            let (_, parsed): (u16, Option<PrItem>) = self
                .github_request(
                    worker::Method::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            parsed
                .map(|p| PullRequestInfo {
                    number: p.number,
                    url: p.html_url,
                })
                .ok_or_else(|| AppError::Upstream("create PR returned empty".to_owned()))
        })
    }

    fn update_pr(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        number: u64,
        title: &str,
        body: &str,
    ) -> BoxFuture<'_, PullRequestInfo> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/pulls/{number}");
        let payload = serde_json::json!({ "title": title, "body": body });
        Box::pin(async move {
            #[derive(Deserialize)]
            struct PrItem {
                number: u64,
                html_url: String,
            }
            let (_, parsed): (u16, Option<PrItem>) = self
                .github_request(
                    worker::Method::Patch,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            parsed
                .map(|p| PullRequestInfo {
                    number: p.number,
                    url: p.html_url,
                })
                .ok_or_else(|| AppError::Upstream("update PR returned empty".to_owned()))
        })
    }
}
