//! Create or update a `kazix-release/<base>` pull request from pending notes.

use std::path::Path;
use std::process::Command;

use base64::Engine as _;
use kazix_core::changelog::compute_deterministic_release;
use kazix_core::file_commit::commit_files;
use kazix_core::repository::Repository;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    let readings = repo.tree_notes(&config);
    if !readings.problems.is_empty() {
        return Err(readings.problems);
    }

    let raw_base = base.unwrap_or(&config.base);
    let base_branch = raw_base
        .strip_prefix("origin/")
        .unwrap_or(raw_base)
        .to_owned();
    let release_date = date.map(str::to_owned).unwrap_or_else(today_utc);

    let computed = compute_deterministic_release(
        &config,
        |p| repo.file_in_tree(p),
        &readings.items,
        &release_date,
    )?;

    let output_target = github_output.map(str::to_owned).or_else(|| {
        std::env::var("GITHUB_OUTPUT")
            .ok()
            .filter(|v| !v.is_empty())
    });

    if !computed.plan.has_release {
        let result = CiReleasePrOutput {
            has_pending: false,
            bumped_packages: Vec::new(),
            dry_run,
            branch: None,
            base: Some(base_branch),
            pr_url: None,
        };
        write_github_output(output_target.as_deref(), &result)?;
        return Ok(result);
    }

    let bumped_packages: Vec<String> = computed
        .plan
        .packages
        .iter()
        .map(|p| p.package.clone())
        .collect();
    let release_branch = format!("kazix-release/{base_branch}");

    if dry_run {
        let result = CiReleasePrOutput {
            has_pending: true,
            bumped_packages,
            dry_run: true,
            branch: Some(release_branch),
            base: Some(base_branch),
            pr_url: None,
        };
        write_github_output(output_target.as_deref(), &result)?;
        return Ok(result);
    }

    repo.git(&["checkout", "-B", &release_branch])
        .map_err(|e| vec![e])?;
    commit_files(&repo.root, &computed.changes).map_err(|e| vec![e])?;

    let hook = post_version_command.or(config.release.post_version_command.as_deref());
    if let Some(cmd) = hook {
        let status = Command::new("sh")
            .args(["-c", cmd])
            .current_dir(&repo.root)
            .output()
            .map_err(|e| vec![format!("failed to run post-version command `{cmd}`: {e}")])?;
        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr).trim().to_owned();
            return Err(vec![format!(
                "post-version command `{cmd}` failed: {stderr}"
            )]);
        }
    }

    repo.git(&["add", "-A"]).map_err(|e| vec![e])?;
    let porcelain = repo.git(&["status", "--porcelain"]).map_err(|e| vec![e])?;
    if !porcelain.trim().is_empty() {
        commit_with_identity(&repo.root, &computed.pr_title)?;
    }

    push_release_branch(&repo, &release_branch)?;

    let pr_url = upsert_pull_request(
        &repo.root,
        &base_branch,
        &release_branch,
        &computed.pr_title,
        &computed.pr_body,
    )?;

    let result = CiReleasePrOutput {
        has_pending: true,
        bumped_packages,
        dry_run: false,
        branch: Some(release_branch),
        base: Some(base_branch),
        pr_url: Some(pr_url),
    };
    write_github_output(output_target.as_deref(), &result)?;
    Ok(result)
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
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh pr list: {e}")])?;
    if !list_out.status.success() {
        let stderr = String::from_utf8_lossy(&list_out.stderr).trim().to_owned();
        return Err(vec![format!("gh pr list failed: {stderr}")]);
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
            .current_dir(root)
            .output()
            .map_err(|e| vec![format!("failed to invoke gh pr edit: {e}")])?;
        if !edit_out.status.success() {
            let stderr = String::from_utf8_lossy(&edit_out.stderr).trim().to_owned();
            return Err(vec![format!("gh pr edit failed: {stderr}")]);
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
        .current_dir(root)
        .output()
        .map_err(|e| vec![format!("failed to invoke gh pr create: {e}")])?;
    if !create_out.status.success() {
        let stderr = String::from_utf8_lossy(&create_out.stderr)
            .trim()
            .to_owned();
        return Err(vec![format!("gh pr create failed: {stderr}")]);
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

fn push_release_branch(repo: &Repository, release_branch: &str) -> Result<(), Vec<String>> {
    let token = std::env::var("GH_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("GITHUB_TOKEN")
                .ok()
                .filter(|v| !v.trim().is_empty())
        });
    let remote_url = repo
        .git(&["remote", "get-url", "origin"])
        .unwrap_or_default();
    let (args, secrets) =
        github_https_push_args(remote_url.trim(), token.as_deref(), release_branch);
    let output = Command::new("git")
        .args(&args)
        .current_dir(&repo.root)
        .output()
        .map_err(|e| {
            vec![redact_secrets(
                &format!("failed to invoke git push: {e}"),
                &secrets,
            )]
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let redacted = redact_secrets(stderr.trim(), &secrets);
        return Err(vec![format!("git push failed: {redacted}")]);
    }
    Ok(())
}

fn github_https_push_args(
    remote_url: &str,
    token: Option<&str>,
    release_branch: &str,
) -> (Vec<String>, Vec<String>) {
    let refspec = format!("HEAD:refs/heads/{release_branch}");
    if let Some(raw_token) = token.map(str::trim).filter(|t| !t.is_empty())
        && remote_url.starts_with("https://github.com/")
    {
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{raw_token}"));
        let args = vec![
            "-c".to_owned(),
            "http.https://github.com/.extraheader=".to_owned(),
            "-c".to_owned(),
            format!("http.https://github.com/.extraheader=AUTHORIZATION: basic {encoded}"),
            "push".to_owned(),
            "--force".to_owned(),
            "origin".to_owned(),
            refspec,
        ];
        return (args, vec![raw_token.to_owned(), encoded]);
    }
    (
        vec![
            "push".to_owned(),
            "--force".to_owned(),
            "origin".to_owned(),
            refspec,
        ],
        Vec::new(),
    )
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

    #[test]
    fn github_https_push_args_overrides_extraheader_when_token_present() {
        let (args, secrets) = github_https_push_args(
            "https://github.com/Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            "kazix-release/main",
        );
        assert_eq!(args[0], "-c");
        assert_eq!(args[1], "http.https://github.com/.extraheader=");
        assert_eq!(args[2], "-c");
        assert!(args[3].starts_with("http.https://github.com/.extraheader=AUTHORIZATION: basic "));
        assert_eq!(
            &args[4..],
            [
                "push",
                "--force",
                "origin",
                "HEAD:refs/heads/kazix-release/main"
            ]
        );
        assert_eq!(secrets.len(), 2);
        assert!(secrets.contains(&"ghs_secret_token".to_owned()));
    }

    #[test]
    fn github_https_push_args_skips_header_for_local_or_ssh_remotes() {
        let (local_args, local_secrets) = github_https_push_args(
            "/tmp/bare-repo.git",
            Some("ghs_secret_token"),
            "kazix-release/main",
        );
        assert_eq!(
            local_args,
            [
                "push",
                "--force",
                "origin",
                "HEAD:refs/heads/kazix-release/main"
            ]
        );
        assert!(local_secrets.is_empty());

        let (ssh_args, ssh_secrets) = github_https_push_args(
            "git@github.com:Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            "kazix-release/main",
        );
        assert_eq!(
            ssh_args,
            [
                "push",
                "--force",
                "origin",
                "HEAD:refs/heads/kazix-release/main"
            ]
        );
        assert!(ssh_secrets.is_empty());
    }

    #[test]
    fn redact_secrets_scrubs_raw_token_and_encoded_header() {
        let (_args, secrets) = github_https_push_args(
            "https://github.com/Hebilicious/gommage.git",
            Some("ghs_secret_token"),
            "kazix-release/main",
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
