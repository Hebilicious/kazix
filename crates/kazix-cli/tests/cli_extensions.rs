//! Integration tests for note.add, release.plan, deterministic releases, github-release, ci release-pr, and CLI surface.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

struct TestEnv {
    repo: TempDir,
    _remote: TempDir,
    gh_bin: PathBuf,
    gh_mock: PathBuf,
}

impl TestEnv {
    fn new(config: serde_json::Value) -> Self {
        let repo = TempDir::new().unwrap();
        let remote = TempDir::new().unwrap();
        let gh_dir = TempDir::new().unwrap();
        let gh_bin = gh_dir.path().join("bin");
        let gh_mock = gh_dir.path().join("mock");
        fs::create_dir_all(&gh_bin).unwrap();
        fs::create_dir_all(&gh_mock).unwrap();

        write_fake_gh(&gh_bin, &gh_mock);
        let _ = gh_dir.keep();

        run_git(
            remote.path(),
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        run_git(repo.path(), &["init", "--quiet", "--initial-branch=main"]);
        run_git(
            repo.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        );

        let env = Self {
            repo,
            _remote: remote,
            gh_bin,
            gh_mock,
        };
        env.write(
            "kazix.json",
            &serde_json::to_string_pretty(&config).unwrap(),
        );
        env
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.repo.path().join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, content).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.repo.path().join(rel)).unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        run_git(self.repo.path(), args)
    }

    fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", msg]);
    }

    fn push_main(&self) {
        self.git(&["push", "-u", "origin", "main"]);
    }

    fn kazix(&self, args: &[&str]) -> Output {
        let path_env = std::env::var("PATH").unwrap_or_default();
        Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(args)
            .current_dir(self.repo.path())
            .env("PATH", format!("{}:{path_env}", self.gh_bin.display()))
            .env("GH_MOCK_DIR", &self.gh_mock)
            .output()
            .expect("run kazix")
    }
}

