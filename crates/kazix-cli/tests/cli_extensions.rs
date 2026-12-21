//! Integration tests for note.add, release.plan, deterministic releases, github-release, ci release-pr, and CLI surface.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

struct TestEnv {
    repo: TempDir,
    remote: TempDir,
    gh_bin: PathBuf,
    gh_mock: PathBuf,
}

impl TestEnv {
    fn new(config_pkl: &str) -> Self {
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
            remote,
            gh_bin,
            gh_mock,
        };
        env.write("kazix.pkl", config_pkl);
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
            .env_remove("GITHUB_OUTPUT")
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
printf '%s\n' "$*" >> "$MOCK/requests.log"
if [ "$cmd" = "api" ]; then
  case "$sub" in
    */git/matching-refs/tags/*)
      if [ -f "$MOCK/remote-refs.tsv" ]; then
        cat "$MOCK/remote-refs.tsv"
      fi ;;
    */git/refs)
      printf '%s\t%s\n' "${{4#ref=}}" "${{6#sha=}}" >> "$MOCK/remote-refs.tsv"
      if [ -f "$MOCK/interrupt" ]; then exit 1; fi ;;
    */releases*) echo '[]' ;;
  esac
  exit 0
fi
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
  mkdir -p "$(dirname "$MOCK/releases/$tag.json")"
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
        "repo.init",
        "workspace.sync",
        "workspace.check",
        "branch.check",
        "note.add",
        "notes.pending",
        "notes.drop",
        "versions.check",
        "versions.write",
        "release.plan",
        "release.notes",
        "release.init",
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
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
}
"#;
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
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    tag = "core-v{version}"
  }
}

release {
  mode = "deterministic"
}
"#;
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
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  postVersionCommand = "sh -c 'echo formatted > formatted.txt'"
}
"#;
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
    let det_config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    tag = "v{version}"
  }
}

release {
  mode = "deterministic"
}
"#;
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
            "body": "Written by an external publisher",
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
        release_calls.is_empty(),
        "deterministic release unexpectedly pruned external asset: {release_calls}"
    );

    // 2. Authored release with video fallback stages both .webm and .mp4 and re-uploads on digest mismatch.
    let authored_config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["app"] {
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

release {
  `package` = "app"
  mode = "authored"
}
"#;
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
    auth_env.git(&["tag", "v0.2.0"]);
    let notes = auth_env.kazix(&["release", "notes", "--tag", "v0.2.0"]);
    assert!(
        String::from_utf8_lossy(&notes.stdout).starts_with("Walkthrough."),
        "{notes:?}"
    );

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
            "isDraft": true,
            "body": format!("Walkthrough.\n\n[▶ Demo clip](https://github.com/owner/repo/releases/download/v0.2.0/clip.mp4)\n\n<!-- kazix:{} -->",auth_env.git(&["rev-parse","HEAD"])),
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
    assert!(
        all_calls.contains("release edit v0.2.0 --draft=false"),
        "{all_calls}"
    );
}

#[test]
fn cli_refuses_retired_json_configs_with_migration_message() {
    let dir = TempDir::new().unwrap();
    run_git(dir.path(), &["init", "--quiet", "--initial-branch=main"]);
    fs::write(
        dir.path().join("kazix.json"),
        r#"{"packages":{"core":{"paths":["src/**"]}}}"#,
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["notes", "pending"])
        .current_dir(dir.path())
        .output()
        .expect("run kazix");
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("kazix.json") && stdout.contains("migrate to kazix.pkl"),
        "{stdout}"
    );
}

