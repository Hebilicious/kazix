use indexmap::IndexMap;
use kazix_core::changelog::{
    ChangelogMetadata, compute_deterministic_release_with_metadata, plan_release,
};
use kazix_core::config::{BumpLevel, ReleaseSource};
use kazix_core::conventional::{
    CommitRecord, parse_conventional_commit, resolve_notes_from_history,
};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, NoteKind};
use kazix_core::pkl::eval_pkl_source;

#[test]
fn parses_conventional_commit_types_breaking_changes_and_pr_links() {
    let feat = parse_conventional_commit("feat(core): add streaming parser (#42)").unwrap();
    assert_eq!(feat.commit_type, "feat");
    assert_eq!(feat.scope.as_deref(), Some("core"));
    assert_eq!(feat.kind, NoteKind::Feature);
    assert_eq!(feat.bump, BumpLevel::Minor);
    assert!(!feat.breaking);
    assert_eq!(feat.summary, "add streaming parser");
    assert_eq!(feat.pr, Some(42));

    let fix = parse_conventional_commit("fix: avoid off-by-one EOF crash").unwrap();
    assert_eq!(fix.kind, NoteKind::Fix);
    assert_eq!(fix.bump, BumpLevel::Patch);
    assert_eq!(fix.summary, "avoid off-by-one EOF crash");

    let perf = parse_conventional_commit("perf(lexer): reuse token buffer").unwrap();
    assert_eq!(perf.kind, NoteKind::Improvement);
    assert_eq!(perf.bump, BumpLevel::Patch);

    let revert = parse_conventional_commit("revert: drop experimental cache").unwrap();
    assert_eq!(revert.kind, NoteKind::Fix);
    assert_eq!(revert.bump, BumpLevel::Patch);

    let bang = parse_conventional_commit("feat!: require Node 22 runtime").unwrap();
    assert_eq!(bang.kind, NoteKind::Feature);
    assert_eq!(bang.bump, BumpLevel::Major);
    assert!(bang.breaking);

    let footer = parse_conventional_commit(
        "fix(api): return structured error\n\nClarifies failure codes.\n\nBREAKING CHANGE: error payload shape changed.\nSigned-off-by: Test <test@example.com>",
    )
    .unwrap();
    assert_eq!(footer.kind, NoteKind::Fix);
    assert_eq!(footer.bump, BumpLevel::Major);
    assert!(footer.breaking);
    assert_eq!(
        footer.details.as_deref(),
        Some("Clarifies failure codes.\n\nBREAKING CHANGE: error payload shape changed.")
    );

    let hyphen_footer =
        parse_conventional_commit("refactor: unify config loader\n\nBREAKING-CHANGE: dropped json")
            .unwrap();
    assert_eq!(hyphen_footer.kind, NoteKind::Improvement);
    assert_eq!(hyphen_footer.bump, BumpLevel::Major);
    assert!(hyphen_footer.breaking);

    assert!(parse_conventional_commit("chore: update lockfile").is_none());
    assert!(parse_conventional_commit("docs: fix typo in README").is_none());
    assert!(parse_conventional_commit("non-conventional commit message").is_none());
}

#[test]
fn path_scoping_bootstrap_sha_cutoffs_and_explicit_note_precedence() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    displayName = "@acme/core"
  }
  ["cli"] = (module.npmPackage("packages/cli")) {
    displayName = "@acme/cli"
  }
}

