use std::path::Path;
use std::process::Command;

use indexmap::IndexMap;
use kazix_core::changelog::{
    ChangelogMetadata, compute_deterministic_release, compute_deterministic_release_with_metadata,
    compute_release_prs, plan_release,
};
use kazix_core::check::BranchCheckOutcome;
use kazix_core::config::{
    BumpLevel, PrStrategy, Publish, ReleaseBranchTarget, ReleaseMode, VersionGroupMode,
    combined_release_branch, package_release_branch, parse_config, parse_release_branch,
};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, NoteKind};
use kazix_core::pkl::eval_pkl_source;
use kazix_core::publication::{self, Kind as PublicationKind};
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
        r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "main"
notes = ".kazix/notes"
releases = ".kazix/releases"

packages {{
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {{
    dependsOn {{ "core" }}
  }}
  ["utils"] = module.npmPackage("packages/utils")
}}

release {{
  mode = "{mode}"
  tag = "{{package}}@{{version}}"
}}
"#
    );
    std::fs::write(root.join("kazix.pkl"), config).unwrap();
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
        release_as: Default::default(),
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

#[test]
fn multi_package_per_package_deterministic_override_on_single_release_repo() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "main"

packages {
  ["app"] {
    paths { "src/**" }
    releaseMode = "deterministic"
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
  tag = "v{version}"
}
"#;
    std::fs::write(root.join("kazix.pkl"), config).unwrap();
    std::fs::write(
        root.join("package.json"),
        "{\n  \"name\": \"app\",\n  \"version\": \"0.1.0\"\n}\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/add-widget.json"),
        r#"{"summary":"Add widget.","kind":"feature","changes":{"app":"minor"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "init"]);

    git(root, &["switch", "--quiet", "-c", "release-det"]);
    let repo = Repository::open(root).unwrap();
    let Refusable::Done(accepted) = accept_release(&repo, None, Some("2026-10-09")) else {
        panic!("expected per-package deterministic override to accept without release.md");
    };
    assert_eq!(accepted.version, "0.2.0");
    assert!(!root.join(".kazix/releases/0.2.0/release.md").exists());

    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "release"]);
    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn multi_package_unversioned_carrier_and_shared_changelog_preserve_authored_sections() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "--quiet", "--initial-branch", "main"]);
    // Config order places "b" before "a" while file paths sort "a" before "b",
    // and both packages share CHANGELOG.md.
    let config = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "main"
notes = ".kazix/notes"
releases = ".kazix/releases"

packages {
  ["b"] = (module.npmPackage("pkgs/b")) {
    changelog = "CHANGELOG.md"
  }
  ["a"] = (module.npmPackage("pkgs/a")) {
    changelog = "CHANGELOG.md"
  }
  ["tooling"] = module.toolingPackage(new Listing { "tools/**" })
}