#[test]
fn cli_ci_release_pr_refuses_authored_plan() {
    let authored_config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["app"] = new Package {
    paths { "src/**" }
    changelog = "CHANGELOG.md"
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

release {
  `package` = "app"
}
"#;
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
}

#[test]
fn cli_ci_release_pr_stages_only_release_files_and_tracked_hook_updates() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  postVersionCommand = "sh -c 'echo v=0.2.0 > tracked-lock.txt && echo temp > hook-untracked.tmp'"
}
"#;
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
    let hook_fail_config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  postVersionCommand = "sh -c 'echo dirty > tracked-lock.txt && exit 1'"
}
"#;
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

    let push_fail_config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
}
"#;
    let detach_env = TestEnv::new(push_fail_config);
    detach_env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.1.0"}"#,
    );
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
        "--push",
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
    assert!(
        detach_env
            .git(&["branch", "--list", "kazix-release/main"])
            .is_empty()
    );
    assert!(detach_env.git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn cli_init_scaffolds_npm_cargo_jsr_and_authored_repos_passing_versions_and_plan() {
    let npm_dir = TempDir::new().unwrap();
    run_git(
        npm_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        npm_dir.path().join("package.json"),
        r#"{"name":"@acme/widget","version":"1.2.0"}"#,
    )
    .unwrap();

    let npm_init = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["init", "--install-skill"])
        .current_dir(npm_dir.path())
        .output()
        .unwrap();
    assert!(
        npm_init.status.success(),
        "{}",
        String::from_utf8_lossy(&npm_init.stdout)
    );
    let npm_json: serde_json::Value = serde_json::from_slice(&npm_init.stdout).unwrap();
    assert_eq!(npm_json["preset"], "npm");
    assert_eq!(npm_json["package"], "widget");
    assert_eq!(npm_json["skillInstalled"], true);
    assert_eq!(
        npm_json["workflowPath"],
        ".github/workflows/kazix-release.yml"
    );
    assert!(npm_dir.path().join("kazix.pkl").is_file());
    assert!(
        npm_dir
            .path()
            .join(".github/workflows/kazix-release.yml")
            .is_file()
    );
    assert_eq!(
        fs::read_to_string(npm_dir.path().join(".agents/skills/kazix/SKILL.md")).unwrap(),
        include_str!("../../../skills/kazix/SKILL.md")
    );

    let npm_versions = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["versions", "check"])
        .current_dir(npm_dir.path())
        .output()
        .unwrap();
    assert!(
        npm_versions.status.success(),
        "{}",
        String::from_utf8_lossy(&npm_versions.stdout)
    );
    let versions_json: serde_json::Value = serde_json::from_slice(&npm_versions.stdout).unwrap();
    assert_eq!(versions_json["versions"]["widget"], "1.2.0");

    let npm_plan = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["release", "plan"])
        .current_dir(npm_dir.path())
        .output()
        .unwrap();
    assert!(
        npm_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&npm_plan.stdout)
    );
    let plan_json: serde_json::Value = serde_json::from_slice(&npm_plan.stdout).unwrap();
    assert_eq!(plan_json["hasRelease"], false);

    let second = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["init"])
        .current_dir(npm_dir.path())
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("--force"));

    let cargo_dir = TempDir::new().unwrap();
    run_git(
        cargo_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        cargo_dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo-cli\"\nversion = \"0.3.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    fs::write(
        cargo_dir.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"demo-cli\"\nversion = \"0.3.0\"\n",
    )
    .unwrap();

    let cargo_init = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["init"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_init.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_init.stdout)
    );
    let cargo_json: serde_json::Value = serde_json::from_slice(&cargo_init.stdout).unwrap();
    assert_eq!(cargo_json["preset"], "cargo-workspace");

    let cargo_versions = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["versions", "check"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_versions.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_versions.stdout)
    );
    let cargo_plan = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["release", "plan"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_plan.stdout)
    );

    let web_dir = TempDir::new().unwrap();
    run_git(
        web_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        web_dir.path().join("package.json"),
        r#"{"name":"portal","version":"0.4.0"}"#,
    )
    .unwrap();

    let web_init = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["init", "--mode", "authored"])
        .current_dir(web_dir.path())
        .output()
        .unwrap();
    assert!(
        web_init.status.success(),
        "{}",
        String::from_utf8_lossy(&web_init.stdout)
    );
    let web_json: serde_json::Value = serde_json::from_slice(&web_init.stdout).unwrap();
    assert_eq!(web_json["preset"], "web-app");
    assert_eq!(web_json["mode"], "authored");
    let workflow =
        fs::read_to_string(web_dir.path().join(".github/workflows/kazix-release.yml")).unwrap();
    assert!(
        workflow.contains("command: \"github release\""),
        "{workflow}"
    );

    let web_versions = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["versions", "check"])
        .current_dir(web_dir.path())
        .output()
        .unwrap();
    assert!(
        web_versions.status.success(),
        "{}",
        String::from_utf8_lossy(&web_versions.stdout)
    );
    let web_plan = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["release", "plan"])
        .current_dir(web_dir.path())
        .output()
        .unwrap();
    assert!(
        web_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&web_plan.stdout)
    );

    let jsr_dir = TempDir::new().unwrap();
    run_git(
        jsr_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        jsr_dir.path().join("jsr.json"),
        r#"{"name":"@scope/sdk","version":"0.1.0"}"#,
    )
    .unwrap();
    let jsr_init = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["init", "--skip-workflow"])
        .current_dir(jsr_dir.path())
        .output()
        .unwrap();
    assert!(
        jsr_init.status.success(),
        "{}",
        String::from_utf8_lossy(&jsr_init.stdout)
    );
    assert!(
        !jsr_dir
            .path()
            .join(".github/workflows/kazix-release.yml")
            .exists()
    );
    assert!(
        Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(["versions", "check"])
            .current_dir(jsr_dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn cli_workspace_sync_and_check_handle_pnpm_npm_yarn_and_cargo_workspaces() {
    let pnpm_dir = TempDir::new().unwrap();
    run_git(
        pnpm_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        pnpm_dir.path().join("pnpm-workspace.yaml"),
        "packages:\n  - \"packages/*\"\n  - \"!packages/ignored\"\n",
    )
    .unwrap();
    fs::create_dir_all(pnpm_dir.path().join("packages/core")).unwrap();
    fs::write(
        pnpm_dir.path().join("packages/core/package.json"),
        r#"{"name":"@acme/core","version":"0.1.0"}"#,
    )
    .unwrap();
    fs::create_dir_all(pnpm_dir.path().join("packages/cli")).unwrap();
    fs::write(
        pnpm_dir.path().join("packages/cli/package.json"),
        r#"{"name":"@acme/cli","version":"0.2.0","dependencies":{"@acme/core":"workspace:*"}}"#,
    )
    .unwrap();
    fs::create_dir_all(pnpm_dir.path().join("packages/ignored")).unwrap();
    fs::write(
        pnpm_dir.path().join("packages/ignored/package.json"),
        r#"{"name":"@acme/ignored","version":"0.1.0"}"#,
    )
    .unwrap();

    let dry = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync", "--dry-run"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stdout)
    );
    assert!(!pnpm_dir.path().join("kazix.pkl").exists());

    let sync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(
        sync.status.success(),
        "{}",
        String::from_utf8_lossy(&sync.stdout)
    );
    let sync_json: serde_json::Value = serde_json::from_slice(&sync.stdout).unwrap();
    assert_eq!(sync_json["changed"], true);
    assert_eq!(
        sync_json["sources"],
        serde_json::json!(["pnpm-workspace.yaml"])
    );
    assert_eq!(sync_json["packages"].as_array().unwrap().len(), 2);
    assert_eq!(sync_json["packages"][0]["key"], "core");
    assert_eq!(sync_json["packages"][1]["key"], "cli");
    assert_eq!(
        sync_json["packages"][1]["dependsOn"],
        serde_json::json!(["core"])
    );

    let ws_check = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "check"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(
        ws_check.status.success(),
        "{}",
        String::from_utf8_lossy(&ws_check.stdout)
    );
    assert!(
        Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(["versions", "check"])
            .current_dir(pnpm_dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );

    fs::create_dir_all(pnpm_dir.path().join("packages/utils")).unwrap();
    fs::write(
        pnpm_dir.path().join("packages/utils/package.json"),
        r#"{"name":"@acme/utils","version":"0.1.0"}"#,
    )
    .unwrap();
    fs::write(
        pnpm_dir.path().join("packages/cli/package.json"),
        r#"{"name":"@acme/cli","version":"0.2.0","dependencies":{"@acme/core":"workspace:*","@acme/utils":"workspace:*"}}"#,
    )
    .unwrap();

    let drifted = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "check"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(!drifted.status.success());
    let drift_out = String::from_utf8_lossy(&drifted.stdout);
    assert!(drift_out.contains("utils"), "{drift_out}");

    let resync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(
        resync.status.success(),
        "{}",
        String::from_utf8_lossy(&resync.stdout)
    );
    let clean_check = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "check"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(
        clean_check.status.success(),
        "{}",
        String::from_utf8_lossy(&clean_check.stdout)
    );

    fs::write(
        pnpm_dir.path().join("packages/cli/package.json"),
        r#"{"name":"@acme/cli","version":"0.2.0","dependencies":{"@acme/utils":"workspace:*"}}"#,
    )
    .unwrap();
    let dep_drift = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "check"])
        .current_dir(pnpm_dir.path())
        .output()
        .unwrap();
    assert!(!dep_drift.status.success());
    let dep_out = String::from_utf8_lossy(&dep_drift.stdout);
    assert!(
        dep_out.contains("dependsOn") && dep_out.contains("core"),
        "{dep_out}"
    );

    let npm_dir = TempDir::new().unwrap();
    run_git(
        npm_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        npm_dir.path().join("package.json"),
        r#"{"private":true,"workspaces":["libs/*"]}"#,
    )
    .unwrap();
    fs::create_dir_all(npm_dir.path().join("libs/alpha")).unwrap();
    fs::write(
        npm_dir.path().join("libs/alpha/package.json"),
        r#"{"name":"alpha","version":"1.0.0"}"#,
    )
    .unwrap();
    fs::create_dir_all(npm_dir.path().join("libs/beta")).unwrap();
    fs::write(
        npm_dir.path().join("libs/beta/package.json"),
        r#"{"name":"beta","version":"1.0.0","peerDependencies":{"alpha":"^1.0.0"}}"#,
    )
    .unwrap();

    let npm_sync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(npm_dir.path())
        .output()
        .unwrap();
    assert!(
        npm_sync.status.success(),
        "{}",
        String::from_utf8_lossy(&npm_sync.stdout)
    );
    let npm_json: serde_json::Value = serde_json::from_slice(&npm_sync.stdout).unwrap();
    assert_eq!(npm_json["packages"][1]["key"], "beta");
    assert_eq!(
        npm_json["packages"][1]["dependsOn"],
        serde_json::json!(["alpha"])
    );

    let yarn_dir = TempDir::new().unwrap();
    run_git(
        yarn_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        yarn_dir.path().join("package.json"),
        r#"{"private":true,"workspaces":{"packages":["modules/*"]}}"#,
    )
    .unwrap();
    fs::create_dir_all(yarn_dir.path().join("modules/one")).unwrap();
    fs::write(
        yarn_dir.path().join("modules/one/package.json"),
        r#"{"name":"one","version":"0.5.0"}"#,
    )
    .unwrap();
    let yarn_sync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(yarn_dir.path())
        .output()
        .unwrap();
    assert!(
        yarn_sync.status.success(),
        "{}",
        String::from_utf8_lossy(&yarn_sync.stdout)
    );
    assert!(
        Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(["workspace", "check"])
            .current_dir(yarn_dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );

    let cargo_dir = TempDir::new().unwrap();
    run_git(
        cargo_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        cargo_dir.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/bench\"]\n\n[workspace.package]\nversion = \"0.3.0\"\n",
    )
    .unwrap();
    fs::write(
        cargo_dir.path().join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"demo-core\"\nversion = \"0.3.0\"\n\n[[package]]\nname = \"demo-cli\"\nversion = \"0.4.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(cargo_dir.path().join("crates/core")).unwrap();
    fs::write(
        cargo_dir.path().join("crates/core/Cargo.toml"),
        "[package]\nname = \"demo-core\"\nversion.workspace = true\n",
    )
    .unwrap();
    fs::create_dir_all(cargo_dir.path().join("crates/cli")).unwrap();
    fs::write(
        cargo_dir.path().join("crates/cli/Cargo.toml"),
        "[package]\nname = \"demo-cli\"\nversion = \"0.4.0\"\n\n[dependencies]\ncore_lib = { package = \"demo-core\", path = \"../core\" }\n",
    )
    .unwrap();
    fs::create_dir_all(cargo_dir.path().join("crates/bench")).unwrap();
    fs::write(
        cargo_dir.path().join("crates/bench/Cargo.toml"),
        "[package]\nname = \"demo-bench\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    let cargo_sync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_sync.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_sync.stdout)
    );
    let cargo_json: serde_json::Value = serde_json::from_slice(&cargo_sync.stdout).unwrap();
    assert_eq!(cargo_json["packages"].as_array().unwrap().len(), 2);
    assert_eq!(cargo_json["packages"][0]["key"], "demo-core");
    assert_eq!(cargo_json["packages"][1]["key"], "demo-cli");
    assert_eq!(
        cargo_json["packages"][1]["dependsOn"],
        serde_json::json!(["demo-core"])
    );

    let cargo_ws_check = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "check"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_ws_check.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_ws_check.stdout)
    );
    let cargo_versions = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["versions", "check"])
        .current_dir(cargo_dir.path())
        .output()
        .unwrap();
    assert!(
        cargo_versions.status.success(),
        "{}",
        String::from_utf8_lossy(&cargo_versions.stdout)
    );
    let cargo_ver_json: serde_json::Value = serde_json::from_slice(&cargo_versions.stdout).unwrap();
    assert_eq!(cargo_ver_json["versions"]["demo-core"], "0.3.0");
    assert_eq!(cargo_ver_json["versions"]["demo-cli"], "0.4.0");

    let custom_dir = TempDir::new().unwrap();
    run_git(
        custom_dir.path(),
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(
        custom_dir.path().join("package.json"),
        r#"{"private":true,"workspaces":["packages/*"]}"#,
    )
    .unwrap();
    fs::create_dir_all(custom_dir.path().join("packages/sdk")).unwrap();
    fs::write(
        custom_dir.path().join("packages/sdk/package.json"),
        r#"{"name":"sdk","version":"0.2.0"}"#,
    )
    .unwrap();
    fs::write(
        custom_dir.path().join("kazix.pkl"),
        r#"amends "kazix:/Kazix.pkl"

base = "origin/develop"

packages {
  ["tooling"] = module.toolingPackage(new { ".github/**" })
  ["legacy"] = module.npmPackage("packages/removed")
}

release {
  mode = "deterministic"
  postVersionCommand = "echo synced"
}
"#,
    )
    .unwrap();
    let custom_sync = Command::new(env!("CARGO_BIN_EXE_kazix"))
        .args(["workspace", "sync"])
        .current_dir(custom_dir.path())
        .output()
        .unwrap();
    assert!(
        custom_sync.status.success(),
        "{}",
        String::from_utf8_lossy(&custom_sync.stdout)
    );
    let updated_pkl = fs::read_to_string(custom_dir.path().join("kazix.pkl")).unwrap();
    assert!(
        updated_pkl.contains("base = \"origin/develop\""),
        "{updated_pkl}"
    );
    assert!(
        updated_pkl.contains("postVersionCommand = \"echo synced\""),
        "{updated_pkl}"
    );
    assert!(updated_pkl.contains("[\"tooling\"]"), "{updated_pkl}");
    assert!(!updated_pkl.contains("[\"legacy\"]"), "{updated_pkl}");
    assert!(updated_pkl.contains("[\"sdk\"]"), "{updated_pkl}");
    assert!(
        Command::new(env!("CARGO_BIN_EXE_kazix"))
            .args(["workspace", "check"])
            .current_dir(custom_dir.path())
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn cli_release_plan_and_ci_release_pr_support_commits_and_notes_or_commits_modes() {
    let commits_config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    let env = TestEnv::new(commits_config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"@demo/core","version":"1.0.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@demo/cli","version":"0.5.0"}"#,
    );
    env.commit_all("chore: initial setup");
    let bootstrap_sha = env.git(&["rev-parse", "HEAD"]);
    env.git(&["tag", "core@1.0.0"]);

    env.write(
        "kazix.pkl",
        &format!(
            r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {{
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}}

release {{
  mode = "deterministic"
  source = "commits"
  bootstrapSha = "{bootstrap_sha}"
}}
"#
        ),
    );
    env.commit_all("chore: pin bootstrap sha");

    env.write("packages/core/index.ts", "export const v = 2;\n");
    env.commit_all("feat(core): add streaming codec (#12)");
    env.write("packages/cli/index.ts", "export const ok = true;\n");
    env.commit_all("fix(cli): handle empty stdin");
    env.push_main();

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
    assert_eq!(pkgs[0]["nextVersion"], "1.1.0");
    assert_eq!(pkgs[1]["package"], "cli");
    assert_eq!(pkgs[1]["nextVersion"], "0.5.1");
    assert!(plan["consumedNotes"].as_array().unwrap().is_empty());

    let pr_out = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-12"]);
    assert!(
        pr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&pr_out.stdout)
    );
    let pr_json: serde_json::Value = serde_json::from_slice(&pr_out.stdout).unwrap();
    assert_eq!(pr_json["hasPending"], true);
    assert_eq!(
        pr_json["bumpedPackages"],
        serde_json::json!(["core", "cli"])
    );
    let core_cl = env.read("packages/core/CHANGELOG.md");
    assert!(core_cl.starts_with("# @demo/core\n\n"), "{core_cl}");
    assert!(core_cl.contains("add streaming codec"), "{core_cl}");
    let cli_cl = env.read("packages/cli/CHANGELOG.md");
    assert!(cli_cl.contains("handle empty stdin"), "{cli_cl}");

    env.git(&["switch", "main"]);
    env.write(
        "kazix.pkl",
        &format!(
            r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {{
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
}}

release {{
  mode = "deterministic"
  source = "notes-or-commits"
  bootstrapSha = "{bootstrap_sha}"
}}
"#
        ),
    );
    env.write(
        ".kazix/notes/core-override.json",
        r#"{"summary":"Explicit core major note.","kind":"feature","changes":{"core":"major"}}"#,
    );
    env.commit_all("chore: switch to notes-or-commits with explicit core note");
    env.push_main();

    let mixed_plan_out = env.kazix(&["release", "plan"]);
    assert!(
        mixed_plan_out.status.success(),
        "{}",
        String::from_utf8_lossy(&mixed_plan_out.stdout)
    );
    let mixed_plan: serde_json::Value = serde_json::from_slice(&mixed_plan_out.stdout).unwrap();
    assert_eq!(mixed_plan["packages"][0]["package"], "core");
    assert_eq!(mixed_plan["packages"][0]["nextVersion"], "2.0.0");
    assert_eq!(
        mixed_plan["packages"][0]["notes"],
        serde_json::json!(["core-override"])
    );
    assert_eq!(mixed_plan["packages"][1]["package"], "cli");
    assert_eq!(mixed_plan["packages"][1]["nextVersion"], "0.5.1");
    assert_eq!(
        mixed_plan["consumedNotes"],
        serde_json::json!(["core-override"])
    );

    let mixed_pr_out = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-10-12"]);
    assert!(
        mixed_pr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&mixed_pr_out.stdout)
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/notes/core-override.json")
            .exists()
    );
    let updated_core_cl = env.read("packages/core/CHANGELOG.md");
    assert!(
        updated_core_cl.contains("Explicit core major note."),
        "{updated_core_cl}"
    );
    assert!(
        !updated_core_cl.contains("add streaming codec"),
        "{updated_core_cl}"
    );
}

