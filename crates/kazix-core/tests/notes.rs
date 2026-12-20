use std::path::Path;
use std::process::Command;

use indexmap::IndexMap;
use kazix_core::branch_version::write_versions;
use kazix_core::check::BranchCheckOutcome;
use kazix_core::config::{BumpLevel, parse_config};
use kazix_core::note_add::{AddNoteInput, add_note};
use kazix_core::note_drop::drop_note;
use kazix_core::notes::{NoteKind, parse_draft_note, parse_note};
use kazix_core::refusals::Refusable;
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

fn setup_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "main"
notes = ".kazix/notes"
releases = ".kazix/releases"

packages {
  ["solver"] {
    paths { "solver/**" }
    version {
      bump = "branch"
      files {
        new TomlVersionFile {
          path = "solver/Cargo.toml"
          table = "package"
          key = "version"
        }
      }
    }
  }
  ["tooling"] = module.toolingPackage(new Listing { "tools/**" })
  ["app"] {
    paths { "**" }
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
  tag = "v{version}"
}
"#;
    std::fs::write(root.join("kazix.pkl"), config).unwrap();
    std::fs::create_dir_all(root.join("solver/src")).unwrap();
    std::fs::write(
        root.join("solver/Cargo.toml"),
        "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(root.join("solver/src/lib.rs"), "pub fn solve() {}\n").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/route.ts"), "export const route = 1;\n").unwrap();
    std::fs::write(
        root.join("package.json"),
        "{\n  \"name\": \"app\",\n  \"version\": \"0.1.0\"\n}\n",
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "initial"]);
    dir
}

#[test]
fn notes_parsing_validates_slug_unknown_fields_and_packages() {
    assert!(
        parse_draft_note(
            ".kazix/notes/BadSlug.json",
            "BadSlug",
            r#"{"summary":"x","kind":"fix"}"#
        )
        .unwrap_err()
        .contains("kebab-case")
    );
    let err = parse_draft_note(
        ".kazix/notes/faster.json",
        "faster",
        r#"{"summary":"Routes are faster.","kind":"fix","changes":{"app":"patch"},"detials":"typo"}"#,
    )
    .unwrap_err();
    assert!(err.contains("detials"), "{err}");

    let cfg = parse_config(
        r#"{
      "packages": { "app": { "paths": ["**"], "version": { "bump": "release", "files": [{ "format": "json", "path": "package.json", "key": "version" }] } } },
      "release": { "package": "app", "tag": "v{version}" }
    }"#,
    )
    .unwrap();
    let unknown = parse_note(
        ".kazix/notes/faster.json",
        "faster",
        r#"{"summary":"Faster.","kind":"fix","changes":{"inventory":"patch"}}"#,
        Some(&cfg),
    )
    .unwrap_err();
    assert!(unknown.contains("inventory"), "{unknown}");
}

#[test]
fn notes_add_fills_touched_packages_and_bumps_branch_versions() {
    let dir = setup_repo();
    let root = dir.path();
    git(root, &["switch", "--quiet", "-c", "feat-solver"]);
    std::fs::write(
        root.join("solver/src/lib.rs"),
        "pub fn solve() -> u8 { 1 }\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::write(root.join("tools/bench.ts"), "export const b = 1;\n").unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(added) = add_note(
        &repo,
        AddNoteInput {
            name: "faster-solver".into(),
            kind: NoteKind::Improvement,
            summary: "Solver runs faster.".into(),
            details: None,
            base: None,
            changes: IndexMap::from([("solver".into(), BumpLevel::Minor)]),
            release_as: IndexMap::new(),
        },
    ) else {
        panic!("expected add_note to succeed");
    };

    assert_eq!(added.filled, vec!["tooling"]);
    assert_eq!(added.note.changes["solver"], BumpLevel::Minor);
    assert_eq!(added.note.changes["tooling"], BumpLevel::Patch);
    assert_eq!(
        added.raised.get("solver").map(String::as_str),
        Some("0.2.0")
    );
    assert!(
        std::fs::read_to_string(root.join("solver/Cargo.toml"))
            .unwrap()
            .contains("version = \"0.2.0\"")
    );

    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "add note"]);

    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn notes_versions_write_supports_stacked_base_and_idempotence() {
    let dir = setup_repo();
    let root = dir.path();

    git(root, &["switch", "--quiet", "-c", "lower"]);
    std::fs::create_dir_all(root.join("tools")).unwrap();
    std::fs::write(root.join("tools/lint.ts"), "export const l = 1;\n").unwrap();
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/lower-note.json"),
        r#"{"summary":"Add lint.","kind":"internal","changes":{"tooling":"patch"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "lower"]);

    git(root, &["switch", "--quiet", "-c", "upper"]);
    std::fs::write(root.join("src/route.ts"), "export const route = 2;\n").unwrap();
    std::fs::write(
        root.join(".kazix/notes/upper-note.json"),
        r#"{"summary":"Update route.","kind":"feature"}"#,
    )
    .unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(first) = write_versions(&repo, Some("lower")) else {
        panic!("write_versions failed");
    };
    assert_eq!(first.filled["upper-note"], vec!["app"]);

    let Refusable::Done(second) = write_versions(&repo, Some("lower")) else {
        panic!("second write_versions failed");
    };
    assert!(second.filled.is_empty());

    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "upper"]);
    let (_, _, outcome) = repo.run_branch_check("lower", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn notes_drop_records_dropped_pending_note_and_passes_check() {
    let dir = setup_repo();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/share-a-route.json"),
        r#"{"summary":"Share routes.","kind":"feature","changes":{"app":"minor"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "pending note"]);

    git(root, &["switch", "--quiet", "-c", "unshare"]);
    std::fs::write(root.join("src/route.ts"), "export const route = 0;\n").unwrap();
    std::fs::write(
        root.join(".kazix/notes/unshare-routes.json"),
        r#"{"summary":"Drop share.","kind":"internal"}"#,
    )
    .unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(dropped) = drop_note(&repo, "share-a-route", None) else {
        panic!("drop_note failed");
    };
    assert_eq!(dropped.removed, "share-a-route");
    assert_eq!(dropped.drops, vec!["share-a-route"]);
    assert!(!root.join(".kazix/notes/share-a-route.json").exists());

    let Refusable::Done(_) = write_versions(&repo, Some("main")) else {
        panic!("write_versions failed");
    };
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "drop pending note"]);

    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn notes_drop_removes_sole_branch_added_note_without_recorder() {
    let dir = setup_repo();
    let root = dir.path();
    git(root, &["switch", "--quiet", "-c", "drop-local"]);
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/branch-only.json"),
        r#"{"summary":"Temporary note.","kind":"fix","changes":{"app":"patch"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "branch note"]);

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(dropped) = drop_note(&repo, "branch-only", None) else {
        panic!("expected drop_note on branch-added note without recorder to succeed");
    };
    assert_eq!(dropped.removed, "branch-only");
    assert_eq!(dropped.recorder, "");
    assert!(dropped.drops.is_empty());
    assert!(!root.join(".kazix/notes/branch-only.json").exists());
}

