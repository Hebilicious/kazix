//! Integration tests for `kazix-app` webhook verification, file-gating, Git Data PR creation, and OIDC token exchange.

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use kazix_app::crypto::{
    GITHUB_OIDC_ISSUER, JwkKey, decode_app_private_key, mint_app_jwt, verify_webhook_signature,
};
use kazix_app::error::AppError;
use kazix_app::github_api::{
    AppEnvConfig, BoxFuture, CheckRunConclusion, CheckRunInfo, CheckRunRequest, CompareFile,
    CreatePrRequest, CreateReleaseRequest, GitCommitInfo, GitHubClient, GitHubReleaseInfo,
    GitHubRestClient, HttpMethod, HttpResponse, HttpTransport, IssueComment, JwksProvider,
    MergedPullRequestInfo, PackageCommitQuery, PullRequestInfo, RepoMetadata, RepoTreeEntry,
    TreeUpdateEntry, build_package_commit_query,
};
use kazix_app::service::{
    AppRuntime, PR_CHECK_RUN_NAME, PR_STATUS_COMMENT_MARKER, WebhookResponse,
    handle_oidc_token_exchange, handle_webhook,
};
use kazix_core::conventional::CommitRecord;
use rsa::pkcs1v15::{SigningKey, VerifyingKey};
use rsa::sha2::Sha256 as RsaSha256;
use rsa::signature::{SignatureEncoding, Signer, Verifier};
use sha2::Sha256;

const TEST_NOW_2026_10_08_UTC: u64 = 1_791_417_600;

struct EphemeralRsaKeys {
    pkcs8_pem: String,
    pkcs1_pem: String,
    jwk: JwkKey,
}

fn generate_ephemeral_rsa_keys(kid: &str) -> EphemeralRsaKeys {
    let pkcs8_out = Command::new("openssl")
        .args([
            "genpkey",
            "-algorithm",
            "RSA",
            "-pkeyopt",
            "rsa_keygen_bits:2048",
        ])
        .output()
        .expect("openssl genpkey");
    assert!(
        pkcs8_out.status.success(),
        "{}",
        String::from_utf8_lossy(&pkcs8_out.stderr)
    );
    let pkcs8_pem = String::from_utf8(pkcs8_out.stdout).unwrap();

    let mut pkcs1_child = Command::new("openssl")
        .args(["rsa", "-traditional"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("openssl rsa -traditional");
    pkcs1_child
        .stdin
        .take()
        .unwrap()
        .write_all(pkcs8_pem.as_bytes())
        .unwrap();
    let pkcs1_out = pkcs1_child.wait_with_output().unwrap();
    assert!(
        pkcs1_out.status.success(),
        "{}",
        String::from_utf8_lossy(&pkcs1_out.stderr)
    );
    let pkcs1_pem = String::from_utf8(pkcs1_out.stdout).unwrap();

    let mut mod_child = Command::new("openssl")
        .args(["rsa", "-noout", "-modulus"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("openssl rsa -modulus");
    mod_child
        .stdin
        .take()
        .unwrap()
        .write_all(pkcs8_pem.as_bytes())
        .unwrap();
    let mod_out = mod_child.wait_with_output().unwrap();
    assert!(mod_out.status.success());
    let mod_str = String::from_utf8(mod_out.stdout).unwrap();
    let hex_mod = mod_str.trim().strip_prefix("Modulus=").unwrap();
    let n_bytes = hex::decode(hex_mod).unwrap();

    EphemeralRsaKeys {
        pkcs8_pem,
        pkcs1_pem,
        jwk: JwkKey {
            kty: "RSA".to_owned(),
            kid: kid.to_owned(),
            alg: Some("RS256".to_owned()),
            key_use: Some("sig".to_owned()),
            n: URL_SAFE_NO_PAD.encode(n_bytes),
            e: URL_SAFE_NO_PAD.encode([1u8, 0, 1]),
        },
    }
}

fn sign_rs256_jwt(header: serde_json::Value, claims: serde_json::Value, pem: &str) -> String {
    let key = decode_app_private_key(pem).unwrap();
    let h = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&header).unwrap());
    let c = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
    let input = format!("{h}.{c}");
    let sig = SigningKey::<RsaSha256>::new(key).sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
}

fn sign_webhook_body(secret: &str, payload: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(payload);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

#[derive(Default)]
struct MockGitHubState {
    default_branch: String,
    installation_id: u64,
    files: BTreeMap<String, String>,
    files_by_ref: BTreeMap<(String, String), String>,
    branches: BTreeMap<String, GitCommitInfo>,
    commit_messages: Vec<String>,
    pr_titles: Vec<String>,
    open_prs: Vec<(String, String, PullRequestInfo)>,
    merged_prs: Vec<MergedPullRequestInfo>,
    blobs: BTreeMap<String, String>,
    last_tree_updates: Vec<TreeUpdateEntry>,
    created_pr_count: usize,
    updated_pr_count: usize,
    minted_token_requests: Vec<(String, serde_json::Value)>,
    compare_results: BTreeMap<(String, String), Vec<CompareFile>>,
    compare_calls: Vec<(String, String)>,
    issue_comments: BTreeMap<u64, Vec<IssueComment>>,
    next_comment_id: u64,
    created_comment_count: usize,
    updated_comment_count: usize,
    check_runs: Vec<(String, String, CheckRunConclusion, String, String)>,
    created_tags: Vec<(String, String)>,
    releases: BTreeMap<String, (GitHubReleaseInfo, String, String, bool)>,
    tags: Vec<String>,
    commits_by_cutoff: BTreeMap<Option<String>, Vec<CommitRecord>>,
    commits_by_head_and_cutoff: BTreeMap<(String, Option<String>), Vec<CommitRecord>>,
}

#[derive(Clone)]
struct MockGitHub {
    state: Arc<Mutex<MockGitHubState>>,
    jwks: Vec<JwkKey>,
}

impl JwksProvider for MockGitHub {
    fn fetch_jwks(&self, _url: &str) -> BoxFuture<'_, Vec<JwkKey>> {
        let keys = self.jwks.clone();
        Box::pin(async move { Ok(keys) })
    }
}

impl GitHubClient for MockGitHub {
    fn get_installation_for_repo(
        &self,
        _app_jwt: &str,
        _owner: &str,
        _repo: &str,
    ) -> BoxFuture<'_, u64> {
        let id = self.state.lock().unwrap().installation_id;
        Box::pin(async move { Ok(id) })
    }

    fn create_installation_token(
        &self,
        _app_jwt: &str,
        _installation_id: u64,
        repo_name: &str,
        permissions: serde_json::Value,
    ) -> BoxFuture<'_, (String, String)> {
        let mut s = self.state.lock().unwrap();
        s.minted_token_requests
            .push((repo_name.to_owned(), permissions));
        let token = format!("ghs_scoped_{repo_name}");
        Box::pin(async move { Ok((token, "2026-10-08T01:00:00Z".to_owned())) })
    }

    fn get_repo_metadata(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
    ) -> BoxFuture<'_, RepoMetadata> {
        let default_branch = self.state.lock().unwrap().default_branch.clone();
        Box::pin(async move { Ok(RepoMetadata { default_branch }) })
    }

    fn get_file(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        git_ref: &str,
        path: &str,
    ) -> BoxFuture<'_, Option<String>> {
        let s = self.state.lock().unwrap();
        let found = s
            .files_by_ref
            .get(&(git_ref.to_owned(), path.to_owned()))
            .or_else(|| s.files.get(path))
            .cloned();
        Box::pin(async move { Ok(found) })
    }

    fn list_tree(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        _tree_sha: &str,
    ) -> BoxFuture<'_, Vec<RepoTreeEntry>> {
        let s = self.state.lock().unwrap();
        let entries = s
            .files
            .keys()
            .enumerate()
            .map(|(i, p)| RepoTreeEntry {
                path: p.clone(),
                mode: "100644".to_owned(),
                sha: format!("blob-{i}"),
            })
            .collect();
        Box::pin(async move { Ok(entries) })
    }

    fn get_ref_commit(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        git_ref: &str,
    ) -> BoxFuture<'_, Option<GitCommitInfo>> {
        let found = self.state.lock().unwrap().branches.get(git_ref).cloned();
        Box::pin(async move { Ok(found) })
    }

    fn create_blob(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        content: &str,
    ) -> BoxFuture<'_, String> {
        let mut s = self.state.lock().unwrap();
        let sha = format!("blob-created-{}", s.blobs.len() + 1);
        s.blobs.insert(sha.clone(), content.to_owned());
        Box::pin(async move { Ok(sha) })
    }

    fn create_tree(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        _base_tree: &str,
        entries: Vec<TreeUpdateEntry>,
    ) -> BoxFuture<'_, String> {
        self.state.lock().unwrap().last_tree_updates = entries;
        Box::pin(async move { Ok("new-tree-sha".to_owned()) })
    }

    fn create_commit(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        message: &str,
        _tree_sha: &str,
        _parents: Vec<String>,
    ) -> BoxFuture<'_, String> {
        self.state
            .lock()
            .unwrap()
            .commit_messages
            .push(message.to_owned());
        Box::pin(async move { Ok("new-commit-sha".to_owned()) })
    }

    fn upsert_branch_ref(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        branch: &str,
        sha: &str,
        _exists: bool,
    ) -> BoxFuture<'_, ()> {
        let mut s = self.state.lock().unwrap();
        s.branches.insert(
            format!("heads/{branch}"),
            GitCommitInfo {
                sha: sha.to_owned(),
                tree_sha: "new-tree-sha".to_owned(),
            },
        );
        Box::pin(async move { Ok(()) })
    }

    fn find_open_pr(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        _head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Option<PullRequestInfo>> {
        let s = self.state.lock().unwrap();
        let found = s
            .open_prs
            .iter()
            .find(|(h, b, _)| h == head_branch && b == base)
            .map(|(_, _, pr)| pr.clone());
        Box::pin(async move { Ok(found) })
    }

    fn list_recent_merged_prs(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        _head_owner: &str,
        head_branch: &str,
        base: &str,
    ) -> BoxFuture<'_, Vec<MergedPullRequestInfo>> {
        let s = self.state.lock().unwrap();
        let found = s
            .merged_prs
            .iter()
            .filter(|pr| pr.head_ref == head_branch && pr.base_ref == base)
            .cloned()
            .collect();
        Box::pin(async move { Ok(found) })
    }

    fn create_pr(
        &self,
        _token: &str,
        owner: &str,
        repo: &str,
        req: CreatePrRequest<'_>,
    ) -> BoxFuture<'_, Option<PullRequestInfo>> {
        let mut s = self.state.lock().unwrap();
        if s.open_prs
            .iter()
            .any(|(h, b, _)| h == req.head && b == req.base)
        {
            return Box::pin(async move { Ok(None) });
        }
        s.pr_titles.push(req.title.to_owned());
        s.created_pr_count += 1;
        let num = s.created_pr_count as u64 + 10;
        let pr = PullRequestInfo {
            number: num,
            url: format!("https://github.com/{owner}/{repo}/pull/{num}"),
        };
        s.open_prs
            .push((req.head.to_owned(), req.base.to_owned(), pr.clone()));
        Box::pin(async move { Ok(Some(pr)) })
    }

    fn update_pr(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        number: u64,
        title: &str,
        _body: &str,
    ) -> BoxFuture<'_, PullRequestInfo> {
        let mut s = self.state.lock().unwrap();
        s.pr_titles.push(title.to_owned());
        s.updated_pr_count += 1;
        let pr = s
            .open_prs
            .iter()
            .find(|(_, _, pr)| pr.number == number)
            .map(|(_, _, pr)| pr.clone())
            .unwrap();
        Box::pin(async move { Ok(pr) })
    }

    fn compare_commits(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        base: &str,
        head: &str,
    ) -> BoxFuture<'_, Vec<CompareFile>> {
        let mut s = self.state.lock().unwrap();
        s.compare_calls.push((base.to_owned(), head.to_owned()));
        let files = s
            .compare_results
            .get(&(base.to_owned(), head.to_owned()))
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(files) })
    }

    fn list_issue_comments(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        issue_number: u64,
    ) -> BoxFuture<'_, Vec<IssueComment>> {
        let comments = self
            .state
            .lock()
            .unwrap()
            .issue_comments
            .get(&issue_number)
            .cloned()
            .unwrap_or_default();
        Box::pin(async move { Ok(comments) })
    }

    fn create_issue_comment(
        &self,
        _token: &str,
        owner: &str,
        repo: &str,
        issue_number: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment> {
        let mut s = self.state.lock().unwrap();
        s.next_comment_id += 1;
        s.created_comment_count += 1;
        let id = s.next_comment_id;
        let comment = IssueComment {
            id,
            body: body.to_owned(),
            html_url: Some(format!(
                "https://github.com/{owner}/{repo}/pull/{issue_number}#issuecomment-{id}"
            )),
            is_bot: true,
        };
        s.issue_comments
            .entry(issue_number)
            .or_default()
            .push(comment.clone());
        Box::pin(async move { Ok(comment) })
    }

    fn update_issue_comment(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        comment_id: u64,
        body: &str,
    ) -> BoxFuture<'_, IssueComment> {
        let mut s = self.state.lock().unwrap();
        s.updated_comment_count += 1;
        for comments in s.issue_comments.values_mut() {
            if let Some(comment) = comments.iter_mut().find(|c| c.id == comment_id) {
                comment.body = body.to_owned();
                let updated = comment.clone();
                return Box::pin(async move { Ok(updated) });
            }
        }
        Box::pin(async move {
            Err(AppError::NotFound(format!(
                "comment {comment_id} not found"
            )))
        })
    }

    fn create_check_run(
        &self,
        _token: &str,
        owner: &str,
        repo: &str,
        check: CheckRunRequest<'_>,
    ) -> BoxFuture<'_, CheckRunInfo> {
        let mut s = self.state.lock().unwrap();
        s.check_runs.push((
            check.name.to_owned(),
            check.head_sha.to_owned(),
            check.conclusion,
            check.title.to_owned(),
            check.summary.to_owned(),
        ));
        let id = s.check_runs.len() as u64;
        let html_url = Some(format!("https://github.com/{owner}/{repo}/runs/{id}"));
        Box::pin(async move { Ok(CheckRunInfo { id, html_url }) })
    }

    fn create_tag_ref(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        tag: &str,
        sha: &str,
    ) -> BoxFuture<'_, bool> {
        let mut s = self.state.lock().unwrap();
        s.created_tags.push((tag.to_owned(), sha.to_owned()));
        if !s.tags.iter().any(|existing| existing == tag) {
            s.tags.push(tag.to_owned());
        }
        s.branches.insert(
            format!("tags/{tag}"),
            GitCommitInfo {
                sha: sha.to_owned(),
                tree_sha: "tag-tree".to_owned(),
            },
        );
        Box::pin(async move { Ok(true) })
    }

    fn get_release_by_tag(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        tag: &str,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>> {
        let found = self
            .state
            .lock()
            .unwrap()
            .releases
            .get(tag)
            .map(|(info, _, _, _)| info.clone());
        Box::pin(async move { Ok(found) })
    }

    fn create_release(
        &self,
        _token: &str,
        owner: &str,
        repo: &str,
        release: CreateReleaseRequest<'_>,
    ) -> BoxFuture<'_, Option<GitHubReleaseInfo>> {
        let mut s = self.state.lock().unwrap();
        let id = s.releases.len() as u64 + 1;
        let info = GitHubReleaseInfo {
            id,
            tag_name: release.tag_name.to_owned(),
            html_url: Some(format!(
                "https://github.com/{owner}/{repo}/releases/tag/{}",
                release.tag_name
            )),
            draft: release.draft,
        };
        s.releases.insert(
            release.tag_name.to_owned(),
            (
                info.clone(),
                release.name.to_owned(),
                release.body.to_owned(),
                release.prerelease,
            ),
        );
        Box::pin(async move { Ok(Some(info)) })
    }

    fn list_tags(&self, _token: &str, _owner: &str, _repo: &str) -> BoxFuture<'_, Vec<String>> {
        let tags = self.state.lock().unwrap().tags.clone();
        Box::pin(async move { Ok(tags) })
    }

    fn list_package_commits(
        &self,
        _token: &str,
        _owner: &str,
        _repo: &str,
        head_ref: &str,
        queries: &[PackageCommitQuery],
        _commit_types: &indexmap::IndexMap<String, kazix_core::config::CommitTypeRule>,
    ) -> BoxFuture<'_, indexmap::IndexMap<String, Vec<CommitRecord>>> {
        let state = self.state.lock().unwrap();
        let mut out = indexmap::IndexMap::new();
        for query in queries {
            let commits = state
                .commits_by_head_and_cutoff
                .get(&(head_ref.to_owned(), query.cutoff.clone()))
                .or_else(|| state.commits_by_cutoff.get(&query.cutoff))
                .cloned()
                .unwrap_or_default();
            out.insert(query.package.clone(), commits);
        }
        Box::pin(async move { Ok(out) })
    }
}

