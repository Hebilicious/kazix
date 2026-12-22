use std::process::Command;

use indexmap::IndexMap;
use kazix_core::changelog::{
    ChangelogMetadata, NoteMetadata, compute_deterministic_release_with_metadata, upsert_changelog,
};
use kazix_core::config::{BumpLevel, ReleaseMode};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, NoteKind};
use kazix_core::pkl::eval_pkl_source;
use kazix_core::refusals::Refusable;
use kazix_core::release_acceptance::accept_release;
use kazix_core::repository::Repository;

fn git(root: &std::path::Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[test]
fn deterministic_changelog_renders_multiparagraph_details_commit_pr_links_and_compare_url() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

release {
  mode = "deterministic"
  tag = "{package}@{version}"
}
"#,
    )
    .expect("eval config");

    let notes = vec![
        Note {
            name: "streaming-parser".into(),
            summary: "Add streaming parser.".into(),
            details: Some(
                "Supports chunked UTF-8 streams without buffering whole files.\n\nIncludes zero-copy slices for common tokens:\n\n- Identifiers\n- String literals\n"
                    .into(),
            ),
            kind: NoteKind::Feature,
            changes: [("core".to_owned(), BumpLevel::Minor)].into_iter().collect(),
            drops: vec![],
            release_as: IndexMap::new(),
        },
        Note {
            name: "eof-fix".into(),
            summary: "Fix EOF boundary panic.".into(),
            details: None,
            kind: NoteKind::Fix,
            changes: [("core".to_owned(), BumpLevel::Patch)].into_iter().collect(),
            drops: vec![],
            release_as: IndexMap::new(),
        },
    ];

    let mut note_metadata = IndexMap::new();
    note_metadata.insert(
        "streaming-parser".to_owned(),
        NoteMetadata {
            commit: Some("1234567890abcdef1234567890abcdef12345678".to_owned()),
            pr: Some(42),
            ..Default::default()
        },
    );
    note_metadata.insert(
        "eof-fix".to_owned(),
        NoteMetadata {
            commit: Some("fedcba0987654321fedcba0987654321fedcba09".to_owned()),
            ..Default::default()
        },
    );
    let mut previous_tags = IndexMap::new();
    previous_tags.insert("core".to_owned(), "core@1.0.0".to_owned());

    let metadata = ChangelogMetadata {
        repository_url: Some("git@github.com:Hebilicious/kazix.git".to_owned()),
        note_metadata,
        previous_tags,
    };

    let computed = compute_deterministic_release_with_metadata(
        &config,
        |p| match p {
            "packages/core/package.json" => Some(r#"{"name":"core","version":"1.0.0"}"#.to_owned()),
            _ => None,
        },
        &notes,
        "2026-10-08",
        &metadata,
    )
    .expect("compute release");

    let cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/core/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("changelog write");

    assert!(
        cl.contains("## [1.1.0](https://github.com/Hebilicious/kazix/compare/core@1.0.0...core@1.1.0) (2026-10-08)"),
        "{cl}"
    );
    assert!(
        cl.contains("- Add streaming parser. ([#42](https://github.com/Hebilicious/kazix/pull/42), [`1234567`](https://github.com/Hebilicious/kazix/commit/1234567890abcdef1234567890abcdef12345678))\n\n  Supports chunked UTF-8 streams without buffering whole files.\n\n  Includes zero-copy slices for common tokens:\n\n  - Identifiers\n  - String literals"),
        "{cl}"
    );
    assert!(
        cl.contains("- Fix EOF boundary panic. ([`fedcba0`](https://github.com/Hebilicious/kazix/commit/fedcba0987654321fedcba0987654321fedcba09))"),
        "{cl}"
    );

    let replaced = upsert_changelog(
        Some(cl),
        "core",
        "1.1.0",
        "## [1.1.0](https://github.com/Hebilicious/kazix/compare/core@1.0.0...core@1.1.0) (2026-10-09)\n\n### Fixes\n\n- Updated.",
    );
    assert_eq!(replaced.matches("## [1.1.0]").count(), 1, "{replaced}");
    assert!(replaced.contains("2026-10-09"), "{replaced}");
}

#[test]
fn display_name_controls_changelog_headings_and_updated_dependencies() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["cssforge"] = (module.npmPackage("packages/cssforge")) {
    displayName = "@hebilicious/cssforge"
  }
  ["vite-plugin"] = (module.npmPackage("packages/vite-plugin")) {
    dependsOn { "cssforge" }
  }
}