#[test]
fn branch_check_and_versions_write_handle_renamed_package_directory_and_updated_config() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);

    let config_for_dir = |app_dir: &str| {
        format!(
            r##"amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.6.3#/Kazix.pkl"

base = "main"
notes = ".kazix/notes"
releases = ".kazix/releases"

packages {{
  ["solver"] {{
    paths {{ "solver/**" }}
    version {{
      bump = "branch"
      files {{
        new TomlVersionFile {{
          path = "solver/Cargo.toml"
          table = "package"
          key = "version"
        }}
        new PatternVersionFile {{
          path = "{app_dir}/src/generated/solver-version.ts"
          pattern = #"export const SOLVER_VERSION = "(?<version>[^"]+)""#
        }}
      }}
    }}
  }}
  ["app"] {{
    paths {{ "{app_dir}/**" }}
    version {{
      bump = "release"
      files {{
        new JsonVersionFile {{
          path = "{app_dir}/package.json"
          key = "version"
        }}
      }}
    }}
  }}
}}

release {{
  `package` = "app"
  tag = "v{{version}}"
}}
"##
        )
    };

    std::fs::write(root.join("kazix.pkl"), config_for_dir("apps/web")).unwrap();
    std::fs::create_dir_all(root.join("solver/src")).unwrap();
    std::fs::write(
        root.join("solver/Cargo.toml"),
        "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(root.join("solver/src/lib.rs"), "pub fn solve() {}\n").unwrap();
    std::fs::create_dir_all(root.join("apps/web/src/generated")).unwrap();
    std::fs::write(
        root.join("apps/web/src/generated/solver-version.ts"),
        "export const SOLVER_VERSION = \"0.1.0\";\n",
    )
    .unwrap();
    std::fs::write(
        root.join("apps/web/package.json"),
        "{\n  \"name\": \"web\",\n  \"version\": \"1.0.0\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("apps/web/src/index.ts"),
        "export const app = 1;\n",
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "initial"]);

    git(root, &["switch", "--quiet", "-c", "rename-web"]);
    git(root, &["mv", "apps/web", "apps/site"]);
    std::fs::write(root.join("kazix.pkl"), config_for_dir("apps/site")).unwrap();
    std::fs::write(
        root.join("solver/src/lib.rs"),
        "pub fn solve() -> u8 { 2 }\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/rename-web.json"),
        r#"{"summary":"Rename web directory and tweak solver.","kind":"internal","changes":{"solver":"minor"}}"#,
    )
    .unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(raised) = write_versions(&repo, Some("main")) else {
        panic!("write_versions should succeed when package directory and kazix.pkl move together");
    };
    assert_eq!(raised.filled["rename-web"], vec!["app"]);
    assert_eq!(
        raised.raised.get("solver").map(String::as_str),
        Some("0.2.0")
    );
    assert!(
        std::fs::read_to_string(root.join("apps/site/src/generated/solver-version.ts"))
            .unwrap()
            .contains("0.2.0")
    );

    git(root, &["add", "--all"]);
    git(
        root,
        &["commit", "--quiet", "-m", "rename web and bump solver"],
    );

    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn branch_check_falls_back_to_head_config_when_base_has_no_kazix_pkl() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/index.ts"), "export const x = 1;\n").unwrap();
    std::fs::write(
        root.join("package.json"),
        "{\n  \"name\": \"app\",\n  \"version\": \"1.0.0\"\n}\n",
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "before kazix"]);

    git(root, &["switch", "--quiet", "-c", "adopt-kazix"]);
    std::fs::write(
        root.join("kazix.pkl"),
        r#"amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.6.3#/Kazix.pkl"

base = "main"

packages {
  ["app"] {
    paths { "**" }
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
  tag = "v{version}"
}
"#,
    )
    .unwrap();
    std::fs::write(root.join("src/index.ts"), "export const x = 2;\n").unwrap();
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/adopt-kazix.json"),
        r#"{"summary":"Adopt kazix.","kind":"internal","changes":{"app":"patch"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "adopt kazix"]);

    let repo = Repository::open(root).unwrap();
    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}