fn test_env(app_pem: &str) -> AppEnvConfig {
    AppEnvConfig {
        app_id: "123456".to_owned(),
        webhook_secret: "whsec_test_secret".to_owned(),
        private_key_pem: app_pem.to_owned(),
        oidc_audience: "kazix-app".to_owned(),
        jwks_url: "https://token.actions.githubusercontent.com/.well-known/jwks".to_owned(),
    }
}

#[tokio::test]
async fn webhook_hmac_and_jwt_support_both_pkcs1_and_pkcs8() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let body = br#"{"hello":"world"}"#;
    let good_sig = sign_webhook_body("whsec_test_secret", body);
    verify_webhook_signature("whsec_test_secret", &good_sig, body).unwrap();

    let bad = verify_webhook_signature("whsec_test_secret", "sha256=deadbeef", body).unwrap_err();
    assert_eq!(bad.status_code(), 401);
    let missing = verify_webhook_signature("whsec_test_secret", "md5=1234", body).unwrap_err();
    assert_eq!(missing.status_code(), 401);

    let n_bytes = URL_SAFE_NO_PAD.decode(&app_keys.jwk.n).unwrap();
    let e_bytes = URL_SAFE_NO_PAD.decode(&app_keys.jwk.e).unwrap();
    let pkcs1_pub = rsa::pkcs1::RsaPublicKey {
        modulus: rsa::pkcs1::UintRef::new(&n_bytes).unwrap(),
        public_exponent: rsa::pkcs1::UintRef::new(&e_bytes).unwrap(),
    };
    use rsa::pkcs1::DecodeRsaPublicKey;
    use rsa::pkcs1::der::Encode;
    let pub_key = rsa::PublicKey::from_pkcs1_der(&pkcs1_pub.to_der().unwrap()).unwrap();
    let verifier = VerifyingKey::<RsaSha256>::new(pub_key);

    for pem in [&app_keys.pkcs1_pem, &app_keys.pkcs8_pem] {
        let jwt = mint_app_jwt("123456", pem, TEST_NOW_2026_10_08_UTC).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let msg = format!("{}.{}", parts[0], parts[1]);
        let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        let sig = rsa::pkcs1v15::Signature::try_from(sig_bytes.as_slice()).unwrap();
        verifier.verify(msg.as_bytes(), &sig).unwrap();
    }
}

#[tokio::test]
async fn webhook_non_kazix_repo_returns_instant_200_noop() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mock = MockGitHub {
        state: Arc::new(Mutex::new(MockGitHubState {
            default_branch: "main".to_owned(),
            installation_id: 99,
            ..Default::default()
        })),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": "abc123",
        "repository": { "name": "plain-repo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 99 }
    }))
    .unwrap();
    let sig = sign_webhook_body(&rt.env.webhook_secret, &payload);
    let res = handle_webhook(&rt, "push", &sig, &payload).await.unwrap();
    assert_eq!(res.status, "ignored");
    assert!(res.pr_url.is_none());
    {
        let state = mock.state.lock().unwrap();
        assert_eq!(state.created_pr_count, 0);
        assert_eq!(
            state.minted_token_requests,
            vec![(
                "plain-repo".to_owned(),
                serde_json::json!({ "contents": "read" })
            )]
        );
    }

    let err_up = AppError::Upstream("GitHub API /secret returned 500: raw trace".to_owned());
    assert_eq!(err_up.public_message(), "upstream GitHub API error");
    assert!(!err_up.public_message().contains("raw trace"));
    let err_int = AppError::Internal("secret key parse details".to_owned());
    assert_eq!(err_int.public_message(), "internal server error");
    assert!(!err_int.public_message().contains("secret key"));

    mock.state
        .lock()
        .unwrap()
        .files
        .insert("kazix.json".to_owned(), "{}".to_owned());
    let json_err = handle_webhook(&rt, "push", &sig, &payload)
        .await
        .unwrap_err();
    assert!(
        matches!(&json_err, AppError::BadRequest(msg) if msg.contains("kazix.json") && msg.contains("migrate to kazix.pkl")),
        "{json_err}"
    );
    mock.state.lock().unwrap().files.clear();
    mock.state
        .lock()
        .unwrap()
        .files
        .insert(".kazix/config.json".to_owned(), "{}".to_owned());
    let snap_err = handle_webhook(&rt, "push", &sig, &payload)
        .await
        .unwrap_err();
    assert!(
        matches!(&snap_err, AppError::BadRequest(msg) if msg.contains(".kazix/config.json") && msg.contains("no longer supported")),
        "{snap_err}"
    );
}

#[tokio::test]
async fn webhook_creates_and_updates_release_pr_with_internal_folding() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 77,
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: "main-sha-1".to_owned(),
            tree_sha: "main-tree-1".to_owned(),
        },
    );
    state.files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["tooling"] = module.toolingPackage(new Listing { "scripts/**" })
}

release {
  mode = "deterministic"
  templates { prTitle = "publish {{package_summary}}" }
}
"#
        .to_owned(),
    );
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@scope/core","version":"0.1.0"}"#.to_owned(),
    );
    state.files.insert(
        ".kazix/notes/add-cache.json".to_owned(),
        r#"{"summary":"Add LRU cache.","kind":"feature","changes":{"core":"minor"}}"#.to_owned(),
    );
    state.files.insert(
        ".kazix/notes/tidy-ci.json".to_owned(),
        r#"{"summary":"Speed up CI script.","kind":"internal","changes":{"tooling":"patch"}}"#
            .to_owned(),
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": "main-sha-1",
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 77 }
    }))
    .unwrap();
    let sig = sign_webhook_body(&rt.env.webhook_secret, &payload);
    let res1 = handle_webhook(&rt, "push", &sig, &payload).await.unwrap();
    assert_eq!(res1.status, "updated");
    assert_eq!(res1.branch.as_deref(), Some("kazix-release/main"));
    assert_eq!(res1.bumped_packages, vec!["core"]);
    assert_eq!(
        res1.pr_url.as_deref(),
        Some("https://github.com/Hebilicious/kazix-demo/pull/11")
    );

    {
        let s = mock.state.lock().unwrap();
        assert_eq!(s.created_pr_count, 1);
        assert_eq!(s.updated_pr_count, 0);
        let removed: Vec<&str> = s
            .last_tree_updates
            .iter()
            .filter(|e| e.sha.is_none())
            .map(|e| e.path.as_str())
            .collect();
        assert!(removed.contains(&".kazix/notes/add-cache.json"));
        assert!(removed.contains(&".kazix/notes/tidy-ci.json"));

        let changelog_blob = s
            .last_tree_updates
            .iter()
            .find(|e| e.path == "packages/core/CHANGELOG.md")
            .and_then(|e| e.sha.as_ref())
            .unwrap();
        let changelog = &s.blobs[changelog_blob];
        assert!(changelog.contains("0.2.0"), "{changelog}");
        assert!(changelog.contains("### Features"), "{changelog}");
        assert!(changelog.contains("### Internal"), "{changelog}");
        assert!(changelog.contains("Speed up CI script."), "{changelog}");
    }

    let res2 = handle_webhook(&rt, "push", &sig, &payload).await.unwrap();
    assert_eq!(res2.pr_url, res1.pr_url);
    let state = mock.state.lock().unwrap();
    assert_eq!(state.updated_pr_count, 1);
    assert_eq!(state.pr_titles, ["publish core 0.2.0"; 2]);
    assert_eq!(state.commit_messages, state.pr_titles);
}

#[tokio::test]
async fn oidc_token_exchange_verifies_jwt_and_enforces_kazix_policy() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let oidc_keys = generate_ephemeral_rsa_keys("oidc-key-1");

    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 55,
        ..Default::default()
    };
    state.files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "./config/base.pkl"

packages {
  ["core"] {
    paths { "src/**" }
    version {
      bump = "release"
      files {
        new JsonVersionFile {
          path = "package.json"
          key = "version"
        }
      }
    }
  }
}
"#
        .to_owned(),
    );
    state.files.insert(
        "config/base.pkl".to_owned(),
        r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

app {
  enabled = true
  oidcToken = true
  allowedRefs {
    "refs/heads/main"
    "refs/tags/v*"
  }
  allowedWorkflows {
    ".github/workflows/release.yml"
  }
}
"#
        .to_owned(),
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: vec![oidc_keys.jwk.clone()],
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let make_oidc = |aud: &str, git_ref: &str, workflow_ref: &str, exp: u64, repo: &str| {
        sign_rs256_jwt(
            serde_json::json!({ "alg": "RS256", "kid": "oidc-key-1", "typ": "JWT" }),
            serde_json::json!({
                "iss": GITHUB_OIDC_ISSUER,
                "aud": aud,
                "exp": exp,
                "nbf": TEST_NOW_2026_10_08_UTC - 10,
                "repository": repo,
                "ref": git_ref,
                "job_workflow_ref": workflow_ref
            }),
            &oidc_keys.pkcs8_pem,
        )
    };

    let valid_jwt = make_oidc(
        "kazix-app",
        "refs/heads/main",
        "Hebilicious/gommage/.github/workflows/release.yml@refs/heads/main",
        TEST_NOW_2026_10_08_UTC + 300,
        "Hebilicious/gommage",
    );
    let ok = handle_oidc_token_exchange(
        &rt,
        &format!("Bearer {valid_jwt}"),
        br#"{"repository":"Hebilicious/gommage"}"#,
    )
    .await
    .unwrap();
    assert_eq!(ok.token, "ghs_scoped_gommage");
    assert_eq!(ok.repository, "Hebilicious/gommage");

    let bad_aud = make_oidc(
        "other-service",
        "refs/heads/main",
        "Hebilicious/gommage/.github/workflows/release.yml@refs/heads/main",
        TEST_NOW_2026_10_08_UTC + 300,
        "Hebilicious/gommage",
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {bad_aud}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)), "{err}");

    let expired = make_oidc(
        "kazix-app",
        "refs/heads/main",
        "Hebilicious/gommage/.github/workflows/release.yml@refs/heads/main",
        TEST_NOW_2026_10_08_UTC - 1,
        "Hebilicious/gommage",
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {expired}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Unauthorized(_)), "{err}");

    let bad_ref = make_oidc(
        "kazix-app",
        "refs/heads/pr-branch",
        "Hebilicious/gommage/.github/workflows/release.yml@refs/heads/pr-branch",
        TEST_NOW_2026_10_08_UTC + 300,
        "Hebilicious/gommage",
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {bad_ref}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Forbidden(_)), "{err}");

    let bad_wf = make_oidc(
        "kazix-app",
        "refs/heads/main",
        "Hebilicious/gommage/.github/workflows/untrusted.yml@refs/heads/main",
        TEST_NOW_2026_10_08_UTC + 300,
        "Hebilicious/gommage",
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {bad_wf}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Forbidden(_)), "{err}");

    mock.state.lock().unwrap().files.clear();
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {valid_jwt}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Forbidden(_)), "{err}");

    mock.state.lock().unwrap().files.insert(
        "kazix.json".to_owned(),
        r#"{"packages":{"core":{"paths":["src/**"]}}}"#.to_owned(),
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {valid_jwt}"), b"")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AppError::BadRequest(msg) if msg.contains("kazix.json") && msg.contains("migrate to kazix.pkl")),
        "{err}"
    );

    mock.state.lock().unwrap().files.clear();
    mock.state.lock().unwrap().files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["core"] = module.npmPackage(".")
}
"#
        .to_owned(),
    );
    mock.state
        .lock()
        .unwrap()
        .files
        .insert(".kazix/config.json".to_owned(), "{}".to_owned());
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {valid_jwt}"), b"")
        .await
        .unwrap_err();
    assert!(
        matches!(&err, AppError::BadRequest(msg) if msg.contains(".kazix/config.json") && msg.contains("no longer supported")),
        "{err}"
    );

    mock.state
        .lock()
        .unwrap()
        .files
        .remove(".kazix/config.json");
    let ok_default_main = handle_oidc_token_exchange(&rt, &format!("Bearer {valid_jwt}"), b"")
        .await
        .unwrap();
    assert_eq!(ok_default_main.token, "ghs_scoped_gommage");

    let tag_ref = make_oidc(
        "kazix-app",
        "refs/tags/v1.0.0",
        "Hebilicious/gommage/.github/workflows/release.yml@refs/tags/v1.0.0",
        TEST_NOW_2026_10_08_UTC + 300,
        "Hebilicious/gommage",
    );
    let err = handle_oidc_token_exchange(&rt, &format!("Bearer {tag_ref}"), b"")
        .await
        .unwrap_err();
    assert!(matches!(err, AppError::Forbidden(_)), "{err}");
}

#[derive(Default)]
struct MockHttpState {
    responses: BTreeMap<String, HttpResponse>,
    recorded: Vec<(HttpMethod, String, String)>,
}

struct MockHttpTransport {
    state: Arc<Mutex<MockHttpState>>,
}

impl HttpTransport for MockHttpTransport {
    fn send<'a>(
        &'a self,
        method: HttpMethod,
        url: &'a str,
        _bearer: Option<&'a str>,
        accept: &'a str,
        _json_body: Option<String>,
    ) -> BoxFuture<'a, HttpResponse> {
        let mut s = self.state.lock().unwrap();
        s.recorded.push((method, url.to_owned(), accept.to_owned()));
        let resp = s.responses.get(url).cloned().unwrap_or(HttpResponse {
            status: 404,
            body: String::new(),
        });
        Box::pin(async move { Ok(resp) })
    }
}

