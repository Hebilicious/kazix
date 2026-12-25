//! Async GitHub REST/Git Data API and JWKS client traits plus transport-backed and Cloudflare Worker implementations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use indexmap::IndexMap;
use kazix_core::config::{CommitTypeRule, Config};
use kazix_core::conventional::{CommitRecord, parse_conventional_commit_with_rules};
use serde::{Deserialize, Serialize};

use crate::crypto::JwkKey;
use crate::error::AppError;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, AppError>> + 'a>>;

pub const GITHUB_JWKS_URL: &str = "https://token.actions.githubusercontent.com/.well-known/jwks";
const FALLBACK_NOTES_DIR: &str = ".kazix/notes";
const GRAPHQL_PAGE_SIZE: usize = 100;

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
pub struct MergedPullRequestInfo {
    pub number: u64,
    pub head_ref: String,
    pub base_ref: String,
    pub base_sha: String,
    pub merge_commit_sha: String,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompareFile {
    pub filename: String,
    pub status: String,
    #[serde(default)]
    pub previous_filename: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueComment {
    pub id: u64,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub is_bot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckRunConclusion {
    Success,
    Neutral,
    Failure,
}

impl CheckRunConclusion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Neutral => "neutral",
            Self::Failure => "failure",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRunRequest<'a> {
    pub name: &'a str,
    pub head_sha: &'a str,
    pub conclusion: CheckRunConclusion,
    pub title: &'a str,
    pub summary: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRunInfo {
    pub id: u64,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateReleaseRequest<'a> {
    pub tag_name: &'a str,
    pub target_commitish: &'a str,
    pub name: &'a str,
    pub body: &'a str,
    pub draft: bool,
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubReleaseInfo {
    pub id: u64,
    pub tag_name: String,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub draft: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Patch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub trait HttpTransport {
    fn send<'a>(
        &'a self,
        method: HttpMethod,
        url: &'a str,
        bearer: Option<&'a str>,
        accept: &'a str,
        json_body: Option<String>,
    ) -> BoxFuture<'a, HttpResponse>;
}

pub trait JwksProvider {
    fn fetch_jwks(&self, url: &str) -> BoxFuture<'_, Vec<JwkKey>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackagePathFilter {
    pub path: Option<String>,
    pub exact_synthetic: Option<String>,
    pub excluded_changelog: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageCommitQuery {
    pub package: String,
    pub cutoff: Option<String>,
    pub filters: Vec<PackagePathFilter>,
}

fn has_glob_meta(segment: &str) -> bool {
    segment.contains(['*', '?', '[', ']', '{', '}'])
}

fn literal_dir_prefix(glob: &str) -> Option<String> {
    let trimmed = glob.trim_start_matches("./").trim_end_matches('/');
    let mut parts = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty() || has_glob_meta(seg) {
            break;
        }
        parts.push(seg);
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn glob_could_overlap_prefix(raw_glob: &str, prefix: &str) -> bool {
    let clean = raw_glob
        .trim_start_matches('!')
        .trim_start_matches("./")
        .trim_end_matches('/');
    if clean == "**" || clean.is_empty() {
        return false;
    }
    let slash_prefix = format!("{prefix}/");
    match literal_dir_prefix(clean) {
        Some(other_prefix) => {
            if other_prefix == prefix || other_prefix.starts_with(&slash_prefix) {
                return true;
            }
            has_glob_meta(clean) && prefix.starts_with(&format!("{other_prefix}/"))
        }
        None => has_glob_meta(clean),
    }
}

fn path_entry_overlaps_prefix(entry: &str, prefix: &str) -> bool {
    let clean = entry.trim_start_matches("./").trim_end_matches('/');
    if clean.is_empty() || clean == "**" {
        return true;
    }
    if has_glob_meta(clean) {
        return glob_could_overlap_prefix(clean, prefix);
    }
    clean == prefix
        || clean.starts_with(&format!("{prefix}/"))
        || prefix.starts_with(&format!("{clean}/"))
}

fn is_exclusive_prefix(config: &Config, pkg_name: &str, prefix: &str) -> bool {
    let probe = format!("{prefix}/__kazix_path_match__");
    if config.package_of(&probe) != Some(pkg_name) {
        return false;
    }
    for (other_name, other_cfg) in &config.packages {
        if other_name == pkg_name {
            continue;
        }
        if other_cfg
            .paths
            .iter()
            .any(|glob| glob_could_overlap_prefix(glob, prefix))
        {
            return false;
        }
    }
    if path_entry_overlaps_prefix(&config.notes, prefix)
        || path_entry_overlaps_prefix(&config.releases, prefix)
        || config
            .release
            .modules
            .as_deref()
            .is_some_and(|modules| path_entry_overlaps_prefix(modules, prefix))
        || config
            .derived
            .iter()
            .any(|derived| path_entry_overlaps_prefix(derived, prefix))
    {
        return false;
    }
    true
}

pub fn build_package_commit_query(
    config: &Config,
    pkg_name: &str,
    cutoff: Option<String>,
) -> PackageCommitQuery {
    let pkg_cfg = config.packages.get(pkg_name);
    let paths = pkg_cfg.map(|p| p.paths.as_slice()).unwrap_or(&[]);
    let pkg_changelog = pkg_cfg
        .and_then(|p| p.changelog.as_deref())
        .map(|c| c.trim_start_matches("./"));
    let has_negation = paths.iter().any(|g| g.starts_with('!'));
    let mut filters = Vec::new();
    let mut has_root = false;

    for raw in paths {
        if raw.starts_with('!') {
            continue;
        }
        let clean = raw.trim_start_matches("./");
        if clean == "**" || clean.is_empty() {
            has_root = true;
            break;
        }
        if let Some(prefix) = clean.strip_suffix("/**") {
            let prefix = prefix.trim_end_matches('/');
            if !prefix.is_empty() && !has_glob_meta(prefix) {
                let exclusive = !has_negation && is_exclusive_prefix(config, pkg_name, prefix);
                let exact_synthetic = exclusive.then(|| format!("{prefix}/__kazix_path_match__"));
                let excluded_changelog = if exclusive {
                    pkg_changelog
                        .filter(|c| *c == prefix || c.starts_with(&format!("{prefix}/")))
                        .map(str::to_owned)
                } else {
                    None
                };
                filters.push(PackagePathFilter {
                    path: Some(prefix.to_owned()),
                    exact_synthetic,
                    excluded_changelog,
                });
                continue;
            }
        }
        match literal_dir_prefix(clean) {
            Some(prefix) => filters.push(PackagePathFilter {
                path: Some(prefix),
                exact_synthetic: None,
                excluded_changelog: None,
            }),
            None => {
                has_root = true;
                break;
            }
        }
    }

    if has_root || filters.is_empty() {
        return PackageCommitQuery {
            package: pkg_name.to_owned(),
            cutoff,
            filters: vec![PackagePathFilter {
                path: None,
                exact_synthetic: None,
                excluded_changelog: None,
            }],
        };
    }

    let mut deduped: Vec<PackagePathFilter> = Vec::new();
    for filter in filters {
        if let Some(existing) = deduped.iter_mut().find(|e| e.path == filter.path) {
            if filter.exact_synthetic.is_none() {
                existing.exact_synthetic = None;
                existing.excluded_changelog = None;
            } else if existing.exact_synthetic.is_some() && existing.excluded_changelog.is_none() {
                existing.excluded_changelog = filter.excluded_changelog;
            }
        } else {
            deduped.push(filter);
        }
    }

    PackageCommitQuery {
        package: pkg_name.to_owned(),
        cutoff,
        filters: deduped,
    }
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

    fn list_recent_merged_prs(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Vec<MergedPullRequestInfo>>;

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

    fn compare_commits(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        base: &str,
        head: &str,
    ) -> BoxFuture<'_, Vec<CompareFile>>;

    fn list_issue_comments(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        issue_number: u64,
    ) -> BoxFuture<'_, Vec<IssueComment>>;

    fn create_issue_comment(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        issue_number: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment>;

    fn update_issue_comment(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        comment_id: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment>;

    fn create_check_run(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        check: CheckRunRequest<'_>,
    ) -> BoxFuture<'_, CheckRunInfo>;

    fn create_tag_ref(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tag: &str,
        sha: &str,
    ) -> BoxFuture<'_, bool>;

    fn get_release_by_tag(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tag: &str,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>>;

    fn create_release(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        release: CreateReleaseRequest<'_>,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>>;

    fn list_tags(&self, token: &str, owner: &str, repo: &str) -> BoxFuture<'_, Vec<String>>;

    fn list_package_commits(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_ref: &str,
        queries: &[PackageCommitQuery],
        commit_types: &IndexMap<String, CommitTypeRule>,
    ) -> BoxFuture<'_, IndexMap<String, Vec<CommitRecord>>>;
}

pub struct GitHubRestClient<T> {
    api_base: String,
    transport: T,
}

#[derive(Deserialize)]
struct GitTreeResponse {
    tree: Vec<GitTreeItem>,
    #[serde(default)]
    truncated: bool,
}

#[derive(Deserialize)]
struct GitTreeItem {
    path: String,
    mode: String,
    sha: String,
    #[serde(rename = "type")]
    kind: String,
}

fn encode_path_segments(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(|seg| urlencoding::encode(seg).into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

struct HistoryPageRequest<'a> {
    owner: &'a str,
    repo: &'a str,
    expr: &'a str,
    path: Option<&'a str>,
    cursor: &'a str,
    node_fields: &'a str,
}

impl<T: HttpTransport> GitHubRestClient<T> {
    pub fn with_transport(transport: T) -> Self {
        Self {
            api_base: "https://api.github.com".to_owned(),
            transport,
        }
    }

    fn resolve_url(&self, path: &str) -> String {
        if path.starts_with("http://") || path.starts_with("https://") {
            path.to_owned()
        } else {
            format!("{}{path}", self.api_base)
        }
    }

    async fn send_checked(
        &self,
        method: HttpMethod,
        path: &str,
        bearer: Option<&str>,
        accept: &str,
        json_body: Option<String>,
    ) -> Result<Option<String>, AppError> {
        let url = self.resolve_url(path);
        let resp = self
            .transport
            .send(method, &url, bearer, accept, json_body)
            .await?;
        if resp.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(AppError::Upstream(format!(
                "GitHub API {path} returned {}: {}",
                resp.status, resp.body
            )));
        }
        Ok(Some(resp.body))
    }

    async fn github_request<B: Serialize, R: for<'de> Deserialize<'de>>(
        &self,
        method: HttpMethod,
        path: &str,
        bearer: Option<&str>,
        accept: &str,
        body: Option<&B>,
    ) -> Result<(u16, Option<R>), AppError> {
        let json_body = match body {
            Some(payload) => Some(
                serde_json::to_string(payload)
                    .map_err(|e| AppError::Internal(format!("JSON encode error: {e}")))?,
            ),
            None => None,
        };
        let Some(raw) = self
            .send_checked(method, path, bearer, accept, json_body)
            .await?
        else {
            return Ok((404, None));
        };
        let parsed: R = serde_json::from_str(&raw).map_err(|e| {
            AppError::Upstream(format!("failed decoding response JSON for {path}: {e}"))
        })?;
        Ok((200, Some(parsed)))
    }

    async fn post_idempotent<B: Serialize>(
        &self,
        path: &str,
        bearer: &str,
        payload: &B,
    ) -> Result<Option<String>, AppError> {
        let json_body = serde_json::to_string(payload)
            .map_err(|e| AppError::Internal(format!("JSON encode error: {e}")))?;
        let url = self.resolve_url(path);
        let resp = self
            .transport
            .send(
                HttpMethod::Post,
                &url,
                Some(bearer),
                "application/vnd.github+json",
                Some(json_body),
            )
            .await?;
        if resp.status == 422 && resp.body.to_ascii_lowercase().contains("already") {
            return Ok(None);
        }
        if !(200..300).contains(&resp.status) {
            return Err(AppError::Upstream(format!(
                "GitHub API {path} returned {}: {}",
                resp.status, resp.body
            )));
        }
        Ok(Some(resp.body))
    }

    async fn fetch_git_tree(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tree_sha: &str,
        recursive: bool,
    ) -> Result<Option<GitTreeResponse>, AppError> {
        let encoded_sha = urlencoding::encode(tree_sha);
        let path = if recursive {
            format!("/repos/{owner}/{repo}/git/trees/{encoded_sha}?recursive=1")
        } else {
            format!("/repos/{owner}/{repo}/git/trees/{encoded_sha}")
        };
        let (_, parsed): (u16, Option<GitTreeResponse>) = self
            .github_request::<(), GitTreeResponse>(
                HttpMethod::Get,
                &path,
                Some(token),
                "application/vnd.github+json",
                None,
            )
            .await?;
        Ok(parsed)
    }

    async fn traverse_target_dir(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        root_tree_sha: &str,
        known_tree_shas: &HashMap<String, String>,
        target_dir: &str,
    ) -> Result<Vec<RepoTreeEntry>, AppError> {
        let segments: Vec<&str> = target_dir
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .collect();
        if segments.is_empty() {
            return Ok(Vec::new());
        }

        let mut current_sha = root_tree_sha.to_owned();
        let mut start_idx = 0usize;
        for depth in (1..=segments.len()).rev() {
            let prefix = segments[..depth].join("/");
            if let Some(sha) = known_tree_shas.get(&prefix) {
                current_sha = sha.clone();
                start_idx = depth;
                break;
            }
        }

        for segment in &segments[start_idx..] {
            let Some(resp) = self
                .fetch_git_tree(token, owner, repo, &current_sha, false)
                .await?
            else {
                return Ok(Vec::new());
            };
            if let Some(next_tree) = resp
                .tree
                .into_iter()
                .find(|item| item.kind == "tree" && item.path == *segment)
            {
                current_sha = next_tree.sha;
            } else if resp.truncated {
                return Err(AppError::Upstream(format!(
                    "non-recursive git tree {current_sha} was truncated while resolving {target_dir}"
                )));
            } else {
                return Ok(Vec::new());
            }
        }

        let mut found = Vec::new();
        let target_prefix = segments.join("/");
        let mut pending = vec![(target_prefix, current_sha)];
        while let Some((dir_prefix, dir_sha)) = pending.pop() {
            let Some(resp) = self
                .fetch_git_tree(token, owner, repo, &dir_sha, false)
                .await?
            else {
                continue;
            };
            if resp.truncated {
                return Err(AppError::Upstream(format!(
                    "git tree for {dir_prefix} was truncated"
                )));
            }
            for item in resp.tree {
                let full_path = format!("{dir_prefix}/{}", item.path);
                if item.kind == "blob" {
                    found.push(RepoTreeEntry {
                        path: full_path,
                        mode: item.mode,
                        sha: item.sha,
                    });
                } else if item.kind == "tree" {
                    pending.push((full_path, item.sha));
                }
            }
        }
        Ok(found)
    }

    async fn post_graphql_repository(
        &self,
        token: &str,
        query: &str,
        variables: serde_json::Value,
    ) -> Result<serde_json::Value, AppError> {
        #[derive(Deserialize)]
        struct GqlErr {
            message: String,
        }
        #[derive(Deserialize)]
        struct GqlEnvelope {
            data: Option<serde_json::Value>,
            #[serde(default)]
            errors: Vec<GqlErr>,
        }

        let body = serde_json::json!({
            "query": query,
            "variables": variables,
        });
        let (_, resp): (u16, Option<GqlEnvelope>) = self
            .github_request(
                HttpMethod::Post,
                "/graphql",
                Some(token),
                "application/json",
                Some(&body),
            )
            .await?;
        let resp =
            resp.ok_or_else(|| AppError::Upstream("empty GitHub GraphQL response".into()))?;
        if !resp.errors.is_empty() {
            let msgs: Vec<&str> = resp.errors.iter().map(|e| e.message.as_str()).collect();
            return Err(AppError::Upstream(format!(
                "GitHub GraphQL error: {}",
                msgs.join("; ")
            )));
        }
        resp.data
            .and_then(|mut d| d.get_mut("repository").map(serde_json::Value::take))
            .ok_or_else(|| AppError::Upstream("GitHub GraphQL response missing repository".into()))
    }

    async fn fetch_graphql_history_page<R: for<'de> Deserialize<'de>>(
        &self,
        token: &str,
        req: HistoryPageRequest<'_>,
    ) -> Result<R, AppError> {
        let mut vars = serde_json::Map::from_iter([
            (
                "owner".into(),
                serde_json::Value::String(req.owner.to_owned()),
            ),
            (
                "name".into(),
                serde_json::Value::String(req.repo.to_owned()),
            ),
            (
                "expr".into(),
                serde_json::Value::String(req.expr.to_owned()),
            ),
            (
                "cursor".into(),
                serde_json::Value::String(req.cursor.to_owned()),
            ),
        ]);
        let (path_decl, path_arg) = match req.path {
            Some(p) => {
                vars.insert("path".into(), serde_json::Value::String(p.to_owned()));
                (", $path: String!", ", path: $path")
            }
            None => ("", ""),
        };
        let query = format!(
            "query($owner: String!, $name: String!, $expr: String!, $cursor: String!{path_decl}) {{ repository(owner: $owner, name: $name) {{ target: object(expression: $expr) {{ ... on Commit {{ q: history(first: {GRAPHQL_PAGE_SIZE}, after: $cursor{path_arg}) {{ nodes {{ {} }} pageInfo {{ hasNextPage endCursor }} }} }} }} }} }}",
            req.node_fields
        );
        let repo_obj = self
            .post_graphql_repository(token, &query, serde_json::Value::Object(vars))
            .await?;
        let next_val = repo_obj
            .get("target")
            .and_then(|t| t.get("q"))
            .ok_or_else(|| {
                AppError::Upstream("GraphQL pagination response missing target.q".into())
            })?;
        serde_json::from_value(next_val.clone())
            .map_err(|e| AppError::Upstream(format!("invalid GraphQL history page: {e}")))
    }
}

impl<T: HttpTransport> JwksProvider for GitHubRestClient<T> {
    fn fetch_jwks(&self, url: &str) -> BoxFuture<'_, Vec<JwkKey>> {
        let target = url.to_owned();
        Box::pin(async move {
            #[derive(Deserialize)]
            struct JwksDoc {
                keys: Vec<JwkKey>,
            }
            let (_, doc): (u16, Option<JwksDoc>) = self
                .github_request::<(), JwksDoc>(
                    HttpMethod::Get,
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

impl<T: HttpTransport> GitHubClient for GitHubRestClient<T> {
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
                    HttpMethod::Get,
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
        #[cfg(target_arch = "wasm32")]
        let repo_log = repo_name.to_owned();
        Box::pin(async move {
            #[derive(Deserialize)]
            struct TokenResp {
                token: String,
                expires_at: String,
                #[cfg(target_arch = "wasm32")]
                #[serde(default)]
                permissions: BTreeMap<String, String>,
                #[cfg(target_arch = "wasm32")]
                #[serde(default)]
                repository_selection: Option<String>,
            }
            let (_, parsed): (u16, Option<TokenResp>) = self
                .github_request(
                    HttpMethod::Post,
                    &path,
                    Some(&jwt),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            let tok = parsed.ok_or_else(|| {
                AppError::Upstream("empty installation token response".to_owned())
            })?;
            #[cfg(target_arch = "wasm32")]
            worker::console_log!(
                "minted installation token installation_id={} repo={} selection={:?} permissions={:?}",
                installation_id,
                repo_log,
                tok.repository_selection,
                tok.permissions
            );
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
                    HttpMethod::Get,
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
        let encoded_path = encode_path_segments(file_path);
        let encoded_ref = urlencoding::encode(git_ref);
        let path = format!("/repos/{owner}/{repo}/contents/{encoded_path}?ref={encoded_ref}");
        Box::pin(async move {
            self.send_checked(
                HttpMethod::Get,
                &path,
                Some(&tok),
                "application/vnd.github.raw+json",
                None,
            )
            .await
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
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        let tree_sha = tree_sha.to_owned();
        Box::pin(async move {
            let Some(parsed) = self
                .fetch_git_tree(&tok, &owner, &repo, &tree_sha, true)
                .await?
            else {
                return Ok(Vec::new());
            };
            let mut blobs = BTreeMap::new();
            let mut known_tree_shas = HashMap::new();
            for item in parsed.tree {
                if item.kind == "blob" {
                    blobs.insert(
                        item.path.clone(),
                        RepoTreeEntry {
                            path: item.path,
                            mode: item.mode,
                            sha: item.sha,
                        },
                    );
                } else if item.kind == "tree" {
                    known_tree_shas.insert(item.path, item.sha);
                }
            }
            if parsed.truncated {
                for entry in self
                    .traverse_target_dir(
                        &tok,
                        &owner,
                        &repo,
                        &tree_sha,
                        &known_tree_shas,
                        FALLBACK_NOTES_DIR,
                    )
                    .await?
                {
                    blobs.insert(entry.path.clone(), entry);
                }
            }
            Ok(blobs.into_values().collect())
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
        let encoded_ref = encode_path_segments(git_ref);
        let ref_path = format!("/repos/{owner}/{repo}/git/ref/{encoded_ref}");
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
                    HttpMethod::Get,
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
                    HttpMethod::Get,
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
                    HttpMethod::Post,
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
                    HttpMethod::Post,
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
                    HttpMethod::Post,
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
                let encoded_branch = encode_path_segments(&branch);
                let path = format!("/repos/{owner}/{repo}/git/refs/heads/{encoded_branch}");
                let payload = serde_json::json!({ "sha": sha, "force": true });
                let _: (u16, Option<serde_json::Value>) = self
                    .github_request(
                        HttpMethod::Patch,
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
                        HttpMethod::Post,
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
        let head_param = format!("{head_owner}:{head_branch}");
        let encoded_head = urlencoding::encode(&head_param);
        let encoded_base = urlencoding::encode(base);
        let path = format!(
            "/repos/{owner}/{repo}/pulls?state=open&head={encoded_head}&base={encoded_base}"
        );
        Box::pin(async move {
            #[derive(Deserialize)]
            struct PrItem {
                number: u64,
                html_url: String,
            }
            let (_, parsed): (u16, Option<Vec<PrItem>>) = self
                .github_request::<(), Vec<PrItem>>(
                    HttpMethod::Get,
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

    fn list_recent_merged_prs(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Vec<MergedPullRequestInfo>> {
        let tok = token.to_owned();
        let head_param = format!("{head_owner}:{head_branch}");
        let encoded_head = urlencoding::encode(&head_param);
        let encoded_base = urlencoding::encode(base);
        let path = format!(
            "/repos/{owner}/{repo}/pulls?state=closed&head={encoded_head}&base={encoded_base}&sort=updated&direction=desc&per_page=10"
        );
        Box::pin(async move {
            #[derive(Deserialize)]
            struct PrRef {
                #[serde(rename = "ref")]
                ref_name: String,
                sha: String,
            }
            #[derive(Deserialize)]
            struct PrItem {
                number: u64,
                #[serde(default)]
                merged_at: Option<String>,
                #[serde(default)]
                merge_commit_sha: Option<String>,
                head: PrRef,
                base: PrRef,
            }
            let (_, parsed): (u16, Option<Vec<PrItem>>) = self
                .github_request::<(), Vec<PrItem>>(
                    HttpMethod::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            Ok(parsed
                .unwrap_or_default()
                .into_iter()
                .filter_map(|p| {
                    p.merged_at?;
                    let merge_commit_sha = p.merge_commit_sha.filter(|s| !s.is_empty())?;
                    Some(MergedPullRequestInfo {
                        number: p.number,
                        head_ref: p.head.ref_name,
                        base_ref: p.base.ref_name,
                        base_sha: p.base.sha,
                        merge_commit_sha,
                    })
                })
                .collect())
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
                    HttpMethod::Post,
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
                    HttpMethod::Patch,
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

    fn compare_commits(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        base: &str,
        head: &str,
    ) -> BoxFuture<'_, Vec<CompareFile>> {
        let tok = token.to_owned();
        let encoded_base = urlencoding::encode(base);
        let encoded_head = urlencoding::encode(head);
        let path = format!("/repos/{owner}/{repo}/compare/{encoded_base}...{encoded_head}");
        let missing_msg = format!("GitHub compare {base}...{head} not found");
        Box::pin(async move {
            #[derive(Deserialize)]
            struct CompareResp {
                #[serde(default)]
                files: Vec<CompareFile>,
            }
            let (_, parsed): (u16, Option<CompareResp>) = self
                .github_request::<(), CompareResp>(
                    HttpMethod::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            parsed
                .map(|r| r.files)
                .ok_or(AppError::Upstream(missing_msg))
        })
    }

    fn list_issue_comments(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        issue_number: u64,
    ) -> BoxFuture<'_, Vec<IssueComment>> {
        let tok = token.to_owned();
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        Box::pin(async move {
            #[derive(Deserialize)]
            struct CommentUser {
                #[serde(default, rename = "type")]
                kind: Option<String>,
            }
            #[derive(Deserialize)]
            struct RawComment {
                id: u64,
                #[serde(default)]
                body: Option<String>,
                #[serde(default)]
                html_url: Option<String>,
                #[serde(default)]
                user: Option<CommentUser>,
            }
            let mut comments = Vec::new();
            for page in 1..=10u32 {
                let path = format!(
                    "/repos/{owner}/{repo}/issues/{issue_number}/comments?per_page=100&page={page}"
                );
                let (_, parsed): (u16, Option<Vec<RawComment>>) = self
                    .github_request::<(), Vec<RawComment>>(
                        HttpMethod::Get,
                        &path,
                        Some(&tok),
                        "application/vnd.github+json",
                        None,
                    )
                    .await?;
                let batch = parsed.unwrap_or_default();
                let count = batch.len();
                comments.extend(batch.into_iter().map(|c| IssueComment {
                    id: c.id,
                    body: c.body.unwrap_or_default(),
                    html_url: c.html_url,
                    is_bot: c.user.and_then(|u| u.kind).as_deref() == Some("Bot"),
                }));
                if count < 100 {
                    break;
                }
            }
            Ok(comments)
        })
    }

    fn create_issue_comment(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        issue_number: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/issues/{issue_number}/comments");
        let payload = serde_json::json!({ "body": body });
        Box::pin(async move {
            let (_, parsed): (u16, Option<IssueComment>) = self
                .github_request(
                    HttpMethod::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            parsed.ok_or_else(|| AppError::Upstream("create comment returned empty".to_owned()))
        })
    }

    fn update_issue_comment(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        comment_id: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/issues/comments/{comment_id}");
        let payload = serde_json::json!({ "body": body });
        Box::pin(async move {
            let (_, parsed): (u16, Option<IssueComment>) = self
                .github_request(
                    HttpMethod::Patch,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            parsed.ok_or_else(|| AppError::Upstream("update comment returned empty".to_owned()))
        })
    }

    fn create_check_run(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        check: CheckRunRequest<'_>,
    ) -> BoxFuture<'_, CheckRunInfo> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/check-runs");
        let payload = serde_json::json!({
            "name": check.name,
            "head_sha": check.head_sha,
            "status": "completed",
            "conclusion": check.conclusion.as_str(),
            "output": {
                "title": check.title,
                "summary": check.summary,
            }
        });
        Box::pin(async move {
            let (_, parsed): (u16, Option<CheckRunInfo>) = self
                .github_request(
                    HttpMethod::Post,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    Some(&payload),
                )
                .await?;
            parsed.ok_or_else(|| AppError::Upstream("create check run returned empty".to_owned()))
        })
    }

    fn create_tag_ref(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tag: &str,
        sha: &str,
    ) -> BoxFuture<'_, bool> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/refs");
        let payload = serde_json::json!({
            "ref": format!("refs/tags/{tag}"),
            "sha": sha,
        });
        Box::pin(async move { Ok(self.post_idempotent(&path, &tok, &payload).await?.is_some()) })
    }

    fn get_release_by_tag(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        tag: &str,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>> {
        let tok = token.to_owned();
        let wanted = tag.to_owned();
        let list = format!("/repos/{owner}/{repo}/releases?per_page=100");
        let encoded_tag = urlencoding::encode(tag);
        let path = format!("/repos/{owner}/{repo}/releases/tags/{encoded_tag}");
        Box::pin(async move {
            let (_, parsed): (u16, Option<GitHubReleaseInfo>) = self
                .github_request::<(), GitHubReleaseInfo>(
                    HttpMethod::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            if parsed.is_some() {
                return Ok(parsed);
            }
            for page in 1.. {
                let (_, items) = self
                    .github_request::<(), Vec<GitHubReleaseInfo>>(
                        HttpMethod::Get,
                        &format!("{list}&page={page}"),
                        Some(&tok),
                        "application/vnd.github+json",
                        None,
                    )
                    .await?;
                let items =
                    items.ok_or_else(|| AppError::Upstream("cannot list draft releases".into()))?;
                let last = items.len() < 100;
                if let Some(found) = items.into_iter().find(|r| r.tag_name == wanted) {
                    return Ok(Some(found));
                }
                if last {
                    break;
                }
            }
            Ok(None)
        })
    }

    fn create_release(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        release: CreateReleaseRequest<'_>,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/releases");
        let payload = serde_json::json!({
            "tag_name": release.tag_name,
            "target_commitish": release.target_commitish,
            "name": release.name,
            "body": release.body,
            "draft": release.draft,
            "prerelease": release.prerelease,
        });
        Box::pin(async move {
            let Some(raw) = self.post_idempotent(&path, &tok, &payload).await? else {
                return Ok(None);
            };
            let parsed: GitHubReleaseInfo = serde_json::from_str(&raw).map_err(|e| {
                AppError::Upstream(format!("failed decoding response JSON for {path}: {e}"))
            })?;
            Ok(Some(parsed))
        })
    }

    fn list_tags(&self, token: &str, owner: &str, repo: &str) -> BoxFuture<'_, Vec<String>> {
        let tok = token.to_owned();
        let path = format!("/repos/{owner}/{repo}/git/matching-refs/tags");
        Box::pin(async move {
            #[derive(Deserialize)]
            struct RefItem {
                #[serde(rename = "ref")]
                git_ref: String,
            }
            let (_, parsed): (u16, Option<Vec<RefItem>>) = self
                .github_request::<(), Vec<RefItem>>(
                    HttpMethod::Get,
                    &path,
                    Some(&tok),
                    "application/vnd.github+json",
                    None,
                )
                .await?;
            Ok(parsed
                .unwrap_or_default()
                .into_iter()
                .filter_map(|item| item.git_ref.strip_prefix("refs/tags/").map(str::to_owned))
                .collect())
        })
    }

    fn list_package_commits(
        &self,
        token: &str,
        owner: &str,
        repo: &str,
        head_ref: &str,
        queries: &[PackageCommitQuery],
        commit_types: &IndexMap<String, CommitTypeRule>,
    ) -> BoxFuture<'_, IndexMap<String, Vec<CommitRecord>>> {
        let tok = token.to_owned();
        let owner = owner.to_owned();
        let repo = repo.to_owned();
        let head_owned = head_ref.to_owned();
        let queries = queries.to_vec();
        let commit_types = commit_types.clone();
        Box::pin(async move {
            const MAX_HISTORY_PAGES: usize = 10;
            const GRAPHQL_PATH_CHUNK: usize = 24;
            const MAX_COMMIT_DETAIL_FETCHES: usize = 50;

            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ParentCount {
                total_count: usize,
            }
            #[derive(Deserialize)]
            struct HistoryNode {
                oid: String,
                #[serde(default)]
                message: String,
                #[serde(default)]
                parents: Option<ParentCount>,
            }
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct PageInfo {
                has_next_page: bool,
                end_cursor: Option<String>,
            }
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct HistoryConn {
                #[serde(default)]
                nodes: Vec<HistoryNode>,
                page_info: Option<PageInfo>,
            }
            #[derive(Deserialize)]
            struct CommitFile {
                filename: String,
            }
            #[derive(Deserialize)]
            struct CommitDetailResp {
                #[serde(default)]
                files: Vec<CommitFile>,
            }
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum HistoryScanState {
                Linear,
                MergeSeen,
                Done,
            }

            if queries.is_empty() {
                return Ok(IndexMap::new());
            }

            type CutoffPathKey = (Option<String>, Option<String>);
            type CommitSummaryEntry = (String, String);

            let mut unique_pairs: Vec<CutoffPathKey> = Vec::new();
            let mut push_pair = |key: CutoffPathKey| {
                if !unique_pairs.contains(&key) {
                    unique_pairs.push(key);
                }
            };
            for query in &queries {
                for filter in &query.filters {
                    push_pair((query.cutoff.clone(), filter.path.clone()));
                    if filter.exact_synthetic.is_some()
                        && let Some(excluded) = &filter.excluded_changelog
                    {
                        push_pair((query.cutoff.clone(), Some(excluded.clone())));
                    }
                }
            }

            let mut unreleased_by_pair: HashMap<CutoffPathKey, Vec<CommitSummaryEntry>> =
                HashMap::new();

            for chunk in unique_pairs.chunks(GRAPHQL_PATH_CHUNK) {
                let mut distinct_paths: Vec<Option<String>> = Vec::new();
                let mut distinct_cutoffs: Vec<String> = Vec::new();
                let mut cutoff_paths: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();

                for (cutoff, path) in chunk {
                    let path_idx = match distinct_paths.iter().position(|p| p == path) {
                        Some(idx) => idx,
                        None => {
                            distinct_paths.push(path.clone());
                            distinct_paths.len() - 1
                        }
                    };
                    if let Some(c) = cutoff {
                        let cutoff_idx = match distinct_cutoffs.iter().position(|x| x == c) {
                            Some(idx) => idx,
                            None => {
                                distinct_cutoffs.push(c.clone());
                                distinct_cutoffs.len() - 1
                            }
                        };
                        cutoff_paths.entry(cutoff_idx).or_default().insert(path_idx);
                    }
                }

                let mut var_decls = vec![
                    "$owner: String!".to_owned(),
                    "$name: String!".to_owned(),
                    "$head: String!".to_owned(),
                ];
                let mut vars = serde_json::Map::new();
                vars.insert("owner".into(), serde_json::Value::String(owner.clone()));
                vars.insert("name".into(), serde_json::Value::String(repo.clone()));
                vars.insert(
                    "head".into(),
                    serde_json::Value::String(format!("{head_owned}^{{commit}}")),
                );

                for (i, path) in distinct_paths.iter().enumerate() {
                    if let Some(p) = path {
                        var_decls.push(format!("$p{i}: String!"));
                        vars.insert(format!("p{i}"), serde_json::Value::String(p.clone()));
                    }
                }
                for (i, cutoff) in distinct_cutoffs.iter().enumerate() {
                    var_decls.push(format!("$c{i}: String!"));
                    vars.insert(
                        format!("c{i}"),
                        serde_json::Value::String(format!("{cutoff}^{{commit}}")),
                    );
                }

                let mut head_fields = String::from("oid ");
                for (i, path) in distinct_paths.iter().enumerate() {
                    let path_arg = if path.is_some() {
                        format!(", path: $p{i}")
                    } else {
                        String::new()
                    };
                    head_fields.push_str(&format!(
                        "q{i}: history(first: {GRAPHQL_PAGE_SIZE}{path_arg}) {{ nodes {{ oid message parents {{ totalCount }} }} pageInfo {{ hasNextPage endCursor }} }} "
                    ));
                }

                let mut base_blocks = String::new();
                for (ci, path_indices) in &cutoff_paths {
                    let mut fields = String::from("oid ");
                    for pi in path_indices {
                        let path_arg = if distinct_paths[*pi].is_some() {
                            format!(", path: $p{pi}")
                        } else {
                            String::new()
                        };
                        fields.push_str(&format!(
                            "q{pi}: history(first: {GRAPHQL_PAGE_SIZE}{path_arg}) {{ nodes {{ oid }} pageInfo {{ hasNextPage endCursor }} }} "
                        ));
                    }
                    base_blocks.push_str(&format!(
                        "b{ci}: object(expression: $c{ci}) {{ ... on Commit {{ {fields}}} }} "
                    ));
                }

                let gql_query = format!(
                    "query({}) {{ repository(owner: $owner, name: $name) {{ head: object(expression: $head) {{ ... on Commit {{ {head_fields}}} }} {base_blocks}}} }}",
                    var_decls.join(", ")
                );
                let repo_obj = self
                    .post_graphql_repository(&tok, &gql_query, serde_json::Value::Object(vars))
                    .await?;
                let head_obj = repo_obj
                    .get("head")
                    .filter(|v| !v.is_null())
                    .ok_or_else(|| {
                        AppError::Upstream(format!(
                            "head commit `{head_owned}` not found in {owner}/{repo}"
                        ))
                    })?;
                let head_oid = head_obj
                    .get("oid")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_owned();

                for (cutoff, path) in chunk {
                    let pi = distinct_paths.iter().position(|p| p == path).unwrap();
                    let head_conn_val = head_obj.get(format!("q{pi}")).ok_or_else(|| {
                        AppError::Upstream(format!("GraphQL response missing head.q{pi}"))
                    })?;
                    let mut conn: HistoryConn = serde_json::from_value(head_conn_val.clone())
                        .map_err(|e| AppError::Upstream(format!("invalid GraphQL history: {e}")))?;

                    let mut released_oids: HashSet<String> = HashSet::new();
                    let mut base_page_info: Option<PageInfo> = None;
                    if let Some(c) = cutoff {
                        let ci = distinct_cutoffs.iter().position(|x| x == c).unwrap();
                        let base_obj = repo_obj
                            .get(format!("b{ci}"))
                            .filter(|v| !v.is_null())
                            .ok_or_else(|| {
                                AppError::Upstream(format!(
                                    "cutoff commit or tag `{c}` not found in {owner}/{repo}"
                                ))
                            })?;
                        let base_oid = base_obj
                            .get("oid")
                            .and_then(|v| v.as_str())
                            .unwrap_or_default();
                        if !base_oid.is_empty() && base_oid == head_oid {
                            unreleased_by_pair.insert((cutoff.clone(), path.clone()), Vec::new());
                            continue;
                        }
                        if !base_oid.is_empty() {
                            released_oids.insert(base_oid.to_owned());
                        }
                        if let Some(base_conn_val) = base_obj.get(format!("q{pi}"))
                            && let Ok(base_conn) =
                                serde_json::from_value::<HistoryConn>(base_conn_val.clone())
                        {
                            for node in base_conn.nodes {
                                released_oids.insert(node.oid);
                            }
                            base_page_info = base_conn.page_info;
                        }
                    }

                    let mut collected: Vec<CommitSummaryEntry> = Vec::new();
                    let mut scan_state = HistoryScanState::Linear;
                    let mut head_pages = 1usize;
                    let mut base_pages = 1usize;

                    loop {
                        for node in conn.nodes {
                            if released_oids.contains(&node.oid) {
                                match scan_state {
                                    HistoryScanState::Linear => {
                                        scan_state = HistoryScanState::Done;
                                        break;
                                    }
                                    HistoryScanState::MergeSeen => continue,
                                    HistoryScanState::Done => break,
                                }
                            }
                            if matches!(scan_state, HistoryScanState::Linear)
                                && node.parents.as_ref().is_some_and(|p| p.total_count > 1)
                            {
                                scan_state = HistoryScanState::MergeSeen;
                                if let Some(c) = cutoff {
                                    while let Some(b_info) = base_page_info.take() {
                                        if !b_info.has_next_page {
                                            break;
                                        }
                                        let Some(b_cursor) = b_info.end_cursor else {
                                            return Err(AppError::Upstream(format!(
                                                "GitHub GraphQL base history for path {} returned hasNextPage=true without endCursor",
                                                path.as_deref().unwrap_or("<root>"),
                                            )));
                                        };
                                        if base_pages >= MAX_HISTORY_PAGES {
                                            return Err(AppError::Upstream(format!(
                                                "cutoff history for path {} exceeds {} commits during merge traversal",
                                                path.as_deref().unwrap_or("<root>"),
                                                MAX_HISTORY_PAGES * GRAPHQL_PAGE_SIZE,
                                            )));
                                        }
                                        base_pages += 1;
                                        let base_expr = format!("{c}^{{commit}}");
                                        let next_base: HistoryConn = self
                                            .fetch_graphql_history_page(
                                                &tok,
                                                HistoryPageRequest {
                                                    owner: &owner,
                                                    repo: &repo,
                                                    expr: &base_expr,
                                                    path: path.as_deref(),
                                                    cursor: &b_cursor,
                                                    node_fields: "oid",
                                                },
                                            )
                                            .await?;
                                        for base_node in next_base.nodes {
                                            released_oids.insert(base_node.oid);
                                        }
                                        base_page_info = next_base.page_info;
                                    }
                                }
                                if released_oids.contains(&node.oid) {
                                    continue;
                                }
                            }
                            collected.push((node.oid, node.message));
                        }
                        if matches!(scan_state, HistoryScanState::Done) {
                            break;
                        }
                        let Some(page_info) = conn.page_info else {
                            break;
                        };
                        if !page_info.has_next_page {
                            break;
                        }
                        let Some(cursor) = page_info.end_cursor else {
                            return Err(AppError::Upstream(format!(
                                "GitHub GraphQL history for path {} returned hasNextPage=true without endCursor",
                                path.as_deref().unwrap_or("<root>"),
                            )));
                        };
                        if head_pages >= MAX_HISTORY_PAGES {
                            return Err(AppError::Upstream(format!(
                                "commit history for path {} exceeds {} commits without reaching cutoff; create a release or set release.bootstrapSha",
                                path.as_deref().unwrap_or("<root>"),
                                MAX_HISTORY_PAGES * GRAPHQL_PAGE_SIZE,
                            )));
                        }
                        head_pages += 1;

                        let head_expr = format!("{head_owned}^{{commit}}");
                        conn = self
                            .fetch_graphql_history_page(
                                &tok,
                                HistoryPageRequest {
                                    owner: &owner,
                                    repo: &repo,
                                    expr: &head_expr,
                                    path: path.as_deref(),
                                    cursor: &cursor,
                                    node_fields: "oid message parents { totalCount }",
                                },
                            )
                            .await?;
                    }

                    unreleased_by_pair.insert((cutoff.clone(), path.clone()), collected);
                }
            }

            struct CandidateEntry {
                sha: String,
                message: String,
                synthetics: Vec<String>,
                all_exact: bool,
            }

            let mut pkg_candidates: IndexMap<String, Vec<CandidateEntry>> = IndexMap::new();
            let mut sha_needs_exact_detail: IndexMap<String, bool> = IndexMap::new();

            for query in &queries {
                let mut by_sha: IndexMap<String, CandidateEntry> = IndexMap::new();
                for filter in &query.filters {
                    let key = (query.cutoff.clone(), filter.path.clone());
                    let Some(commits) = unreleased_by_pair.get(&key) else {
                        continue;
                    };
                    let excluded_shas: HashSet<&str> = filter
                        .exact_synthetic
                        .as_ref()
                        .and(filter.excluded_changelog.as_ref())
                        .and_then(|excluded| {
                            unreleased_by_pair.get(&(query.cutoff.clone(), Some(excluded.clone())))
                        })
                        .into_iter()
                        .flatten()
                        .map(|(sha, _)| sha.as_str())
                        .collect();
                    for (sha, message) in commits {
                        if parse_conventional_commit_with_rules(message, &commit_types).is_none() {
                            continue;
                        }
                        let entry = by_sha.entry(sha.clone()).or_insert_with(|| CandidateEntry {
                            sha: sha.clone(),
                            message: message.clone(),
                            synthetics: Vec::new(),
                            all_exact: true,
                        });
                        match &filter.exact_synthetic {
                            Some(synth) if !excluded_shas.contains(sha.as_str()) => {
                                if !entry.synthetics.contains(synth) {
                                    entry.synthetics.push(synth.clone());
                                }
                            }
                            _ => {
                                entry.all_exact = false;
                            }
                        }
                    }
                }
                for entry in by_sha.values() {
                    let prev = sha_needs_exact_detail
                        .entry(entry.sha.clone())
                        .or_insert(false);
                    if !entry.all_exact {
                        *prev = true;
                    }
                }
                pkg_candidates.insert(query.package.clone(), by_sha.into_values().collect());
            }

            let shas_to_fetch: Vec<String> = sha_needs_exact_detail
                .iter()
                .filter(|&(_, needs_detail)| *needs_detail)
                .map(|(sha, _)| sha.clone())
                .collect();
            if shas_to_fetch.len() > MAX_COMMIT_DETAIL_FETCHES {
                return Err(AppError::Upstream(format!(
                    "conventional commits exceed {MAX_COMMIT_DETAIL_FETCHES} unreleased commits needing file inspection; create a release or set release.bootstrapSha"
                )));
            }

            let mut files_by_sha: HashMap<String, Vec<String>> = HashMap::new();
            for sha in shas_to_fetch {
                let detail_path = format!("/repos/{owner}/{repo}/commits/{sha}");
                let (_, detail): (u16, Option<CommitDetailResp>) = self
                    .github_request::<(), CommitDetailResp>(
                        HttpMethod::Get,
                        &detail_path,
                        Some(&tok),
                        "application/vnd.github+json",
                        None,
                    )
                    .await?;
                let files = detail
                    .map(|d| d.files.into_iter().map(|f| f.filename).collect())
                    .unwrap_or_default();
                files_by_sha.insert(sha, files);
            }

            let mut result: IndexMap<String, Vec<CommitRecord>> = IndexMap::new();
            for (pkg, entries) in pkg_candidates {
                let records = entries
                    .into_iter()
                    .map(|entry| {
                        let files = files_by_sha
                            .get(&entry.sha)
                            .cloned()
                            .unwrap_or(entry.synthetics);
                        CommitRecord {
                            sha: entry.sha,
                            message: entry.message,
                            files,
                        }
                    })
                    .collect();
                result.insert(pkg, records);
            }

            Ok(result)
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub struct WorkerFetchTransport;

#[cfg(target_arch = "wasm32")]
impl HttpTransport for WorkerFetchTransport {
    fn send<'a>(
        &'a self,
        method: HttpMethod,
        url: &'a str,
        bearer: Option<&'a str>,
        accept: &'a str,
        json_body: Option<String>,
    ) -> BoxFuture<'a, HttpResponse> {
        let url = url.to_owned();
        let bearer = bearer.map(str::to_owned);
        let accept = accept.to_owned();
        Box::pin(async move {
            let headers = worker::Headers::new();
            headers
                .set("User-Agent", "kazix-app/0.1")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            headers
                .set("Accept", &accept)
                .map_err(|e| AppError::Internal(e.to_string()))?;
            headers
                .set("X-GitHub-Api-Version", "2022-11-28")
                .map_err(|e| AppError::Internal(e.to_string()))?;
            if let Some(tok) = bearer {
                headers
                    .set("Authorization", &format!("Bearer {tok}"))
                    .map_err(|e| AppError::Internal(e.to_string()))?;
            }
            let worker_method = match method {
                HttpMethod::Get => worker::Method::Get,
                HttpMethod::Post => worker::Method::Post,
                HttpMethod::Patch => worker::Method::Patch,
            };
            let mut init = worker::RequestInit::new();
            init.with_method(worker_method).with_headers(headers);
            if let Some(serialized) = json_body {
                init.headers
                    .set("Content-Type", "application/json")
                    .map_err(|e| AppError::Internal(e.to_string()))?;
                init.with_body(Some(worker::wasm_bindgen::JsValue::from_str(&serialized)));
            }
            let req = worker::Request::new_with_init(&url, &init)
                .map_err(|e| AppError::Internal(format!("request build failed: {e}")))?;
            let mut resp = worker::Fetch::Request(req)
                .send()
                .await
                .map_err(|e| AppError::Upstream(format!("fetch failed: {e}")))?;
            let status = resp.status_code();
            let body = if status == 404 {
                String::new()
            } else {
                resp.text()
                    .await
                    .map_err(|e| AppError::Upstream(format!("failed reading response body: {e}")))?
            };
            Ok(HttpResponse { status, body })
        })
    }
}

#[cfg(target_arch = "wasm32")]
pub type WorkerHttpClient = GitHubRestClient<WorkerFetchTransport>;

#[cfg(target_arch = "wasm32")]
impl Default for WorkerHttpClient {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_arch = "wasm32")]
impl WorkerHttpClient {
    pub fn new() -> Self {
        Self::with_transport(WorkerFetchTransport)
    }
}