release {
  mode = "deterministic"
  templates {
    prTitle = "chore(release): publish {{package_summary}}"
    prBody = "{{pr_title}}"
  }
}
"#,
    )
    .expect("eval config");

    let notes = vec![Note {
        name: "css-nesting".into(),
        summary: "Support native CSS nesting.".into(),
        details: None,
        kind: NoteKind::Fix,
        changes: [("cssforge".to_owned(), BumpLevel::Patch)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: IndexMap::new(),
    }];

    let computed = compute_deterministic_release_with_metadata(
        &config,
        |p| match p {
            "packages/cssforge/package.json" => {
                Some(r#"{"name":"cssforge-internal","version":"0.12.1"}"#.to_owned())
            }
            "packages/vite-plugin/package.json" => {
                Some(r#"{"name":"@hebilicious/vite-plugin-cssforge","version":"0.4.0"}"#.to_owned())
            }
            _ => None,
        },
        &notes,
        "2026-10-08",
        &ChangelogMetadata::default(),
    )
    .expect("compute release");

    assert_eq!(
        computed.pr_title,
        "chore(release): publish cssforge 0.12.2 and vite-plugin 0.4.1"
    );
    assert_eq!(computed.pr_body, format!("{}\n", computed.pr_title));

    let cssforge_cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/cssforge/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("cssforge changelog");
    assert!(
        cssforge_cl.starts_with("# @hebilicious/cssforge\n\n"),
        "{cssforge_cl}"
    );

    let plugin_cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/vite-plugin/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("vite-plugin changelog");
    assert!(
        plugin_cl.starts_with("# @hebilicious/vite-plugin-cssforge\n\n"),
        "{plugin_cl}"
    );
    assert!(
        plugin_cl.contains("- Updated dependency `@hebilicious/cssforge@0.12.2`"),
        "{plugin_cl}"
    );
}

#[test]
fn custom_changelog_and_pr_body_templates_render_and_invalid_templates_are_refused() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["cssforge"] = (module.npmPackage("packages/cssforge")) {
    displayName = "@hebilicious/cssforge"
  }
}

release {
  mode = "deterministic"
  templates {
    changelog = """
## {{display_name}} {{version}} ({{date}})
{{#compare_url}}
[Diff]({{compare_url}})
{{/compare_url}}
{{#has_features}}

### Added
{{#features}}
- {{summary}}{{#links}} [{{links}}]{{/links}}
{{#details}}

  {{details}}
{{/details}}
{{/features}}
{{/has_features}}
"""
    prBody = """
# Release PR ({{date}}) — {{package_count}} package(s)

{{#packages}}
## {{display_name}} (`{{current_version}}` -> `{{version}}`)

{{section}}
{{/packages}}
"""
  }
}
"#,
    )
    .expect("eval templated config");

    let notes = vec![Note {
        name: "add-tokens".into(),
        summary: "Add design token export.".into(),
        details: Some("Exports CSS custom properties.".into()),
        kind: NoteKind::Feature,
        changes: [("cssforge".to_owned(), BumpLevel::Minor)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: IndexMap::new(),
    }];

    let mut note_metadata = IndexMap::new();
    note_metadata.insert(
        "add-tokens".to_owned(),
        NoteMetadata {
            commit: Some("abcdef1234567890".to_owned()),
            pr: Some(99),
            ..Default::default()
        },
    );
    let mut previous_tags = IndexMap::new();
    previous_tags.insert("cssforge".to_owned(), "cssforge@0.12.0".to_owned());

    let metadata = ChangelogMetadata {
        repository_url: Some("https://github.com/Hebilicious/cssforge".to_owned()),
        note_metadata,
        previous_tags,
    };

    let computed = compute_deterministic_release_with_metadata(
        &config,
        |p| match p {
            "packages/cssforge/package.json" => {
                Some(r#"{"name":"@hebilicious/cssforge","version":"0.12.0"}"#.to_owned())
            }
            _ => None,
        },
        &notes,
        "2026-10-10",
        &metadata,
    )
    .expect("render custom templates");

    let cl = computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/cssforge/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("changelog");

    assert!(
        cl.contains("## @hebilicious/cssforge 0.13.0 (2026-10-10)"),
        "{cl}"
    );
    assert!(
        cl.contains("[Diff](https://github.com/Hebilicious/cssforge/compare/cssforge@0.12.0...cssforge@0.13.0)"),
        "{cl}"
    );
    assert!(cl.contains("### Added\n- Add design token export."), "{cl}");
    assert!(cl.contains("  Exports CSS custom properties."), "{cl}");

    assert!(
        computed
            .pr_body
            .contains("# Release PR (2026-10-10) — 1 package(s)"),
        "{}",
        computed.pr_body
    );
    assert!(
        computed
            .pr_body
            .contains("## @hebilicious/cssforge (`0.12.0` -> `0.13.0`)"),
        "{}",
        computed.pr_body
    );

    for (field, template) in [
        ("changelog", "{{nope}}"),
        ("prTitle", "{{nope}}"),
        ("prBody", "{{#packages}}{{nonexistent}}{{/packages}}"),
    ] {
        let source = format!(
            r#"
amends "kazix:/Kazix.pkl"
packages {{ ["core"] = module.npmPackage("packages/core") }}
release {{
  mode = "deterministic"
  templates {{ {field} = "{template}" }}
}}
"#
        );
        let err = eval_pkl_source(&source).expect_err("unknown template variable");
        assert!(err.contains(&format!("release.templates.{field}")), "{err}");
    }
}

#[test]
fn native_repository_collects_commit_pr_and_compare_url_metadata_for_deterministic_release() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    git(
        root,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/Hebilicious/demo.git",
        ],
    );
    std::fs::write(
        root.join("kazix.pkl"),
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    displayName = "@hebilicious/demo-core"
  }
}