fn tree_resp(truncated: bool, items: &[(&str, &str, &str)]) -> HttpResponse {
    let tree: Vec<_> = items
        .iter()
        .map(|(path, kind, sha)| {
            let mode = if *kind == "tree" { "040000" } else { "100644" };
            serde_json::json!({ "path": path, "mode": mode, "type": kind, "sha": sha })
        })
        .collect();
    HttpResponse {
        status: 200,
        body: serde_json::json!({ "truncated": truncated, "tree": tree }).to_string(),
    }
}

#[tokio::test]
async fn list_tree_falls_back_to_notes_directory_traversal_when_truncated() {
    let base = "https://api.github.com/repos/Hebilicious/big-repo/git/trees";
    let responses = BTreeMap::from([
        (
            format!("{base}/root-tree-1?recursive=1"),
            tree_resp(true, &[("README.md", "blob", "readme-sha")]),
        ),
        (
            format!("{base}/root-tree-1"),
            tree_resp(
                false,
                &[
                    ("README.md", "blob", "readme-sha"),
                    (".kazix", "tree", "kazix-tree-1"),
                ],
            ),
        ),
        (
            format!("{base}/kazix-tree-1"),
            tree_resp(false, &[("notes", "tree", "notes-tree-1")]),
        ),
        (
            format!("{base}/notes-tree-1"),
            tree_resp(
                false,
                &[
                    ("add-cache.json", "blob", "note-sha-1"),
                    ("fix-race.json", "blob", "note-sha-2"),
                ],
            ),
        ),
        (
            format!("{base}/root-tree-2?recursive=1"),
            tree_resp(
                true,
                &[
                    (".kazix/notes", "tree", "notes-tree-2"),
                    (".kazix/notes/existing.json", "blob", "note-sha-a"),
                ],
            ),
        ),
        (
            format!("{base}/notes-tree-2"),
            tree_resp(
                false,
                &[
                    ("existing.json", "blob", "note-sha-a"),
                    ("missed.json", "blob", "note-sha-b"),
                ],
            ),
        ),
        (
            format!("{base}/root-tree-3?recursive=1"),
            tree_resp(true, &[("README.md", "blob", "readme-sha")]),
        ),
        (
            format!("{base}/root-tree-3"),
            tree_resp(false, &[("README.md", "blob", "readme-sha")]),
        ),
    ]);

    let state = Arc::new(Mutex::new(MockHttpState {
        responses,
        recorded: Vec::new(),
    }));
    let client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::clone(&state),
    });

    let entries = client
        .list_tree("tok", "Hebilicious", "big-repo", "root-tree-1")
        .await
        .unwrap();
    assert_eq!(
        entries,
        vec![
            RepoTreeEntry {
                path: ".kazix/notes/add-cache.json".to_owned(),
                mode: "100644".to_owned(),
                sha: "note-sha-1".to_owned(),
            },
            RepoTreeEntry {
                path: ".kazix/notes/fix-race.json".to_owned(),
                mode: "100644".to_owned(),
                sha: "note-sha-2".to_owned(),
            },
            RepoTreeEntry {
                path: "README.md".to_owned(),
                mode: "100644".to_owned(),
                sha: "readme-sha".to_owned(),
            },
        ]
    );

    state.lock().unwrap().recorded.clear();
    let shortcut = client
        .list_tree("tok", "Hebilicious", "big-repo", "root-tree-2")
        .await
        .unwrap();
    assert_eq!(
        shortcut,
        vec![
            RepoTreeEntry {
                path: ".kazix/notes/existing.json".to_owned(),
                mode: "100644".to_owned(),
                sha: "note-sha-a".to_owned(),
            },
            RepoTreeEntry {
                path: ".kazix/notes/missed.json".to_owned(),
                mode: "100644".to_owned(),
                sha: "note-sha-b".to_owned(),
            },
        ]
    );
    assert_eq!(state.lock().unwrap().recorded.len(), 2);

    let without_kazix = client
        .list_tree("tok", "Hebilicious", "big-repo", "root-tree-3")
        .await
        .unwrap();
    assert_eq!(
        without_kazix,
        vec![RepoTreeEntry {
            path: "README.md".to_owned(),
            mode: "100644".to_owned(),
            sha: "readme-sha".to_owned(),
        }]
    );
}

#[tokio::test]
async fn get_file_percent_encodes_special_chars_in_path_and_ref() {
    let expected_url = "https://api.github.com/repos/Hebilicious/kazix/contents/docs/notes%20%231/my%20file%3Fv%3D100%25.json?ref=feat%2Ffix%20%2342%3Fdraft%3D100%25%20now";
    let mut responses = BTreeMap::new();
    responses.insert(
        expected_url.to_owned(),
        HttpResponse {
            status: 200,
            body: r#"{"ok":true}"#.to_owned(),
        },
    );

    let state = Arc::new(Mutex::new(MockHttpState {
        responses,
        recorded: Vec::new(),
    }));
    let client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::clone(&state),
    });

    let found = client
        .get_file(
            "tok",
            "Hebilicious",
            "kazix",
            "feat/fix #42?draft=100% now",
            "docs/notes #1/my file?v=100%.json",
        )
        .await
        .unwrap();
    assert_eq!(found.as_deref(), Some(r#"{"ok":true}"#));

    let missing = client
        .get_file(
            "tok",
            "Hebilicious",
            "kazix",
            "branch with space",
            "missing #1?.json",
        )
        .await
        .unwrap();
    assert!(missing.is_none());

    let recorded = &state.lock().unwrap().recorded;
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0].0, HttpMethod::Get);
    assert_eq!(recorded[0].1, expected_url);
    assert_eq!(recorded[0].2, "application/vnd.github.raw+json");
    assert_eq!(
        recorded[1].1,
        "https://api.github.com/repos/Hebilicious/kazix/contents/missing%20%231%3F.json?ref=branch%20with%20space"
    );
}

fn monorepo_pr_state(branch_check_pkl: &str) -> MockGitHubState {
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 77,
        ..Default::default()
    };
    state.files.insert(
        "kazix.pkl".to_owned(),
        format!(
            r#"amends "kazix:/Kazix.pkl"

packages {{
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {{
    dependsOn {{ "core" }}
  }}
  ["tooling"] = module.toolingPackage(new Listing {{ "scripts/**" }})
}}

branchCheck {{
{branch_check_pkl}
}}
"#
        ),
    );
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@scope/core","version":"0.1.0"}"#.to_owned(),
    );
    state.files.insert(
        "packages/cli/package.json".to_owned(),
        r#"{"name":"@scope/cli","version":"0.1.0"}"#.to_owned(),
    );
    state
}

async fn send_pr_webhook(
    rt: &AppRuntime<'_>,
    action: &str,
    number: u64,
    (head_ref, head_sha): (&str, &str),
    (base_ref, base_sha): (&str, &str),
    author: &str,
) -> WebhookResponse {
    let body = serde_json::to_vec(&serde_json::json!({
        "action": action,
        "pull_request": {
            "number": number,
            "html_url": format!("https://github.com/Hebilicious/kazix-demo/pull/{number}"),
            "user": { "login": author },
            "head": { "ref": head_ref, "sha": head_sha },
            "base": { "ref": base_ref, "sha": base_sha }
        },
        "repository": {
            "name": "kazix-demo",
            "owner": { "login": "Hebilicious" },
            "default_branch": "main"
        },
        "installation": { "id": 77 }
    }))
    .unwrap();
    let sig = sign_webhook_body(&rt.env.webhook_secret, &body);
    handle_webhook(rt, "pull_request", &sig, &body)
        .await
        .unwrap()
}

