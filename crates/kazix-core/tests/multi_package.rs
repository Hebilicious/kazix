use std::path::Path;
use std::process::Command;

use kazix_core::changelog::{compute_deterministic_release, plan_release};
use kazix_core::check::BranchCheckOutcome;
use kazix_core::config::{BumpLevel, ReleaseMode, parse_config};
use kazix_core::notes::{Note, NoteKind};
use kazix_core::refusals::Refusable;
use kazix_core::release_acceptance::accept_release;
use kazix_core::repository::Repository;

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "kazix test")
        .env("GIT_AUTHOR_EMAIL", "kazix@example.test")
        .env("GIT_COMMITTER_NAME", "kazix test")
        .env("GIT_COMMITTER_EMAIL", "kazix@example.test")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn setup_multi_package_repo(mode: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let config = format!(
        r#"{{
      "base": "main",
      "notes": ".kazix/notes",
      "releases": ".kazix/releases",
      "packages": {{
        "core": {{
          "paths": ["packages/core/**"],
          "version": {{
            "bump": "release",
            "files": [{{ "format": "json", "path": "packages/core/package.json", "key": "version" }}]
          }},
          "changelog": "packages/core/CHANGELOG.md"
        }},
        "cli": {{
          "paths": ["packages/cli/**"],
          "dependsOn": ["core"],
          "version": {{
            "bump": "release",
            "files": [{{ "format": "json", "path": "packages/cli/package.json", "key": "version" }}]
          }},
          "changelog": "packages/cli/CHANGELOG.md"
        }},
        "utils": {{
          "paths": ["packages/utils/**"],
          "version": {{
            "bump": "release",
            "files": [{{ "format": "json", "path": "packages/utils/package.json", "key": "version" }}]
          }},
          "changelog": "packages/utils/CHANGELOG.md"
        }}
      }},
      "release": {{
        "mode": "{mode}",
        "tag": "{{package}}@{{version}}"
      }}
    }}"#
    );
    std::fs::write(root.join("kazix.json"), config).unwrap();
    for (pkg, ver) in [("core", "1.0.0"), ("cli", "2.0.0"), ("utils", "0.5.0")] {
        let pkg_dir = root.join(format!("packages/{pkg}"));
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::write(
            pkg_dir.join("package.json"),
            format!("{{\n  \"name\": \"{pkg}\",\n  \"version\": \"{ver}\"\n}}\n"),
        )
        .unwrap();
    }
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "init"]);
    dir
}

#[test]
fn multi_package_independent_bumps_and_cascade_changelogs_deterministic() {
    let dir = setup_multi_package_repo("deterministic");
    let root = dir.path();

    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/core-feature.json"),
        r#"{"summary":"Add streaming parser.","kind":"feature","changes":{"core":"minor"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "add core note"]);

    let repo = Repository::open(root).unwrap();
    let cfg = repo.tree_config().unwrap();
    let notes = repo.tree_notes(&cfg).items;

    let plan = plan_release(&cfg, |p| repo.file_in_tree(p), &notes, None).unwrap();
    assert!(plan.has_release);
    assert_eq!(plan.packages.len(), 2);
    assert_eq!(plan.packages[0].package, "core");
    assert_eq!(plan.packages[0].next_version, "1.1.0");
    assert_eq!(plan.packages[0].tag, "core@1.1.0");
    assert_eq!(plan.packages[1].package, "cli");
    assert_eq!(plan.packages[1].next_version, "2.0.1");
    assert_eq!(plan.packages[1].updated_dependencies, vec!["core@1.1.0"]);

    let Refusable::Done(accepted) =
        accept_release(&repo, Some(ReleaseMode::Deterministic), Some("2026-10-08"))
    else {
        panic!("expected deterministic release acceptance");
    };
    assert_eq!(accepted.versions["core"], "1.1.0");
    assert_eq!(accepted.versions["cli"], "2.0.1");
    assert!(!accepted.versions.contains_key("utils"));

    let core_cl = std::fs::read_to_string(root.join("packages/core/CHANGELOG.md")).unwrap();
    assert!(core_cl.contains("## 1.1.0 (2026-10-08)"), "{core_cl}");
    assert!(core_cl.contains("### Features"), "{core_cl}");
    assert!(core_cl.contains("Add streaming parser."), "{core_cl}");

    let cli_cl = std::fs::read_to_string(root.join("packages/cli/CHANGELOG.md")).unwrap();
    assert!(cli_cl.contains("## 2.0.1 (2026-10-08)"), "{cli_cl}");
    assert!(cli_cl.contains("### Updated dependencies"), "{cli_cl}");
    assert!(cli_cl.contains("core@1.1.0"), "{cli_cl}");

    assert!(!root.join("packages/utils/CHANGELOG.md").exists());
    assert!(!root.join(".kazix/notes/core-feature.json").exists());
}