#[test]
fn cli_supports_prerelease_graduate_snapshot_and_set_version_overrides() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  preMajor {
    majorAsMinor = true
  }
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"core","version":"0.2.0"}"#,
    );
    env.write(
        ".kazix/notes/breaking-change.json",
        r#"{"summary":"Refactor API.","kind":"feature","changes":{"core":"major"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    let pre_plan = env.kazix(&["release", "plan", "--prerelease", "alpha"]);
    assert!(
        pre_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&pre_plan.stdout)
    );
    let pre_json: serde_json::Value = serde_json::from_slice(&pre_plan.stdout).unwrap();
    assert_eq!(pre_json["packages"][0]["nextVersion"], "0.3.0-alpha.0");

    let snap_plan = env.kazix(&["release", "plan", "--snapshot", "canary:20261210"]);
    assert!(
        snap_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&snap_plan.stdout)
    );
    let snap_json: serde_json::Value = serde_json::from_slice(&snap_plan.stdout).unwrap();
    assert_eq!(
        snap_json["packages"][0]["nextVersion"],
        "0.3.0-canary.20261210"
    );

    let set_plan = env.kazix(&["release", "plan", "--set-version", "core=1.0.0"]);
    assert!(
        set_plan.status.success(),
        "{}",
        String::from_utf8_lossy(&set_plan.stdout)
    );
    let set_json: serde_json::Value = serde_json::from_slice(&set_plan.stdout).unwrap();
    assert_eq!(set_json["packages"][0]["nextVersion"], "1.0.0");

    let accept_pre = env.kazix(&[
        "release",
        "accept",
        "--date",
        "2026-12-10",
        "--prerelease",
        "alpha",
    ]);
    assert!(
        accept_pre.status.success(),
        "{}",
        String::from_utf8_lossy(&accept_pre.stdout)
    );
    assert!(
        env.read("packages/core/package.json")
            .contains("0.3.0-alpha.0")
    );

    env.write(
        ".kazix/notes/polish.json",
        r#"{"summary":"Polish release.","kind":"fix","changes":{"core":"patch"}}"#,
    );
    let accept_grad = env.kazix(&["release", "accept", "--date", "2026-12-10", "--graduate"]);
    assert!(
        accept_grad.status.success(),
        "{}",
        String::from_utf8_lossy(&accept_grad.stdout)
    );
    assert!(env.read("packages/core/package.json").contains("0.3.0"));
}