#[tokio::test]
async fn pr_webhook_upserts_one_sticky_comment_and_updates_when_note_added() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = monorepo_pr_state("  prComment = true");
    state.files_by_ref.insert(
        ("head-sha-1".to_owned(), "kazix.pkl".to_owned()),
        "amends \"kazix:/Kazix.pkl\"\npackages { [\"core\"] = module.npmPackage(\"packages/core\") }\nbranchCheck { prComment = false }\n"
            .to_owned(),
    );
    state.issue_comments.insert(
        42,
        vec![IssueComment {
            id: 500,
            body: format!("{PR_STATUS_COMMENT_MARKER}\nhuman spoof"),
            html_url: None,
            is_bot: false,
        }],
    );
    state.compare_results.insert(
        ("base-sha-1".to_owned(), "head-sha-1".to_owned()),
        vec![CompareFile {
            filename: "packages/core/src/lib.rs".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let res1 = send_pr_webhook(
        &rt,
        "opened",
        42,
        ("feat/add-cache", "head-sha-1"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res1.status, "checked");
    assert_eq!(res1.comment_action.as_deref(), Some("created"));
    assert!(res1.check_conclusion.is_none());

    {
        let s = mock.state.lock().unwrap();
        assert_eq!(s.created_comment_count, 1);
        assert_eq!(s.updated_comment_count, 0);
        assert!(s.issue_comments[&42][0].body.contains("human spoof"));
        let comment = &s.issue_comments[&42][1].body;
        assert!(comment.contains(PR_STATUS_COMMENT_MARKER));
        assert!(comment.contains("`core`"));
        assert!(comment.contains("missing"));
        assert!(comment.contains(
            "kazix note add --name add-cache --kind fix --summary \"Describe the change.\" --changes core:patch"
        ));
    }

    {
        let mut s = mock.state.lock().unwrap();
        s.files_by_ref.insert(
            (
                "head-sha-2".to_owned(),
                ".kazix/notes/add-cache.json".to_owned(),
            ),
            r#"{"summary":"Add LRU cache.","kind":"feature","changes":{"core":"minor"}}"#
                .to_owned(),
        );
        s.compare_results.insert(
            ("base-sha-1".to_owned(), "head-sha-2".to_owned()),
            vec![
                CompareFile {
                    filename: "packages/core/src/lib.rs".to_owned(),
                    status: "modified".to_owned(),
                    previous_filename: None,
                },
                CompareFile {
                    filename: ".kazix/notes/add-cache.json".to_owned(),
                    status: "added".to_owned(),
                    previous_filename: None,
                },
            ],
        );
    }

    let res2 = send_pr_webhook(
        &rt,
        "synchronize",
        42,
        ("feat/add-cache", "head-sha-2"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res2.comment_action.as_deref(), Some("updated"));
    assert_eq!(res2.bumped_packages, vec!["core", "cli"]);

    {
        let s = mock.state.lock().unwrap();
        assert_eq!(s.updated_comment_count, 1);
        assert_eq!(s.issue_comments[&42].len(), 2);
        let comment = &s.issue_comments[&42][1].body;
        assert!(comment.contains("ready"));
        assert!(comment.contains("`0.1.0` -> `0.2.0` (`minor`)"));
        assert!(comment.contains("`0.1.0` -> `0.1.1` (`patch`)"));
        assert!(comment.contains("Add LRU cache."));
    }

    let res_closed = send_pr_webhook(
        &rt,
        "closed",
        42,
        ("feat/add-cache", "head-sha-2"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res_closed.status, "ignored");
}

#[tokio::test]
async fn pr_webhook_stays_quiet_for_unversioned_tooling_only_release_branch_and_disabled() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = monorepo_pr_state("  enabled = true\n  prComment = true");
    state.compare_results.insert(
        ("base-sha-1".to_owned(), "tooling-sha-1".to_owned()),
        vec![CompareFile {
            filename: "scripts/ci.nu".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );
    state.compare_results.insert(
        ("base-sha-1".to_owned(), "release-sha-1".to_owned()),
        vec![CompareFile {
            filename: "packages/core/package.json".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let res = send_pr_webhook(
        &rt,
        "opened",
        55,
        ("chore/ci-cleanup", "tooling-sha-1"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res.comment_action.as_deref(), Some("quiet"));
    assert_eq!(res.check_conclusion, Some(CheckRunConclusion::Neutral));
    assert_eq!(mock.state.lock().unwrap().created_comment_count, 0);

    mock.state.lock().unwrap().issue_comments.insert(
        55,
        vec![IssueComment {
            id: 901,
            body: format!("{PR_STATUS_COMMENT_MARKER}\nold warning"),
            html_url: None,
            is_bot: true,
        }],
    );
    let res_reopened = send_pr_webhook(
        &rt,
        "reopened",
        55,
        ("chore/ci-cleanup", "tooling-sha-1"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res_reopened.comment_action.as_deref(), Some("updated"));
    assert!(
        mock.state.lock().unwrap().issue_comments[&55][0]
            .body
            .contains("no release note is required")
    );

    let res_rel = send_pr_webhook(
        &rt,
        "opened",
        57,
        ("kazix-release/main", "release-sha-1"),
        ("main", "base-sha-1"),
        "kazix[bot]",
    )
    .await;
    assert_eq!(res_rel.check_conclusion, Some(CheckRunConclusion::Success));
    assert_eq!(res_rel.comment_action.as_deref(), Some("quiet"));

    {
        let mut s = mock.state.lock().unwrap();
        *s = monorepo_pr_state("  prComment = false");
    }
    let res_disabled = send_pr_webhook(
        &rt,
        "opened",
        56,
        ("feat/no-comment", "tooling-sha-1"),
        ("main", "base-sha-1"),
        "hebilicious",
    )
    .await;
    assert_eq!(res_disabled.status, "ignored");
    let s = mock.state.lock().unwrap();
    assert_eq!(
        s.minted_token_requests,
        vec![(
            "kazix-demo".to_owned(),
            serde_json::json!({ "contents": "read" })
        )]
    );
}

#[tokio::test]
async fn pr_webhook_publishes_check_runs_for_failure_success_and_neutral() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = monorepo_pr_state(
        "  enabled = true\n  prComment = false\n  skipBranches { \"dependabot/*\" }",
    );
    state.compare_results.insert(
        ("base-sha".to_owned(), "fail-sha".to_owned()),
        vec![CompareFile {
            filename: "packages/core/src/lib.rs".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );
    state.files_by_ref.insert(
        (
            "pass-sha".to_owned(),
            ".kazix/notes/fix-core.json".to_owned(),
        ),
        r#"{"summary":"Fix parser.","kind":"fix","changes":{"core":"patch"}}"#.to_owned(),
    );
    state.compare_results.insert(
        ("base-sha".to_owned(), "pass-sha".to_owned()),
        vec![
            CompareFile {
                filename: "packages/core/src/lib.rs".to_owned(),
                status: "modified".to_owned(),
                previous_filename: None,
            },
            CompareFile {
                filename: ".kazix/notes/fix-core.json".to_owned(),
                status: "added".to_owned(),
                previous_filename: None,
            },
        ],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let fail_res = send_pr_webhook(
        &rt,
        "opened",
        60,
        ("fix/core", "fail-sha"),
        ("main", "base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(fail_res.check_conclusion, Some(CheckRunConclusion::Failure));
    assert!(fail_res.comment_action.is_none());

    let pass_res = send_pr_webhook(
        &rt,
        "synchronize",
        60,
        ("fix/core", "pass-sha"),
        ("main", "base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(pass_res.check_conclusion, Some(CheckRunConclusion::Success));

    let skip_res = send_pr_webhook(
        &rt,
        "edited",
        61,
        ("dependabot/cargo-bump", "fail-sha"),
        ("main", "base-sha"),
        "dependabot[bot]",
    )
    .await;
    assert_eq!(skip_res.check_conclusion, Some(CheckRunConclusion::Neutral));

    let s = mock.state.lock().unwrap();
    assert_eq!(s.created_comment_count, 0);
    assert_eq!(s.check_runs.len(), 3);
    assert_eq!(s.check_runs[0].0, PR_CHECK_RUN_NAME);
    assert_eq!(s.check_runs[0].2, CheckRunConclusion::Failure);
    assert_eq!(s.check_runs[1].2, CheckRunConclusion::Success);
    assert_eq!(s.check_runs[2].2, CheckRunConclusion::Neutral);
}

#[tokio::test]
async fn pr_webhook_stacked_pr_diffs_strictly_against_base_sha() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = monorepo_pr_state("  enabled = true\n  prComment = true");
    state.compare_results.insert(
        ("main".to_owned(), "stack-top-sha-1".to_owned()),
        vec![CompareFile {
            filename: "packages/core/src/lib.rs".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );
    state.compare_results.insert(
        ("stack-base-sha".to_owned(), "stack-top-sha-1".to_owned()),
        vec![CompareFile {
            filename: "scripts/ci.nu".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );
    state.compare_results.insert(
        ("stack-base-sha".to_owned(), "stack-top-sha-2".to_owned()),
        vec![CompareFile {
            filename: "packages/cli/src/main.rs".to_owned(),
            status: "modified".to_owned(),
            previous_filename: None,
        }],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let res1 = send_pr_webhook(
        &rt,
        "opened",
        70,
        ("stack-layer-2", "stack-top-sha-1"),
        ("stack-layer-1", "stack-base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(res1.check_conclusion, Some(CheckRunConclusion::Neutral));
    assert_eq!(res1.comment_action.as_deref(), Some("quiet"));
    assert_eq!(
        mock.state.lock().unwrap().compare_calls,
        vec![("stack-base-sha".to_owned(), "stack-top-sha-1".to_owned())]
    );

    let res2 = send_pr_webhook(
        &rt,
        "synchronize",
        70,
        ("stack-layer-2", "stack-top-sha-2"),
        ("stack-layer-1", "stack-base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(res2.check_conclusion, Some(CheckRunConclusion::Failure));
    assert_eq!(res2.comment_action.as_deref(), Some("created"));
    let s = mock.state.lock().unwrap();
    let comment = &s.issue_comments[&70][0].body;
    assert!(
        comment
            .contains("Stacked PR: diffed against base `stack-layer-1` (`stack-b`), not `main`.")
    );
    assert!(comment.contains("--base stack-layer-1 --changes cli:patch"));
    assert!(!comment.contains("`core`"));
}

#[tokio::test]
async fn pr_webhook_handles_renamed_package_directory_with_updated_config() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 77,
        ..Default::default()
    };
    let config_for = |core_dir: &str| {
        format!(
            r#"amends "kazix:/Kazix.pkl"

packages {{
  ["core"] {{
    paths {{ "{core_dir}/**" }}
    version {{
      bump = "branch"
      files {{
        new JsonVersionFile {{
          path = "{core_dir}/package.json"
          key = "version"
        }}
      }}
    }}
  }}
}}

branchCheck {{
  enabled = true
  prComment = false
}}
"#
        )
    };
    state.files_by_ref.insert(
        ("base-sha".to_owned(), "kazix.pkl".to_owned()),
        config_for("packages/core"),
    );
    state.files_by_ref.insert(
        (
            "base-sha".to_owned(),
            "packages/core/package.json".to_owned(),
        ),
        r#"{"name":"@scope/core","version":"0.1.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        ("head-sha".to_owned(), "kazix.pkl".to_owned()),
        config_for("packages/engine"),
    );
    state.files_by_ref.insert(
        (
            "head-sha".to_owned(),
            "packages/engine/package.json".to_owned(),
        ),
        r#"{"name":"@scope/core","version":"0.1.1"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (
            "head-sha".to_owned(),
            ".kazix/notes/rename-core.json".to_owned(),
        ),
        r#"{"summary":"Move core into packages/engine.","kind":"internal","changes":{"core":"patch"}}"#
            .to_owned(),
    );
    state.compare_results.insert(
        ("base-sha".to_owned(), "head-sha".to_owned()),
        vec![
            CompareFile {
                filename: "packages/engine/package.json".to_owned(),
                status: "renamed".to_owned(),
                previous_filename: Some("packages/core/package.json".to_owned()),
            },
            CompareFile {
                filename: "packages/engine/src/index.ts".to_owned(),
                status: "renamed".to_owned(),
                previous_filename: Some("packages/core/src/index.ts".to_owned()),
            },
            CompareFile {
                filename: "kazix.pkl".to_owned(),
                status: "modified".to_owned(),
                previous_filename: None,
            },
            CompareFile {
                filename: ".kazix/notes/rename-core.json".to_owned(),
                status: "added".to_owned(),
                previous_filename: None,
            },
        ],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let res = send_pr_webhook(
        &rt,
        "opened",
        71,
        ("rename-core", "head-sha"),
        ("main", "base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(res.check_conclusion, Some(CheckRunConclusion::Success));

    {
        let mut s = mock.state.lock().unwrap();
        s.files_by_ref.insert(
            ("bad-head-sha".to_owned(), "kazix.pkl".to_owned()),
            "amends \"kazix:/Kazix.pkl\"\npackages = {{{".to_owned(),
        );
        s.compare_results.insert(
            ("base-sha".to_owned(), "bad-head-sha".to_owned()),
            vec![CompareFile {
                filename: "kazix.pkl".to_owned(),
                status: "modified".to_owned(),
                previous_filename: None,
            }],
        );
    }
    let bad_res = send_pr_webhook(
        &rt,
        "synchronize",
        71,
        ("rename-core", "bad-head-sha"),
        ("main", "base-sha"),
        "hebilicious",
    )
    .await;
    assert_eq!(bad_res.check_conclusion, Some(CheckRunConclusion::Failure));
}

#[tokio::test]
async fn rest_client_compare_encoding_404_and_comment_pagination() {
    let page1: Vec<_> = (1..=100)
        .map(|id| serde_json::json!({ "id": id, "body": null }))
        .collect();
    let page2 = serde_json::json!([
        { "id": 101, "body": "human", "user": { "type": "User" } },
        { "id": 102, "body": "<!-- kazix-app:pr-status -->\nbot", "user": { "type": "Bot" } }
    ]);
    let responses = BTreeMap::from([
        (
            "https://api.github.com/repos/Hebilicious/kazix/compare/base%231...head%202".to_owned(),
            HttpResponse {
                status: 200,
                body: serde_json::json!({
                    "files": [{ "filename": "packages/core/src/lib.rs", "status": "modified" }]
                })
                .to_string(),
            },
        ),
        (
            "https://api.github.com/repos/Hebilicious/kazix/issues/9/comments?per_page=100&page=1"
                .to_owned(),
            HttpResponse {
                status: 200,
                body: serde_json::to_string(&page1).unwrap(),
            },
        ),
        (
            "https://api.github.com/repos/Hebilicious/kazix/issues/9/comments?per_page=100&page=2"
                .to_owned(),
            HttpResponse {
                status: 200,
                body: page2.to_string(),
            },
        ),
    ]);

    let state = Arc::new(Mutex::new(MockHttpState {
        responses,
        recorded: Vec::new(),
    }));
    let client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::clone(&state),
    });

    let files = client
        .compare_commits("tok", "Hebilicious", "kazix", "base#1", "head 2")
        .await
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].filename, "packages/core/src/lib.rs");

    let missing_err = client
        .compare_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "missing-base",
            "missing-head",
        )
        .await
        .unwrap_err();
    assert!(matches!(missing_err, AppError::Upstream(_)));

    let comments = client
        .list_issue_comments("tok", "Hebilicious", "kazix", 9)
        .await
        .unwrap();
    assert_eq!(comments.len(), 102);
    assert_eq!(comments[0].body, "");
    assert!(!comments[100].is_bot);
    assert!(comments[101].is_bot);
    assert_eq!(comments[101].id, 102);
}

#[tokio::test]
async fn webhook_merged_release_pr_creates_package_and_group_tags_and_draft_releases() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli" }
    tag = "npm/v{version}"
  }
}

release {
  mode = "deterministic"
  draft = true
}
"#;
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 88,
        ..Default::default()
    };
    state
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    state.files_by_ref.insert(
        (
            "base-sha".to_owned(),
            "packages/core/package.json".to_owned(),
        ),
        r#"{"name":"@scope/core","version":"1.0.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (
            "base-sha".to_owned(),
            "packages/cli/package.json".to_owned(),
        ),
        r#"{"name":"@scope/cli","version":"1.0.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (
            "merge-sha".to_owned(),
            "packages/core/package.json".to_owned(),
        ),
        r#"{"name":"@scope/core","version":"1.1.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (
            "merge-sha".to_owned(),
            "packages/cli/package.json".to_owned(),
        ),
        r#"{"name":"@scope/cli","version":"1.1.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (
            "merge-sha".to_owned(),
            "packages/core/CHANGELOG.md".to_owned(),
        ),
        "# core\n\n## 1.1.0 (2026-12-10)\n\n### Features\n\n- Add streaming API.\n".to_owned(),
    );
    state.files_by_ref.insert(
        (
            "merge-sha".to_owned(),
            "packages/cli/CHANGELOG.md".to_owned(),
        ),
        "# cli\n\n## 1.1.0 (2026-12-10)\n\n### Fixes\n\n- Update CLI flags.\n".to_owned(),
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let closed_unmerged = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 50,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/50",
            "merged": false,
            "head": { "ref": "kazix-release/main", "sha": "head-sha" },
            "base": { "ref": "main", "sha": "base-sha" }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 88 }
    }))
    .unwrap();
    let sig_unmerged = sign_webhook_body(&rt.env.webhook_secret, &closed_unmerged);
    let ignored = handle_webhook(&rt, "pull_request", &sig_unmerged, &closed_unmerged)
        .await
        .unwrap();
    assert_eq!(ignored.status, "ignored");

    let merged_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 50,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/50",
            "merged": true,
            "merge_commit_sha": "merge-sha",
            "head": { "ref": "kazix-release/main", "sha": "head-sha" },
            "base": { "ref": "main", "sha": "base-sha" }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 88 }
    }))
    .unwrap();
    let sig_merged = sign_webhook_body(&rt.env.webhook_secret, &merged_payload);
    let res = handle_webhook(&rt, "pull_request", &sig_merged, &merged_payload)
        .await
        .unwrap();

    assert_eq!(res.status, "released");
    assert_eq!(res.released, Some(true));
    assert_eq!(res.tags, vec!["core@1.1.0", "cli@1.1.0", "npm/v1.1.0"]);
    assert_eq!(res.packages.len(), 4);

    {
        let s = mock.state.lock().unwrap();
        assert_eq!(
            s.created_tags,
            vec![
                ("core@1.1.0".to_owned(), "merge-sha".to_owned()),
                ("cli@1.1.0".to_owned(), "merge-sha".to_owned()),
                ("npm/v1.1.0".to_owned(), "merge-sha".to_owned()),
            ]
        );
        assert_eq!(s.releases.len(), 3);
        assert!(s.releases["core@1.1.0"].0.draft);
        assert!(s.releases["cli@1.1.0"].0.draft);
        assert!(s.releases["npm/v1.1.0"].0.draft);
        assert!(s.releases["core@1.1.0"].2.contains("Add streaming API."));
        assert!(s.releases["npm/v1.1.0"].2.contains("### core (1.1.0)"));
        assert!(s.releases["npm/v1.1.0"].2.contains("### cli (1.1.0)"));
    }

    let res_again = handle_webhook(&rt, "pull_request", &sig_merged, &merged_payload)
        .await
        .unwrap();
    assert_eq!(res_again.status, "noop");
    assert_eq!(res_again.publications.len(), 3);
    let group = &res_again.publications[2];
    assert_eq!(group.result, "unchanged");
    assert_eq!(group.sha, "merge-sha");
    assert_eq!(group.publication.previous_version.as_deref(), Some("1.0.0"));
    assert!(group.release_id.is_some());
    assert_eq!(res_again.released, Some(false));
    assert!(res_again.tags.is_empty());
    assert!(res_again.packages.is_empty());
    assert_eq!(mock.state.lock().unwrap().created_tags.len(), 3);
    {
        let mut s = mock.state.lock().unwrap();
        s.releases.remove("core@1.1.0");
        s.branches.get_mut("tags/npm/v1.1.0").unwrap().sha = "different".into();
    }
    assert!(
        handle_webhook(&rt, "pull_request", &sig_merged, &merged_payload)
            .await
            .is_err()
    );
    assert_eq!(mock.state.lock().unwrap().releases.len(), 2);
    mock.state
        .lock()
        .unwrap()
        .branches
        .get_mut("tags/npm/v1.1.0")
        .unwrap()
        .sha = "merge-sha".into();
    let repaired = handle_webhook(&rt, "pull_request", &sig_merged, &merged_payload)
        .await
        .unwrap();
    assert_eq!(repaired.tags, ["core@1.1.0"]);
    {
        let mut s = mock.state.lock().unwrap();
        s.files.insert(
            "kazix.pkl".into(),
            config_pkl
                .replace("draft = true", "publish = \"none\"")
                .replace("mode = \"fixed\"", "mode = \"fixed\"; publish = \"tag\""),
        );
        s.branches.remove("tags/npm/v1.1.0");
        s.releases.clear();
    }
    let mixed = handle_webhook(&rt, "pull_request", &sig_merged, &merged_payload)
        .await
        .unwrap();
    assert_eq!(mixed.tags, ["npm/v1.1.0"]);
    assert_eq!(
        mixed
            .publications
            .iter()
            .map(|r| r.result.as_str())
            .collect::<Vec<_>>(),
        ["skipped", "skipped", "tagged"]
    );
    assert!(mock.state.lock().unwrap().releases.is_empty());
}

#[tokio::test]
async fn rest_client_create_tag_and_release_treat_422_already_exists_as_idempotent() {
    let mut already_responses = BTreeMap::new();
    already_responses.insert(
        "https://api.github.com/repos/Hebilicious/kazix/git/refs".to_owned(),
        HttpResponse {
            status: 422,
            body: r#"{"message":"Reference already exists"}"#.to_owned(),
        },
    );
    already_responses.insert(
        "https://api.github.com/repos/Hebilicious/kazix/releases".to_owned(),
        HttpResponse {
            status: 422,
            body: r#"{"message":"Validation Failed","errors":[{"code":"already_exists"}]}"#
                .to_owned(),
        },
    );
    let client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::new(Mutex::new(MockHttpState {
            responses: already_responses,
            recorded: Vec::new(),
        })),
    });

    assert!(
        !client
            .create_tag_ref("tok", "Hebilicious", "kazix", "v1.0.0", "deadbeef")
            .await
            .unwrap()
    );
    assert!(
        client
            .create_release(
                "tok",
                "Hebilicious",
                "kazix",
                CreateReleaseRequest {
                    tag_name: "v1.0.0",
                    target_commitish: "deadbeef",
                    name: "v1.0.0",
                    body: "notes",
                    draft: false,
                    prerelease: false,
                },
            )
            .await
            .unwrap()
            .is_none()
    );

    let mut invalid_responses = BTreeMap::new();
    invalid_responses.insert(
        "https://api.github.com/repos/Hebilicious/kazix/git/refs".to_owned(),
        HttpResponse {
            status: 422,
            body: r#"{"message":"Reference is invalid"}"#.to_owned(),
        },
    );
    invalid_responses.insert(
        "https://api.github.com/repos/Hebilicious/kazix/releases".to_owned(),
        HttpResponse {
            status: 422,
            body: r#"{"message":"Validation Failed","errors":[{"code":"invalid"}]}"#.to_owned(),
        },
    );
    let strict_client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::new(Mutex::new(MockHttpState {
            responses: invalid_responses,
            recorded: Vec::new(),
        })),
    });
    assert!(matches!(
        strict_client
            .create_tag_ref("tok", "Hebilicious", "kazix", "v1.0.0", "deadbeef")
            .await
            .unwrap_err(),
        AppError::Upstream(msg) if msg.contains("422")
    ));
    assert!(matches!(
        strict_client
            .create_release(
                "tok",
                "Hebilicious",
                "kazix",
                CreateReleaseRequest {
                    tag_name: "v1.0.0",
                    target_commitish: "deadbeef",
                    name: "v1.0.0",
                    body: "notes",
                    draft: false,
                    prerelease: false,
                },
            )
            .await
            .unwrap_err(),
        AppError::Upstream(msg) if msg.contains("422")
    ));
}

#[tokio::test]
async fn push_webhook_synthesizes_conventional_commit_release_pr_in_notes_or_commits_mode() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 88,
        tags: vec!["core@0.1.0".to_owned()],
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: "main-sha-2".to_owned(),
            tree_sha: "tree-sha-2".to_owned(),
        },
    );
    state.files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    displayName = "@hebilicious/core"
  }
}