#[test]
fn multi_package_authored_mode_writes_per_package_releases_and_syncs_changelog() {
    let dir = setup_multi_package_repo("authored");
    let root = dir.path();

    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/core-fix.json"),
        r#"{"summary":"Fix buffer bounds in streaming parser when reading EOF.","kind":"fix","changes":{"core":"patch"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "pending core fix"]);

    git(root, &["switch", "--quiet", "-c", "release-multi"]);
    std::fs::create_dir_all(root.join(".kazix/releases/core/1.0.1")).unwrap();
    std::fs::write(
        root.join(".kazix/releases/core/1.0.1/release.md"),
        "---\nversion: 1.0.1\ndate: 2026-10-09\ntitle: Core stability patch\nnotes: [core-fix]\n---\n\nThe streaming parser handles EOF cleanly.\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".kazix/releases/cli/2.0.1")).unwrap();
    std::fs::write(
        root.join(".kazix/releases/cli/2.0.1/release.md"),
        "---\nversion: 2.0.1\ndate: 2026-10-09\ntitle: CLI dependency update\nnotes: []\n---\n\nUpdates internal dependency to core 1.0.1.\n",
    )
    .unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(accepted) = accept_release(&repo, Some(ReleaseMode::Authored), None) else {
        panic!("expected authored multi-package release acceptance");
    };
    assert_eq!(accepted.versions["core"], "1.0.1");
    assert_eq!(accepted.versions["cli"], "2.0.1");
    assert!(!root.join(".kazix/notes/core-fix.json").exists());

    let core_cl = std::fs::read_to_string(root.join("packages/core/CHANGELOG.md")).unwrap();
    assert!(
        core_cl.contains("## 1.0.1 (2026-10-09) — Core stability patch"),
        "{core_cl}"
    );
    assert!(
        core_cl.contains("The streaming parser handles EOF cleanly."),
        "{core_cl}"
    );

    let cli_cl = std::fs::read_to_string(root.join("packages/cli/CHANGELOG.md")).unwrap();
    assert!(
        cli_cl.contains("## 2.0.1 (2026-10-09) — CLI dependency update"),
        "{cli_cl}"
    );

    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "release"]);
    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn multi_package_deterministic_compute_preserves_existing_changelog_entries() {
    let config = parse_config(
        r#"{
      "packages": {
        "sdk": {
          "paths": ["**"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "package.json", "key": "version" }] },
          "changelog": "CHANGELOG.md"
        }
      },
      "release": { "mode": "deterministic" }
    }"#,
    )
    .unwrap();

    let existing_cl = "# sdk\n\n## 1.0.0 (2026-09-01)\n\n### Features\n\n- Initial release.\n";
    let pkg_json = "{\n  \"name\": \"sdk\",\n  \"version\": \"1.0.0\"\n}\n";
    let notes = vec![Note {
        name: "add-api".into(),
        summary: "Add new helper.".into(),
        details: None,
        kind: NoteKind::Feature,
        changes: [("sdk".to_owned(), BumpLevel::Minor)].into_iter().collect(),
        drops: vec![],
    }];

    let computed = compute_deterministic_release(
        &config,
        |p| match p {
            "package.json" => Some(pkg_json.to_owned()),
            "CHANGELOG.md" => Some(existing_cl.to_owned()),
            _ => None,
        },
        &notes,
        "2026-10-10",
    )
    .unwrap();

    assert_eq!(computed.plan.packages[0].next_version, "1.1.0");
    let cl_write = computed
        .changes
        .iter()
        .find(|c| c.path() == "CHANGELOG.md")
        .unwrap();
    let kazix_core::file_commit::FileChange::Write { text, .. } = cl_write else {
        panic!("expected write");
    };
    let pos_new = text.find("## 1.1.0").unwrap();
    let pos_old = text.find("## 1.0.0").unwrap();
    assert!(pos_new < pos_old, "{text}");
}
