//! Create or update Kazix release pull requests (`kazix-release/<base>` or `kazix-release/<base>/<package>`) from pending notes.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use kazix_core::changelog::{ReleasePlanOptions, compute_release_prs_full, plan_release_with};
use kazix_core::config::ReleaseMode;
use kazix_core::file_commit::{FileChange, commit_files};
use kazix_core::repository::Repository;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CiReleasePrEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub branch: String,
    pub bumped_packages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CiReleasePrOutput {
    pub has_pending: bool,
    pub bumped_packages: Vec<String>,
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<CiReleasePrEntry>,
}

#[derive(Debug, Deserialize)]
struct ExistingPr {
    number: u64,
    url: String,
}

pub fn today_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let dt = time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(secs);
    let d = dt.date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

struct ReleaseBranchTransaction<'a> {
    repo: &'a Repository,
    original_branch: Option<String>,
    original_head_sha: String,
    release_branch: String,
    created_paths: Vec<String>,
    done: bool,
}

impl<'a> ReleaseBranchTransaction<'a> {
    fn begin(
        repo: &'a Repository,
        original_branch: Option<String>,
        original_head_sha: String,
        release_branch: &str,
        changes: &[FileChange],
    ) -> Result<Self, Vec<String>> {
        let created_paths: Vec<String> = changes
            .iter()
            .filter_map(|change| match change {
                FileChange::Write { path, .. }
                    if !repo.root.join(path).exists() && !is_tracked_in_index(repo, path) =>
                {
                    Some(path.clone())
                }
                _ => None,
            })
            .collect();

        repo.git(&["checkout", "-B", release_branch, &original_head_sha])
            .map_err(|e| vec![e])?;

        Ok(Self {
            repo,
            original_branch,
            original_head_sha,
            release_branch: release_branch.to_owned(),
            created_paths,
            done: false,
        })
    }

    fn finish(mut self) {
        self.done = true;
    }

    fn rollback(&mut self) -> Result<(), String> {
        if self.done {
            return Ok(());
        }
        self.done = true;
        let mut errors = Vec::new();

        if let Err(err) = self.repo.git(&["reset", "--hard", &self.original_head_sha]) {
            errors.push(err);
        }

        for path in &self.created_paths {
            let absolute = self.repo.root.join(path);
            match std::fs::remove_file(&absolute) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => errors.push(format!("failed to remove {path}: {err}")),
            }
        }

        match &self.original_branch {
            Some(branch) => {
                if branch != &self.release_branch
                    && let Err(err) = self.repo.git(&["checkout", "--force", branch])
                {
                    errors.push(err);
                }
            }
            None => {
                if let Err(err) =
                    self.repo
                        .git(&["checkout", "--force", "--detach", &self.original_head_sha])
                {
                    errors.push(err);
                }
            }
        }