release {
  mode = "deterministic"
  source = "notes-or-commits"
}
"#
        .to_owned(),
    );
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@hebilicious/core","version":"0.1.0"}"#.to_owned(),
    );
    state.commits_by_cutoff.insert(
        Some("core@0.1.0".to_owned()),
        vec![CommitRecord {
            sha: "abc1234deadbeef0000000000000000000000000".to_owned(),
            message: "feat(core): stream parsed tokens (#51)\n\nAvoids buffering large documents."
                .to_owned(),
            files: vec!["packages/core/src/index.ts".to_owned()],
        }],
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": "main-sha-2",
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 88 }
    }))
    .unwrap();
    let sig = sign_webhook_body(&rt.env.webhook_secret, &payload);
    let res = handle_webhook(&rt, "push", &sig, &payload).await.unwrap();
    assert_eq!(res.status, "updated");
    assert_eq!(res.bumped_packages, vec!["core"]);

    let s = mock.state.lock().unwrap();
    assert!(
        s.last_tree_updates.iter().all(|e| e.sha.is_some()),
        "virtual commit notes must not emit tree deletions: {:?}",
        s.last_tree_updates
    );
    let cl_sha = s
        .last_tree_updates
        .iter()
        .find(|e| e.path == "packages/core/CHANGELOG.md")
        .and_then(|e| e.sha.as_ref())
        .unwrap();
    let cl = &s.blobs[cl_sha];
    assert!(cl.starts_with("# @hebilicious/core\n\n"), "{cl}");
    assert!(
        cl.contains("## [0.2.0](https://github.com/Hebilicious/kazix-demo/compare/core@0.1.0...core@0.2.0) (2026-10-08)"),
        "{cl}"
    );
    assert!(
        cl.contains("- stream parsed tokens ([#51](https://github.com/Hebilicious/kazix-demo/pull/51), [`abc1234`](https://github.com/Hebilicious/kazix-demo/commit/abc1234deadbeef0000000000000000000000000))"),
        "{cl}"
    );
    assert!(!cl.contains("Avoids buffering large documents."), "{cl}");
}

struct RecordedRequest {
    url: String,
    body: Option<String>,
}

struct QueueHttpTransport {
    graphql_responses: Mutex<std::collections::VecDeque<HttpResponse>>,
    rest_responses: BTreeMap<String, HttpResponse>,
    recorded: Arc<Mutex<Vec<RecordedRequest>>>,
}

impl HttpTransport for QueueHttpTransport {
    fn send<'a>(
        &'a self,
        method: HttpMethod,
        url: &'a str,
        _bearer: Option<&'a str>,
        _accept: &'a str,
        json_body: Option<String>,
    ) -> BoxFuture<'a, HttpResponse> {
        self.recorded.lock().unwrap().push(RecordedRequest {
            url: url.to_owned(),
            body: json_body,
        });
        let resp = if url.ends_with("/graphql") {
            assert_eq!(method, HttpMethod::Post, "GraphQL must use POST");
            self.graphql_responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(HttpResponse {
                    status: 500,
                    body: "missing queued graphql response".into(),
                })
        } else {
            assert_eq!(method, HttpMethod::Get, "commit detail must use GET");
            self.rest_responses
                .get(url)
                .cloned()
                .unwrap_or(HttpResponse {
                    status: 404,
                    body: String::new(),
                })
        };
        Box::pin(async move { Ok(resp) })
    }
}

#[tokio::test]
async fn rest_client_list_package_commits_batches_graphql_paginates_and_handles_over_50_exact_prefix()
 {
    let cfg = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["catalog-py"] = module.pythonPackage("packages/catalog/python")
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  source = "commits"
  commitTypes {
    ["refactor"] { bump = "patch"; kind = "improvement" }
  }
}
"#,
    )
    .unwrap();

    let queries = vec![
        build_package_commit_query(&cfg, "catalog-py", Some("pypi/v0.10.0".into())),
        build_package_commit_query(&cfg, "core", Some("core@0.1.0".into())),
    ];

    let core_page1: Vec<_> = (0..100)
        .map(|i| {
            let msg = if i < 50 {
                format!("feat(core): feature {i}")
            } else if i < 55 {
                format!("refactor(core): cleanup {i}")
            } else {
                format!("chore: skip {i}")
            };
            serde_json::json!({ "oid": format!("core-sha-{i:03}"), "message": msg })
        })
        .collect();
    let mut core_page2: Vec<_> = (100..110)
        .map(|i| {
            serde_json::json!({
                "oid": format!("core-sha-{i:03}"),
                "message": format!("fix(core): bugfix {i}")
            })
        })
        .collect();
    core_page2.push(serde_json::json!({ "oid": "core-base-oid", "message": "chore: release" }));

    let initial_gql = serde_json::json!({
        "data": {
            "repository": {
                "head": {
                    "oid": "head-oid",
                    "q0": {
                        "nodes": [{ "oid": "py-base-oid", "message": "chore(release): 0.10.0" }],
                        "pageInfo": { "hasNextPage": true, "endCursor": "ignored" }
                    },
                    "q1": {
                        "nodes": [{ "oid": "py-base-oid", "message": "chore(release): 0.10.0" }],
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    },
                    "q2": {
                        "nodes": core_page1,
                        "pageInfo": { "hasNextPage": true, "endCursor": "cursor-page-2" }
                    },
                    "q3": {
                        "nodes": [{ "oid": "core-base-oid", "message": "chore(release): 0.1.0" }],
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    }
                },
                "b0": {
                    "oid": "py-base-oid",
                    "q0": { "nodes": [{ "oid": "py-base-oid" }] },
                    "q1": { "nodes": [{ "oid": "py-base-oid" }] }
                },
                "b1": {
                    "oid": "core-base-oid",
                    "q2": { "nodes": [{ "oid": "core-base-oid" }] },
                    "q3": { "nodes": [{ "oid": "core-base-oid" }] }
                }
            }
        }
    });
    let page2_gql = serde_json::json!({
        "data": {
            "repository": {
                "target": {
                    "q": {
                        "nodes": core_page2,
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    }
                }
            }
        }
    });

    let recorded = Arc::new(Mutex::new(Vec::new()));
    let transport = QueueHttpTransport {
        graphql_responses: Mutex::new(std::collections::VecDeque::from([
            HttpResponse {
                status: 200,
                body: initial_gql.to_string(),
            },
            HttpResponse {
                status: 200,
                body: page2_gql.to_string(),
            },
        ])),
        rest_responses: BTreeMap::new(),
        recorded: Arc::clone(&recorded),
    };

    let client = GitHubRestClient::with_transport(transport);
    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &queries,
            &cfg.release.commit_types,
        )
        .await
        .unwrap();

    assert!(by_pkg["catalog-py"].is_empty());
    assert_eq!(by_pkg["core"].len(), 65);
    let resolved = kazix_core::conventional::resolve_notes_from_commits(&cfg, &[], &by_pkg);
    assert_eq!(resolved.notes.len(), 65);

    let reqs = recorded.lock().unwrap();
    assert_eq!(
        reqs.len(),
        2,
        "expected only 2 GraphQL requests and 0 REST detail fetches"
    );
    let batch_body: serde_json::Value =
        serde_json::from_str(reqs[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(batch_body["variables"]["p0"], "packages/catalog/python");
    assert_eq!(
        batch_body["variables"]["p1"],
        "packages/catalog/python/CHANGELOG.md"
    );
    assert_eq!(batch_body["variables"]["p2"], "packages/core");
    assert_eq!(batch_body["variables"]["p3"], "packages/core/CHANGELOG.md");

    let page2_body: serde_json::Value =
        serde_json::from_str(reqs[1].body.as_deref().unwrap()).unwrap();
    assert_eq!(page2_body["variables"]["path"], "packages/core");
    assert_eq!(page2_body["variables"]["cursor"], "cursor-page-2");
}

#[tokio::test]
async fn rest_client_list_package_commits_inspects_changelog_only_commits_and_skips_false_release()
{
    let cfg = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  source = "commits"
}
"#,
    )
    .unwrap();

    let gql = serde_json::json!({
        "data": {
            "repository": {
                "head": {
                    "oid": "head-oid",
                    "q0": {
                        "nodes": [
                            { "oid": "sha-changelog-only", "message": "fix(core): fix typo in changelog" },
                            { "oid": "sha-real-code", "message": "feat(core): add parser" }
                        ],
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    },
                    "q1": {
                        "nodes": [
                            { "oid": "sha-changelog-only", "message": "fix(core): fix typo in changelog" }
                        ],
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    }
                }
            }
        }
    });

    let recorded = Arc::new(Mutex::new(Vec::new()));
    let client = GitHubRestClient::with_transport(QueueHttpTransport {
        graphql_responses: Mutex::new(std::collections::VecDeque::from([HttpResponse {
            status: 200,
            body: gql.to_string(),
        }])),
        rest_responses: BTreeMap::from([(
            "https://api.github.com/repos/Hebilicious/kazix/commits/sha-changelog-only".to_owned(),
            HttpResponse {
                status: 200,
                body:
                    serde_json::json!({ "files": [{ "filename": "packages/core/CHANGELOG.md" }] })
                        .to_string(),
            },
        )]),
        recorded: Arc::clone(&recorded),
    });

    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &[build_package_commit_query(&cfg, "core", None)],
            &cfg.release.commit_types,
        )
        .await
        .unwrap();
    let resolved = kazix_core::conventional::resolve_notes_from_commits(&cfg, &[], &by_pkg);
    assert_eq!(resolved.notes.len(), 1);
    assert_eq!(resolved.notes[0].summary, "add parser");

    let reqs = recorded.lock().unwrap();
    let rest_urls: Vec<&str> = reqs
        .iter()
        .filter(|r| !r.url.ends_with("/graphql"))
        .map(|r| r.url.as_str())
        .collect();
    assert_eq!(
        rest_urls,
        vec!["https://api.github.com/repos/Hebilicious/kazix/commits/sha-changelog-only"]
    );
}

#[tokio::test]
async fn rest_client_list_package_commits_rejects_wildcard_over_detail_cap() {
    let cfg = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["wild"] {
    paths { "crates/*/src/**" }
    version {
      bump = "release"
      files {
        new TomlVersionFile { path = "Cargo.toml"; table = "package"; key = "version" }
      }
    }
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#,
    )
    .unwrap();

    let queries = vec![build_package_commit_query(&cfg, "wild", None)];
    let nodes: Vec<_> = (0..51)
        .map(|i| serde_json::json!({ "oid": format!("wild-sha-{i:02}"), "message": format!("feat: item {i}") }))
        .collect();
    let gql = serde_json::json!({
        "data": {
            "repository": {
                "head": {
                    "oid": "head-oid",
                    "q0": {
                        "nodes": nodes,
                        "pageInfo": { "hasNextPage": false, "endCursor": null }
                    }
                }
            }
        }
    });

    let client = GitHubRestClient::with_transport(QueueHttpTransport {
        graphql_responses: Mutex::new(std::collections::VecDeque::from([HttpResponse {
            status: 200,
            body: gql.to_string(),
        }])),
        rest_responses: BTreeMap::new(),
        recorded: Arc::new(Mutex::new(Vec::new())),
    });
    let err = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &queries,
            &cfg.release.commit_types,
        )
        .await
        .unwrap_err();
    match err {
        AppError::Upstream(msg) => assert!(msg.contains("50"), "{msg}"),
        other => panic!("unexpected error: {other:?}"),
    }
}

fn simple_core_cfg() -> kazix_core::config::Config {
    kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"
packages { ["core"] = module.npmPackage("packages/core") }
release { mode = "deterministic"; source = "commits" }
"#,
    )
    .unwrap()
}

fn gql_target_page(nodes: serde_json::Value, end_cursor: Option<&str>) -> serde_json::Value {
    serde_json::json!({
        "data": {
            "repository": {
                "target": {
                    "q": {
                        "nodes": nodes,
                        "pageInfo": { "hasNextPage": end_cursor.is_some(), "endCursor": end_cursor }
                    }
                }
            }
        }
    })
}

fn queue_client(
    gql_pages: impl IntoIterator<Item = serde_json::Value>,
    rest_files: impl IntoIterator<Item = (&'static str, &'static [&'static str])>,
) -> (
    GitHubRestClient<QueueHttpTransport>,
    Arc<Mutex<Vec<RecordedRequest>>>,
) {
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let graphql_responses = gql_pages
        .into_iter()
        .map(|body| HttpResponse {
            status: 200,
            body: body.to_string(),
        })
        .collect();
    let rest_responses = rest_files
        .into_iter()
        .map(|(sha, files)| {
            let entries: Vec<_> = files
                .iter()
                .map(|f| serde_json::json!({ "filename": f }))
                .collect();
            (
                format!("https://api.github.com/repos/Hebilicious/kazix/commits/{sha}"),
                HttpResponse {
                    status: 200,
                    body: serde_json::json!({ "files": entries }).to_string(),
                },
            )
        })
        .collect();
    let client = GitHubRestClient::with_transport(QueueHttpTransport {
        graphql_responses: Mutex::new(graphql_responses),
        rest_responses,
        recorded: Arc::clone(&recorded),
    });
    (client, recorded)
}

#[tokio::test]
async fn rest_client_list_package_commits_does_not_release_package_for_overlapping_parent_wildcard_docs()
 {
    let overlap_cfg = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"
packages {
  ["docs"] = module.toolingPackage(new { "packages/*/docs/**" })
  ["foo"] = module.npmPackage("packages/foo")
}
release { mode = "deterministic"; source = "commits" }
"#,
    )
    .unwrap();
    let gql = serde_json::json!({
        "data": { "repository": { "head": {
            "oid": "head-oid",
            "q0": {
                "nodes": [{ "oid": "sha-docs-only", "message": "feat(foo): add guide" }],
                "pageInfo": { "hasNextPage": false, "endCursor": null }
            }
        }}}
    });
    let (client, _) = queue_client(
        [gql],
        [("sha-docs-only", &["packages/foo/docs/guide.md"][..])],
    );
    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &[build_package_commit_query(&overlap_cfg, "foo", None)],
            &overlap_cfg.release.commit_types,
        )
        .await
        .unwrap();
    assert!(
        kazix_core::conventional::resolve_notes_from_commits(&overlap_cfg, &[], &by_pkg)
            .notes
            .is_empty()
    );
}