#[test]
fn cli_github_release_supports_draft_and_structured_outputs() {
    let config = r#"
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
  draft = true
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"@scope/core","version":"1.0.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@scope/cli","version":"1.0.0"}"#,
    );
    env.write(
        ".kazix/notes/add-feat.json",
        r#"{"summary":"Add streaming.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.commit_all("init");

    let preview = env.kazix(&["release", "plan"]);
    let plan: serde_json::Value = serde_json::from_slice(&preview.stdout).unwrap();
    assert_eq!(plan["publications"][0]["policy"], "draft");
    assert_eq!(plan["publications"][0]["target"], "npm");
    assert_eq!(plan["publications"][0]["kind"], "group");
    assert_eq!(plan["publications"].as_array().unwrap().len(), 1);
    let accept = env.kazix(&["release", "accept", "--date", "2026-12-10"]);
    assert!(
        accept.status.success(),
        "{}",
        String::from_utf8_lossy(&accept.stdout)
    );
    env.commit_all("release");

    env.git(&["tag", "npm/v1.1.0"]);
    let notes = env.kazix(&["release", "notes", "--tag", "npm/v1.1.0", "--json"]);
    let grouped: serde_json::Value = serde_json::from_slice(&notes.stdout).unwrap();
    assert_eq!(grouped["kind"], "group", "{notes:?}");
    assert!(
        grouped["markdown"]
            .as_str()
            .unwrap()
            .contains("### cli (1.1.0)")
    );
    let gh_output = env.repo.path().join(".git/release-output.txt");
    let rel = env.kazix(&[
        "github",
        "release",
        "--commit",
        "main",
        "--github-output",
        gh_output.to_str().unwrap(),
    ]);
    assert!(
        rel.status.success(),
        "{}",
        String::from_utf8_lossy(&rel.stdout)
    );
    let out: serde_json::Value = serde_json::from_slice(&rel.stdout).unwrap();
    assert_eq!(out["released"], true);
    assert_eq!(out["tags"], serde_json::json!(["npm/v1.1.0"]));
    assert_eq!(
        out["packages"],
        serde_json::json!([
            { "package": "core", "version": "1.1.0", "tag": "npm/v1.1.0" },
            { "package": "cli", "version": "1.1.0", "tag": "npm/v1.1.0" }
        ])
    );
    assert_eq!(out["published"][0]["draft"], true);
    let item = &out["publications"][0];
    assert_eq!(item["sha"], env.git(&["rev-parse", "HEAD"]));
    assert_eq!(item["policy"], "draft");
    assert_eq!(item["previousVersion"], "1.0.0");
    assert_eq!(item["result"], "created");
    assert!(
        fs::read_to_string(&gh_output)
            .unwrap()
            .contains("publications=[")
    );

    let gh_calls = fs::read_to_string(env.gh_mock.join("release-calls.log")).unwrap();
    assert!(gh_calls.contains("--draft"), "{gh_calls}");

    let output_text = fs::read_to_string(&gh_output).unwrap();
    assert!(output_text.contains("released=true"), "{output_text}");
    assert!(
        output_text.contains("tags=[\"npm/v1.1.0\"]"),
        "{output_text}"
    );
    assert!(
        output_text.contains("\"package\":\"core\""),
        "{output_text}"
    );
}

#[test]
fn cli_release_init_writes_empty_body_front_matter_and_translation_shells() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["app"] = module.webApp(".")
  ["tooling"] = module.toolingPackage(new { ".github/**" })
}

release {
  `package` = "app"
  mode = "authored"
  tag = "v{version}"
  languages {
    new ReleaseLanguage {
      tag = "fr"
      since = "0.2.0"
    }
    new ReleaseLanguage {
      tag = "de"
      since = "0.3.0"
    }
  }
}
"#;
    let env = TestEnv::new(config);
    env.write("package.json", r#"{"name":"demo-app","version":"0.1.0"}"#);
    env.write(
        ".kazix/notes/share-a-route.json",
        r#"{"summary":"Users can share solved routes as links.","kind":"feature","changes":{"app":"minor"}}"#,
    );
    env.write(
        ".kazix/notes/tidy-ci.json",
        r#"{"summary":"Streamline CI caching.","kind":"internal","changes":{"tooling":"patch"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    let missing_translations = env.kazix(&["release", "init", "--translations"]);
    assert!(!missing_translations.status.success());
    let missing_json: serde_json::Value =
        serde_json::from_slice(&missing_translations.stdout).unwrap();
    assert_eq!(missing_json["_tag"], "refused");
    assert!(
        missing_json["problems"][0]
            .as_str()
            .unwrap()
            .contains(".kazix/releases/0.2.0/release.md"),
        "{missing_json}"
    );

    let bad_date = env.kazix(&["release", "init", "--date", "2026/10/08"]);
    assert!(!bad_date.status.success());
    let bad_date_json: serde_json::Value = serde_json::from_slice(&bad_date.stdout).unwrap();
    assert_eq!(bad_date_json["_tag"], "refused");
    assert!(
        bad_date_json["problems"][0]
            .as_str()
            .unwrap()
            .contains("YYYY-MM-DD"),
        "{bad_date_json}"
    );

    let init_out = env.kazix(&["release", "init", "--date", "2026-10-08"]);
    assert!(
        init_out.status.success(),
        "{}",
        String::from_utf8_lossy(&init_out.stdout)
    );
    let init_json: serde_json::Value = serde_json::from_slice(&init_out.stdout).unwrap();
    assert_eq!(
        init_json["created"],
        serde_json::json!([".kazix/releases/0.2.0/release.md"])
    );
    assert_eq!(init_json["releases"][0]["package"], "app");
    assert_eq!(init_json["releases"][0]["version"], "0.2.0");
    assert_eq!(init_json["releases"][0]["date"], "2026-10-08");
    assert_eq!(
        init_json["releases"][0]["notes"],
        serde_json::json!(["share-a-route", "tidy-ci"])
    );

    let release_md = env.read(".kazix/releases/0.2.0/release.md");
    assert_eq!(
        release_md,
        "---\nversion: 0.2.0\ndate: 2026-10-08\ntitle: \"\"\nnotes:\n  - share-a-route\n  - tidy-ci\n---\n"
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/releases/0.2.0/release.fr.md")
            .exists()
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/releases/0.2.0/release.de.md")
            .exists()
    );

    let overwrite_refused = env.kazix(&["release", "init", "--date", "2026-10-09"]);
    assert!(!overwrite_refused.status.success());
    let overwrite_json: serde_json::Value =
        serde_json::from_slice(&overwrite_refused.stdout).unwrap();
    assert_eq!(overwrite_json["_tag"], "refused");
    assert!(
        overwrite_json["problems"][0]
            .as_str()
            .unwrap()
            .contains("--force"),
        "{overwrite_json}"
    );

    let force_overwrite = env.kazix(&["release", "init", "--date", "2026-10-09", "--force"]);
    assert!(
        force_overwrite.status.success(),
        "{}",
        String::from_utf8_lossy(&force_overwrite.stdout)
    );
    assert!(
        env.read(".kazix/releases/0.2.0/release.md")
            .contains("date: 2026-10-09")
    );

    let accept_unauthored = env.kazix(&["release", "accept"]);
    assert!(!accept_unauthored.status.success());

    let unauthored_translations = env.kazix(&["release", "init", "--translations"]);
    assert!(!unauthored_translations.status.success());

    let english_release = "\
---
version: 0.2.0
date: 2026-10-09
title: Share solved routes
notes:
  - share-a-route
  - tidy-ci
---

Send anyone a direct link to your solved route from the result screen.
";
    env.write(".kazix/releases/0.2.0/release.md", english_release);

    let show_out = env.kazix(&["release-source", "show", "--release", "0.2.0"]);
    assert!(
        show_out.status.success(),
        "{}",
        String::from_utf8_lossy(&show_out.stdout)
    );
    let show_json: serde_json::Value = serde_json::from_slice(&show_out.stdout).unwrap();
    let expected_source = show_json["source"].as_str().unwrap().to_owned();

    let tr_out = env.kazix(&["release", "init", "--translations"]);
    assert!(
        tr_out.status.success(),
        "{}",
        String::from_utf8_lossy(&tr_out.stdout)
    );
    let tr_json: serde_json::Value = serde_json::from_slice(&tr_out.stdout).unwrap();
    assert_eq!(
        tr_json["created"],
        serde_json::json!([".kazix/releases/0.2.0/release.fr.md"])
    );
    assert_eq!(tr_json["releases"][0]["source"], expected_source);
    assert_eq!(
        tr_json["releases"][0]["translations"],
        serde_json::json!([{
            "language": "fr",
            "path": ".kazix/releases/0.2.0/release.fr.md",
            "source": expected_source,
        }])
    );

    assert_eq!(
        env.read(".kazix/releases/0.2.0/release.md"),
        english_release
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/releases/0.2.0/release.de.md")
            .exists()
    );
    assert_eq!(
        env.read(".kazix/releases/0.2.0/release.fr.md"),
        format!("---\nversion: 0.2.0\ntitle: \"\"\nsource: \"{expected_source}\"\n---\n")
    );

    let tr_overwrite_refused = env.kazix(&["release", "init", "--translations"]);
    assert!(!tr_overwrite_refused.status.success());
    let tr_refused_json: serde_json::Value =
        serde_json::from_slice(&tr_overwrite_refused.stdout).unwrap();
    assert!(
        tr_refused_json["problems"][0]
            .as_str()
            .unwrap()
            .contains("--force"),
        "{tr_refused_json}"
    );

    let updated_english = "\
---
version: 0.2.0
date: 2026-10-09
title: Share solved routes
notes:
  - share-a-route
  - tidy-ci
---

Send anyone a direct link to your solved route right from the result screen.
";
    env.write(".kazix/releases/0.2.0/release.md", updated_english);
    let updated_show: serde_json::Value = serde_json::from_slice(
        &env.kazix(&["release-source", "show", "--release", "0.2.0"])
            .stdout,
    )
    .unwrap();
    let updated_source = updated_show["source"].as_str().unwrap().to_owned();
    assert_ne!(updated_source, expected_source);

    let tr_force = env.kazix(&["release", "init", "--translations", "--force"]);
    assert!(
        tr_force.status.success(),
        "{}",
        String::from_utf8_lossy(&tr_force.stdout)
    );
    assert_eq!(
        env.read(".kazix/releases/0.2.0/release.md"),
        updated_english
    );
    assert_eq!(
        env.read(".kazix/releases/0.2.0/release.fr.md"),
        format!("---\nversion: 0.2.0\ntitle: \"\"\nsource: \"{updated_source}\"\n---\n")
    );

    let fr_shell = env.read(".kazix/releases/0.2.0/release.fr.md");
    let fr_written = format!(
        "{}\nEnvoyez un lien direct vers votre itineraire depuis l'ecran de resultat.\n",
        fr_shell.replacen("title: \"\"", "title: Partagez vos itineraires", 1)
    );
    env.write(".kazix/releases/0.2.0/release.fr.md", &fr_written);

    let accept_ok = env.kazix(&["release", "accept"]);
    assert!(
        accept_ok.status.success(),
        "{}",
        String::from_utf8_lossy(&accept_ok.stdout)
    );

    let post_accept_tr = env.kazix(&[
        "release",
        "init",
        "--translations",
        "--release",
        "0.2.0",
        "--force",
    ]);
    assert!(
        post_accept_tr.status.success(),
        "{}",
        String::from_utf8_lossy(&post_accept_tr.stdout)
    );
    assert_eq!(
        env.read(".kazix/releases/0.2.0/release.fr.md"),
        format!("---\nversion: 0.2.0\ntitle: \"\"\nsource: \"{updated_source}\"\n---\n")
    );
}

#[test]
fn cli_release_init_supports_multi_package_authored_repos_and_rejects_deterministic_targets() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    releaseMode = "authored"
  }
  ["cli"] = (module.npmPackage("packages/cli")) {
    releaseMode = "authored"
  }
  ["helper"] = (module.npmPackage("packages/helper")) {
    releaseMode = "deterministic"
  }
  ["tooling"] = module.toolingPackage(new { ".github/**" })
}