fn run_git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "Kazix Test")
        .env("GIT_AUTHOR_EMAIL", "test@kazix.example")
        .env("GIT_COMMITTER_NAME", "Kazix Test")
        .env("GIT_COMMITTER_EMAIL", "test@kazix.example")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn write_fake_gh(gh_bin: &Path, gh_mock: &Path) {
    let shim = gh_bin.join("gh");
    let script = format!(
        r#"#!/bin/sh
set -eu
MOCK="{}"
mkdir -p "$MOCK/releases" "$MOCK/prs"
cmd="${{1:-}}"
sub="${{2:-}}"
if [ "$cmd" = "repo" ] && [ "$sub" = "view" ]; then
  echo "owner/repo"
  exit 0
fi
if [ "$cmd" = "release" ] && [ "$sub" = "view" ]; then
  tag="$3"
  if [ -f "$MOCK/releases/$tag.json" ]; then
    cat "$MOCK/releases/$tag.json"
    exit 0
  fi
  echo "release not found" >&2
  exit 1
fi
if [ "$cmd" = "release" ] && [ "$sub" = "create" ]; then
  tag="$3"
  printf '%s\n' "$*" >> "$MOCK/release-calls.log"
  printf '{{"name":"%s","body":"created","assets":[]}}\n' "$tag" > "$MOCK/releases/$tag.json"
  exit 0
fi
if [ "$cmd" = "release" ] && [ "$sub" = "upload" ]; then
  printf '%s\n' "$*" >> "$MOCK/release-calls.log"
  exit 0
fi
if [ "$cmd" = "release" ] && [ "$sub" = "edit" ]; then
  printf '%s\n' "$*" >> "$MOCK/release-calls.log"
  exit 0
fi
if [ "$cmd" = "release" ] && [ "$sub" = "delete-asset" ]; then
  printf '%s\n' "$*" >> "$MOCK/release-calls.log"
  exit 0
fi
if [ "$cmd" = "pr" ] && [ "$sub" = "list" ]; then
  if [ -f "$MOCK/prs/existing.json" ]; then
    cat "$MOCK/prs/existing.json"
  else
    echo "[]"
  fi
  exit 0
fi
if [ "$cmd" = "pr" ] && [ "$sub" = "create" ]; then
  printf '%s\n' "$*" >> "$MOCK/pr-calls.log"
  url="https://github.com/owner/repo/pull/42"
  printf '[{{"number":42,"url":"%s"}}]\n' "$url" > "$MOCK/prs/existing.json"
  echo "$url"
  exit 0
fi
if [ "$cmd" = "pr" ] && [ "$sub" = "edit" ]; then
  printf '%s\n' "$*" >> "$MOCK/pr-calls.log"
  exit 0
fi
"#,
        gh_mock.display()
    );
    fs::write(&shim, script).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn cli_help_and_list_expose_all_capabilities() {
    let help = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(
        text.contains("branch check") || text.contains("branch.check") || text.contains("check"),
        "{text}"
    );
    assert!(
        text.contains("ci release-pr") || text.contains("ci.release-pr"),
        "{text}"
    );

    let list = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .arg("list")
        .output()
        .unwrap();
    assert!(list.status.success());
    let list_text = String::from_utf8_lossy(&list.stdout);
    for expected in [
        "branch.check",
        "note.add",
        "notes.pending",
        "notes.drop",
        "versions.check",
        "versions.write",
        "release.plan",
        "release.accept",
        "release-source.show",
        "app-modules.write",
        "app-modules.check",
        "build.check",
        "github.release",
        "ci.release-pr",
    ] {
        assert!(
            list_text.contains(expected),
            "missing {expected} in list: {list_text}"
        );
    }
}

#[test]
fn cli_note_add_and_release_plan_multi_package() {
    let config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            },
            "cli": {
                "paths": ["packages/cli/**"],
                "dependsOn": ["core"],
                "changelog": "packages/cli/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/cli/package.json", "key": "version" }]
                }
            }
        }
    });
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"cli","version":"0.2.0"}"#,
    );
    env.commit_all("init");
    env.push_main();

    env.git(&["switch", "-c", "feat/add-note"]);
    env.write("packages/core/index.ts", "export const x = 1;\n");

    let add_out = env.kazix(&[
        "note",
        "add",
        "--name",
        "add-core-feature",
        "--kind",
        "feature",
        "--summary",
        "Add streaming parser to core.",
    ]);
    assert!(
        add_out.status.success(),
        "{}",
        String::from_utf8_lossy(&add_out.stdout)
    );
    let added: serde_json::Value = serde_json::from_slice(&add_out.stdout).unwrap();
    assert_eq!(added["filled"], serde_json::json!(["core"]));
    assert_eq!(added["note"]["changes"]["core"], "patch");

    let plan_out = env.kazix(&["release", "plan"]);
    assert!(
        plan_out.status.success(),
        "{}",
        String::from_utf8_lossy(&plan_out.stdout)
    );
    let plan: serde_json::Value = serde_json::from_slice(&plan_out.stdout).unwrap();
    assert_eq!(plan["hasRelease"], true);
    let pkgs = plan["packages"].as_array().unwrap();
    assert_eq!(pkgs.len(), 2);
    assert_eq!(pkgs[0]["package"], "core");
    assert_eq!(pkgs[0]["tag"], "core@0.1.1");
    assert_eq!(pkgs[1]["package"], "cli");
    assert_eq!(pkgs[1]["tag"], "cli@0.2.1");
}

#[test]
fn cli_github_release_works_without_build_when_modules_unconfigured_and_supports_per_package_tags()
{
    let config = serde_json::json!({
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "tag": "core-v{version}",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic"
        }
    });
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    env.write(
        ".kazix/notes/core-fix.json",
        r#"{"summary":"Fix parser bug.","kind":"fix","changes":{"core":"patch"}}"#,
    );
    env.commit_all("init");

    let accept = env.kazix(&["release", "accept", "--date", "2026-10-08"]);
    assert!(
        accept.status.success(),
        "{}",
        String::from_utf8_lossy(&accept.stdout)
    );
    env.commit_all("release");

    let gh_rel = env.kazix(&["github-release", "--commit", "main"]);
    assert!(
        gh_rel.status.success(),
        "{}",
        String::from_utf8_lossy(&gh_rel.stdout)
    );
    let out: serde_json::Value = serde_json::from_slice(&gh_rel.stdout).unwrap();
    assert_eq!(out["published"][0]["tag"], "core-v0.1.1");
    assert!(env.gh_mock.join("releases/core-v0.1.1.json").exists());
}