#[tokio::test]
async fn rest_client_list_package_commits_fails_when_next_page_lacks_end_cursor() {
    let cfg = simple_core_cfg();
    let gql = serde_json::json!({
        "data": { "repository": { "head": {
            "oid": "head-oid",
            "q0": {
                "nodes": [{ "oid": "sha-1", "message": "feat: one" }],
                "pageInfo": { "hasNextPage": true, "endCursor": null }
            },
            "q1": { "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": null } }
        }}}
    });
    let (client, _) = queue_client([gql], []);
    let err = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &[build_package_commit_query(&cfg, "core", None)],
            &cfg.release.commit_types,
        )
        .await
        .unwrap_err();
    match err {
        AppError::Upstream(msg) => assert!(msg.contains("endCursor"), "{msg}"),
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn rest_client_list_package_commits_does_not_release_literal_path_on_child_file() {
    let cfg = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"
packages {
  ["doc-file"] {
    paths { "docs" }
    version {
      bump = "release"
      files { new JsonVersionFile { path = "package.json"; key = "version" } }
    }
  }
}
release { mode = "deterministic"; source = "commits" }
"#,
    )
    .unwrap();
    let gql = serde_json::json!({
        "data": { "repository": { "head": {
            "oid": "head-oid",
            "q0": {
                "nodes": [{ "oid": "sha-child-file", "message": "feat: add guide" }],
                "pageInfo": { "hasNextPage": false, "endCursor": null }
            }
        }}}
    });
    let (client, _) = queue_client([gql], [("sha-child-file", &["docs/guide.md"][..])]);
    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "main",
            &[build_package_commit_query(&cfg, "doc-file", None)],
            &cfg.release.commit_types,
        )
        .await
        .unwrap();
    assert!(
        kazix_core::conventional::resolve_notes_from_commits(&cfg, &[], &by_pkg)
            .notes
            .is_empty()
    );
}

#[tokio::test]
async fn rest_client_list_package_commits_keeps_side_branch_commits_across_pages_after_merge() {
    let cfg = simple_core_cfg();
    let page1 = serde_json::json!({
        "data": { "repository": {
            "head": {
                "oid": "merge-oid",
                "q0": {
                    "nodes": [
                        { "oid": "merge-oid", "message": "Merge pull request #9", "parents": { "totalCount": 2 } },
                        { "oid": "released-shared", "message": "fix: already released", "parents": { "totalCount": 1 } }
                    ],
                    "pageInfo": { "hasNextPage": true, "endCursor": "merge-page-2" }
                },
                "q1": {
                    "nodes": [{ "oid": "cutoff-base-oid", "message": "chore: release 0.1.0", "parents": { "totalCount": 1 } }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            },
            "b0": {
                "oid": "cutoff-base-oid",
                "q0": {
                    "nodes": [{ "oid": "cutoff-base-oid" }, { "oid": "released-shared" }],
                    "pageInfo": { "hasNextPage": true, "endCursor": "base-page-2" }
                },
                "q1": {
                    "nodes": [{ "oid": "cutoff-base-oid" }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            }
        }}
    });
    let base_p2 = gql_target_page(serde_json::json!([{ "oid": "older-released" }]), None);
    let head_p2 = gql_target_page(
        serde_json::json!([{ "oid": "older-released", "message": "fix(core): ancient release", "parents": { "totalCount": 1 } }]),
        Some("merge-page-3"),
    );
    let head_p3 = gql_target_page(
        serde_json::json!([
            { "oid": "side-branch-feat", "message": "feat(core): from side branch", "parents": { "totalCount": 1 } },
            { "oid": "cutoff-base-oid", "message": "chore: release 0.1.0", "parents": { "totalCount": 1 } }
        ]),
        None,
    );

    let (client, recorded) = queue_client([page1, base_p2, head_p2, head_p3], []);
    let merged = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "merge-oid",
            &[build_package_commit_query(
                &cfg,
                "core",
                Some("core@0.1.0".into()),
            )],
            &cfg.release.commit_types,
        )
        .await
        .unwrap();
    assert_eq!(merged["core"].len(), 1);
    assert_eq!(merged["core"][0].sha, "side-branch-feat");
    assert!(
        recorded
            .lock()
            .unwrap()
            .iter()
            .all(|r| r.url.ends_with("/graphql")),
        "expected 0 REST detail fetches for exact-prefix merge history"
    );
}

#[tokio::test]
async fn rest_client_list_package_commits_stops_linearly_at_released_merge_commit() {
    let cfg = simple_core_cfg();
    let gql = serde_json::json!({
        "data": { "repository": {
            "head": {
                "oid": "new-linear-oid",
                "q0": {
                    "nodes": [
                        { "oid": "new-linear-oid", "message": "feat(core): new linear commit", "parents": { "totalCount": 1 } },
                        { "oid": "released-merge-oid", "message": "Merge pull request #5", "parents": { "totalCount": 2 } }
                    ],
                    "pageInfo": { "hasNextPage": true, "endCursor": "should-not-fetch-head" }
                },
                "q1": {
                    "nodes": [{ "oid": "released-merge-oid", "message": "Merge pull request #5", "parents": { "totalCount": 2 } }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            },
            "b0": {
                "oid": "released-merge-oid",
                "q0": {
                    "nodes": [{ "oid": "released-merge-oid" }],
                    "pageInfo": { "hasNextPage": true, "endCursor": "should-not-fetch-base" }
                },
                "q1": {
                    "nodes": [{ "oid": "released-merge-oid" }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                }
            }
        }}
    });
    let (client, _) = queue_client([gql], []);
    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "new-linear-oid",
            &[build_package_commit_query(
                &cfg,
                "core",
                Some("core@0.1.0".into()),
            )],
            &cfg.release.commit_types,
        )
        .await
        .unwrap();
    assert_eq!(by_pkg["core"].len(), 1);
    assert_eq!(by_pkg["core"][0].sha, "new-linear-oid");
}

#[tokio::test]
async fn rest_client_list_package_commits_skips_merge_commit_found_on_later_base_page() {
    let cfg = simple_core_cfg();
    let page1 = serde_json::json!({
        "data": { "repository": {
            "head": {
                "oid": "released-merge-p2",
                "q0": {
                    "nodes": [{ "oid": "released-merge-p2", "message": "feat(core): merge already on base page 2", "parents": { "totalCount": 2 } }],
                    "pageInfo": { "hasNextPage": false, "endCursor": null }
                },
                "q1": { "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": null } }
            },
            "b0": {
                "oid": "cutoff-base-oid",
                "q0": {
                    "nodes": [{ "oid": "cutoff-base-oid" }],
                    "pageInfo": { "hasNextPage": true, "endCursor": "base-p2" }
                },
                "q1": { "nodes": [], "pageInfo": { "hasNextPage": false, "endCursor": null } }
            }
        }}
    });
    let base_p2 = gql_target_page(serde_json::json!([{ "oid": "released-merge-p2" }]), None);
    let (client, _) = queue_client([page1, base_p2], []);
    let by_pkg = client
        .list_package_commits(
            "tok",
            "Hebilicious",
            "kazix",
            "released-merge-p2",
            &[build_package_commit_query(
                &cfg,
                "core",
                Some("core@0.1.0".into()),
            )],
            &cfg.release.commit_types,
        )
        .await
        .unwrap();
    assert!(by_pkg["core"].is_empty());
}

#[tokio::test]
async fn push_and_merged_pr_webhooks_handle_tag_only_go_module_from_github_tags() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 91,
        tags: vec!["sdk/client/v0.4.0".to_owned()],
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: "main-sha-go".to_owned(),
            tree_sha: "tree-sha-go".to_owned(),
        },
    );
    state.files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["client"] = module.goModule("sdk/client")
}

release {
  mode = "deterministic"
}
"#
        .to_owned(),
    );
    state.files.insert(
        ".kazix/notes/add-retry.json".to_owned(),
        r#"{
  "summary": "Add exponential backoff.",
  "kind": "feature",
  "changes": { "client": "minor" }
}"#
        .to_owned(),
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": "main-sha-go",
        "repository": { "name": "go-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 91 }
    }))
    .unwrap();
    let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
    let push_res = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_res.status, "updated");
    assert_eq!(push_res.bumped_packages, vec!["client"]);

    let cl_text = {
        let s = mock.state.lock().unwrap();
        let written: Vec<&str> = s
            .last_tree_updates
            .iter()
            .filter(|e| e.sha.is_some())
            .map(|e| e.path.as_str())
            .collect();
        assert_eq!(written, vec!["sdk/client/CHANGELOG.md"]);
        let cl_sha = s
            .last_tree_updates
            .iter()
            .find(|e| e.path == "sdk/client/CHANGELOG.md")
            .and_then(|e| e.sha.as_ref())
            .unwrap();
        let cl = s.blobs[cl_sha].clone();
        assert!(cl.contains("0.5.0"), "{cl}");
        cl
    };

    {
        let mut s = mock.state.lock().unwrap();
        s.files_by_ref.insert(
            (
                "merge-sha-go".to_owned(),
                "sdk/client/CHANGELOG.md".to_owned(),
            ),
            cl_text,
        );
    }

    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 7,
            "html_url": "https://github.com/Hebilicious/go-demo/pull/7",
            "merged": true,
            "merge_commit_sha": "merge-sha-go",
            "head": { "ref": "kazix-release/main", "sha": "release-head" },
            "base": { "ref": "main", "sha": "main-sha-go" }
        },
        "repository": { "name": "go-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 91 }
    }))
    .unwrap();
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["sdk/client/v0.5.0"]);
}

#[tokio::test]
async fn push_and_merged_pr_webhooks_support_release_branches_and_per_package_strategy() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 95,
        ..Default::default()
    };
    state.branches.insert(
        "heads/release/1.x".to_owned(),
        GitCommitInfo {
            sha: "rel-1x-sha".to_owned(),
            tree_sha: "rel-1x-tree".to_owned(),
        },
    );
    state.files.insert(
        "kazix.pkl".to_owned(),
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
}

release {
  mode = "deterministic"
  prStrategy = "per-package"
}

app {
  releaseBranches {
    "main"
    "release/*"
  }
}
"#
        .to_owned(),
    );
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@scope/core","version":"1.0.0"}"#.to_owned(),
    );
    state.files.insert(
        "packages/cli/package.json".to_owned(),
        r#"{"name":"@scope/cli","version":"1.0.0","dependencies":{"@scope/core":"^1.0.0"}}"#
            .to_owned(),
    );
    state.files.insert(
        ".kazix/notes/backport-fix.json".to_owned(),
        r#"{"summary":"Backport parser fix.","kind":"fix","changes":{"core":"patch"}}"#.to_owned(),
    );

    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };

    // Unconfigured non-default branch remains ignored.
    let ignored_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/feature/unrelated",
        "after": "feat-sha",
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 95 }
    }))
    .unwrap();
    let ignored_sig = sign_webhook_body(&rt.env.webhook_secret, &ignored_payload);
    let ignored_res = handle_webhook(&rt, "push", &ignored_sig, &ignored_payload)
        .await
        .unwrap();
    assert_eq!(ignored_res.status, "ignored");
    assert!(
        ignored_res
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("not a configured release branch")),
        "{:?}",
        ignored_res.reason
    );

    // Configured glob release branch `release/1.x` is processed with per-package PRs.
    let rel_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/release/1.x",
        "after": "rel-1x-sha",
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 95 }
    }))
    .unwrap();
    let rel_sig = sign_webhook_body(&rt.env.webhook_secret, &rel_payload);
    let rel_res = handle_webhook(&rt, "push", &rel_sig, &rel_payload)
        .await
        .unwrap();
    assert_eq!(rel_res.status, "updated");
    assert_eq!(rel_res.bumped_packages, vec!["core", "cli"]);
    assert_eq!(rel_res.prs.len(), 2);
    assert_eq!(rel_res.prs[0].package.as_deref(), Some("core"));
    assert_eq!(rel_res.prs[0].branch, "kazix-release/release/1.x/core");
    assert_eq!(rel_res.prs[1].package.as_deref(), Some("cli"));
    assert_eq!(rel_res.prs[1].branch, "kazix-release/release/1.x/cli");

    {
        let s = mock.state.lock().unwrap();
        assert_eq!(s.created_pr_count, 2);
        assert!(s.open_prs.iter().any(|(head, base, _)| {
            head == "kazix-release/release/1.x/core" && base == "release/1.x"
        }));
        assert!(s.open_prs.iter().any(|(head, base, _)| {
            head == "kazix-release/release/1.x/cli" && base == "release/1.x"
        }));
    }

    // Merging the per-package `core` release PR tags only `core@1.0.1`.
    {
        let mut s = mock.state.lock().unwrap();
        s.files_by_ref.insert(
            (
                "merge-core-sha".to_owned(),
                "packages/core/package.json".to_owned(),
            ),
            r#"{"name":"@scope/core","version":"1.0.1"}"#.to_owned(),
        );
        s.files_by_ref.insert(
            (
                "merge-core-sha".to_owned(),
                "packages/core/CHANGELOG.md".to_owned(),
            ),
            "# @scope/core\n\n## 1.0.1 (2026-10-08)\n\n### Fixes\n\n- Backport parser fix.\n"
                .to_owned(),
        );
    }

    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 12,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/12",
            "merged": true,
            "merge_commit_sha": "merge-core-sha",
            "head": { "ref": "kazix-release/release/1.x/core", "sha": "core-pr-head" },
            "base": { "ref": "release/1.x", "sha": "rel-1x-sha" }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 95 }
    }))
    .unwrap();
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["core@1.0.1"]);
    assert_eq!(merge_res.bumped_packages, vec!["core"]);
}

#[tokio::test]
async fn publication_discovers_draft_beyond_first_page() {
    let list = "https://api.github.com/repos/owner/project/releases?per_page=100";
    let old = serde_json::json!({"id":1,"tag_name":"old","draft":true});
    let responses = BTreeMap::from([
        (
            format!("{list}&page=1"),
            HttpResponse {
                status: 200,
                body: serde_json::to_string(&vec![old; 100]).unwrap(),
            },
        ),
        (
            format!("{list}&page=2"),
            HttpResponse {
                status: 200,
                body: r#"[{"id":123,"tag_name":"suite/1.0.0","draft":true}]"#.into(),
            },
        ),
    ]);
    let client = GitHubRestClient::with_transport(MockHttpTransport {
        state: Arc::new(Mutex::new(MockHttpState {
            responses,
            recorded: Vec::new(),
        })),
    });
    let draft = client
        .get_release_by_tag("tok", "owner", "project", "suite/1.0.0")
        .await
        .unwrap()
        .unwrap();
    assert!(draft.draft);
    assert_eq!(draft.id, 123);
}