release {
  mode = "authored"
  tag = "{package}@{version}"
}
"#;
    std::fs::write(root.join("kazix.pkl"), config).unwrap();
    for pkg in ["b", "a"] {
        std::fs::create_dir_all(root.join(format!("pkgs/{pkg}"))).unwrap();
        std::fs::write(
            root.join(format!("pkgs/{pkg}/package.json")),
            format!("{{\n  \"name\": \"{pkg}\",\n  \"version\": \"1.0.0\"\n}}\n"),
        )
        .unwrap();
    }
    std::fs::create_dir_all(root.join(".kazix/notes")).unwrap();
    std::fs::write(
        root.join(".kazix/notes/a-feat.json"),
        r#"{"summary":"Feature in a package.","kind":"feature","changes":{"a":"minor"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join(".kazix/notes/b-fix.json"),
        r#"{"summary":"Bug fix in b package.","kind":"fix","changes":{"b":"patch"}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join(".kazix/notes/ci-tidy.json"),
        r#"{"summary":"Simplify local dev scripts.","kind":"internal","changes":{"tooling":"patch"}}"#,
    )
    .unwrap();
    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "pending notes"]);

    git(root, &["switch", "--quiet", "-c", "release-shared"]);
    std::fs::create_dir_all(root.join(".kazix/releases/a/1.1.0")).unwrap();
    std::fs::write(
        root.join(".kazix/releases/a/1.1.0/release.md"),
        "---\nversion: 1.1.0\ndate: 2026-10-10\ntitle: Package A\nnotes: [a-feat]\n---\n\nPackage A introduces streaming handlers.\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".kazix/releases/b/1.0.1")).unwrap();
    std::fs::write(
        root.join(".kazix/releases/b/1.0.1/release.md"),
        "---\nversion: 1.0.1\ndate: 2026-10-10\ntitle: Package B\nnotes: [b-fix, ci-tidy]\n---\n\nPackage B closes edge retry races.\n",
    )
    .unwrap();

    let repo = Repository::open(root).unwrap();
    let Refusable::Done(accepted) = accept_release(&repo, None, None) else {
        panic!("expected shared changelog authored release acceptance");
    };
    assert_eq!(accepted.versions["b"], "1.0.1");
    assert_eq!(accepted.versions["a"], "1.1.0");

    let shared_cl = std::fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
    assert!(
        shared_cl.contains("## 1.0.1 (2026-10-10) — Package B"),
        "{shared_cl}"
    );
    assert!(
        shared_cl.contains("## 1.1.0 (2026-10-10) — Package A"),
        "{shared_cl}"
    );
    assert!(shared_cl.contains("### Internal"), "{shared_cl}");
    assert!(
        shared_cl.contains("Simplify local dev scripts."),
        "{shared_cl}"
    );

    git(root, &["add", "--all"]);
    git(root, &["commit", "--quiet", "-m", "release shared"]);
    let (_, _, outcome) = repo.run_branch_check("main", "HEAD", false).unwrap();
    assert_eq!(outcome, BranchCheckOutcome::Accepted);
}

#[test]
fn multi_package_version_groups_emit_group_tags_alongside_or_instead_of_package_tags() {
    let alongside_cfg = eval_pkl_source(
        r#"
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
  }
}