        if self.original_branch.as_deref() != Some(self.release_branch.as_str())
            && let Err(err) = self.repo.git(&["branch", "-D", &self.release_branch])
        {
            errors.push(err);
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

pub fn run_ci_release_pr(
    root: &Path,
    base: Option<&str>,
    date: Option<&str>,
    post_version_command: Option<&str>,
    dry_run: bool,
    github_output: Option<&str>,
) -> Result<CiReleasePrOutput, Vec<String>> {
    let repo = Repository::open(root).map_err(|e| vec![e])?;
    let config = repo.tree_config().map_err(|e| vec![e])?;
    if !dry_run {
        sync_origin_tags(&repo)?;
    }

    let (resolved, metadata) = repo.resolve_release_notes(&config, "HEAD")?;

    let raw_base = base.unwrap_or(&config.base);
    let base_branch = raw_base
        .strip_prefix("origin/")
        .unwrap_or(raw_base)
        .to_owned();
    let release_date = date.map(str::to_owned).unwrap_or_else(today_utc);

    let plan_options = ReleasePlanOptions {
        tags: repo.reachable_tags("HEAD"),
        ..Default::default()
    };
    repo.check_optional_version_files_readable(&config)?;
    let plan = plan_release_with(
        &config,
        |p| repo.file_in_tree(p),
        &resolved.notes,
        &plan_options,
    )?;

    let output_target = github_output.map(str::to_owned).or_else(|| {
        std::env::var("GITHUB_OUTPUT")
            .ok()
            .filter(|v| !v.is_empty())
    });

    if !plan.has_release {
        let result = CiReleasePrOutput {
            has_pending: false,
            bumped_packages: Vec::new(),
            dry_run,
            branch: None,
            base: Some(base_branch),
            pr_url: None,
            prs: Vec::new(),
        };
        write_github_output(output_target.as_deref(), &result)?;
        return Ok(result);
    }

    let authored_packages: Vec<&str> = plan
        .packages
        .iter()
        .filter(|p| p.mode == ReleaseMode::Authored)
        .map(|p| p.package.as_str())
        .collect();
    if !authored_packages.is_empty() {
        return Err(vec![format!(
            "ci release-pr only supports deterministic releases, but {} use authored mode; write the release under {} and run `kazix release accept` instead",
            authored_packages.join(", "),
            config.releases,
        )]);
    }

    let release_prs = compute_release_prs_full(
        &config,
        &base_branch,
        |p| repo.file_in_tree(p),
        &resolved.notes,
        &release_date,
        &plan_options,
        &metadata,
    )?;

    let bumped_packages: Vec<String> = release_prs
        .iter()
        .flat_map(|pr| pr.release.plan.packages.iter().map(|p| p.package.clone()))
        .collect();
    let first_branch = release_prs.first().map(|pr| pr.branch.clone());

    if dry_run {
        let prs = release_prs
            .iter()
            .map(|pr| CiReleasePrEntry {
                package: pr.package.clone(),
                branch: pr.branch.clone(),
                bumped_packages: pr
                    .release
                    .plan
                    .packages
                    .iter()
                    .map(|p| p.package.clone())
                    .collect(),
                pr_url: None,
            })
            .collect();
        let result = CiReleasePrOutput {
            has_pending: true,
            bumped_packages,
            dry_run: true,
            branch: first_branch,
            base: Some(base_branch),
            pr_url: None,
            prs,
        };
        write_github_output(output_target.as_deref(), &result)?;
        return Ok(result);
    }

    let hook = post_version_command.or(config.release.post_version_command.as_deref());
    let original_head_sha = repo
        .git(&["rev-parse", "--verify", "HEAD"])
        .map_err(|e| vec![e])?
        .trim()
        .to_owned();
    let original_branch = repo.current_branch();
    let multiple_prs = release_prs.len() > 1;
    let mut published_prs = Vec::with_capacity(release_prs.len());

    for pr_plan in &release_prs {
        let mut tx = ReleaseBranchTransaction::begin(
            &repo,
            original_branch.clone(),
            original_head_sha.clone(),
            &pr_plan.branch,
            &pr_plan.release.changes,
        )?;

        let publish_result = (|| -> Result<String, Vec<String>> {
            commit_files(&repo.root, &pr_plan.release.changes).map_err(|e| vec![e])?;

            if let Some(cmd) = hook {
                let status = Command::new("sh")
                    .args(["-c", cmd])
                    .current_dir(&repo.root)
                    .output()
                    .map_err(|e| {
                        vec![format!("failed to run post-version command `{cmd}`: {e}")]
                    })?;
                if !status.status.success() {
                    let stderr = String::from_utf8_lossy(&status.stderr).trim().to_owned();
                    return Err(vec![format!(
                        "post-version command `{cmd}` failed: {stderr}"
                    )]);
                }
            }

            if stage_release_changes(&repo, &pr_plan.release.changes, hook.is_some())? {
                commit_with_identity(&repo.root, &pr_plan.release.pr_title)?;
            }

            push_release_branch(&repo, &pr_plan.branch)?;

            upsert_pull_request(
                &repo.root,
                &base_branch,
                &pr_plan.branch,
                &pr_plan.release.pr_title,
                &pr_plan.release.pr_body,
            )
        })();

        let pr_url = match publish_result {
            Ok(url) => {
                tx.finish();
                url
            }
            Err(mut errs) => {
                if let Err(rollback_err) = tx.rollback() {
                    errs.push(format!(
                        "failed to restore original git state: {rollback_err}"
                    ));
                }
                return Err(errs);
            }
        };

        published_prs.push(CiReleasePrEntry {
            package: pr_plan.package.clone(),
            branch: pr_plan.branch.clone(),
            bumped_packages: pr_plan
                .release
                .plan
                .packages
                .iter()
                .map(|p| p.package.clone())
                .collect(),
            pr_url: Some(pr_url),
        });
    }

    if multiple_prs {
        match &original_branch {
            Some(branch) => {
                repo.git(&["checkout", "--force", branch])
                    .map_err(|e| vec![e])?;
            }
            None => {
                repo.git(&["checkout", "--force", "--detach", &original_head_sha])
                    .map_err(|e| vec![e])?;
            }
        }
    }

    let first_pr_url = published_prs.first().and_then(|pr| pr.pr_url.clone());
    let result = CiReleasePrOutput {
        has_pending: true,
        bumped_packages,
        dry_run: false,
        branch: first_branch,
        base: Some(base_branch),
        pr_url: first_pr_url,
        prs: published_prs,
    };
    write_github_output(output_target.as_deref(), &result)?;
    Ok(result)
}

fn is_tracked_in_index(repo: &Repository, path: &str) -> bool {
    repo.git(&[
        "--literal-pathspecs",
        "ls-files",
        "--error-unmatch",
        "--",
        path,
    ])
    .is_ok()
}

fn stage_release_changes(
    repo: &Repository,
    changes: &[FileChange],
    ran_post_version_hook: bool,
) -> Result<bool, Vec<String>> {
    let mut managed_paths: Vec<&str> = Vec::with_capacity(changes.len());
    for change in changes {
        let path = change.path();
        if repo.root.join(path).exists() || is_tracked_in_index(repo, path) {
            managed_paths.push(path);
        }
    }
    if !managed_paths.is_empty() {
        let mut args = Vec::with_capacity(managed_paths.len() + 4);
        args.extend(["--literal-pathspecs", "add", "-A", "--"]);
        args.extend(managed_paths);
        repo.git(&args).map_err(|e| vec![e])?;
    }
    if ran_post_version_hook {
        repo.git(&["add", "-u", "--", "."]).map_err(|e| vec![e])?;
    }
    let staged = repo
        .git(&["diff", "--cached", "--name-only"])
        .map_err(|e| vec![e])?;
    Ok(!staged.trim().is_empty())
}

fn commit_with_identity(root: &Path, message: &str) -> Result<(), Vec<String>> {
    let has_name = Command::new("git")
        .args(["config", "user.name"])
        .current_dir(root)
        .output()
        .is_ok_and(|o| o.status.success() && !o.stdout.is_empty());

    let mut args = Vec::new();
    if !has_name {
        args.extend([
            "-c",
            "user.name=kazix[bot]",
            "-c",
            "user.email=kazix[bot]@users.noreply.github.com",
        ]);
    }
    args.extend(["commit", "-m", message]);
    let output = Command::new("git")
        .args(&args)
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to run git commit: {e}")])?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(vec![format!("git commit failed: {stderr}")]);
    }
    Ok(())
}

fn upsert_pull_request(
    root: &Path,
    base: &str,
    head: &str,
    title: &str,
    body: &str,
) -> Result<String, Vec<String>> {
    let dir = tempfile::tempdir().map_err(|e| vec![format!("failed to create temp dir: {e}")])?;
    let body_file = dir.path().join("pr-body.md");
    std::fs::write(&body_file, body)
        .map_err(|e| vec![format!("failed to write PR body file: {e}")])?;
    let body_path = body_file
        .to_str()
        .ok_or_else(|| vec!["invalid temporary PR body path".to_owned()])?;

    let list_out = Command::new("gh")
        .args([
            "pr",
            "list",
            "--head",
            head,
            "--base",
            base,
            "--state",
            "open",
            "--json",
            "number,url",
        ])
        .env("GH_DEBUG", "api")
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh pr list: {e}")])?;
    if !list_out.status.success() {
        let detail = crate::github_release::format_gh_failure(
            &String::from_utf8_lossy(&list_out.stderr),
            &String::from_utf8_lossy(&list_out.stdout),
        );
        return Err(vec![format!("gh pr list failed: {detail}")]);
    }

    let existing: Vec<ExistingPr> = serde_json::from_slice(&list_out.stdout)
        .map_err(|e| vec![format!("failed to parse gh pr list JSON: {e}")])?;

    if let Some(pr) = existing.first() {
        let num = pr.number.to_string();
        let edit_out = Command::new("gh")
            .args([
                "pr",
                "edit",
                &num,
                "--title",
                title,
                "--body-file",
                body_path,
            ])
            .env("GH_DEBUG", "api")
            .current_dir(root)
            .output()
            .map_err(|e| vec![format!("failed to invoke gh pr edit: {e}")])?;
        if !edit_out.status.success() {
            let detail = crate::github_release::format_gh_failure(
                &String::from_utf8_lossy(&edit_out.stderr),
                &String::from_utf8_lossy(&edit_out.stdout),
            );
            return Err(vec![format!("gh pr edit failed: {detail}")]);
        }
        return Ok(pr.url.clone());
    }

    let create_out = Command::new("gh")
        .args([
            "pr",
            "create",
            "--base",
            base,
            "--head",
            head,
            "--title",
            title,
            "--body-file",
            body_path,
        ])
        .env("GH_DEBUG", "api")
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh pr create: {e}")])?;
    if !create_out.status.success() {
        let detail = crate::github_release::format_gh_failure(
            &String::from_utf8_lossy(&create_out.stderr),
            &String::from_utf8_lossy(&create_out.stdout),
        );
        return Err(vec![format!("gh pr create failed: {detail}")]);
    }
    Ok(String::from_utf8_lossy(&create_out.stdout)
        .trim()
        .to_owned())
}

fn write_github_output(path: Option<&str>, result: &CiReleasePrOutput) -> Result<(), Vec<String>> {
    let Some(path) = path else {
        return Ok(());
    };
    let bumped_json = serde_json::to_string(&result.bumped_packages)
        .map_err(|e| vec![format!("failed to serialize bumped_packages: {e}")])?;
    let mut lines = format!(
        "has_pending={}\nbumped_packages={bumped_json}\n",
        result.has_pending
    );
    if let Some(url) = &result.pr_url {
        lines.push_str(&format!("pr_url={url}\n"));
    }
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

fn sync_origin_tags(repo: &Repository) -> Result<(), Vec<String>> {
    let remotes = repo.git(&["remote"]).map_err(|e| vec![e])?;
    if !Repository::lines(&remotes)
        .iter()
        .any(|name| name == "origin")
    {
        return Ok(());
    }
    let remote_url = repo
        .git(&["remote", "get-url", "origin"])
        .map_err(|e| vec![e])?;
    let remote_url = remote_url.trim();
    if remote_url.is_empty() {
        return Err(vec!["origin remote has an empty URL".to_owned()]);
    }
    let remote_listing = run_authenticated_git_output(
        repo,
        remote_url,
        &["ls-remote", "--tags", "--refs", "origin"],
        "git ls-remote tags",
    )?;
    let local_tags: BTreeSet<String> = Repository::lines(
        &repo
            .git(&["for-each-ref", "--format=%(refname)", "refs/tags"])
            .map_err(|e| vec![e])?,
    )
    .into_iter()
    .collect();
    let missing_refspecs: Vec<String> = remote_listing
        .lines()
        .filter_map(|line| line.split_once('\t').map(|(_, reference)| reference.trim()))
        .filter(|reference| reference.starts_with("refs/tags/") && !local_tags.contains(*reference))
        .map(|reference| format!("{reference}:{reference}"))
        .collect();
    if missing_refspecs.is_empty() {
        return Ok(());
    }
    for chunk in missing_refspecs.chunks(200) {
        let mut args = vec![
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "origin",
        ];
        args.extend(chunk.iter().map(String::as_str));
        run_authenticated_git_output(repo, remote_url, &args, "git fetch tags")?;
    }
    Ok(())
}

fn push_release_branch(repo: &Repository, release_branch: &str) -> Result<(), Vec<String>> {
    let remote_url = repo
        .git(&["remote", "get-url", "origin"])
        .unwrap_or_default();
    let refspec = format!("HEAD:refs/heads/{release_branch}");
    run_authenticated_git_output(
        repo,
        remote_url.trim(),
        &["push", "--force", "origin", &refspec],
        "git push",
    )?;
    Ok(())
}

fn run_authenticated_git_output(
    repo: &Repository,
    remote_url: &str,
    git_args: &[&str],
    action: &str,
) -> Result<String, Vec<String>> {
    let token = std::env::var("GH_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("GITHUB_TOKEN")
                .ok()
                .filter(|v| !v.trim().is_empty())
        });
    let (args, secrets) = github_https_git_args(remote_url, token.as_deref(), git_args);
    let output = Command::new("git")
        .args(&args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(&repo.root)
        .output()
        .map_err(|e| {
            vec![redact_secrets(
                &format!("failed to invoke {action}: {e}"),
                &secrets,
            )]
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let redacted = redact_secrets(stderr.trim(), &secrets);
        return Err(vec![format!("{action} failed: {redacted}")]);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn github_https_git_args(
    remote_url: &str,
    token: Option<&str>,
    git_args: &[&str],
) -> (Vec<String>, Vec<String>) {
    let mut args = Vec::with_capacity(git_args.len() + 4);
    let mut secrets = Vec::new();
    if let Some(raw_token) = token.map(str::trim).filter(|t| !t.is_empty())
        && remote_url.starts_with("https://github.com/")
    {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{raw_token}"));
        args.extend([
            "-c".to_owned(),
            "http.https://github.com/.extraheader=".to_owned(),
            "-c".to_owned(),
            format!("http.https://github.com/.extraheader=AUTHORIZATION: basic {encoded}"),
        ]);
        secrets.push(raw_token.to_owned());
        secrets.push(encoded);
    }
    args.extend(git_args.iter().map(|a| (*a).to_owned()));
    (args, secrets)
}

fn redact_secrets(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GIT_ARGS: &[&str] = &[
        "push",
        "--force",
        "origin",
        "HEAD:refs/heads/kazix-release/main",
    ];

    #[test]
    fn github_https_git_args_overrides_extraheader_when_token_present() {
        let (args, secrets) = github_https_git_args(
            "https://github.com/Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            SAMPLE_GIT_ARGS,
        );
        assert_eq!(args[0], "-c");
        assert_eq!(args[1], "http.https://github.com/.extraheader=");
        assert_eq!(args[2], "-c");
        assert!(args[3].starts_with("http.https://github.com/.extraheader=AUTHORIZATION: basic "));
        assert_eq!(&args[4..], SAMPLE_GIT_ARGS);
        assert_eq!(secrets.len(), 2);
        assert!(secrets.contains(&"ghs_secret_token".to_owned()));
    }

    #[test]
    fn github_https_git_args_skips_header_for_local_or_ssh_remotes() {
        let (local_args, local_secrets) = github_https_git_args(
            "/tmp/bare-repo.git",
            Some("ghs_secret_token"),
            SAMPLE_GIT_ARGS,
        );
        assert_eq!(local_args, SAMPLE_GIT_ARGS);
        assert!(local_secrets.is_empty());

        let (ssh_args, ssh_secrets) = github_https_git_args(
            "git@github.com:Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            SAMPLE_GIT_ARGS,
        );
        assert_eq!(ssh_args, SAMPLE_GIT_ARGS);
        assert!(ssh_secrets.is_empty());
    }

    #[test]
    fn redact_secrets_scrubs_raw_token_and_encoded_header() {
        let (_args, secrets) = github_https_git_args(
            "https://github.com/Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            SAMPLE_GIT_ARGS,
        );
        let msg = format!(
            "remote failed with AUTHORIZATION: basic {} and token {}",
            secrets[1], secrets[0]
        );
        let cleaned = redact_secrets(&msg, &secrets);
        assert!(!cleaned.contains("ghs_secret_token"));
        assert!(!cleaned.contains(&secrets[1]));
        assert!(cleaned.contains("[REDACTED]"));
    }
}