#[tokio::test]
async fn push_before_merged_release_pr_tag_opens_no_duplicate_release_pr() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["capnp-blood"] {
    paths { "src/**"; "Cargo.toml" }
    changelog = "CHANGELOG.md"
    version {
      bump = "release"
      files {
        new TomlVersionFile { path = "Cargo.toml"; table = "package"; key = "version" }
      }
    }
  }
}

release {
  `package` = "capnp-blood"
  mode = "deterministic"
  source = "notes-or-commits"
  tag = "v{version}"
  preMajor {
    majorAsMinor = true
  }
}
"#;
    let base_sha = "8417afd0d84f7617c9c45d3a7b9276dc001090ef";
    let merge_sha = "e78de10e029319ec40d4610b81cb7b33e06dc26d";
    let changelog_0_2_0 = "# capnp-blood\n\n## [0.2.0](https://github.com/Hebilicious/capnp-blood/compare/v0.1.0...v0.2.0) (2026-12-25)\n\n### Features\n\n- add codegen ([#9](https://github.com/Hebilicious/capnp-blood/pull/9), [`8417afd`](https://github.com/Hebilicious/capnp-blood/commit/8417afd0d84f7617c9c45d3a7b9276dc001090ef))\n";

    let build_mock = || {
        let mut state = MockGitHubState {
            default_branch: "main".to_owned(),
            installation_id: 42,
            tags: vec!["v0.1.0".to_owned()],
            merged_prs: vec![MergedPullRequestInfo {
                number: 4,
                head_ref: "kazix-release/main".to_owned(),
                base_ref: "main".to_owned(),
                base_sha: base_sha.to_owned(),
                merge_commit_sha: merge_sha.to_owned(),
            }],
            ..Default::default()
        };
        state.branches.insert(
            "heads/main".to_owned(),
            GitCommitInfo {
                sha: merge_sha.to_owned(),
                tree_sha: "merge-tree".to_owned(),
            },
        );
        state
            .files
            .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
        state.files.insert(
            "Cargo.toml".to_owned(),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.2.0\"\n".to_owned(),
        );
        state
            .files
            .insert("CHANGELOG.md".to_owned(), changelog_0_2_0.to_owned());
        state.files_by_ref.insert(
            (base_sha.to_owned(), "Cargo.toml".to_owned()),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.1.0\"\n".to_owned(),
        );
        state.files_by_ref.insert(
            (merge_sha.to_owned(), "Cargo.toml".to_owned()),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.2.0\"\n".to_owned(),
        );
        state.files_by_ref.insert(
            (merge_sha.to_owned(), "CHANGELOG.md".to_owned()),
            changelog_0_2_0.to_owned(),
        );
        state.commits_by_cutoff.insert(
            Some("v0.1.0".to_owned()),
            vec![CommitRecord {
                sha: base_sha.to_owned(),
                message: "feat: add codegen (#9)".to_owned(),
                files: vec!["src/lib.rs".to_owned()],
            }],
        );
        MockGitHub {
            state: Arc::new(Mutex::new(state)),
            jwks: Vec::new(),
        }
    };

    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": merge_sha,
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();
    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 4,
            "html_url": "https://github.com/Hebilicious/capnp-blood/pull/4",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/main", "sha": "release-pr-head" },
            "base": { "ref": "main", "sha": base_sha }
        },
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();

    for sequence in [
        vec!["push", "pull_request"],
        vec!["pull_request", "push"],
        vec!["push", "push", "pull_request", "pull_request"],
        vec!["pull_request", "pull_request", "push", "push"],
    ] {
        let mock = build_mock();
        let rt = AppRuntime {
            env: test_env(&app_keys.pkcs1_pem),
            github: &mock,
            jwks: &mock,
            now_secs: TEST_NOW_2026_10_08_UTC,
        };
        let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
        let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);

        for event in &sequence {
            let (sig, body) = if *event == "push" {
                (&push_sig, &push_payload)
            } else {
                (&merge_sig, &merge_payload)
            };
            let res = handle_webhook(&rt, event, sig, body).await.unwrap();
            assert!(
                res.prs.is_empty(),
                "sequence {sequence:?} event {event} opened unexpected PR: {res:?}"
            );
            if *event == "push" {
                assert_eq!(res.status, "noop", "sequence {sequence:?}: {res:?}");
            }
        }

        let s = mock.state.lock().unwrap();
        assert_eq!(s.created_pr_count, 0, "sequence {sequence:?}");
        assert_eq!(s.updated_pr_count, 0, "sequence {sequence:?}");
        assert!(s.open_prs.is_empty(), "sequence {sequence:?}");
        assert_eq!(
            s.created_tags,
            vec![("v0.2.0".to_owned(), merge_sha.to_owned())],
            "sequence {sequence:?}"
        );
        assert!(s.releases.contains_key("v0.2.0"), "sequence {sequence:?}");
    }
}

#[tokio::test]
async fn post_merge_commits_get_release_pr_regardless_of_webhook_order() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["capnp-blood"] {
    paths { "src/**"; "Cargo.toml" }
    changelog = "CHANGELOG.md"
    version {
      bump = "release"
      files {
        new TomlVersionFile { path = "Cargo.toml"; table = "package"; key = "version" }
      }
    }
  }
}

release {
  `package` = "capnp-blood"
  mode = "deterministic"
  source = "notes-or-commits"
  tag = "v{version}"
  preMajor {
    majorAsMinor = true
  }
}
"#;
    let base_sha = "8417afd0d84f7617c9c45d3a7b9276dc001090ef";
    let merge_sha = "e78de10e029319ec40d4610b81cb7b33e06dc26d";
    let follow_up_sha = "f1234567890abcdef1234567890abcdef1234567";
    let changelog_0_2_0 = "# capnp-blood\n\n## [0.2.0](https://github.com/Hebilicious/capnp-blood/compare/v0.1.0...v0.2.0) (2026-12-25)\n\n### Features\n\n- add codegen ([#9](https://github.com/Hebilicious/capnp-blood/pull/9))\n";

    let build_mock = || {
        let mut state = MockGitHubState {
            default_branch: "main".to_owned(),
            installation_id: 42,
            tags: vec!["v0.1.0".to_owned()],
            merged_prs: vec![MergedPullRequestInfo {
                number: 4,
                head_ref: "kazix-release/main".to_owned(),
                base_ref: "main".to_owned(),
                base_sha: base_sha.to_owned(),
                merge_commit_sha: merge_sha.to_owned(),
            }],
            ..Default::default()
        };
        state.branches.insert(
            "heads/main".to_owned(),
            GitCommitInfo {
                sha: follow_up_sha.to_owned(),
                tree_sha: "follow-up-tree".to_owned(),
            },
        );
        state
            .files
            .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
        state.files.insert(
            "Cargo.toml".to_owned(),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.2.0\"\n".to_owned(),
        );
        state
            .files
            .insert("CHANGELOG.md".to_owned(), changelog_0_2_0.to_owned());
        state.files_by_ref.insert(
            (base_sha.to_owned(), "Cargo.toml".to_owned()),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.1.0\"\n".to_owned(),
        );
        state.files_by_ref.insert(
            (merge_sha.to_owned(), "Cargo.toml".to_owned()),
            "[package]\nname = \"capnp-blood\"\nversion = \"0.2.0\"\n".to_owned(),
        );
        state.files_by_ref.insert(
            (merge_sha.to_owned(), "CHANGELOG.md".to_owned()),
            changelog_0_2_0.to_owned(),
        );
        state.commits_by_head_and_cutoff.insert(
            (follow_up_sha.to_owned(), Some("v0.1.0".to_owned())),
            vec![
                CommitRecord {
                    sha: follow_up_sha.to_owned(),
                    message: "fix: handle empty union (#12)".to_owned(),
                    files: vec!["src/lib.rs".to_owned()],
                },
                CommitRecord {
                    sha: base_sha.to_owned(),
                    message: "feat: add codegen (#9)".to_owned(),
                    files: vec!["src/lib.rs".to_owned()],
                },
            ],
        );
        state.commits_by_head_and_cutoff.insert(
            (follow_up_sha.to_owned(), Some("v0.2.0".to_owned())),
            vec![CommitRecord {
                sha: follow_up_sha.to_owned(),
                message: "fix: handle empty union (#12)".to_owned(),
                files: vec!["src/lib.rs".to_owned()],
            }],
        );
        MockGitHub {
            state: Arc::new(Mutex::new(state)),
            jwks: Vec::new(),
        }
    };

    let push_merge = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": merge_sha,
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();
    let push_follow_up = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": follow_up_sha,
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();
    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 4,
            "html_url": "https://github.com/Hebilicious/capnp-blood/pull/4",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/main", "sha": "release-pr-head" },
            "base": { "ref": "main", "sha": base_sha }
        },
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();

    for sequence in [
        vec!["push_merge", "push_follow_up", "pull_request"],
        vec!["push_follow_up", "push_merge", "pull_request"],
        vec!["push_merge", "pull_request", "push_follow_up"],
        vec!["push_follow_up", "pull_request", "push_merge"],
        vec!["pull_request", "push_merge", "push_follow_up"],
        vec!["pull_request", "push_follow_up", "push_merge"],
        vec!["push_follow_up", "pull_request", "pull_request"],
        vec!["push_merge", "push_merge", "pull_request", "pull_request"],
    ] {
        let mock = build_mock();
        let rt = AppRuntime {
            env: test_env(&app_keys.pkcs1_pem),
            github: &mock,
            jwks: &mock,
            now_secs: TEST_NOW_2026_10_08_UTC,
        };
        let mut pull_request_count = 0usize;
        for step in &sequence {
            let (event, body) = match *step {
                "push_merge" => ("push", &push_merge),
                "push_follow_up" => ("push", &push_follow_up),
                _ => {
                    pull_request_count += 1;
                    ("pull_request", &merge_payload)
                }
            };
            let sig = sign_webhook_body(&rt.env.webhook_secret, body);
            let res = handle_webhook(&rt, event, &sig, body).await.unwrap();
            if event == "pull_request" && pull_request_count > 1 {
                assert_eq!(
                    res.status, "updated",
                    "redelivery with follow-up PR must not report noop: {res:?}"
                );
                assert_eq!(res.released, Some(false));
            }
        }

        let s = mock.state.lock().unwrap();
        assert_eq!(s.open_prs.len(), 1, "sequence {sequence:?}");
        assert_eq!(s.created_pr_count, 1, "sequence {sequence:?}");
        assert_eq!(
            s.pr_titles.last().map(String::as_str),
            Some("Release capnp-blood 0.2.1"),
            "sequence {sequence:?}: {:?}",
            s.pr_titles
        );
        let cl_sha = s
            .last_tree_updates
            .iter()
            .find(|e| e.path == "CHANGELOG.md")
            .and_then(|e| e.sha.as_ref())
            .unwrap();
        let cl = &s.blobs[cl_sha];
        assert!(cl.contains("compare/v0.2.0...v0.2.1"), "{cl}");
        assert!(cl.contains("handle empty union"), "{cl}");
        assert!(
            !cl.split("## [0.2.0]")
                .next()
                .unwrap()
                .contains("add codegen"),
            "0.2.1 section must not repeat 0.2.0 commit: {cl}"
        );
    }
}

#[tokio::test]
async fn push_opens_first_release_pr_when_untagged_version_has_no_merged_release_pr() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["capnp-blood"] {
    paths { "src/**"; "Cargo.toml" }
    changelog = "CHANGELOG.md"
    version {
      bump = "release"
      files {
        new TomlVersionFile { path = "Cargo.toml"; table = "package"; key = "version" }
      }
    }
  }
}

release {
  `package` = "capnp-blood"
  mode = "deterministic"
  source = "notes-or-commits"
  tag = "v{version}"
  preMajor {
    majorAsMinor = true
  }
}
"#;
    let head_sha = "f1234567890abcdef1234567890abcdef1234567";
    let mut fresh = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 42,
        ..Default::default()
    };
    fresh.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: head_sha.to_owned(),
            tree_sha: "fresh-tree".to_owned(),
        },
    );
    fresh
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    fresh.files.insert(
        "Cargo.toml".to_owned(),
        "[package]\nname = \"capnp-blood\"\nversion = \"0.1.0\"\n".to_owned(),
    );
    fresh.files.insert(
        "CHANGELOG.md".to_owned(),
        "# capnp-blood\n\n## 0.1.0 (2026-01-01)\n\nInitial manual release.\n".to_owned(),
    );
    fresh.commits_by_cutoff.insert(
        None,
        vec![CommitRecord {
            sha: head_sha.to_owned(),
            message: "feat: first kazix feature (#1)".to_owned(),
            files: vec!["src/lib.rs".to_owned()],
        }],
    );
    let fresh_mock = MockGitHub {
        state: Arc::new(Mutex::new(fresh)),
        jwks: Vec::new(),
    };
    let fresh_rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &fresh_mock,
        jwks: &fresh_mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };
    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": head_sha,
        "repository": { "name": "capnp-blood", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 42 }
    }))
    .unwrap();
    let sig = sign_webhook_body(&fresh_rt.env.webhook_secret, &push_payload);
    let fresh_res = handle_webhook(&fresh_rt, "push", &sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(fresh_res.status, "updated");
    assert_eq!(
        fresh_mock.state.lock().unwrap().pr_titles,
        vec!["Release capnp-blood 0.2.0"]
    );
}

#[tokio::test]
async fn webhook_merge_race_handles_per_package_release_branch_without_duplicate() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}

release {
  mode = "deterministic"
  source = "commits"
  prStrategy = "per-package"
}

app {
  releaseBranches {
    "main"
    "release/*"
  }
}
"#;
    let base_sha = "rel-base-sha";
    let merge_sha = "rel-merge-core-sha";
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 95,
        tags: vec![
            "core@1.0.0".to_owned(),
            "cli@1.0.0".to_owned(),
            "core@2.0.0".to_owned(),
        ],
        merged_prs: vec![MergedPullRequestInfo {
            number: 12,
            head_ref: "kazix-release/release/1.x/core".to_owned(),
            base_ref: "release/1.x".to_owned(),
            base_sha: base_sha.to_owned(),
            merge_commit_sha: merge_sha.to_owned(),
        }],
        ..Default::default()
    };
    state.branches.insert(
        "heads/release/1.x".to_owned(),
        GitCommitInfo {
            sha: merge_sha.to_owned(),
            tree_sha: "rel-tree".to_owned(),
        },
    );
    state
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@scope/core","version":"1.0.1"}"#.to_owned(),
    );
    state.files.insert(
        "packages/core/CHANGELOG.md".to_owned(),
        "# @scope/core\n\n## 1.0.1 (2026-10-08)\n\n### Fixes\n\n- Backport parser fix.\n"
            .to_owned(),
    );
    state.files.insert(
        "packages/cli/package.json".to_owned(),
        r#"{"name":"@scope/cli","version":"1.0.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (base_sha.to_owned(), "packages/core/package.json".to_owned()),
        r#"{"name":"@scope/core","version":"1.0.0"}"#.to_owned(),
    );
    state.commits_by_cutoff.insert(
        Some("core@2.0.0".to_owned()),
        vec![CommitRecord {
            sha: "core-fix-sha".to_owned(),
            message: "fix(core): backport parser fix".to_owned(),
            files: vec!["packages/core/src/index.ts".to_owned()],
        }],
    );
    state.commits_by_cutoff.insert(
        Some("cli@1.0.0".to_owned()),
        vec![CommitRecord {
            sha: "cli-fix-sha".to_owned(),
            message: "fix(cli): backport flag fix".to_owned(),
            files: vec!["packages/cli/src/index.ts".to_owned()],
        }],
    );
    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };
    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/release/1.x",
        "after": merge_sha,
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 95 }
    }))
    .unwrap();
    let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
    let push_res = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_res.status, "noop", "{push_res:?}");
    assert_eq!(mock.state.lock().unwrap().created_pr_count, 0);

    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 12,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/12",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/release/1.x/core", "sha": "core-pr-head" },
            "base": { "ref": "release/1.x", "sha": base_sha }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 95 }
    }))
    .unwrap();
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["core@1.0.1"]);
    assert_eq!(merge_res.prs.len(), 1);
    assert_eq!(merge_res.prs[0].package.as_deref(), Some("cli"));
    assert_eq!(merge_res.prs[0].branch, "kazix-release/release/1.x/cli");

    let push_after = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_after.status, "updated");
    assert_eq!(push_after.bumped_packages, vec!["cli"]);
}

