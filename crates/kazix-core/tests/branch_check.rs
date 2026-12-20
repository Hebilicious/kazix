use std::collections::HashMap;

use kazix_core::check::{BranchCheckOutcome, BranchView, ChangeStatus, ChangedFile, check_branch};
use kazix_core::config::{Config, parse_config};

fn fixture_config() -> Config {
    parse_config(
        r#"{
      "base": "origin/main",
      "notes": ".kazix/notes",
      "releases": ".kazix/releases",
      "packages": {
        "solver": {
          "paths": ["solver/src/**", "solver/Cargo.toml"],
          "version": {
            "bump": "branch",
            "files": [{ "format": "toml", "path": "solver/Cargo.toml", "table": "package", "key": "version" }]
          }
        },
        "worker": { "paths": ["workers/**"] },
        "app": {
          "paths": ["**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "package.json", "key": "version" }]
          }
        }
      },
      "derived": ["build/inputs.yml", "build/traced/"],
      "release": { "package": "app", "tag": "v{version}" }
    }"#,
    )
    .unwrap()
}

fn base_files() -> HashMap<String, String> {
    HashMap::from([
        (
            "solver/Cargo.toml".into(),
            "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n".into(),
        ),
        (
            "package.json".into(),
            "{\n  \"name\": \"app\",\n  \"version\": \"0.1.0\"\n}\n".into(),
        ),
    ])
}

#[test]
fn branch_check_enforces_core_note_and_version_refusal_rules() {
    let config = fixture_config();
    let base = base_files();
    let head = base.clone();

    let outcome = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![ChangedFile {
            status: ChangeStatus::Modified,
            path: "src/route.ts".into(),
        }],
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("feat".into()),
        author: None,
        strict: false,
    });
    let BranchCheckOutcome::Refused { problems } = outcome else {
        panic!("expected refusal");
    };
    assert!(problems.iter().any(|p| p.contains(".kazix/notes/")));

    let mut head_early = base.clone();
    head_early.insert(
        "package.json".into(),
        "{\n  \"name\": \"app\",\n  \"version\": \"0.1.1\"\n}\n".into(),
    );
    head_early.insert(
        ".kazix/notes/fix-route.json".into(),
        r#"{"summary":"Fix route.","kind":"fix","changes":{"app":"patch"}}"#.into(),
    );
    let outcome = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![
            ChangedFile {
                status: ChangeStatus::Modified,
                path: "src/route.ts".into(),
            },
            ChangedFile {
                status: ChangeStatus::Modified,
                path: "package.json".into(),
            },
            ChangedFile {
                status: ChangeStatus::Added,
                path: ".kazix/notes/fix-route.json".into(),
            },
        ],
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head_early.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: None,
        author: None,
        strict: false,
    });
    let BranchCheckOutcome::Refused { problems } = outcome else {
        panic!("expected refusal for early release bump");
    };
    assert!(problems.iter().any(|p| p.contains("0.1.1")));
}

#[test]
fn branch_check_respects_opt_in_skip_rules_and_strict_override() {
    let config = parse_config(
        r#"{
      "packages": {
        "tooling": { "paths": [".github/**", "docs/**", "*.md"] },
        "core": {
          "paths": ["src/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "package.json", "key": "version" }]
          }
        }
      },
      "branchCheck": {
        "enabled": true,
        "skipUnversionedOnly": true,
        "skipBranches": ["renovate/**"]
      }
    }"#,
    )
    .unwrap();

    let base: HashMap<String, String> = HashMap::from([(
        "package.json".into(),
        "{\n  \"name\": \"core\",\n  \"version\": \"1.0.0\"\n}\n".into(),
    )]);
    let head = base.clone();

    let renovate = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![ChangedFile {
            status: ChangeStatus::Modified,
            path: "src/index.ts".into(),
        }],
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("renovate/lodash-4.x".into()),
        author: None,
        strict: false,
    });
    assert!(matches!(renovate, BranchCheckOutcome::Skipped { .. }));

    let strict_renovate = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![ChangedFile {
            status: ChangeStatus::Modified,
            path: "src/index.ts".into(),
        }],
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("renovate/lodash-4.x".into()),
        author: None,
        strict: true,
    });
    assert!(matches!(
        strict_renovate,
        BranchCheckOutcome::Refused { .. }
    ));

    let tooling_only = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![ChangedFile {
            status: ChangeStatus::Modified,
            path: "docs/guide.md".into(),
        }],
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("docs-tweak".into()),
        author: None,
        strict: false,
    });
    assert!(matches!(tooling_only, BranchCheckOutcome::Skipped { .. }));

    let mut base_with_note = base.clone();
    base_with_note.insert(
        ".kazix/notes/pending.json".into(),
        r#"{"summary":"Keep me.","kind":"fix","changes":{"core":"patch"}}"#.into(),
    );
    let deletes_note = check_branch(&BranchView {
        config: &config,
        base_config: None,
        changed: vec![
            ChangedFile {
                status: ChangeStatus::Modified,
                path: "docs/guide.md".into(),
            },
            ChangedFile {
                status: ChangeStatus::Deleted,
                path: ".kazix/notes/pending.json".into(),
            },
        ],
        at_base: Box::new(|p| base_with_note.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![".kazix/notes/pending.json".into()],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("docs-tweak".into()),
        author: None,
        strict: false,
    });
    assert!(matches!(deletes_note, BranchCheckOutcome::Refused { .. }));
}

