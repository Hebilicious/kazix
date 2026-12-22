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
        Some("BREAKING CHANGE: error payload shape changed.")
    );

    let hyphen_footer =
        parse_conventional_commit("refactor: unify config loader\n\nBREAKING-CHANGE: dropped json")
            .unwrap();
    assert_eq!(hyphen_footer.kind, NoteKind::Improvement);
    assert_eq!(hyphen_footer.bump, BumpLevel::Major);
    assert!(hyphen_footer.breaking);
    assert_eq!(
        hyphen_footer.details.as_deref(),
        Some("BREAKING-CHANGE: dropped json")
    );

    let squash_pr = parse_conventional_commit(
        "feat(cli): add streaming output (#535)\n\n## Summary\n\nStreams JSON lines.\n\n## Verification\n\n- cargo test\n\nRefs: KAZ-70\nCo-authored-by: Pair <pair@example.com>",
    )
    .unwrap();
    assert_eq!(squash_pr.summary, "add streaming output");
    assert_eq!(squash_pr.pr, Some(535));
    assert!(!squash_pr.breaking);
    assert_eq!(squash_pr.details, None);

    let bang_with_body = parse_conventional_commit(
        "feat(api)!: require Node 22 (#540)\n\n## Summary\n\nDrops Node 18 support.\n\nRefs: KAZ-70",
    )
    .unwrap();
    assert!(bang_with_body.breaking);
    assert_eq!(bang_with_body.bump, BumpLevel::Major);
    assert_eq!(bang_with_body.details, None);

    let multiline_breaking = parse_conventional_commit(
        "feat(api): redesign client options (#541)\n\n## Summary\n\nPR body prose that stays out of changelog details.\n\nBREAKING CHANGE: `timeout` was renamed to `requestTimeoutMs`.\nCallers passing `timeout` now fail validation.\n\nSee migration guide:\nhttps://example.com/migrate\n  timeout: 30 -> requestTimeoutMs: 30000\n\nSigned-off-by: Alice <alice@example.com>\nCo-authored-by: Bob <bob@example.com>\nRefs: KAZ-70",
    )
    .unwrap();
    assert!(multiline_breaking.breaking);
    assert_eq!(multiline_breaking.bump, BumpLevel::Major);
    assert_eq!(
        multiline_breaking.details.as_deref(),
        Some(
            "BREAKING CHANGE: `timeout` was renamed to `requestTimeoutMs`.\nCallers passing `timeout` now fail validation.\n\nSee migration guide:\nhttps://example.com/migrate\n  timeout: 30 -> requestTimeoutMs: 30000"
        )
    );

    let multiple_footers = parse_conventional_commit(
        "feat(auth): overhaul auth\n\nBREAKING CHANGE: header renamed to X-Auth-Token.\nRefs #123\nBREAKING-CHANGE:\nBasic auth was removed.\nMigrate to bearer tokens.\nRefs: KAZ-70",
    )
    .unwrap();
    assert!(multiple_footers.breaking);
    assert_eq!(
        multiple_footers.details.as_deref(),
        Some(
            "BREAKING CHANGE: header renamed to X-Auth-Token.\n\nBREAKING-CHANGE:\nBasic auth was removed.\nMigrate to bearer tokens."
        )
    );

    let empty_breaking =
        parse_conventional_commit("feat(api): drop v1\n\nBREAKING CHANGE:\nRefs: KAZ-70").unwrap();
    assert!(empty_breaking.breaking);
    assert_eq!(empty_breaking.details, None);

    let compact_trailers = parse_conventional_commit(
        "feat(api): drop v1\n\nBREAKING CHANGE: removed v1 endpoint.\nSigned-off-by:Alice <alice@example.com>\nBREAKING-CHANGE: removed v2 endpoint.\nRefs\t#123",
    )
    .unwrap();
    assert_eq!(
        compact_trailers.details.as_deref(),
        Some("BREAKING CHANGE: removed v1 endpoint.\n\nBREAKING-CHANGE: removed v2 endpoint.")
    );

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
            message: "feat(cli): add --json flag (#18)\n\n## Summary\n\nSquash-merge PR prose that must not enter CHANGELOG.md.\n\nRefs: KAZ-70".into(),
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
        details: Some("Explicit note details remain rendered.".into()),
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

    let core_cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/core/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("core changelog");
    assert!(
        core_cl.contains("  Explicit note details remain rendered."),
        "{core_cl}"
    );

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
    assert!(!cli_cl.contains("## Summary"), "{cli_cl}");
    assert!(!cli_cl.contains("Squash-merge PR prose"), "{cli_cl}");
    assert!(!cli_cl.contains("Refs: KAZ-70"), "{cli_cl}");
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