release {
  languages {
    new ReleaseLanguage {
      tag = "es"
      since = "1.0.0"
    }
  }
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"@demo/core","version":"1.0.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@demo/cli","version":"0.4.0"}"#,
    );
    env.write(
        "packages/helper/package.json",
        r#"{"name":"@demo/helper","version":"0.1.0"}"#,
    );
    env.write(
        ".kazix/notes/add-core-api.json",
        r#"{"summary":"Add streaming API.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.write(
        ".kazix/notes/fix-cli-flag.json",
        r#"{"summary":"Fix CLI flag parsing.","kind":"fix","changes":{"cli":"patch"}}"#,
    );
    env.write(
        ".kazix/notes/fix-helper.json",
        r#"{"summary":"Fix helper formatting.","kind":"fix","changes":{"helper":"patch"}}"#,
    );
    env.write(
        ".kazix/notes/ci-cache.json",
        r#"{"summary":"Refresh CI cache key.","kind":"internal","changes":{"tooling":"patch"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    let det_refused = env.kazix(&["release", "init", "--package", "helper"]);
    assert!(!det_refused.status.success());
    let det_json: serde_json::Value = serde_json::from_slice(&det_refused.stdout).unwrap();
    assert_eq!(det_json["_tag"], "refused");
    assert!(
        det_json["problems"][0]
            .as_str()
            .unwrap()
            .contains("deterministic"),
        "{det_json}"
    );

    let unknown_refused = env.kazix(&["release", "init", "--package", "missing"]);
    assert!(!unknown_refused.status.success());

    let core_only = env.kazix(&[
        "release",
        "init",
        "--package",
        "core",
        "--date",
        "2026-10-12",
    ]);
    assert!(
        core_only.status.success(),
        "{}",
        String::from_utf8_lossy(&core_only.stdout)
    );
    assert_eq!(
        env.read(".kazix/releases/core/1.1.0/release.md"),
        "---\nversion: 1.1.0\ndate: 2026-10-12\ntitle: \"\"\nnotes:\n  - add-core-api\n  - ci-cache\n---\n"
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/releases/cli/0.4.1/release.md")
            .exists()
    );
    assert!(
        !env.repo
            .path()
            .join(".kazix/releases/helper/0.1.1/release.md")
            .exists()
    );

    let cli_only = env.kazix(&[
        "release",
        "init",
        "--package",
        "cli",
        "--date",
        "2026-10-12",
    ]);
    assert!(
        cli_only.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_only.stdout)
    );
    assert_eq!(
        env.read(".kazix/releases/cli/0.4.1/release.md"),
        "---\nversion: 0.4.1\ndate: 2026-10-12\ntitle: \"\"\nnotes:\n  - fix-cli-flag\n---\n"
    );

    env.write(
        ".kazix/releases/core/1.1.0/release.md",
        "\
---
version: 1.1.0
date: 2026-10-12
title: Streaming core output
notes:
  - add-core-api
  - ci-cache
---

Stream large documents incrementally without buffering the whole payload.
",
    );
    let core_tr = env.kazix(&["release", "init", "--translations", "--package", "core"]);
    assert!(
        core_tr.status.success(),
        "{}",
        String::from_utf8_lossy(&core_tr.stdout)
    );
    let core_show: serde_json::Value = serde_json::from_slice(
        &env.kazix(&[
            "release-source",
            "show",
            "--package",
            "core",
            "--release",
            "1.1.0",
        ])
        .stdout,
    )
    .unwrap();
    let core_source = core_show["source"].as_str().unwrap();
    assert_eq!(
        env.read(".kazix/releases/core/1.1.0/release.es.md"),
        format!("---\nversion: 1.1.0\ntitle: \"\"\nsource: \"{core_source}\"\n---\n")
    );

    env.write(
        ".kazix/releases/cli/0.4.1/release.md",
        "\
---
version: 0.4.1
date: 2026-10-12
title: Fix CLI flags
notes:
  - fix-cli-flag
---

Fix CLI flag parsing when values contain equals signs.
",
    );
    let cli_tr_none = env.kazix(&["release", "init", "--translations", "--package", "cli"]);
    assert!(!cli_tr_none.status.success());
    let cli_tr_json: serde_json::Value = serde_json::from_slice(&cli_tr_none.stdout).unwrap();
    assert_eq!(cli_tr_json["_tag"], "refused");
    assert!(
        cli_tr_json["problems"][0]
            .as_str()
            .unwrap()
            .contains("no release languages are due"),
        "{cli_tr_json}"
    );
}

#[test]
fn cli_ci_release_pr_supports_per_package_strategy_and_branch_naming() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
}