#[test]
fn cli_ci_release_pr_creates_and_updates_pr_with_hook_and_outputs() {
    let config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic",
            "postVersionCommand": "sh -c 'echo formatted > formatted.txt'"
        }
    });
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    env.commit_all("init");
    env.push_main();

    let gh_output = env.repo.path().join(".git/ci-output.txt");

    let dry_none = env.kazix(&[
        "ci",
        "release-pr",
        "--base",
        "main",
        "--github-output",
        gh_output.to_str().unwrap(),
    ]);
    assert!(
        dry_none.status.success(),
        "{}",
        String::from_utf8_lossy(&dry_none.stdout)
    );
    let parsed_none: serde_json::Value = serde_json::from_slice(&dry_none.stdout).unwrap();
    assert_eq!(parsed_none["hasPending"], false);

    env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add batch API.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.commit_all("note");
    env.push_main();

    let dry_out = env.kazix(&["ci", "release-pr", "--base", "main", "--dry-run"]);
    assert!(dry_out.status.success());
    let dry_json: serde_json::Value = serde_json::from_slice(&dry_out.stdout).unwrap();
    assert_eq!(dry_json["hasPending"], true);
    assert_eq!(dry_json["dryRun"], true);
    assert_eq!(dry_json["branch"], "kazix-release/main");

    let gh_output2 = env.repo.path().join(".git/ci-output2.txt");
    let run1 = env.kazix(&[
        "ci",
        "release-pr",
        "--base",
        "main",
        "--date",
        "2026-10-08",
        "--github-output",
        gh_output2.to_str().unwrap(),
    ]);
    assert!(
        run1.status.success(),
        "{}",
        String::from_utf8_lossy(&run1.stdout)
    );
    let out1: serde_json::Value = serde_json::from_slice(&run1.stdout).unwrap();
    assert_eq!(out1["hasPending"], true);
    assert_eq!(out1["bumpedPackages"], serde_json::json!(["core"]));
    assert_eq!(out1["branch"], "kazix-release/main");
    assert_eq!(out1["prUrl"], "https://github.com/owner/repo/pull/42");
    assert_eq!(env.read("formatted.txt"), "formatted\n");
    let outputs_written = fs::read_to_string(&gh_output2).unwrap();
    assert!(
        outputs_written.contains("has_pending=true"),
        "{outputs_written}"
    );
    assert!(
        outputs_written.contains("bumped_packages=[\"core\"]"),
        "{outputs_written}"
    );

    env.git(&["switch", "main"]);
    env.write(
        ".kazix/notes/fix-parser.json",
        r#"{"summary":"Fix parser edge case.","kind":"fix","changes":{"core":"patch"}}"#,
    );
    env.commit_all("second note");
    env.push_main();

    let run2 = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(
        run2.status.success(),
        "{}",
        String::from_utf8_lossy(&run2.stdout)
    );
    let pr_log = fs::read_to_string(env.gh_mock.join("pr-calls.log")).unwrap();
    assert!(pr_log.contains("pr create"), "{pr_log}");
    assert!(pr_log.contains("pr edit 42"), "{pr_log}");
}