release {
  mode = "deterministic"
}
"#,
    )
    .unwrap();
    let note = Note {
        name: "add-api".into(),
        summary: "Add public API.".into(),
        details: None,
        kind: NoteKind::Feature,
        changes: [("core".to_owned(), BumpLevel::Minor)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: Default::default(),
    };
    let read = |p: &str| match p {
        "packages/core/package.json" => Some(r#"{"name":"@scope/core","version":"1.0.0"}"#.into()),
        "packages/cli/package.json" => Some(r#"{"name":"@scope/cli","version":"1.0.0"}"#.into()),
        _ => None,
    };

    let plan_alongside =
        plan_release(&alongside_cfg, read, std::slice::from_ref(&note), None).unwrap();
    assert_eq!(plan_alongside.groups.len(), 1);
    assert_eq!(plan_alongside.groups[0].group, "npm");
    assert_eq!(plan_alongside.groups[0].mode, VersionGroupMode::Fixed);
    assert_eq!(plan_alongside.groups[0].version, "1.1.0");
    assert_eq!(plan_alongside.groups[0].tag.as_deref(), Some("npm/v1.1.0"));
    assert_eq!(
        plan_alongside.tags,
        vec!["core@1.1.0", "cli@1.1.0", "npm/v1.1.0"]
    );
    assert_eq!(plan_alongside.packages[0].tag, "core@1.1.0");
    assert_eq!(plan_alongside.packages[1].tag, "cli@1.1.0");

    let replace_cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = module.npmPackage("packages/cli")
  ["extra"] = module.npmPackage("packages/extra")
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
"#,
    )
    .unwrap();
    let note_both = Note {
        name: "add-api-both".into(),
        summary: "Add API and extra patch.".into(),
        details: None,
        kind: NoteKind::Feature,
        changes: [
            ("core".to_owned(), BumpLevel::Minor),
            ("extra".to_owned(), BumpLevel::Patch),
        ]
        .into_iter()
        .collect(),
        drops: vec![],
        release_as: Default::default(),
    };
    let read_all = |p: &str| match p {
        "packages/core/package.json" => Some(r#"{"name":"@scope/core","version":"1.0.0"}"#.into()),
        "packages/cli/package.json" => Some(r#"{"name":"@scope/cli","version":"1.0.0"}"#.into()),
        "packages/extra/package.json" => {
            Some(r#"{"name":"@scope/extra","version":"0.2.0"}"#.into())
        }
        _ => None,
    };
    let plan_replace = plan_release(
        &replace_cfg,
        read_all,
        std::slice::from_ref(&note_both),
        None,
    )
    .unwrap();
    assert_eq!(plan_replace.tags, vec!["extra@0.2.1", "npm/v1.1.0"]);

    let replace_tags = vec!["npm/v1.0.0".to_owned(), "extra@0.2.0".to_owned()];
    let mut replace_prev = IndexMap::new();
    for pkg in ["core", "cli", "extra"] {
        if let Some(prev) = replace_cfg.find_latest_package_tag(pkg, &replace_tags) {
            replace_prev.insert(pkg.to_owned(), prev.to_owned());
        }
    }
    let replace_computed = compute_deterministic_release_with_metadata(
        &replace_cfg,
        read_all,
        std::slice::from_ref(&note_both),
        "2026-12-20",
        &ChangelogMetadata {
            repository_url: Some("https://github.com/acme/repo".to_owned()),
            previous_tags: replace_prev,
            ..Default::default()
        },
    )
    .unwrap();
    let core_cl = replace_computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/core/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("core changelog");
    let extra_cl = replace_computed
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/extra/CHANGELOG.md" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("extra changelog");
    assert!(
        core_cl.contains(
            "## [1.1.0](https://github.com/acme/repo/compare/npm/v1.0.0...npm/v1.1.0) (2026-12-20)"
        ),
        "{core_cl}"
    );
    assert!(!core_cl.contains("core@1.1.0"), "{core_cl}");
    assert!(
        extra_cl.contains("## [0.2.1](https://github.com/acme/repo/compare/extra@0.2.0...extra@0.2.1) (2026-12-20)"),
        "{extra_cl}"
    );
    assert!(
        replace_computed
            .pr_body
            .contains("### @scope/core (npm/v1.1.0)"),
        "{}",
        replace_computed.pr_body
    );
    assert!(
        replace_computed
            .pr_body
            .contains("### @scope/cli (npm/v1.1.0)"),
        "{}",
        replace_computed.pr_body
    );
    assert!(
        replace_computed
            .pr_body
            .contains("### @scope/extra (extra@0.2.1)"),
        "{}",
        replace_computed.pr_body
    );
    assert!(
        !replace_computed.pr_body.contains("core@1.1.0")
            && !replace_computed.pr_body.contains("cli@1.1.0"),
        "{}",
        replace_computed.pr_body
    );

    let baseline_only_cfg = eval_pkl_source(
        r#"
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
    publish = "release"
  }
}

release {
  mode = "deterministic"
  publish = "none"
}
"#,
    )
    .unwrap();
    let baseline_plan =
        plan_release(&baseline_only_cfg, read, std::slice::from_ref(&note), None).unwrap();
    assert_eq!(baseline_plan.packages[0].tag, "npm/v1.1.0");
    let pubs = publication::preview(&baseline_only_cfg, &baseline_plan.packages).unwrap();
    let core_pub = pubs
        .iter()
        .find(|p| p.kind == PublicationKind::Package && p.target == "core")
        .unwrap();
    let group_pub = pubs
        .iter()
        .find(|p| p.kind == PublicationKind::Group && p.target == "npm")
        .unwrap();
    assert_eq!(core_pub.policy, Publish::None);
    assert_eq!(core_pub.tag, "core@1.1.0");
    assert_eq!(group_pub.policy, Publish::Release);
    assert_eq!(group_pub.tag, "npm/v1.1.0");
}

#[test]
fn multi_package_pr_strategy_plans_combined_and_per_package_release_prs() {
    assert_eq!(combined_release_branch("main"), "kazix-release/main");
    assert_eq!(
        package_release_branch("main", "core"),
        "kazix-release/main/core"
    );
    assert_eq!(
        package_release_branch("release/1.x", "cli"),
        "kazix-release/release/1.x/cli"
    );
    assert_eq!(
        parse_release_branch("kazix-release/main", "main"),
        Some(ReleaseBranchTarget::Combined)
    );
    assert_eq!(
        parse_release_branch("kazix-release/main/core", "main"),
        Some(ReleaseBranchTarget::Package("core"))
    );
    assert_eq!(
        parse_release_branch("kazix-release/release/1.x/cli", "release/1.x"),
        Some(ReleaseBranchTarget::Package("cli"))
    );
    assert_eq!(
        parse_release_branch("kazix-release/release/1.x", "main"),
        None
    );

    let combined_cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
  ["tooling"] = module.toolingPackage(new Listing { "scripts/**" })
}

release {
  mode = "deterministic"
}
"#,
    )
    .unwrap();
    assert_eq!(combined_cfg.release.pr_strategy, PrStrategy::Combined);

    let per_pkg_cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
  ["tooling"] = module.toolingPackage(new Listing { "scripts/**" })
}