release {
  mode = "deterministic"
  prStrategy = "per-package"
  templates { prTitle = "publish {{package_summary}}" }
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"@scope/core","version":"0.1.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@scope/cli","version":"0.2.0","dependencies":{"@scope/core":"^0.1.0"}}"#,
    );
    env.write(
        ".kazix/notes/core-feat.json",
        r#"{"summary":"Add streaming API.","kind":"feature","changes":{"core":"minor"}}"#,
    );
    env.write(
        ".kazix/notes/cli-fix.json",
        r#"{"summary":"Fix help output.","kind":"fix","changes":{"cli":"patch"}}"#,
    );
    env.commit_all("init");
    env.push_main();

    let dry = env.kazix(&["ci", "release-pr", "--base", "main", "--dry-run"]);
    assert!(
        dry.status.success(),
        "{}",
        String::from_utf8_lossy(&dry.stdout)
    );
    let dry_json: serde_json::Value = serde_json::from_slice(&dry.stdout).unwrap();
    assert_eq!(dry_json["hasPending"], true);
    assert_eq!(
        dry_json["bumpedPackages"],
        serde_json::json!(["core", "cli"])
    );
    assert_eq!(dry_json["prs"].as_array().unwrap().len(), 2);
    assert_eq!(dry_json["prs"][0]["package"], "core");
    assert_eq!(dry_json["prs"][0]["branch"], "kazix-release/main/core");
    assert_eq!(dry_json["prs"][1]["package"], "cli");
    assert_eq!(dry_json["prs"][1]["branch"], "kazix-release/main/cli");

    let run = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-12-10"]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stdout)
    );
    let out: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(out["hasPending"], true);
    assert_eq!(out["prs"].as_array().unwrap().len(), 2);
    assert_eq!(out["prs"][0]["branch"], "kazix-release/main/core");
    assert_eq!(out["prs"][1]["branch"], "kazix-release/main/cli");
    assert_eq!(env.git(&["symbolic-ref", "--short", "HEAD"]), "main");

    let calls = fs::read_to_string(env.gh_mock.join("pr-calls.log")).unwrap();
    for (key, title) in [("core", "publish core 0.2.0"), ("cli", "publish cli 0.2.1")] {
        let branch = format!("origin/kazix-release/main/{key}");
        assert_eq!(env.git(&["log", "-1", "--format=%s", &branch]), title);
        assert!(
            calls.contains(&format!("--title {title} --body")),
            "{calls}"
        );
    }

    let core_files = env.git(&[
        "show",
        "--pretty=",
        "--name-status",
        "origin/kazix-release/main/core",
    ]);
    assert!(
        core_files.contains("packages/core/package.json"),
        "{core_files}"
    );
    assert!(
        !core_files.contains("packages/cli/package.json"),
        "{core_files}"
    );

    let cli_files = env.git(&[
        "show",
        "--pretty=",
        "--name-status",
        "origin/kazix-release/main/cli",
    ]);
    assert!(
        cli_files.contains("packages/cli/package.json"),
        "{cli_files}"
    );
    assert!(
        !cli_files.contains("packages/core/package.json"),
        "{cli_files}"
    );
}