release {
  mode = "deterministic"
  source = "notes-or-commits"
  bootstrapSha = "aaaaaaa000000000000000000000000000000000"
}
"#,
    )
    .expect("eval config");
    assert_eq!(config.release.source, ReleaseSource::NotesOrCommits);

    let history = vec![
        CommitRecord {
            sha: "4444444000000000000000000000000000000000".into(),
            message: "feat(cli): add --json flag (#18)".into(),
            files: vec!["packages/cli/src/main.ts".into()],
        },
        CommitRecord {
            sha: "3333333000000000000000000000000000000000".into(),
            message: "feat!(core): drop legacy export".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "2222222000000000000000000000000000000000".into(),
            message: "chore: format repository".into(),
            files: vec!["packages/cli/src/main.ts".into()],
        },
        CommitRecord {
            sha: "aaaaaaa000000000000000000000000000000000".into(),
            message: "feat: bootstrap commit".into(),
            files: vec![
                "packages/core/src/index.ts".into(),
                "packages/cli/src/main.ts".into(),
            ],
        },
        CommitRecord {
            sha: "1111111000000000000000000000000000000000".into(),
            message: "feat!: ancient breaking change before bootstrap".into(),
            files: vec!["packages/cli/src/main.ts".into()],
        },
    ];

    let explicit_notes = vec![Note {
        name: "core-manual-fix".into(),
        summary: "Hand-written core patch note.".into(),
        details: None,
        kind: NoteKind::Fix,
        changes: [("core".to_owned(), BumpLevel::Patch)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: IndexMap::new(),
    }];

    let resolved =
        resolve_notes_from_history(&config, &explicit_notes, &history, &IndexMap::new()).unwrap();

    let plan = plan_release(
        &config,
        |p| match p {
            "packages/core/package.json" => {
                Some(r#"{"name":"@acme/core","version":"1.0.0"}"#.to_owned())
            }
            "packages/cli/package.json" => {
                Some(r#"{"name":"@acme/cli","version":"2.0.0"}"#.to_owned())
            }
            _ => None,
        },
        &resolved.notes,
        None,
    )
    .unwrap();

    assert!(plan.has_release);
    assert_eq!(plan.packages.len(), 2);

    assert_eq!(plan.packages[0].package, "core");
    assert_eq!(plan.packages[0].bump, BumpLevel::Patch);
    assert_eq!(plan.packages[0].next_version, "1.0.1");
    assert_eq!(plan.packages[0].notes, vec!["core-manual-fix"]);

    assert_eq!(plan.packages[1].package, "cli");
    assert_eq!(plan.packages[1].bump, BumpLevel::Minor);
    assert_eq!(plan.packages[1].next_version, "2.1.0");
    assert_eq!(plan.packages[1].notes, vec!["commit:4444444"]);

    assert_eq!(plan.consumed_notes, vec!["core-manual-fix"]);

    let metadata = ChangelogMetadata {
        repository_url: Some("https://github.com/acme/repo".to_owned()),
        note_metadata: resolved.note_metadata,
        previous_tags: IndexMap::new(),
    };
    let computed = compute_deterministic_release_with_metadata(
        &config,
        |p| match p {
            "packages/core/package.json" => {
                Some(r#"{"name":"@acme/core","version":"1.0.0"}"#.to_owned())
            }
            "packages/cli/package.json" => {
                Some(r#"{"name":"@acme/cli","version":"2.0.0"}"#.to_owned())
            }
            _ => None,
        },
        &resolved.notes,
        "2026-10-12",
        &metadata,
    )
    .unwrap();

    let removed_paths: Vec<&str> = computed
        .changes
        .iter()
        .filter_map(|c| match c {
            FileChange::Remove { path } => Some(path.as_str()),
            FileChange::Write { .. } => None,
        })
        .collect();
    assert_eq!(removed_paths, vec![".kazix/notes/core-manual-fix.json"]);

    let cli_cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/cli/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("cli changelog");
    assert!(cli_cl.starts_with("# @acme/cli\n\n"), "{cli_cl}");
    assert!(
        cli_cl.contains("- add --json flag ([#18](https://github.com/acme/repo/pull/18), [`4444444`](https://github.com/acme/repo/commit/4444444000000000000000000000000000000000))"),
        "{cli_cl}"
    );
}

#[test]
fn rejects_invalid_bootstrap_sha_and_default_notes_source_ignores_commits() {
    let bad = r#"
amends "kazix:/Kazix.pkl"
packages { ["core"] = module.npmPackage("packages/core") }
release {
  source = "commits"
  bootstrapSha = "not-a-sha"
}
"#;
    assert!(eval_pkl_source(bad).is_err());

    let notes_only = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"
packages { ["core"] = module.npmPackage("packages/core") }
"#,
    )
    .unwrap();
    assert_eq!(notes_only.release.source, ReleaseSource::Notes);

    let history = vec![CommitRecord {
        sha: "abcdef1234567890".into(),
        message: "feat: should be ignored in notes mode".into(),
        files: vec!["packages/core/src/lib.ts".into()],
    }];
    let resolved =
        resolve_notes_from_history(&notes_only, &[], &history, &IndexMap::new()).unwrap();
    assert!(resolved.notes.is_empty());
}