release {
  mode = "deterministic"
  prStrategy = "per-package"
}
"#,
    )
    .unwrap();
    assert_eq!(per_pkg_cfg.release.pr_strategy, PrStrategy::PerPackage);

    let notes = vec![
        Note {
            name: "core-feat".into(),
            summary: "Add streaming API.".into(),
            details: None,
            kind: NoteKind::Feature,
            changes: [("core".to_owned(), BumpLevel::Minor)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
        Note {
            name: "shared-fix".into(),
            summary: "Tighten error messages.".into(),
            details: None,
            kind: NoteKind::Fix,
            changes: [
                ("core".to_owned(), BumpLevel::Patch),
                ("cli".to_owned(), BumpLevel::Patch),
            ]
            .into_iter()
            .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
        Note {
            name: "ci-tweak".into(),
            summary: "Cache build artifacts.".into(),
            details: None,
            kind: NoteKind::Internal,
            changes: [("tooling".to_owned(), BumpLevel::Patch)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
    ];

    let read_files = |p: &str| {
        match p {
        "packages/core/package.json" => {
            Some("{\n  \"name\": \"@scope/core\",\n  \"version\": \"1.0.0\"\n}\n".to_owned())
        }
        "packages/cli/package.json" => Some(
            "{\n  \"name\": \"@scope/cli\",\n  \"version\": \"2.0.0\",\n  \"dependencies\": {\n    \"@scope/core\": \"^1.0.0\"\n  }\n}\n"
                .to_owned(),
        ),
        _ => None,
    }
    };

    let combined =
        compute_release_prs(&combined_cfg, "main", read_files, &notes, "2026-12-10").unwrap();
    assert_eq!(combined.len(), 1);
    assert_eq!(combined[0].package, None);
    assert_eq!(combined[0].branch, "kazix-release/main");
    assert_eq!(combined[0].release.plan.packages.len(), 2);
    assert_eq!(
        combined[0].release.pr_title,
        "Release @scope/core@1.1.0, @scope/cli@2.0.1"
    );

    let per_pkg = compute_release_prs(
        &per_pkg_cfg,
        "release/1.x",
        read_files,
        &notes,
        "2026-12-10",
    )
    .unwrap();
    assert_eq!(per_pkg.len(), 2);

    let core_pr = &per_pkg[0];
    assert_eq!(core_pr.package.as_deref(), Some("core"));
    assert_eq!(core_pr.branch, "kazix-release/release/1.x/core");
    assert_eq!(core_pr.release.pr_title, "Release @scope/core 1.1.0");
    assert!(core_pr.release.changes.iter().any(|c| matches!(
        c,
        FileChange::Write { path, text }
            if path == "packages/core/package.json" && text.contains("1.1.0")
    )));
    assert!(
        !core_pr
            .release
            .changes
            .iter()
            .any(|c| c.path() == "packages/cli/package.json")
    );
    assert!(core_pr.release.changes.iter().any(|c| matches!(
        c,
        FileChange::Remove { path } if path == ".kazix/notes/core-feat.json"
    )));
    assert!(core_pr.release.changes.iter().any(|c| matches!(
        c,
        FileChange::Remove { path } if path == ".kazix/notes/ci-tweak.json"
    )));
    let rewritten_shared = core_pr
        .release
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == ".kazix/notes/shared-fix.json" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("shared note rewritten to retain cli");
    assert!(!rewritten_shared.contains("\"core\""), "{rewritten_shared}");
    assert!(rewritten_shared.contains("\"cli\""), "{rewritten_shared}");

    let cli_pr = &per_pkg[1];
    assert_eq!(cli_pr.package.as_deref(), Some("cli"));
    assert_eq!(cli_pr.branch, "kazix-release/release/1.x/cli");
    assert_eq!(cli_pr.release.pr_title, "Release @scope/cli 2.0.1");
    let cli_pkg_json = cli_pr
        .release
        .changes
        .iter()
        .find_map(|c| match c {
            FileChange::Write { path, text } if path == "packages/cli/package.json" => {
                Some(text.as_str())
            }
            _ => None,
        })
        .expect("cli package.json updated");
    assert!(
        cli_pkg_json.contains("\"version\": \"2.0.1\""),
        "{cli_pkg_json}"
    );
    assert!(
        cli_pkg_json.contains("\"@scope/core\": \"^1.1.0\""),
        "{cli_pkg_json}"
    );
    assert!(!cli_pr.release.changes.iter().any(|c| {
        c.path() == "packages/core/package.json" || c.path() == ".kazix/notes/ci-tweak.json"
    }));
}

#[test]
fn replaced_tags_supply_the_version_and_commit_cutoff() {
    let source = r#"amends "kazix:/Kazix.pkl"
packages { ["lib"] = module.goModule(".") }
groups { ["sdk"] { packages { "lib" }; tag = "{group}/{version}"; replacePackageTags = true } }
release { mode = "deterministic" }
"#;
    let cfg = eval_pkl_source(source).unwrap();
    let tags = vec!["v1.0.0".into(), "sdk/2.0.0".into()];
    assert_eq!(cfg.find_latest_package_tag("lib", &tags), Some("sdk/2.0.0"));
    assert_eq!(
        kazix_core::versions::tag_only_package_version(&cfg, "lib", &tags),
        "2.0.0"
    );
    assert!(
        eval_pkl_source(&source.replace("mode =", "prStrategy = \"per-package\"; mode =")).is_err()
    );
}

#[test]
fn publication_plan_validates_fixed_group_membership_against_commit_config() {
    use kazix_core::publication::{Change, Kind, plan_with_configs};

    let prev_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["migrated"] = module.npmPackage("packages/migrated")
}
groups {
  ["npm"] {
    mode = "fixed"
    packages { "a"; "b" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();

    let head_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["c"] = module.npmPackage("packages/c")
  ["migrated"] = module.npmPackage("packages/migrated")
}
groups {
  ["npm"] {
    mode = "fixed"
    packages { "b"; "a"; "c"; "migrated" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();

    let changes = vec![
        Change {
            package: "a".into(),
            version: "0.52.0".into(),
            previous: Some("0.51.0".into()),
            sha: "commit-52".into(),
        },
        Change {
            package: "b".into(),
            version: "0.52.0".into(),
            previous: Some("0.51.0".into()),
            sha: "commit-52".into(),
        },
        Change {
            package: "migrated".into(),
            version: "0.10.0".into(),
            previous: None,
            sha: "commit-52".into(),
        },
    ];

    let targets = plan_with_configs(&head_cfg, &changes, |sha| match sha {
        "commit-52" => Some(&prev_cfg),
        _ => Some(&head_cfg),
    })
    .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].publication.kind, Kind::Group);
    assert_eq!(targets[0].publication.tag, "npm/v0.52.0");
    assert_eq!(
        targets[0].publication.packages,
        vec![("a".into(), "0.52.0".into()), ("b".into(), "0.52.0".into())]
    );

    let historical_partial_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["c"] = module.npmPackage("packages/c")
}
groups {
  ["npm"] {
    mode = "fixed"
    packages { "a"; "b"; "c" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();
    let shrunk_head_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["c"] = module.npmPackage("packages/c")
}
groups {
  ["npm"] {
    mode = "fixed"
    packages { "a"; "b" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();
    let complete_three = vec![
        Change {
            package: "a".into(),
            version: "0.52.0".into(),
            previous: Some("0.51.0".into()),
            sha: "commit-52".into(),
        },
        Change {
            package: "b".into(),
            version: "0.52.0".into(),
            previous: Some("0.51.0".into()),
            sha: "commit-52".into(),
        },
        Change {
            package: "c".into(),
            version: "0.52.0".into(),
            previous: Some("0.51.0".into()),
            sha: "commit-52".into(),
        },
    ];
    let left_group_targets =
        plan_with_configs(&shrunk_head_cfg, &complete_three, |sha| match sha {
            "commit-52" => Some(&historical_partial_cfg),
            _ => Some(&shrunk_head_cfg),
        })
        .unwrap();
    let group_target = left_group_targets
        .iter()
        .find(|t| t.publication.kind == Kind::Group)
        .unwrap();
    assert_eq!(group_target.publication.tag, "npm/v0.52.0");
    assert_eq!(
        group_target.publication.packages,
        vec![
            ("a".into(), "0.52.0".into()),
            ("b".into(), "0.52.0".into()),
            ("c".into(), "0.52.0".into()),
        ]
    );

    let err = plan_with_configs(&shrunk_head_cfg, &changes[..2], |sha| match sha {
        "commit-52" => Some(&historical_partial_cfg),
        _ => Some(&shrunk_head_cfg),
    })
    .err()
    .unwrap();
    assert_eq!(err, "incomplete fixed group npm at 0.52.0");

    let renamed_prev_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["other"] = module.npmPackage("packages/other")
}
groups {
  ["rust"] {
    mode = "fixed"
    packages { "other" }
    tag = "{group}/v{version}"
    replacePackageTags = true
  }
  ["js"] {
    mode = "fixed"
    packages { "a"; "b" }
    tag = "npm/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();
    let templated_head_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["other"] = module.npmPackage("packages/other")
}
groups {
  ["npm"] {
    mode = "fixed"
    packages { "a"; "b" }
    tag = "{group}/v{version}"
    replacePackageTags = true
  }
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();
    let renamed_targets = plan_with_configs(&templated_head_cfg, &changes[..2], |sha| match sha {
        "commit-52" => Some(&renamed_prev_cfg),
        _ => Some(&templated_head_cfg),
    })
    .unwrap();
    assert_eq!(renamed_targets.len(), 1);
    assert_eq!(renamed_targets[0].publication.tag, "npm/v0.52.0");
    assert_eq!(
        renamed_targets[0].publication.packages,
        vec![("a".into(), "0.52.0".into()), ("b".into(), "0.52.0".into())]
    );

    let no_group_cfg = eval_pkl_source(
        r#"amends "kazix:/Kazix.pkl"
packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
}
release { mode = "deterministic" }
"#,
    )
    .unwrap();
    let pre_group_targets = plan_with_configs(&shrunk_head_cfg, &changes[..1], |sha| match sha {
        "commit-52" => Some(&no_group_cfg),
        _ => Some(&shrunk_head_cfg),
    })
    .unwrap();
    assert!(pre_group_targets.is_empty());
}