#[test]
fn branch_check_uses_base_config_for_moved_package_files_and_falls_back_for_new_packages() {
    let base_config = parse_config(
        r#"{
      "packages": {
        "solver": {
          "paths": ["solver/**"],
          "version": {
            "bump": "branch",
            "files": [
              { "format": "toml", "path": "solver/Cargo.toml", "table": "package", "key": "version" },
              { "format": "pattern", "path": "apps/web/src/generated/solver-version.ts", "pattern": "export const SOLVER_VERSION = \"(?<version>[^\"]+)\"" }
            ]
          }
        },
        "web": {
          "paths": ["apps/web/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "apps/web/package.json", "key": "version" }]
          }
        },
        "tooling": { "paths": ["**"] }
      }
    }"#,
    )
    .unwrap();

    let head_config = parse_config(
        r#"{
      "packages": {
        "solver": {
          "paths": ["solver/**"],
          "version": {
            "bump": "branch",
            "files": [
              { "format": "toml", "path": "solver/Cargo.toml", "table": "package", "key": "version" },
              { "format": "pattern", "path": "apps/site/src/generated/solver-version.ts", "pattern": "export const SOLVER_VERSION = \"(?<version>[^\"]+)\"" }
            ]
          }
        },
        "web": {
          "paths": ["apps/site/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "apps/site/package.json", "key": "version" }]
          }
        },
        "extra": {
          "paths": ["packages/extra/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "packages/extra/package.json", "key": "version" }]
          }
        },
        "tooling": { "paths": ["**"] }
      }
    }"#,
    )
    .unwrap();

    let base: HashMap<String, String> = HashMap::from([
        (
            "solver/Cargo.toml".into(),
            "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n".into(),
        ),
        (
            "apps/web/src/generated/solver-version.ts".into(),
            "export const SOLVER_VERSION = \"0.1.0\";\n".into(),
        ),
        (
            "apps/web/package.json".into(),
            "{\n  \"name\": \"web\",\n  \"version\": \"1.0.0\"\n}\n".into(),
        ),
        (
            "packages/extra/package.json".into(),
            "{\n  \"name\": \"extra\",\n  \"version\": \"2.0.0\"\n}\n".into(),
        ),
    ]);

    let head: HashMap<String, String> = HashMap::from([
        (
            "solver/Cargo.toml".into(),
            "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n".into(),
        ),
        (
            "apps/site/src/generated/solver-version.ts".into(),
            "export const SOLVER_VERSION = \"0.1.0\";\n".into(),
        ),
        (
            "apps/site/package.json".into(),
            "{\n  \"name\": \"web\",\n  \"version\": \"1.0.0\"\n}\n".into(),
        ),
        (
            "packages/extra/package.json".into(),
            "{\n  \"name\": \"extra\",\n  \"version\": \"2.0.0\"\n}\n".into(),
        ),
        (
            ".kazix/notes/rename-web.json".into(),
            r#"{"summary":"Rename web directory.","kind":"internal","changes":{"web":"patch"}}"#
                .into(),
        ),
    ]);

    let changed = vec![
        ChangedFile {
            status: ChangeStatus::Deleted,
            path: "apps/web/package.json".into(),
        },
        ChangedFile {
            status: ChangeStatus::Deleted,
            path: "apps/web/src/generated/solver-version.ts".into(),
        },
        ChangedFile {
            status: ChangeStatus::Deleted,
            path: "apps/web/src/index.ts".into(),
        },
        ChangedFile {
            status: ChangeStatus::Added,
            path: "apps/site/package.json".into(),
        },
        ChangedFile {
            status: ChangeStatus::Added,
            path: "apps/site/src/generated/solver-version.ts".into(),
        },
        ChangedFile {
            status: ChangeStatus::Added,
            path: "apps/site/src/index.ts".into(),
        },
        ChangedFile {
            status: ChangeStatus::Modified,
            path: "kazix.pkl".into(),
        },
        ChangedFile {
            status: ChangeStatus::Added,
            path: ".kazix/notes/rename-web.json".into(),
        },
    ];

    let outcome = check_branch(&BranchView {
        config: &head_config,
        base_config: Some(&base_config),
        changed: changed.clone(),
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("rename-web".into()),
        author: None,
        strict: false,
    });
    assert_eq!(outcome, BranchCheckOutcome::Accepted);

    let mut head_bad_extra = head.clone();
    head_bad_extra.insert(
        "packages/extra/package.json".into(),
        "{\n  \"name\": \"extra\",\n  \"version\": \"2.0.1\"\n}\n".into(),
    );
    let mut changed_bad_extra = changed;
    changed_bad_extra.push(ChangedFile {
        status: ChangeStatus::Modified,
        path: "packages/extra/package.json".into(),
    });
    let refused = check_branch(&BranchView {
        config: &head_config,
        base_config: Some(&base_config),
        changed: changed_bad_extra,
        at_base: Box::new(|p| base.get(p).cloned()),
        at_head: Box::new(|p| head_bad_extra.get(p).cloned()),
        notes_at_base: vec![],
        files_at_head: Box::new(|_| vec![]),
        branch_name: Some("rename-web".into()),
        author: None,
        strict: false,
    });
    let BranchCheckOutcome::Refused { problems } = refused else {
        panic!("expected refusal when newly configured package moved its version early");
    };
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].contains("2.0.0") && problems[0].contains("2.0.1"),
        "{problems:?}"
    );
}