#[test]
fn release_commit_types_extends_overrides_and_renders_custom_sections() {
    let cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  source = "commits"
  commitTypes {
    ["refactor"] {
      bump = "patch"
      kind = "improvement"
      section = "Code Refactoring"
    }
    ["perf"] {
      bump = "none"
    }
    ["chore"] {
      bump = "patch"
      hide = true
    }
    ["milestone"] { bump = "major" }
  }
}
"#,
    )
    .unwrap();

    let history = vec![
        CommitRecord {
            sha: "1111111111111111111111111111111111111111".into(),
            message: "refactor(core): simplify state machine (#12)".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "2222222222222222222222222222222222222222".into(),
            message: "perf(core): ignored because bump = none".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "3333333333333333333333333333333333333333".into(),
            message: "chore(core): bump internal metadata".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "4444444444444444444444444444444444444444".into(),
            message: "perf!: remove cache".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "5555555".into(),
            message: "refactor: rename option (#42)\n\nBREAKING CHANGE: use timeoutMs\nPass milliseconds.\nBREAKING-CHANGE: drop legacy units\nRefs: ABC-1".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "6666666".into(),
            message: "milestone: stable release".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
        CommitRecord {
            sha: "7777777".into(),
            message: "fix: retire flags\n\nBREAKING CHANGE:\n- drop --fast\n- drop --safe".into(),
            files: vec!["packages/core/src/index.ts".into()],
        },
    ];

    let non_breaking =
        resolve_notes_from_history(&cfg, &[], &history[..3], &IndexMap::new()).unwrap();
    assert_eq!(non_breaking.notes.len(), 2);
    assert!(
        non_breaking
            .notes
            .iter()
            .all(|n| !n.summary.contains("ignored because bump = none"))
    );

    let files = std::collections::BTreeMap::from([(
        "packages/core/package.json".to_owned(),
        "{\n  \"name\": \"@demo/core\",\n  \"version\": \"1.0.0\"\n}\n".to_owned(),
    )]);
    let patch_metadata = kazix_core::changelog::ChangelogMetadata {
        note_metadata: non_breaking.note_metadata,
        ..Default::default()
    };
    let patch_computed = kazix_core::changelog::compute_deterministic_release_full(
        &cfg,
        |p| files.get(p).cloned(),
        &non_breaking.notes,
        "2026-12-18",
        &kazix_core::changelog::ReleasePlanOptions::default(),
        &patch_metadata,
    )
    .unwrap();
    assert_eq!(patch_computed.plan.packages[0].next_version, "1.0.1");
    assert!(!patch_computed.pr_body.contains("BREAKING CHANGES"));

    let resolved = resolve_notes_from_history(&cfg, &[], &history, &IndexMap::new()).unwrap();
    assert_eq!(resolved.notes.len(), 6);
    assert_eq!(
        resolved
            .notes
            .iter()
            .find(|n| n.name == "commit:4444444")
            .unwrap()
            .changes["core"],
        BumpLevel::Major
    );
    assert!(
        resolved
            .notes
            .iter()
            .all(|n| !n.summary.contains("ignored because bump = none"))
    );

    let metadata = kazix_core::changelog::ChangelogMetadata {
        note_metadata: resolved.note_metadata,
        ..Default::default()
    };
    let computed = kazix_core::changelog::compute_deterministic_release_full(
        &cfg,
        |p| files.get(p).cloned(),
        &resolved.notes,
        "2026-12-18",
        &kazix_core::changelog::ReleasePlanOptions::default(),
        &metadata,
    )
    .unwrap();
    assert_eq!(computed.plan.packages[0].next_version, "2.0.0");
    let changelog = computed
        .changes
        .iter()
        .find_map(|c| match c {
            kazix_core::file_commit::FileChange::Write { path, text }
                if path == "packages/core/CHANGELOG.md" =>
            {
                Some(text.as_str())
            }
            _ => None,
        })
        .unwrap();
    let (warnings, categories) = changelog.split_once("### Improvements").unwrap();
    assert!(warnings.contains("### ⚠ BREAKING CHANGES"), "{changelog}");
    assert!(warnings.contains("- remove cache (`4444444`)"));
    assert!(warnings.contains("- use timeoutMs (#42, `5555555`)\n  Pass milliseconds."));
    assert!(warnings.contains("- drop legacy units (#42, `5555555`)"));
    assert!(
        warnings.contains("- retire flags (`7777777`)\n\n  - drop --fast\n  - drop --safe"),
        "{warnings}"
    );
    assert!(!warnings.contains("stable release"));
    assert!(!warnings.contains("rename option"));
    assert!(categories.contains("- remove cache"));
    assert!(categories.contains("- stable release"));
    let (_, refactoring) = categories.split_once("### Code Refactoring").unwrap();
    assert!(refactoring.contains("simplify state machine"));
    assert!(refactoring.contains("- rename option (#42, `5555555`)"));
    assert!(!refactoring.contains("timeoutMs"));
    assert!(!changelog.contains("bump internal metadata"));
}