#[test]
fn cli_github_release_preserves_external_deterministic_assets_uploads_mp4_and_reuploads_changed_digest()
 {
    // 1. Deterministic existing release must keep external assets (no delete-asset).
    let det_config = serde_json::json!({
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "tag": "v{version}",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": { "mode": "deterministic" }
    });
    let det_env = TestEnv::new(det_config);
    det_env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.2.0"}"#,
    );
    det_env.write(
        "packages/core/CHANGELOG.md",
        "# core\n\n## 0.2.0 (2026-10-08)\n\n### Features\n\n- Added binary.\n",
    );
    det_env.commit_all("release 0.2.0");

    fs::create_dir_all(det_env.gh_mock.join("releases")).unwrap();
    fs::write(
        det_env.gh_mock.join("releases/v0.2.0.json"),
        serde_json::json!({
            "name": "v0.2.0",
            "body": "### Features\n\n- Added binary.",
            "assets": [{ "name": "kazix-v0.2.0-linux-x86_64.tar.gz", "digest": "sha256:abc" }]
        })
        .to_string(),
    )
    .unwrap();

    let det_out = det_env.kazix(&["github-release", "--commit", "main"]);
    assert!(
        det_out.status.success(),
        "{}",
        String::from_utf8_lossy(&det_out.stdout)
    );
    let release_calls =
        fs::read_to_string(det_env.gh_mock.join("release-calls.log")).unwrap_or_default();
    assert!(
        !release_calls.contains("delete-asset"),
        "deterministic release unexpectedly pruned external asset: {release_calls}"
    );

    // 2. Authored release with video fallback stages both .webm and .mp4 and re-uploads on digest mismatch.
    let authored_config = serde_json::json!({
        "packages": {
            "app": {
                "paths": ["src/**"],
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "package.json", "key": "version" }]
                }
            }
        },
        "release": { "package": "app", "mode": "authored" }
    });
    let auth_env = TestEnv::new(authored_config);
    auth_env.write("package.json", r#"{"name":"app","version":"0.2.0"}"#);
    auth_env.write(
        ".kazix/releases/0.2.0/release.md",
        "---\nversion: 0.2.0\ndate: 2026-10-08\ntitle: Video Release\nnotes: []\n---\n\nWalkthrough.\n\n![Demo clip](./clip.webm)\n",
    );
    let media_dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../kazix-core/tests/fixtures/media");
    fs::write(
        auth_env.repo.path().join(".kazix/releases/0.2.0/clip.webm"),
        b"webm-bytes-v1",
    )
    .unwrap();
    fs::copy(
        media_dir.join("clip.mp4"),
        auth_env.repo.path().join(".kazix/releases/0.2.0/clip.mp4"),
    )
    .unwrap();
    auth_env.commit_all("authored 0.2.0");

    let first_create = auth_env.kazix(&["github-release", "--commit", "main"]);
    assert!(
        first_create.status.success(),
        "{}",
        String::from_utf8_lossy(&first_create.stdout)
    );
    let create_log = fs::read_to_string(auth_env.gh_mock.join("release-calls.log")).unwrap();
    assert!(create_log.contains("clip.webm"), "{create_log}");
    assert!(create_log.contains("clip.mp4"), "{create_log}");

    fs::write(
        auth_env.gh_mock.join("releases/v0.2.0.json"),
        serde_json::json!({
            "name": "Video Release",
            "body": "Walkthrough.\n\n[▶ Demo clip](https://github.com/owner/repo/releases/download/v0.2.0/clip.mp4)",
            "assets": [
                { "name": "clip.webm", "digest": "sha256:stale_digest" },
                { "name": "clip.mp4", "digest": "sha256:stale_mp4_digest" }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let reupload = auth_env.kazix(&["github-release", "--commit", "main"]);
    assert!(
        reupload.status.success(),
        "{}",
        String::from_utf8_lossy(&reupload.stdout)
    );
    let all_calls = fs::read_to_string(auth_env.gh_mock.join("release-calls.log")).unwrap();
    assert!(
        all_calls.contains("release upload v0.2.0 --clobber"),
        "{all_calls}"
    );
    assert!(all_calls.contains("clip.mp4"), "{all_calls}");
    assert!(all_calls.contains("clip.webm"), "{all_calls}");
}

#[test]
fn cli_ci_release_pr_refuses_authored_only_and_mixed_authored_plans() {
    let authored_config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "app": {
                "paths": ["src/**"],
                "changelog": "CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "package": "app"
        }
    });
    let authored_env = TestEnv::new(authored_config);
    authored_env.write("package.json", r#"{"name":"app","version":"0.1.0"}"#);
    authored_env.write(
        ".kazix/notes/add-ui.json",
        r#"{"summary":"Add dashboard view.","kind":"feature","changes":{"app":"minor"}}"#,
    );
    authored_env.commit_all("init");
    authored_env.push_main();

    let authored_out =
        authored_env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(
        !authored_out.status.success(),
        "expected refusal for authored-only repo, got: {}",
        String::from_utf8_lossy(&authored_out.stdout)
    );
    let authored_json: serde_json::Value = serde_json::from_slice(&authored_out.stdout).unwrap();
    assert_eq!(authored_json["_tag"], "refused");
    assert!(
        authored_json["problems"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap_or_default().contains("authored")),
        "{authored_json}"
    );
    assert!(!authored_env.repo.path().join("CHANGELOG.md").exists());
    assert!(authored_env.read("package.json").contains("0.1.0"));
    assert!(
        authored_env
            .repo
            .path()
            .join(".kazix/notes/add-ui.json")
            .exists()
    );
    assert_eq!(
        authored_env.git(&["symbolic-ref", "--short", "HEAD"]),
        "main"
    );
    assert!(
        authored_env
            .git(&["branch", "--list", "kazix-release/main"])
            .is_empty()
    );
    assert!(!authored_env.gh_mock.join("pr-calls.log").exists());

    let mixed_config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "app": {
                "paths": ["apps/web/**"],
                "changelog": "apps/web/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "apps/web/package.json", "key": "version" }]
                }
            },
            "sdk": {
                "paths": ["packages/sdk/**"],
                "changelog": "packages/sdk/CHANGELOG.md",
                "releaseMode": "deterministic",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/sdk/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "authored"
        }
    });
    let mixed_env = TestEnv::new(mixed_config);
    mixed_env.write(
        "apps/web/package.json",
        r#"{"name":"app","version":"1.0.0"}"#,
    );
    mixed_env.write(
        "packages/sdk/package.json",
        r#"{"name":"sdk","version":"0.1.0"}"#,
    );
    mixed_env.write(
        ".kazix/notes/web-change.json",
        r#"{"summary":"Refine web nav.","kind":"improvement","changes":{"app":"patch"}}"#,
    );
    mixed_env.commit_all("init mixed");
    mixed_env.push_main();

    let mixed_refused =
        mixed_env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(
        !mixed_refused.status.success(),
        "expected refusal when planned package uses authored mode, got: {}",
        String::from_utf8_lossy(&mixed_refused.stdout)
    );
    assert!(!mixed_env.repo.path().join("apps/web/CHANGELOG.md").exists());

    fs::remove_file(mixed_env.repo.path().join(".kazix/notes/web-change.json")).unwrap();
    mixed_env.write(
        ".kazix/notes/sdk-change.json",
        r#"{"summary":"Export client retry helper.","kind":"feature","changes":{"sdk":"minor"}}"#,
    );
    mixed_env.commit_all("sdk-only note");
    mixed_env.push_main();

    let mixed_ok = mixed_env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(
        mixed_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&mixed_ok.stdout)
    );
    let mixed_json: serde_json::Value = serde_json::from_slice(&mixed_ok.stdout).unwrap();
    assert_eq!(mixed_json["bumpedPackages"], serde_json::json!(["sdk"]));
}