#[test]
fn cli_github_release_targets_the_commit_introducing_each_version() {
    let env = TestEnv::new(
        r#"amends "kazix:/Kazix.pkl"
packages { ["lib"] = module.npmPackage("lib") }
release { mode = "deterministic" }
"#,
    );
    let mut log = String::new();
    let mut revisions = Vec::new();
    for version in ["1.0.0", "1.0.1"] {
        log = format!("## [{version}]\n\nChanges\n\n{log}");
        env.write("lib/CHANGELOG.md", &log);
        env.write("lib/package.json", &format!(r#"{{"version":"{version}"}}"#));
        env.commit_all(version);
        revisions.push(env.git(&["rev-parse", "HEAD"]));
    }
    env.write("lib/CHANGELOG.md", &format!("# Changes\n{log}"));
    env.commit_all("edit heading");
    for (revision, sha) in ["HEAD~2", "HEAD"].into_iter().zip(revisions) {
        let out = env.kazix(&["github-release", "--commit", revision]);
        assert!(out.status.success(), "{out:?}");
        let calls = fs::read_to_string(env.gh_mock.join("release-calls.log")).unwrap();
        assert!(calls.contains(&format!("--target {sha}")), "{calls}");
    }
}

#[test]
fn cli_github_release_rejects_collisions_before_writes() {
    for tag in ["lib", "suite"] {
        let env = TestEnv::new(
            &r#"amends "kazix:/Kazix.pkl"
packages {
 ["a"] = (module.npmPackage("a")) { tag = "lib-{version}" }
 ["b"] = (module.npmPackage("b")) { tag = "OTHER-{version}" }
}
groups { ["both"] { mode = "fixed"; packages { "a"; "b" }; tag = "suite-{version}" } }
release { mode = "deterministic" }
"#
            .replace("OTHER", tag),
        );
        for pkg in ["a", "b"] {
            env.write(&format!("{pkg}/CHANGELOG.md"), "## 1.0.0\nChanges");
            env.write(&format!("{pkg}/package.json"), r#"{"version":"1.0.0"}"#);
        }
        env.commit_all("release");
        let out = env.kazix(&["github-release"]);
        assert!(!out.status.success(), "{out:?}");
        assert!(format!("{out:?}").contains("collision"), "{out:?}");
        assert!(!env.gh_mock.join("release-calls.log").exists());
    }
}

#[test]
fn cli_github_release_reads_only_tagged_notes() {
    let env = TestEnv::new(
        r#"amends "kazix:/Kazix.pkl"
packages { ["lib"] = module.npmPackage("lib") }
"#,
    );
    env.write("lib/package.json", r#"{"version":"1.0.0"}"#);
    env.write("lib/CHANGELOG.md", "## 1.0.0\n\nFirst release.");
    env.commit_all("release");
    env.git(&["tag", "-a", "lib@1.0.0", "-m", "annotated"]);
    env.git(&["tag", "unrelated"]);
    env.write("lib/CHANGELOG.md", "## 1.0.0\nLater\n## 1.0.0\nDuplicate");
    env.commit_all("ambiguous");
    env.git(&["tag", "duplicate"]);
    env.write("kazix.pkl", "invalid");
    env.commit_all("later");
    let read = |tag: &str| env.kazix(&["release", "notes", "--tag", tag]);
    let out = read("lib@1.0.0");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "First release.\n",
        "{out:?}"
    );
    let explicit = env.kazix(&[
        "release",
        "notes",
        "--tag",
        "lib@1.0.0",
        "--view",
        "markdown",
    ]);
    assert_eq!(explicit.stdout, out.stdout);
    let json = env.kazix(&["release", "notes", "--tag", "lib@1.0.0", "--json"]);
    let notes: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(notes["markdown"], "First release.\n");
    assert_eq!(notes["sha"], env.git(&["rev-parse", "lib@1.0.0^{}"]));
    assert_eq!(notes["tag"], "lib@1.0.0");
    for (tag, reason) in [
        ("absent", "missing local tag"),
        ("unrelated", "no release notes"),
        ("duplicate", "ambiguous"),
    ] {
        let out = read(tag);
        assert!(
            !out.status.success() && format!("{out:?}").contains(reason),
            "{out:?}"
        );
    }
    assert!(env.git(&["status", "--porcelain"]).is_empty());
    assert!(!env.gh_mock.join("release-calls.log").exists());
}

#[test]
fn cli_github_release_external_consumer_recovers_after_ref_creation() {
    let env = TestEnv::new(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["bin"] = (module.npmPackage("bin")) { publish = "tag" }
  ["docs"] = module.npmPackage("docs")
  ["sdk"] = (module.npmPackage("sdk")) { publish = "release" }
}
release { mode = "deterministic"; publish = "none" }
"#,
    );
    for pkg in ["bin", "docs", "sdk"] {
        env.write(&format!("{pkg}/package.json"), r#"{"version":"1.0.0"}"#);
    }
    env.write(".kazix/notes/products.json",r#"{"kind":"fix","summary":"Repair downloads.","changes":{"bin":"patch","docs":"patch","sdk":"patch"}}"#);
    env.commit_all("changes");
    let accepted = env.kazix(&["release", "accept", "--date", "2026-12-10"]);
    assert!(accepted.status.success(), "{accepted:?}");
    env.commit_all("release");
    let release = env.git(&["rev-parse", "HEAD"]);
    env.write("later", "outside release");
    env.commit_all("later");
    let interrupt = env.gh_mock.join("interrupt");
    fs::write(&interrupt, "").unwrap();
    let publish = || env.kazix(&["github", "release", "--draft"]);
    assert!(!publish().status.success());
    let remote_refs = fs::read_to_string(env.gh_mock.join("remote-refs.tsv")).unwrap();
    assert!(
        remote_refs.contains("refs/tags/bin@1.0.1\t"),
        "{remote_refs}"
    );
    assert_eq!(env.git(&["tag", "--list", "--sort=refname"]), "");
    fs::remove_file(interrupt).unwrap();
    let consume = || {
        let result = publish();
        assert!(result.status.success(), "{result:?}");
        let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        let items = json["publications"].as_array().unwrap();
        assert_eq!(items.len(), 3);
        let item = items.iter().find(|p| p["policy"] == "tag").unwrap();
        let tag = item["tag"].as_str().unwrap();
        assert_eq!(item["result"], "unchanged");
        assert_eq!(item["previousVersion"], "1.0.0");
        assert_eq!(item["sha"], env.git(&["rev-parse", tag]));
        assert_eq!(item["sha"], release);
        assert_eq!(
            items.iter().find(|p| p["target"] == "docs").unwrap()["result"],
            "skipped"
        );
        assert_eq!(
            items.iter().find(|p| p["target"] == "sdk").unwrap()["policy"],
            "draft"
        );
        let output = env.kazix(&["release", "notes", "--tag", tag, "--json"]);
        let notes: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(notes["sha"], item["sha"]);
        assert!(
            notes["markdown"]
                .as_str()
                .unwrap()
                .contains("Repair downloads.")
        );
        notes
    };
    let handoff = consume();
    let external = env.gh_mock.join("releases/bin@1.0.1.json");
    fs::write(&external, handoff.to_string()).unwrap();
    assert_eq!(consume(), handoff);
    assert_eq!(fs::read_to_string(external).unwrap(), handoff.to_string());
    assert_eq!(
        env.git(&["tag", "--list", "--sort=refname"]),
        "bin@1.0.1\nsdk@1.0.1"
    );
    let calls = fs::read_to_string(env.gh_mock.join("requests.log")).unwrap();
    assert!(
        !calls
            .lines()
            .any(|line| line.starts_with("release ") && line.contains("bin@")),
        "{calls}"
    );
    assert_eq!(calls.matches("release create ").count(), 1);
    assert_eq!(calls.matches("api repos/owner/repo/git/refs ").count(), 2);
}

#[test]
fn schema_command_prints_bundled_pkl_and_json_metadata_outside_git_repo() {
    let dir = TempDir::new().unwrap();
    let bin = env!("CARGO_BIN_EXE_kazix");

    let raw = Command::new(bin)
        .args(["schema"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(raw.status.success(), "{raw:?}");
    assert_eq!(
        String::from_utf8(raw.stdout).unwrap().trim_end(),
        kazix_core::pkl::BUNDLED_KAZIX_SCHEMA.trim_end()
    );

    let json_out = Command::new(bin)
        .args(["schema", "--json"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(json_out.status.success(), "{json_out:?}");
    let parsed: serde_json::Value = serde_json::from_slice(&json_out.stdout).unwrap();
    let version = kazix_core::crate_version();
    assert_eq!(parsed["version"], version);
    assert_eq!(
        parsed["packageUri"],
        format!(
            "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@{version}#/Kazix.pkl"
        )
    );
    assert_eq!(parsed["pkl"], kazix_core::pkl::BUNDLED_KAZIX_SCHEMA);
}

#[test]
fn cli_github_release_syncs_local_tags_for_back_to_back_ci_release_pr() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["npm"] = (module.npmPackage("packages/npm")) {
    tag = "npm/v{version}"
  }
  ["crates-core"] = (module.cargoPackage("crates/core", "acidcat-core")) {
    tag = "crates-core/v{version}"
  }
  ["core-go"] = (module.goModule("packages/core-go")) {
    tag = "packages/core-go/v{version}"
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/npm/package.json",
        r#"{"name":"@acidcat/npm","version":"0.50.0"}"#,
    );
    env.write(
        "crates/core/Cargo.toml",
        "[package]\nname = \"acidcat-core\"\nversion = \"0.35.0\"\n",
    );
    env.write("packages/core-go/go.mod", "module example.com/core-go\n");
    env.commit_all("chore: initial release");
    env.git(&["tag", "npm/v0.50.0"]);
    env.git(&["tag", "crates-core/v0.35.0"]);
    env.git(&["tag", "packages/core-go/v0.18.0"]);
    env.push_main();
    env.git(&["push", "origin", "--tags"]);

    env.write("packages/npm/index.ts", "export const v = 51;\n");
    env.write("crates/core/src/lib.rs", "pub const V: u32 = 36;\n");
    env.write("packages/core-go/core.go", "package corego\nconst V = 19\n");
    env.commit_all("feat: ship new release features");

    let accept = env.kazix(&["release", "accept", "--date", "2026-12-19"]);
    assert!(
        accept.status.success(),
        "{}",
        String::from_utf8_lossy(&accept.stdout)
    );
    env.commit_all("chore(release): release 0.51.0");
    let release_sha = env.git(&["rev-parse", "HEAD"]);
    env.push_main();

    let gh_rel = env.kazix(&["github", "release"]);
    assert!(
        gh_rel.status.success(),
        "{}",
        String::from_utf8_lossy(&gh_rel.stdout)
    );
    let rel_json: serde_json::Value = serde_json::from_slice(&gh_rel.stdout).unwrap();
    assert_eq!(rel_json["released"], true);
    for tag in [
        "npm/v0.51.0",
        "crates-core/v0.36.0",
        "packages/core-go/v0.19.0",
    ] {
        assert_eq!(
            env.git(&["rev-parse", &format!("refs/tags/{tag}^{{commit}}")]),
            release_sha,
            "expected local tag {tag} to point to release commit {release_sha}"
        );
    }

    let next_pr = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-12-19"]);
    assert!(
        next_pr.status.success(),
        "{}",
        String::from_utf8_lossy(&next_pr.stdout)
    );
    let pr_json: serde_json::Value = serde_json::from_slice(&next_pr.stdout).unwrap();
    assert_eq!(
        pr_json["hasPending"], false,
        "ci release-pr opened a duplicate release PR after github release: {pr_json}"
    );
    assert_eq!(pr_json["bumpedPackages"], serde_json::json!([]));
    assert!(!env.gh_mock.join("pr-calls.log").exists());
}

#[test]
fn cli_ci_release_pr_fetches_remote_tags_from_origin_before_planning() {
    let config = r#"
amends "kazix:/Kazix.pkl"

base = "origin/main"

packages {
  ["npm"] = (module.npmPackage("packages/npm")) {
    tag = "npm/v{version}"
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    let env = TestEnv::new(config);
    env.write(
        "packages/npm/package.json",
        r#"{"name":"@acidcat/npm","version":"0.50.0"}"#,
    );
    env.commit_all("chore: initial");
    let init_sha = env.git(&["rev-parse", "HEAD"]);
    env.git(&["tag", "npm/v0.50.0"]);
    env.git(&["tag", "v1"]);
    env.push_main();
    env.git(&["push", "origin", "--tags"]);

    env.write("packages/npm/index.ts", "export const v = 51;\n");
    env.commit_all("feat: add endpoint");
    let accept = env.kazix(&["release", "accept", "--date", "2026-12-19"]);
    assert!(
        accept.status.success(),
        "{}",
        String::from_utf8_lossy(&accept.stdout)
    );
    env.commit_all("chore(release): release npm 0.51.0");
    let release_sha = env.git(&["rev-parse", "HEAD"]);
    env.push_main();

    run_git(
        env.remote.path(),
        &["update-ref", "refs/tags/npm/v0.51.0", &release_sha],
    );
    run_git(
        env.remote.path(),
        &["update-ref", "refs/tags/v1", &release_sha],
    );
    assert_eq!(env.git(&["rev-parse", "refs/tags/v1^{commit}"]), init_sha);
    assert!(
        !env.git(&["tag", "--list", "npm/v0.51.0"])
            .contains("npm/v0.51.0")
    );

    let dry_run = env.kazix(&["ci", "release-pr", "--base", "main", "--dry-run"]);
    assert!(
        dry_run.status.success(),
        "{}",
        String::from_utf8_lossy(&dry_run.stdout)
    );
    assert!(
        !env.git(&["tag", "--list", "npm/v0.51.0"])
            .contains("npm/v0.51.0"),
        "dry-run must not mutate local tags"
    );
    assert_eq!(env.git(&["rev-parse", "refs/tags/v1^{commit}"]), init_sha);

    let next_pr = env.kazix(&["ci", "release-pr", "--base", "main", "--date", "2026-12-19"]);
    assert!(
        next_pr.status.success(),
        "{}",
        String::from_utf8_lossy(&next_pr.stdout)
    );
    let pr_json: serde_json::Value = serde_json::from_slice(&next_pr.stdout).unwrap();
    assert_eq!(
        pr_json["hasPending"], false,
        "ci release-pr missed remote tag on origin: {pr_json}"
    );
    assert_eq!(
        env.git(&["rev-parse", "refs/tags/npm/v0.51.0^{commit}"]),
        release_sha
    );
    assert_eq!(
        env.git(&["rev-parse", "refs/tags/v1^{commit}"]),
        init_sha,
        "existing unrelated local tag must not be overwritten"
    );
    assert!(!env.gh_mock.join("pr-calls.log").exists());
}

#[test]
fn cli_github_release_allows_new_package_added_to_published_fixed_group() {
    let base_config = r#"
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
    let env = TestEnv::new(base_config);
    env.write(
        "packages/core/package.json",
        r#"{"name":"@scope/core","version":"0.51.0"}"#,
    );
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@scope/cli","version":"0.51.0"}"#,
    );
    env.commit_all("chore: init");
    env.git(&["tag", "npm/v0.51.0"]);

    env.write("packages/core/index.ts", "export const v = 52;\n");
    env.commit_all("feat: release 0.52.0");

    let accept_52 = env.kazix(&["release", "accept", "--date", "2026-12-20"]);
    assert!(
        accept_52.status.success(),
        "{}",
        String::from_utf8_lossy(&accept_52.stdout)
    );
    env.commit_all("chore(release): release 0.52.0");
    let release_52_sha = env.git(&["rev-parse", "HEAD"]);

    let publish_52 = env.kazix(&["github", "release"]);
    assert!(
        publish_52.status.success(),
        "{}",
        String::from_utf8_lossy(&publish_52.stdout)
    );
    let published_52: serde_json::Value = serde_json::from_slice(&publish_52.stdout).unwrap();
    assert_eq!(published_52["released"], true);
    assert_eq!(published_52["tags"], serde_json::json!(["npm/v0.52.0"]));

    let expanded_config = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
  ["toolkit"] = module.npmPackage("packages/toolkit")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli"; "toolkit" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
  source = "commits"
}
"#;
    env.write("kazix.pkl", expanded_config);
    env.write(
        "packages/toolkit/package.json",
        r#"{"name":"@scope/toolkit","version":"0.52.0"}"#,
    );
    env.write(
        "packages/toolkit/index.ts",
        "export const toolkit = true;\n",
    );
    env.commit_all("feat: add toolkit package");

    let replay_52 = env.kazix(&["github", "release"]);
    assert!(
        replay_52.status.success(),
        "{}",
        String::from_utf8_lossy(&replay_52.stdout)
    );
    let replayed: serde_json::Value = serde_json::from_slice(&replay_52.stdout).unwrap();
    assert_eq!(replayed["released"], false);
    assert_eq!(replayed["skipped"], serde_json::json!(["npm/v0.52.0"]));
    assert_eq!(replayed["publications"][0]["tag"], "npm/v0.52.0");
    assert_eq!(replayed["publications"][0]["sha"], release_52_sha);
    assert_eq!(replayed["publications"][0]["result"], "unchanged");
    assert_eq!(
        replayed["publications"][0]["packages"],
        serde_json::json!([["core", "0.52.0"], ["cli", "0.52.0"]])
    );
}

#[test]
fn cli_github_release_refuses_incomplete_unpublished_fixed_group_bump() {
    let env = TestEnv::new(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
  ["toolkit"] = module.npmPackage("packages/toolkit")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli"; "toolkit" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
}
"#,
    );
    env.write(
        "packages/core/package.json",
        r#"{"name":"@scope/core","version":"0.53.0"}"#,
    );
    env.write("packages/core/CHANGELOG.md", "## [0.53.0]\n\nCore 0.53.0\n");
    env.write(
        "packages/cli/package.json",
        r#"{"name":"@scope/cli","version":"0.53.0"}"#,
    );
    env.write("packages/cli/CHANGELOG.md", "## [0.53.0]\n\nCli 0.53.0\n");
    env.write(
        "packages/toolkit/package.json",
        r#"{"name":"@scope/toolkit","version":"0.52.0"}"#,
    );
    env.commit_all("broken partial release 0.53.0");

    let refused = env.kazix(&["github", "release"]);
    assert!(!refused.status.success(), "{refused:?}");
    let out = String::from_utf8_lossy(&refused.stdout);
    assert!(
        out.contains("incomplete fixed group npm at 0.53.0"),
        "expected incomplete fixed group refusal, got: {out}"
    );
    assert!(!env.gh_mock.join("remote-refs.tsv").exists());
}

#[test]
fn cli_github_release_surfaces_invalid_historical_config_error() {
    let env = TestEnv::new("invalid pkl");
    env.write(
        "packages/core/package.json",
        r#"{"name":"@scope/core","version":"0.52.0"}"#,
    );
    env.write("packages/core/CHANGELOG.md", "## [0.52.0]\n\nCore 0.52.0\n");
    env.commit_all("broken historical config");
    let broken_sha = env.git(&["rev-parse", "HEAD"]);

    env.write(
        "kazix.pkl",
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
}
"#,
    );
    env.commit_all("fix config");

    let refused = env.kazix(&["github", "release"]);
    assert!(!refused.status.success(), "{refused:?}");
    let parsed: serde_json::Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(parsed["_tag"], "refused");
    let problems = parsed["problems"].as_array().unwrap();
    assert!(
        problems
            .iter()
            .filter_map(|p| p.as_str())
            .any(|p| p.contains(&broken_sha)),
        "expected refusal problem referencing historical commit {broken_sha}, got: {parsed}"
    );
}

#[test]
fn cli_github_release_allows_deleted_package_from_published_fixed_group() {
    let full_config = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
  ["legacy"] = module.npmPackage("packages/legacy")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli"; "legacy" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
}
"#;
    let env = TestEnv::new(full_config);
    for pkg in ["core", "cli", "legacy"] {
        env.write(
            &format!("packages/{pkg}/package.json"),
            &format!(r#"{{"name":"@scope/{pkg}","version":"0.52.0"}}"#),
        );
        env.write(
            &format!("packages/{pkg}/CHANGELOG.md"),
            &format!("## [0.52.0]\n\n{pkg} 0.52.0\n"),
        );
    }
    env.commit_all("chore(release): release 0.52.0");
    let release_52_sha = env.git(&["rev-parse", "HEAD"]);

    let publish_52 = env.kazix(&["github", "release"]);
    assert!(
        publish_52.status.success(),
        "{}",
        String::from_utf8_lossy(&publish_52.stdout)
    );
    let published_52: serde_json::Value = serde_json::from_slice(&publish_52.stdout).unwrap();
    assert_eq!(published_52["released"], true);
    assert_eq!(published_52["tags"], serde_json::json!(["npm/v0.52.0"]));
    let expected_body = format!(
        "### core (0.52.0)\n\ncore 0.52.0\n\n### cli (0.52.0)\n\ncli 0.52.0\n\n### legacy (0.52.0)\n\nlegacy 0.52.0\n\n<!-- kazix:{release_52_sha} -->\n"
    );
    fs::write(
        env.gh_mock.join("releases/npm/v0.52.0.json"),
        serde_json::json!({
            "name": "npm/v0.52.0",
            "body": expected_body,
            "assets": []
        })
        .to_string(),
    )
    .unwrap();

    let shrunk_config = r#"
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
}
"#;
    env.write("kazix.pkl", shrunk_config);
    fs::remove_dir_all(env.repo.path().join("packages/legacy")).unwrap();
    env.commit_all("refactor: remove legacy package");

    let replay_52 = env.kazix(&["github", "release"]);
    assert!(
        replay_52.status.success(),
        "{}",
        String::from_utf8_lossy(&replay_52.stdout)
    );
    let replayed: serde_json::Value = serde_json::from_slice(&replay_52.stdout).unwrap();
    assert_eq!(replayed["released"], false);
    assert_eq!(replayed["skipped"], serde_json::json!(["npm/v0.52.0"]));
    assert_eq!(replayed["publications"][0]["tag"], "npm/v0.52.0");
    assert_eq!(replayed["publications"][0]["sha"], release_52_sha);
    assert_eq!(replayed["publications"][0]["result"], "unchanged");
    assert_eq!(
        replayed["publications"][0]["packages"],
        serde_json::json!([["core", "0.52.0"], ["cli", "0.52.0"], ["legacy", "0.52.0"]])
    );
    let calls = fs::read_to_string(env.gh_mock.join("release-calls.log")).unwrap();
    assert!(
        !calls.contains("release edit"),
        "historical release must not be edited after deleting package: {calls}"
    );
}

#[test]
fn cli_github_release_refuses_incomplete_historical_fixed_group_after_member_deleted() {
    let full_config = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
  ["legacy"] = module.npmPackage("packages/legacy")
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "cli"; "legacy" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}

release {
  mode = "deterministic"
}
"#;
    let env = TestEnv::new(full_config);
    for pkg in ["core", "cli", "legacy"] {
        env.write(
            &format!("packages/{pkg}/package.json"),
            &format!(r#"{{"name":"@scope/{pkg}","version":"0.51.0"}}"#),
        );
        env.write(
            &format!("packages/{pkg}/CHANGELOG.md"),
            &format!("## [0.51.0]\n\n{pkg} 0.51.0\n"),
        );
    }
    env.commit_all("chore(release): release 0.51.0");

    for pkg in ["core", "cli"] {
        env.write(
            &format!("packages/{pkg}/package.json"),
            &format!(r#"{{"name":"@scope/{pkg}","version":"0.52.0"}}"#),
        );
        env.write(
            &format!("packages/{pkg}/CHANGELOG.md"),
            &format!("## [0.52.0]\n\n{pkg} 0.52.0\n\n## [0.51.0]\n\n{pkg} 0.51.0\n"),
        );
    }
    env.commit_all("broken partial release 0.52.0");

    let shrunk_config = r#"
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
}
"#;
    env.write("kazix.pkl", shrunk_config);
    fs::remove_dir_all(env.repo.path().join("packages/legacy")).unwrap();
    env.commit_all("refactor: remove legacy package");

    let refused = env.kazix(&["github", "release"]);
    assert!(!refused.status.success(), "{refused:?}");
    let out = String::from_utf8_lossy(&refused.stdout);
    assert!(
        out.contains("incomplete fixed group npm at 0.52.0"),
        "expected incomplete fixed group refusal, got: {out}"
    );
    assert!(!env.gh_mock.join("remote-refs.tsv").exists());
}