#[tokio::test]
async fn webhook_merge_race_handles_fixed_group_with_replaced_package_tags() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    let base_sha = "fixed-base";
    let merge_sha = "fixed-merge";
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 96,
        tags: vec!["npm/v1.0.0".to_owned()],
        merged_prs: vec![MergedPullRequestInfo {
            number: 20,
            head_ref: "kazix-release/main".to_owned(),
            base_ref: "main".to_owned(),
            base_sha: base_sha.to_owned(),
            merge_commit_sha: merge_sha.to_owned(),
        }],
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: merge_sha.to_owned(),
            tree_sha: "fixed-tree".to_owned(),
        },
    );
    state
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    state.files.insert(
        "packages/core/package.json".to_owned(),
        r#"{"name":"@scope/core","version":"1.1.0"}"#.to_owned(),
    );
    state.files.insert(
        "packages/cli/package.json".to_owned(),
        r#"{"name":"@scope/cli","version":"1.1.0"}"#.to_owned(),
    );
    state.files.insert(
        "packages/core/CHANGELOG.md".to_owned(),
        "# core\n\n## 1.1.0 (2026-10-08)\n\n### Features\n\n- Add API.\n".to_owned(),
    );
    state.files.insert(
        "packages/cli/CHANGELOG.md".to_owned(),
        "# cli\n\n## 1.1.0 (2026-10-08)\n\n### Features\n\n- Sync.\n".to_owned(),
    );
    state.files_by_ref.insert(
        (base_sha.to_owned(), "packages/core/package.json".to_owned()),
        r#"{"name":"@scope/core","version":"1.0.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (base_sha.to_owned(), "packages/cli/package.json".to_owned()),
        r#"{"name":"@scope/cli","version":"1.0.0"}"#.to_owned(),
    );
    state.commits_by_cutoff.insert(
        Some("npm/v1.0.0".to_owned()),
        vec![CommitRecord {
            sha: "feat-sha".to_owned(),
            message: "feat(core): add API".to_owned(),
            files: vec!["packages/core/src/index.ts".to_owned()],
        }],
    );
    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };
    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": merge_sha,
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 96 }
    }))
    .unwrap();
    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 20,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/20",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/main", "sha": "fixed-head" },
            "base": { "ref": "main", "sha": base_sha }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 96 }
    }))
    .unwrap();
    let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let push_res = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_res.status, "noop");
    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["npm/v1.1.0"]);
    assert!(merge_res.prs.is_empty());
    assert_eq!(mock.state.lock().unwrap().created_pr_count, 0);
}

#[tokio::test]
async fn webhook_merge_race_handles_linked_group_with_unreleased_sibling() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
}

groups {
  ["sdk"] {
    mode = "linked"
    packages { "a"; "b" }
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    let base_sha = "linked-base";
    let merge_sha = "linked-merge";
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 97,
        tags: vec!["a@1.0.0".to_owned(), "b@1.0.0".to_owned()],
        merged_prs: vec![MergedPullRequestInfo {
            number: 21,
            head_ref: "kazix-release/main".to_owned(),
            base_ref: "main".to_owned(),
            base_sha: base_sha.to_owned(),
            merge_commit_sha: merge_sha.to_owned(),
        }],
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: merge_sha.to_owned(),
            tree_sha: "linked-tree".to_owned(),
        },
    );
    state
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    state.files.insert(
        "packages/a/package.json".to_owned(),
        r#"{"name":"@scope/a","version":"1.1.0"}"#.to_owned(),
    );
    state.files.insert(
        "packages/a/CHANGELOG.md".to_owned(),
        "# a\n\n## 1.1.0 (2026-10-08)\n\n### Features\n\n- Add a.\n".to_owned(),
    );
    state.files.insert(
        "packages/b/package.json".to_owned(),
        r#"{"name":"@scope/b","version":"1.0.0"}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (base_sha.to_owned(), "packages/a/package.json".to_owned()),
        r#"{"name":"@scope/a","version":"1.0.0"}"#.to_owned(),
    );
    state.commits_by_cutoff.insert(
        Some("a@1.0.0".to_owned()),
        vec![CommitRecord {
            sha: "a-feat-sha".to_owned(),
            message: "feat(a): add a".to_owned(),
            files: vec!["packages/a/src/index.ts".to_owned()],
        }],
    );
    state.commits_by_cutoff.insert(
        Some("b@1.0.0".to_owned()),
        vec![CommitRecord {
            sha: "b-fix-sha".to_owned(),
            message: "fix(b): fix b".to_owned(),
            files: vec!["packages/b/src/index.ts".to_owned()],
        }],
    );
    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };
    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": merge_sha,
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 97 }
    }))
    .unwrap();
    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 21,
            "html_url": "https://github.com/Hebilicious/kazix-demo/pull/21",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/main", "sha": "linked-head" },
            "base": { "ref": "main", "sha": base_sha }
        },
        "repository": { "name": "kazix-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 97 }
    }))
    .unwrap();
    let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let push_res = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_res.status, "noop");
    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["a@1.1.0"]);
    assert_eq!(merge_res.prs.len(), 1);
    assert_eq!(merge_res.prs[0].bumped_packages, vec!["b"]);
}

#[tokio::test]
async fn webhook_merge_race_handles_tag_only_package_with_follow_up_note() {
    let app_keys = generate_ephemeral_rsa_keys("app-key");
    let config_pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["client"] = module.goModule("sdk/client")
}

release {
  mode = "deterministic"
  source = "notes-or-commits"
}
"#;
    let base_sha = "go-base";
    let merge_sha = "go-merge";
    let mut state = MockGitHubState {
        default_branch: "main".to_owned(),
        installation_id: 98,
        tags: vec!["sdk/client/v0.4.0".to_owned()],
        merged_prs: vec![MergedPullRequestInfo {
            number: 22,
            head_ref: "kazix-release/main".to_owned(),
            base_ref: "main".to_owned(),
            base_sha: base_sha.to_owned(),
            merge_commit_sha: merge_sha.to_owned(),
        }],
        ..Default::default()
    };
    state.branches.insert(
        "heads/main".to_owned(),
        GitCommitInfo {
            sha: merge_sha.to_owned(),
            tree_sha: "go-tree".to_owned(),
        },
    );
    state
        .files
        .insert("kazix.pkl".to_owned(), config_pkl.to_owned());
    state.files.insert(
        "sdk/client/CHANGELOG.md".to_owned(),
        "# client\n\n## [0.5.0](https://github.com/Hebilicious/go-demo/compare/sdk/client/v0.4.0...sdk/client/v0.5.0) (2026-10-08)\n\n### Features\n\n- Add retry.\n"
            .to_owned(),
    );
    state.files.insert(
        ".kazix/notes/follow-up.json".to_owned(),
        r#"{"summary":"Fix timeout.","kind":"fix","changes":{"client":"patch"}}"#.to_owned(),
    );
    state.files_by_ref.insert(
        (base_sha.to_owned(), "sdk/client/CHANGELOG.md".to_owned()),
        "# client\n\n## 0.4.0 (2026-10-01)\n\n### Features\n\n- Initial.\n".to_owned(),
    );
    let mock = MockGitHub {
        state: Arc::new(Mutex::new(state)),
        jwks: Vec::new(),
    };
    let rt = AppRuntime {
        env: test_env(&app_keys.pkcs1_pem),
        github: &mock,
        jwks: &mock,
        now_secs: TEST_NOW_2026_10_08_UTC,
    };
    let push_payload = serde_json::to_vec(&serde_json::json!({
        "ref": "refs/heads/main",
        "after": merge_sha,
        "repository": { "name": "go-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 98 }
    }))
    .unwrap();
    let merge_payload = serde_json::to_vec(&serde_json::json!({
        "action": "closed",
        "pull_request": {
            "number": 22,
            "html_url": "https://github.com/Hebilicious/go-demo/pull/22",
            "merged": true,
            "merge_commit_sha": merge_sha,
            "head": { "ref": "kazix-release/main", "sha": "go-head" },
            "base": { "ref": "main", "sha": base_sha }
        },
        "repository": { "name": "go-demo", "owner": { "login": "Hebilicious" }, "default_branch": "main" },
        "installation": { "id": 98 }
    }))
    .unwrap();
    let push_sig = sign_webhook_body(&rt.env.webhook_secret, &push_payload);
    let merge_sig = sign_webhook_body(&rt.env.webhook_secret, &merge_payload);
    let push_res = handle_webhook(&rt, "push", &push_sig, &push_payload)
        .await
        .unwrap();
    assert_eq!(push_res.status, "noop");
    assert_eq!(mock.state.lock().unwrap().created_pr_count, 0);

    let merge_res = handle_webhook(&rt, "pull_request", &merge_sig, &merge_payload)
        .await
        .unwrap();
    assert_eq!(merge_res.status, "released");
    assert_eq!(merge_res.tags, vec!["sdk/client/v0.5.0"]);
    assert_eq!(merge_res.prs.len(), 1);
    assert_eq!(
        mock.state.lock().unwrap().pr_titles,
        vec!["Release client 0.5.1"]
    );
}

#[tokio::test]
async fn rest_client_list_recent_merged_prs_and_concurrent_upserts_are_idempotent() {
    struct StatefulTransport {
        pulls_query_url: Arc<Mutex<Option<String>>>,
        branch_refs: Arc<Mutex<BTreeMap<String, String>>>,
    }
    impl HttpTransport for StatefulTransport {
        fn send<'a>(
            &'a self,
            method: HttpMethod,
            url: &'a str,
            _bearer: Option<&'a str>,
            _accept: &'a str,
            json_body: Option<String>,
        ) -> BoxFuture<'a, HttpResponse> {
            let resp = if method == HttpMethod::Get && url.contains("/pulls?") {
                *self.pulls_query_url.lock().unwrap() = Some(url.to_owned());
                HttpResponse {
                    status: 200,
                    body: serde_json::json!([
                        {
                            "number": 15,
                            "merged_at": null,
                            "merge_commit_sha": "ignored-unmerged",
                            "head": { "ref": "kazix-release/release/1.x/core", "sha": "h15" },
                            "base": { "ref": "release/1.x", "sha": "b15" }
                        },
                        {
                            "number": 13,
                            "merged_at": "2026-12-20T10:00:00Z",
                            "merge_commit_sha": "older-sha",
                            "head": { "ref": "kazix-release/release/1.x/core", "sha": "h13" },
                            "base": { "ref": "release/1.x", "sha": "b13" }
                        },
                        {
                            "number": 14,
                            "merged_at": "2026-12-25T14:43:22Z",
                            "merge_commit_sha": "e78de10",
                            "head": { "ref": "kazix-release/release/1.x/core", "sha": "h14" },
                            "base": { "ref": "release/1.x", "sha": "8417afd" }
                        }
                    ])
                    .to_string(),
                }
            } else if method == HttpMethod::Post && url.ends_with("/git/refs") {
                HttpResponse {
                    status: 422,
                    body: r#"{"message":"Reference already exists"}"#.to_owned(),
                }
            } else if method == HttpMethod::Patch && url.contains("/git/refs/heads/") {
                let branch = url.split("/git/refs/heads/").nth(1).unwrap().to_owned();
                let body: serde_json::Value =
                    serde_json::from_str(json_body.as_deref().unwrap()).unwrap();
                assert_eq!(body["force"], true);
                let sha = body["sha"].as_str().unwrap().to_owned();
                self.branch_refs.lock().unwrap().insert(branch, sha);
                HttpResponse {
                    status: 200,
                    body: r#"{"ref":"refs/heads/kazix-release/main"}"#.to_owned(),
                }
            } else if method == HttpMethod::Post && url.ends_with("/pulls") {
                HttpResponse {
                    status: 422,
                    body: r#"{"message":"Validation Failed","errors":[{"message":"A pull request already exists"}]}"#.to_owned(),
                }
            } else {
                HttpResponse {
                    status: 404,
                    body: String::new(),
                }
            };
            Box::pin(async move { Ok(resp) })
        }
    }

    let pulls_query_url = Arc::new(Mutex::new(None));
    let branch_refs = Arc::new(Mutex::new(BTreeMap::from([(
        "kazix-release/main".to_owned(),
        "stale-sha".to_owned(),
    )])));
    let client = GitHubRestClient::with_transport(StatefulTransport {
        pulls_query_url: Arc::clone(&pulls_query_url),
        branch_refs: Arc::clone(&branch_refs),
    });
    let prs = client
        .list_recent_merged_prs(
            "tok",
            "Hebilicious",
            "kazix",
            "Hebilicious",
            "kazix-release/release/1.x/core",
            "release/1.x",
        )
        .await
        .unwrap();
    assert_eq!(
        prs,
        vec![
            MergedPullRequestInfo {
                number: 14,
                head_ref: "kazix-release/release/1.x/core".to_owned(),
                base_ref: "release/1.x".to_owned(),
                base_sha: "8417afd".to_owned(),
                merge_commit_sha: "e78de10".to_owned(),
            },
            MergedPullRequestInfo {
                number: 13,
                head_ref: "kazix-release/release/1.x/core".to_owned(),
                base_ref: "release/1.x".to_owned(),
                base_sha: "b13".to_owned(),
                merge_commit_sha: "older-sha".to_owned(),
            },
        ]
    );

    client
        .upsert_branch_ref(
            "tok",
            "Hebilicious",
            "kazix",
            "kazix-release/main",
            "sha1",
            false,
        )
        .await
        .unwrap();
    assert_eq!(
        branch_refs
            .lock()
            .unwrap()
            .get("kazix-release/main")
            .map(String::as_str),
        Some("sha1")
    );
    assert!(
        client
            .create_pr(
                "tok",
                "Hebilicious",
                "kazix",
                CreatePrRequest {
                    head: "kazix-release/main",
                    base: "main",
                    title: "Release 0.2.1",
                    body: "notes",
                },
            )
            .await
            .unwrap()
            .is_none()
    );

    let pulls_url = pulls_query_url.lock().unwrap().clone().unwrap();
    assert!(pulls_url.contains("state=closed"), "{pulls_url}");
    assert!(
        pulls_url.contains("head=Hebilicious%3Akazix-release%2Frelease%2F1.x%2Fcore"),
        "{pulls_url}"
    );
    assert!(pulls_url.contains("base=release%2F1.x"), "{pulls_url}");
}