#[test]
fn cli_ci_release_pr_stages_only_release_files_and_tracked_hook_updates() {
    let config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic",
            "postVersionCommand": "sh -c 'echo v=0.2.0 > tracked-lock.txt && echo temp > hook-untracked.tmp'"
        }
    });
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    env.write("tracked-lock.txt", "v=0.1.0\n");
    env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add streaming decode.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    env.write("ci-artifact.log", "do-not-commit\n");

    let run = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );

    let committed = env.git(&[
        "show",
        "--pretty=",
        "--name-status",
        "origin/kazix-release/main",
    ]);
    assert!(
        committed.contains("packages/core/package.json"),
        "{committed}"
    );
    assert!(
        committed.contains("packages/core/CHANGELOG.md"),
        "{committed}"
    );
    assert!(
        committed.contains(".kazix/notes/add-feat.json"),
        "{committed}"
    );
    assert!(committed.contains("tracked-lock.txt"), "{committed}");
    assert!(
        !committed.contains("ci-artifact.log"),
        "stray untracked CI artifact was committed: {committed}"
    );
    assert!(
        !committed.contains("hook-untracked.tmp"),
        "untracked hook output was committed: {committed}"
    );
    assert_eq!(env.read("ci-artifact.log"), "do-not-commit\n");
}

