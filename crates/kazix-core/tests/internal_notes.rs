use kazix_core::changelog::{compute_deterministic_release, plan_release};
use kazix_core::config::{BumpLevel, parse_config};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, NoteKind};

fn repo_config() -> kazix_core::config::Config {
    parse_config(
        r#"{
      "packages": {
        "tooling": { "paths": [".github/**", "docs/**", "*.md"] },
        "core": {
          "paths": ["packages/core/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }]
          },
          "changelog": "packages/core/CHANGELOG.md"
        }
      },
      "release": { "mode": "deterministic" }
    }"#,
    )
    .unwrap()
}

#[test]
fn internal_notes_alone_do_not_trigger_a_release() {
    let config = repo_config();
    let notes = vec![Note {
        name: "ci-tweak".into(),
        summary: "Cache Rust toolchain in CI.".into(),
        details: None,
        kind: NoteKind::Internal,
        changes: [("tooling".to_owned(), BumpLevel::Patch)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: Default::default(),
    }];

    let plan = plan_release(
        &config,
        |p| match p {
            "packages/core/package.json" => Some("{\"version\":\"1.0.0\"}\n".into()),
            _ => None,
        },
        &notes,
        None,
    )
    .unwrap();

    assert!(!plan.has_release);
    assert!(plan.packages.is_empty());
    assert!(plan.consumed_notes.is_empty());
    assert_eq!(plan.internal_notes, vec!["ci-tweak"]);

    let computed = compute_deterministic_release(
        &config,
        |p| match p {
            "packages/core/package.json" => Some("{\"version\":\"1.0.0\"}\n".into()),
            _ => None,
        },
        &notes,
        "2026-10-08",
    )
    .unwrap();
    assert!(!computed.plan.has_release);
    assert!(computed.changes.is_empty());
}

#[test]
fn internal_notes_fold_into_internal_section_and_consume_on_versioned_release() {
    let config = repo_config();
    let notes = vec![
        Note {
            name: "ci-tweak".into(),
            summary: "Cache Rust toolchain in CI.".into(),
            details: None,
            kind: NoteKind::Internal,
            changes: [("tooling".to_owned(), BumpLevel::Patch)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
        Note {
            name: "fix-bug".into(),
            summary: "Fix edge-case overflow.".into(),
            details: None,
            kind: NoteKind::Fix,
            changes: [("core".to_owned(), BumpLevel::Patch)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
    ];

    let computed = compute_deterministic_release(
        &config,
        |p| match p {
            "packages/core/package.json" => Some("{\"version\":\"1.0.0\"}\n".into()),
            _ => None,
        },
        &notes,
        "2026-10-08",
    )
    .unwrap();

    assert!(computed.plan.has_release);
    assert_eq!(computed.plan.packages.len(), 1);
    assert_eq!(computed.plan.packages[0].next_version, "1.0.1");
    assert_eq!(computed.plan.consumed_notes, vec!["ci-tweak", "fix-bug"]);

    let cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/core/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("CHANGELOG write");
    assert!(cl.contains("### Fixes"), "{cl}");
    assert!(cl.contains("- Fix edge-case overflow."), "{cl}");
    assert!(cl.contains("### Internal"), "{cl}");
    assert!(cl.contains("- Cache Rust toolchain in CI."), "{cl}");

    assert!(computed.changes.contains(&FileChange::Remove {
        path: ".kazix/notes/ci-tweak.json".into(),
    }));
    assert!(computed.changes.contains(&FileChange::Remove {
        path: ".kazix/notes/fix-bug.json".into(),
    }));
}