release {
  mode = "deterministic"
  tag = "{package}@{version}"
}
"#,
    )
    .unwrap();
    std::fs::create_dir_all(root.join("packages/core")).unwrap();
    std::fs::write(
        root.join("packages/core/package.json"),
        r#"{"name":"@hebilicious/demo-core","version":"1.0.0"}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "initial release"]);
    git(root, &["tag", "core@1.0.0"]);

    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/add-streaming.json"),
        r#"{"summary":"Stream JSON rows.","details":"First paragraph.\n\nSecond paragraph.","kind":"feature","changes":{"core":"minor"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(
        root,
        &["commit", "--quiet", "-m", "feat: stream json rows (#77)"],
    );
    let note_sha = git(root, &["rev-parse", "HEAD"]);
    let short_sha = &note_sha[..7];

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(accepted) =
        accept_release(&repo, Some(ReleaseMode::Deterministic), Some("2026-10-12"))
    else {
        panic!("expected deterministic release acceptance");
    };
    assert_eq!(accepted.versions["core"], "1.1.0");

    let cl = std::fs::read_to_string(root.join("packages/core/CHANGELOG.md")).unwrap();
    assert!(cl.starts_with("# @hebilicious/demo-core\n\n"), "{cl}");
    assert!(
        cl.contains("## [1.1.0](https://github.com/Hebilicious/demo/compare/core@1.0.0...core@1.1.0) (2026-10-12)"),
        "{cl}"
    );
    assert!(
        cl.contains(&format!(
            "- Stream JSON rows. ([#77](https://github.com/Hebilicious/demo/pull/77), [`{short_sha}`](https://github.com/Hebilicious/demo/commit/{note_sha}))\n\n  First paragraph.\n\n  Second paragraph."
        )),
        "{cl}"
    );
}

#[test]
fn breaking_note_is_package_specific_in_a_fixed_pre_major_release() {
    let config = eval_pkl_source(
        r###"
amends "kazix:/Kazix.pkl"
packages {
  ["api"] = module.npmPackage("api")
  ["cli"] = module.npmPackage("cli")
}
groups {
  ["npm"] { mode = "fixed"; packages { "api"; "cli" } }
}
release {
  mode = "deterministic"
  preMajor { majorAsMinor = true }
  templates {
    changelog = "## {{version}}\n{{#notes}}{{#breaking}}Migrate: {{/breaking}}{{summary}}{{/notes}}\n{{default_sections}}"
    prBody = "{{#packages}}### {{package}}\n{{section}}\n{{/packages}}"
  }
}
"###,
    )
    .unwrap();
    let note = kazix_core::notes::parse_note(
        ".kazix/notes/rename.json",
        "rename",
        r#"{"kind":"feature","summary":"Rename command","changes":{"api":"major","cli":"patch"}}"#,
        Some(&config),
    )
    .unwrap();
    let release = kazix_core::changelog::compute_deterministic_release(
        &config,
        |p| {
            p.ends_with("package.json")
                .then(|| r#"{"version":"0.55.0"}"#.to_owned())
        },
        &[note],
        "2026-12-22",
    )
    .unwrap();
    assert!(
        release.pr_body.contains(
            "api\n## 0.56.0\nMigrate: Rename command\n### ⚠ BREAKING CHANGES\n\n- Rename command"
        ),
        "{}",
        release.pr_body
    );
    assert!(
        release
            .pr_body
            .contains("cli\n## 0.56.0\nRename command\n### Features"),
        "{}",
        release.pr_body
    );
}

#[test]
fn single_release_marks_breaks_in_any_versioned_package() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"
packages {
  ["app"] = module.npmPackage("app")
  ["lib"] = module.npmPackage("lib")
  ["tools"] = module.toolingPackage(new Listing { "tools/**" })
}
release { `package` = "app"; mode = "deterministic"; breakingChanges = "inline" }
"#,
    )
    .unwrap();
    let notes = [
        (
            "remove",
            r#"{"kind":"feature","summary":"Remove API","changes":{"lib":"major"}}"#,
        ),
        (
            "tools",
            r#"{"kind":"fix","summary":"Update tools","changes":{"app":"patch","tools":"major"}}"#,
        ),
    ]
    .map(|(name, json)| kazix_core::notes::parse_note(name, name, json, Some(&config)).unwrap());
    let release = kazix_core::changelog::compute_deterministic_release(
        &config,
        |p| {
            p.ends_with("package.json")
                .then(|| r#"{"version":"1.0.0"}"#.to_owned())
        },
        &notes,
        "2026-12-22",
    )
    .unwrap();
    assert!(
        release.pr_body.contains("- **Breaking** · Remove API"),
        "{}",
        release.pr_body
    );
    assert!(release.pr_body.contains("- Update tools"));
    assert!(!release.pr_body.contains("BREAKING CHANGES"));
}