#[test]
fn cli_ci_release_pr_restores_branch_and_detached_head_on_failure() {
    let hook_fail_config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic",
            "postVersionCommand": "sh -c 'echo dirty > tracked-lock.txt && exit 1'"
        }
    });
    let env = TestEnv::new(hook_fail_config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    env.write("tracked-lock.txt", "v=0.1.0\n");
    env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add retry queue.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    env.write("ci-artifact.log", "keep-me\n");
    let orig_sha = env.git(&["rev-parse", "HEAD"]);

    let hook_fail = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(!hook_fail.status.success());
    assert_eq!(env.git(&["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(env.git(&["rev-parse", "HEAD"]), orig_sha);
    assert!(
        env.git(&["branch", "--list", "kazix-release/main"])
            .is_empty()
    );
    assert!(env.read("packages/core/package.json").contains("0.1.0"));
    assert_eq!(env.read("tracked-lock.txt"), "v=0.1.0\n");
    assert!(env.repo.path().join(".kazix/notes/add-feat.json").exists());
    assert!(!env.repo.path().join("packages/core/CHANGELOG.md").exists());
    assert_eq!(env.read("ci-artifact.log"), "keep-me\n");

    let commit_fail_config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic"
        }
    });
    let commit_env = TestEnv::new(commit_fail_config);
    commit_env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    commit_env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add commit guard.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    commit_env.commit_all("init");
    commit_env.push_main();
    commit_env.git(&["config", "core.hooksPath", ".git/hooks"]);
    let pre_commit = commit_env.repo.path().join(".git/hooks/pre-commit");
    fs::write(&pre_commit, "#!/bin/sh\necho blocked >&2\nexit 1\n").unwrap();
    fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
    let commit_orig_sha = commit_env.git(&["rev-parse", "HEAD"]);

    let commit_fail =
        commit_env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(!commit_fail.status.success());
    assert_eq!(commit_env.git(&["symbolic-ref", "--short", "HEAD"]), "main");
    assert_eq!(commit_env.git(&["rev-parse", "HEAD"]), commit_orig_sha);
    assert!(
        commit_env
            .git(&["branch", "--list", "kazix-release/main"])
            .is_empty()
    );
    assert!(
        commit_env
            .read("packages/core/package.json")
            .contains("0.1.0")
    );
    assert!(
        commit_env
            .repo
            .path()
            .join(".kazix/notes/add-feat.json")
            .exists()
    );
    assert!(
        !commit_env
            .repo
            .path()
            .join("packages/core/CHANGELOG.md")
            .exists()
    );
    assert!(commit_env.git(&["status", "--porcelain"]).is_empty());

    let push_fail_config = serde_json::json!({
        "base": "origin/main",
        "packages": {
            "core": {
                "paths": ["packages/core/**"],
                "changelog": "packages/core/CHANGELOG.md",
                "version": {
                    "bump": "release",
                    "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
                }
            }
        },
        "release": {
            "mode": "deterministic"
        }
    });
    let detach_env = TestEnv::new(push_fail_config);
    detach_env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
    detach_env.commit_all("base");
    let prior_release_sha = detach_env.git(&["rev-parse", "HEAD"]);
    detach_env.git(&["branch", "kazix-release/main", &prior_release_sha]);

    detach_env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add metrics.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    detach_env.commit_all("note");
    let detached_sha = detach_env.git(&["rev-parse", "HEAD"]);
    detach_env.git(&["checkout", "--detach", &detached_sha]);
    detach_env.git(&[
        "remote",
        "set-url",
        "origin",
        "/nonexistent/kazix-remote.git",
    ]);

    let push_fail =
        detach_env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-08"]);
    assert!(!push_fail.status.success());
    let sym = Command::new("git")
        .args(["symbolic-ref", "--short", "HEAD"])
        .current_dir(detach_env.repo.path())
        .output()
        .unwrap();
    assert!(!sym.status.success(), "HEAD should remain detached");
    assert_eq!(detach_env.git(&["rev-parse", "HEAD"]), detached_sha);
    assert_eq!(
        detach_env.git(&["rev-parse", "refs/heads/kazix-release/main"]),
        prior_release_sha
    );
    assert!(
        detach_env
            .read("packages/core/package.json")
            .contains("0.1.0")
    );
    assert!(
        detach_env
            .repo
            .path()
            .join(".kazix/notes/add-feat.json")
            .exists()
    );
    assert!(
        !detach_env
            .repo
            .path()
            .join("packages/core/CHANGELOG.md")
            .exists()
    );
    assert!(detach_env.git(&["status", "--porcelain"]).is_empty());
}
