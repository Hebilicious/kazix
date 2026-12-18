use std::collections::HashMap;

use indexmap::IndexMap;
use kazix_core::blocks::compare_versions;
use kazix_core::changelog::{
    ChangelogMetadata, ReleasePlanOptions, compute_deterministic_release,
    compute_deterministic_release_full, latest_changelog_version, plan_release_with,
};
use kazix_core::config::{BumpLevel, PreMajorConfig, VersionFile, parse_config};
use kazix_core::file_commit::FileChange;
use kazix_core::notes::{Note, NoteKind};
use kazix_core::pkl::eval_pkl_source;
use kazix_core::repository::Repository;
use kazix_core::versions::{
    BumpOptions, VersionTarget, bumped_version, bumped_version_with, check_versions,
    check_versions_with_tags, format_snapshot_version, graduate_version,
    manifest_dependency_updates, parse_semver, read_version, rewrite_cargo_toml_dependencies,
    rewrite_jsr_json_dependencies, rewrite_package_json_dependencies, rewrite_version_range,
    write_version,
};
use proptest::prelude::*;

#[test]
fn versions_preserves_json_formatting_and_sibling_keys() {
    let file = VersionFile::Json {
        path: "package.json".into(),
        key: "app.version".into(),
    };
    let before =
        "{\n  \"other\": { \"version\": \"0.1.0\" },\n  \"app\": { \"version\": \"0.1.0\" }\n}\n";
    assert_eq!(read_version(&file, before).unwrap(), "0.1.0");
    let after = write_version(&file, before, "0.2.0").unwrap();
    assert_eq!(
        after,
        "{\n  \"other\": { \"version\": \"0.1.0\" },\n  \"app\": { \"version\": \"0.2.0\" }\n}\n"
    );
}

#[test]
fn versions_preserves_toml_comments_and_dependencies() {
    let file = VersionFile::Toml {
        path: "Cargo.toml".into(),
        table: "package".into(),
        key: "version".into(),
    };
    let before = "# header\n[package]\nname = \"solver\"\nversion = \"0.1.0\" # pkg ver\n\n[dependencies]\nserde = { version = \"1.0.0\" }\n";
    assert_eq!(read_version(&file, before).unwrap(), "0.1.0");
    let after = write_version(&file, before, "0.2.0").unwrap();
    assert_eq!(
        after,
        "# header\n[package]\nname = \"solver\"\nversion = \"0.2.0\" # pkg ver\n\n[dependencies]\nserde = { version = \"1.0.0\" }\n"
    );

    let workspace_file = VersionFile::Toml {
        path: "Cargo.toml".into(),
        table: "workspace.package".into(),
        key: "version".into(),
    };
    let ws_before = "[workspace.package]\nversion = \"1.0.0\"\n";
    assert_eq!(read_version(&workspace_file, ws_before).unwrap(), "1.0.0");
    assert_eq!(
        write_version(&workspace_file, ws_before, "1.1.0").unwrap(),
        "[workspace.package]\nversion = \"1.1.0\"\n"
    );
}

#[test]
fn versions_preserves_cargo_lock_entries() {
    let file = VersionFile::CargoLock {
        path: "Cargo.lock".into(),
        package: "solver".into(),
        optional: false,
    };
    let before = "[[package]]\nname = \"serde\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"solver\"\nversion = \"0.1.0\"\n";
    assert_eq!(read_version(&file, before).unwrap(), "0.1.0");
    assert_eq!(
        write_version(&file, before, "0.2.0").unwrap(),
        "[[package]]\nname = \"serde\"\nversion = \"0.1.0\"\n\n[[package]]\nname = \"solver\"\nversion = \"0.2.0\"\n"
    );
}

#[test]
fn versions_preserves_pattern_prefix_with_identical_text() {
    let file = VersionFile::Pattern {
        path: "version.ts".into(),
        pattern: r#"since 0\.1\.0, VERSION = "(?<version>[^"]+)""#.into(),
    };
    let before = "// since 0.1.0, VERSION = \"0.1.0\"\n";
    assert_eq!(read_version(&file, before).unwrap(), "0.1.0");
    assert_eq!(
        write_version(&file, before, "0.2.0").unwrap(),
        "// since 0.1.0, VERSION = \"0.2.0\"\n"
    );
}

#[test]
fn versions_checks_agreement_across_package_files() {
    let config = parse_config(
        r#"{
      "packages": {
        "solver": {
          "paths": ["solver/**"],
          "version": {
            "bump": "branch",
            "files": [
              { "format": "toml", "path": "Cargo.toml", "table": "package", "key": "version" },
              { "format": "cargo-lock", "path": "Cargo.lock", "package": "solver" }
            ]
          }
        }
      },
      "release": { "mode": "deterministic" }
    }"#,
    )
    .unwrap();

    let mut files = HashMap::from([
        (
            "Cargo.toml",
            "[package]\nname = \"solver\"\nversion = \"0.1.0\"\n",
        ),
        (
            "Cargo.lock",
            "[[package]]\nname = \"solver\"\nversion = \"0.2.0\"\n",
        ),
    ]);

    let errs = check_versions(&config, |p| files.get(p).map(|s| (*s).to_owned())).unwrap_err();
    assert_eq!(errs.len(), 1);
    assert!(errs[0].contains("disagree"));

    files.insert(
        "Cargo.lock",
        "[[package]]\nname = \"solver\"\nversion = \"0.1.0\"\n",
    );
    let versions = check_versions(&config, |p| files.get(p).map(|s| (*s).to_owned())).unwrap();
    assert_eq!(versions["solver"].as_deref(), Some("0.1.0"));
}

#[test]
fn versions_bumps_semver_levels() {
    assert_eq!(bumped_version("1.2.3", None).unwrap(), "1.2.3");
    assert_eq!(
        bumped_version("1.2.3", Some(BumpLevel::Patch)).unwrap(),
        "1.2.4"
    );
    assert_eq!(
        bumped_version("1.2.3", Some(BumpLevel::Minor)).unwrap(),
        "1.3.0"
    );
    assert_eq!(
        bumped_version("1.2.3", Some(BumpLevel::Major)).unwrap(),
        "2.0.0"
    );
}

#[test]
fn versions_pre_major_rules_apply_only_when_configured_and_major_is_zero() {
    let default_opts = BumpOptions::default();
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Major), &default_opts).unwrap(),
        "1.0.0"
    );
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Minor), &default_opts).unwrap(),
        "0.3.0"
    );

    let major_as_minor = BumpOptions {
        pre_major: PreMajorConfig {
            major_as_minor: true,
            minor_as_patch: false,
        },
        target: VersionTarget::Stable,
    };
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Major), &major_as_minor).unwrap(),
        "0.3.0"
    );
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Minor), &major_as_minor).unwrap(),
        "0.3.0"
    );
    assert_eq!(
        bumped_version_with("1.2.3", Some(BumpLevel::Major), &major_as_minor).unwrap(),
        "2.0.0"
    );

    let strict_pre_major = BumpOptions {
        pre_major: PreMajorConfig {
            major_as_minor: true,
            minor_as_patch: true,
        },
        target: VersionTarget::Stable,
    };
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Major), &strict_pre_major).unwrap(),
        "0.3.0"
    );
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Minor), &strict_pre_major).unwrap(),
        "0.2.4"
    );
    assert_eq!(
        bumped_version_with("0.2.3", Some(BumpLevel::Patch), &strict_pre_major).unwrap(),
        "0.2.4"
    );
    assert_eq!(
        bumped_version_with("1.2.3", Some(BumpLevel::Minor), &strict_pre_major).unwrap(),
        "1.3.0"
    );
}

#[test]
fn versions_prerelease_channels_increment_promote_graduate_and_sort() {
    assert!(parse_semver("1.3.0-alpha.0").is_ok());
    assert!(parse_semver("1.3.0+build.1").is_err());

    let alpha = BumpOptions {
        pre_major: PreMajorConfig::default(),
        target: VersionTarget::Prerelease("alpha".into()),
    };
    let beta = BumpOptions {
        pre_major: PreMajorConfig::default(),
        target: VersionTarget::Prerelease("beta".into()),
    };
    let stable = BumpOptions::default();

    assert_eq!(
        bumped_version_with("1.2.3", Some(BumpLevel::Minor), &alpha).unwrap(),
        "1.3.0-alpha.0"
    );
    assert_eq!(
        bumped_version_with("1.3.0-alpha.0", Some(BumpLevel::Patch), &alpha).unwrap(),
        "1.3.0-alpha.1"
    );
    assert_eq!(
        bumped_version_with("1.3.0-alpha.1", Some(BumpLevel::Minor), &alpha).unwrap(),
        "1.3.0-alpha.2"
    );
    assert_eq!(
        bumped_version_with("1.3.0-alpha.2", Some(BumpLevel::Major), &alpha).unwrap(),
        "2.0.0-alpha.0"
    );
    assert_eq!(
        bumped_version_with("1.3.0-alpha.2", Some(BumpLevel::Patch), &beta).unwrap(),
        "1.3.0-beta.0"
    );
    assert!(
        bumped_version_with("1.3.0-beta.0", Some(BumpLevel::Patch), &alpha)
            .unwrap_err()
            .contains("lower channel")
    );

    assert_eq!(
        bumped_version_with("1.3.0-beta.0", Some(BumpLevel::Patch), &stable).unwrap(),
        "1.3.0"
    );
    assert_eq!(
        bumped_version_with("1.3.0-beta.0", Some(BumpLevel::Minor), &stable).unwrap(),
        "1.3.0"
    );
    assert_eq!(
        bumped_version_with("1.3.0-beta.0", Some(BumpLevel::Major), &stable).unwrap(),
        "2.0.0"
    );
    assert_eq!(
        bumped_version_with("2.0.0-rc.1", Some(BumpLevel::Major), &stable).unwrap(),
        "2.0.0"
    );
    assert_eq!(graduate_version("1.3.0-rc.2").unwrap(), "1.3.0");

    assert!(compare_versions("1.3.0-alpha.0", "1.3.0-alpha.1").is_lt());
    assert!(compare_versions("1.3.0-alpha.1", "1.3.0-beta.0").is_lt());
    assert!(compare_versions("1.3.0-beta.0", "1.3.0").is_lt());
}

#[test]
fn versions_snapshot_and_explicit_overrides_work_across_config_notes_and_plan() {
    let snap = format_snapshot_version(
        "1.2.3",
        Some(BumpLevel::Minor),
        PreMajorConfig::default(),
        "canary",
        "20261210",
    )
    .unwrap();
    assert_eq!(snap, "1.3.0-canary.20261210");

    let snap_pre_major = bumped_version_with(
        "0.4.2",
        Some(BumpLevel::Major),
        &BumpOptions {
            pre_major: PreMajorConfig {
                major_as_minor: true,
                minor_as_patch: false,
            },
            target: VersionTarget::Snapshot {
                tag: "canary".into(),
                id: "abc1234".into(),
            },
        },
    )
    .unwrap();
    assert_eq!(snap_pre_major, "0.5.0-canary.abc1234");

    let explicit = bumped_version_with(
        "0.4.2",
        Some(BumpLevel::Patch),
        &BumpOptions {
            pre_major: PreMajorConfig::default(),
            target: VersionTarget::Explicit("1.0.0-rc.0".into()),
        },
    )
    .unwrap();
    assert_eq!(explicit, "1.0.0-rc.0");

    let cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = (module.npmPackage("packages/core")) {
    prerelease = "beta"
    releaseAs = "0.9.0"
  }
  ["cli"] = module.npmPackage("packages/cli")
}

release {
  mode = "deterministic"
  preMajor {
    majorAsMinor = true
    minorAsPatch = true
  }
}
"#,
    )
    .unwrap();

    let note = Note {
        name: "bump-all".into(),
        summary: "Breaking 0.x change.".into(),
        details: None,
        kind: NoteKind::Feature,
        changes: [
            ("core".to_owned(), BumpLevel::Patch),
            ("cli".to_owned(), BumpLevel::Major),
        ]
        .into_iter()
        .collect(),
        drops: vec![],
        release_as: Default::default(),
    };
    let read = |p: &str| match p {
        "packages/core/package.json" => Some(r#"{"version":"0.2.0"}"#.to_owned()),
        "packages/cli/package.json" => Some(r#"{"version":"0.3.1"}"#.to_owned()),
        _ => None,
    };

    let plan = plan_release_with(
        &cfg,
        read,
        std::slice::from_ref(&note),
        &ReleasePlanOptions::default(),
    )
    .unwrap();
    assert_eq!(plan.packages[0].next_version, "0.9.0");
    assert_eq!(plan.packages[1].next_version, "0.4.0");

    let mut note_override = note.clone();
    note_override
        .release_as
        .insert("cli".to_owned(), "1.0.0".to_owned());
    let plan_note_override =
        plan_release_with(&cfg, read, &[note_override], &ReleasePlanOptions::default()).unwrap();
    assert_eq!(plan_note_override.packages[1].next_version, "1.0.0");

    let cli_override = plan_release_with(
        &cfg,
        read,
        &[note],
        &ReleasePlanOptions {
            version_overrides: [("core".to_owned(), "2.0.0-rc.0".to_owned())]
                .into_iter()
                .collect(),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(cli_override.packages[0].next_version, "2.0.0-rc.0");
}

#[test]
fn dependency_rewrites_use_the_config_key_only_for_unnamed_packages() {
    let config = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["unplugin"] = module.npmPackage("plugin")
  ["utils"] = module.npmPackage("utils")
}
"#,
    )
    .unwrap();
    let bumped = IndexMap::from([
        ("unplugin".to_owned(), "0.1.5".to_owned()),
        ("utils".to_owned(), "1.0.1".to_owned()),
    ]);
    let rewrites = manifest_dependency_updates(&config, &bumped, |path| match path {
        "plugin/package.json" => Some(
            r#"{
  "name": "@hebilicious/cssforge-unplugin",
  "version": "0.1.5",
  "dependencies": { "unplugin": "3.4.0", "utils": "1.0.0" }
}"#
            .into(),
        ),
        "utils/package.json" => Some(
            r#"{
  "version": "1.0.1",
  "dependencies": { "@hebilicious/cssforge-unplugin": "^0.1.4" }
}"#
            .into(),
        ),
        _ => None,
    })
    .unwrap();

    let plugin: serde_json::Value = serde_json::from_str(&rewrites["plugin/package.json"]).unwrap();
    assert_eq!(plugin["dependencies"]["unplugin"], "3.4.0");
    assert_eq!(plugin["dependencies"]["utils"], "1.0.1");
    let utils: serde_json::Value = serde_json::from_str(&rewrites["utils/package.json"]).unwrap();
    assert_eq!(
        utils["dependencies"]["@hebilicious/cssforge-unplugin"],
        "^0.1.5"
    );
}

#[test]
fn versions_rewrites_internal_dependencies_preserving_format_and_workspace_protocols() {
    let updates = IndexMap::from([
        ("@scope/core".to_owned(), "1.2.0".to_owned()),
        ("@scope/utils".to_owned(), "2.0.0".to_owned()),
        ("@scope/peer".to_owned(), "3.1.0".to_owned()),
        ("@scope/opt".to_owned(), "0.5.1".to_owned()),
    ]);

    let pkg_before = r#"{
  "name": "@scope/cli",
  "version": "1.0.0",
  "dependencies": {
    "@scope/core": "^1.1.0",
    "@scope/utils": "workspace:*",
    "@scope/ws-caret": "workspace:^",
    "@scope/ws-tilde": "workspace:~",
    "external": "^4.0.0"
  },
  "peerDependencies": {
    "@scope/peer": ">=3.0.0"
  },
  "optionalDependencies": {
    "@scope/opt": "~0.5.0"
  }
}
"#;
    let pkg_after = rewrite_package_json_dependencies(pkg_before, &updates)
        .unwrap()
        .unwrap();
    let pkg_expected = r#"{
  "name": "@scope/cli",
  "version": "1.0.0",
  "dependencies": {
    "@scope/core": "^1.2.0",
    "@scope/utils": "workspace:*",
    "@scope/ws-caret": "workspace:^",
    "@scope/ws-tilde": "workspace:~",
    "external": "^4.0.0"
  },
  "peerDependencies": {
    "@scope/peer": ">=3.1.0"
  },
  "optionalDependencies": {
    "@scope/opt": "~0.5.1"
  }
}
"#;
    assert_eq!(pkg_after, pkg_expected);

    let cargo_updates = IndexMap::from([
        ("kazix-core".to_owned(), "0.2.0".to_owned()),
        ("kazix-util".to_owned(), "1.4.0".to_owned()),
    ]);
    let cargo_before = r#"# workspace header
[workspace.dependencies]
kazix-core = { path = "crates/kazix-core", version = "0.1.0" } # keep comment
serde = "1.0.0"

[dependencies]
kazix-core = "^0.1.0"
util = { package = "kazix-util", version = "~1.3.0" }
ws-dep = { workspace = true }
"#;
    let cargo_after = rewrite_cargo_toml_dependencies(cargo_before, &cargo_updates)
        .unwrap()
        .unwrap();
    let cargo_expected = r#"# workspace header
[workspace.dependencies]
kazix-core = { path = "crates/kazix-core", version = "0.2.0" } # keep comment
serde = "1.0.0"

[dependencies]
kazix-core = "^0.2.0"
util = { package = "kazix-util", version = "~1.4.0" }
ws-dep = { workspace = true }
"#;
    assert_eq!(cargo_after, cargo_expected);

    let jsr_before = r#"{
  "name": "@scope/cli",
  "version": "1.0.0",
  "imports": {
    "@scope/core": "jsr:@scope/core@^1.1.0",
    "lodash": "npm:lodash@^4.17.21"
  }
}
"#;
    let jsr_after = rewrite_jsr_json_dependencies(jsr_before, &updates)
        .unwrap()
        .unwrap();
    let jsr_expected = r#"{
  "name": "@scope/cli",
  "version": "1.0.0",
  "imports": {
    "@scope/core": "jsr:@scope/core@^1.2.0",
    "lodash": "npm:lodash@^4.17.21"
  }
}
"#;
    assert_eq!(jsr_after, jsr_expected);

    let cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
  }
}

release {
  mode = "deterministic"
}
"#,
    )
    .unwrap();
    let note = Note {
        name: "bump-core".into(),
        summary: "Add parser.".into(),
        details: None,
        kind: NoteKind::Feature,
        changes: [("core".to_owned(), BumpLevel::Minor)]
            .into_iter()
            .collect(),
        drops: vec![],
        release_as: Default::default(),
    };
    let computed = compute_deterministic_release(
        &cfg,
        |p| match p {
            "packages/core/package.json" => {
                Some("{\n  \"name\": \"@scope/core\",\n  \"version\": \"1.0.0\"\n}\n".to_owned())
            }
            "packages/cli/package.json" => Some(
                "{\n  \"name\": \"@scope/cli\",\n  \"version\": \"2.0.0\",\n  \"dependencies\": {\n    \"@scope/core\": \"^1.0.0\"\n  }\n}\n"
                    .to_owned(),
            ),
            _ => None,
        },
        &[note],
        "2026-12-10",
    )
    .unwrap();
    let cli_write = computed
        .changes
        .iter()
        .find(|c| c.path() == "packages/cli/package.json")
        .unwrap();
    let FileChange::Write { text, .. } = cli_write else {
        panic!("expected write for cli package.json");
    };
    assert!(text.contains("\"version\": \"2.0.1\""), "{text}");
    assert!(text.contains("\"@scope/core\": \"^1.1.0\""), "{text}");
    assert_eq!(rewrite_version_range("1.2", "1.2.3"), None);
    assert_eq!(rewrite_version_range("^1.2", "1.2.3"), None);
}

#[test]
fn versions_preserves_yaml_comments_indentation_quotes_and_siblings() {
    let before = "# Chart manifest — 日本語 🚀\n# version: 9.9.9\napiVersion: v2\nname: demo\nversion: 0.1.0 # chart version\nappVersion: \"1.2.3\" # quoted app ver\nmetadata:\n  other: { version: '0.0.1' }\n  release:\n    version: '2.3.4' # single-quoted\n";

    let plain = VersionFile::Yaml {
        path: "Chart.yaml".into(),
        key: "version".into(),
    };
    assert_eq!(read_version(&plain, before).unwrap(), "0.1.0");
    let after_plain = write_version(&plain, before, "0.2.0").unwrap();
    assert_eq!(
        after_plain,
        "# Chart manifest — 日本語 🚀\n# version: 9.9.9\napiVersion: v2\nname: demo\nversion: 0.2.0 # chart version\nappVersion: \"1.2.3\" # quoted app ver\nmetadata:\n  other: { version: '0.0.1' }\n  release:\n    version: '2.3.4' # single-quoted\n"
    );

    let double_quoted = VersionFile::Yaml {
        path: "Chart.yaml".into(),
        key: "appVersion".into(),
    };
    assert_eq!(read_version(&double_quoted, &after_plain).unwrap(), "1.2.3");
    let after_dq = write_version(&double_quoted, &after_plain, "1.3.0").unwrap();
    assert!(
        after_dq.contains("appVersion: \"1.3.0\" # quoted app ver\n"),
        "{after_dq}"
    );
    assert!(after_dq.contains("version: 0.2.0 # chart version\n"));

    let nested_single = VersionFile::Yaml {
        path: "Chart.yaml".into(),
        key: "metadata.release.version".into(),
    };
    assert_eq!(read_version(&nested_single, &after_dq).unwrap(), "2.3.4");
    let after_sq = write_version(&nested_single, &after_dq, "2.4.0").unwrap();
    assert!(
        after_sq.contains("    version: '2.4.0' # single-quoted\n"),
        "{after_sq}"
    );
    assert!(after_sq.contains("  other: { version: '0.0.1' }\n"));

    let flow = VersionFile::Yaml {
        path: "Chart.yaml".into(),
        key: "metadata.other.version".into(),
    };
    assert_eq!(read_version(&flow, &after_sq).unwrap(), "0.0.1");
    let after_flow = write_version(&flow, &after_sq, "0.0.2").unwrap();
    assert!(
        after_flow.contains("  other: { version: '0.0.2' }\n"),
        "{after_flow}"
    );

    let multi_doc = "version: 1.0.0\n---\nversion: 2.0.0\n";
    let err = read_version(
        &VersionFile::Yaml {
            path: "Chart.yaml".into(),
            key: "version".into(),
        },
        multi_doc,
    )
    .unwrap_err();
    assert!(err.contains("multi-document YAML"), "{err}");
}

#[test]
fn versions_preserves_xml_comments_attributes_and_nested_structure() {
    let pom = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- <version>0.0.0</version> -->
<project xmlns="http://maven.apache.org/POM/4.0.0"
         description="a > b">
  <parent>
    <groupId>com.example</groupId>
    <version>9.9.9</version>
  </parent>
  <artifactId>demo</artifactId>
  <version>1.2.3</version> <!-- project version -->
  <dependencies>
    <dependency>
      <artifactId>dep</artifactId>
      <version>4.5.6</version>
    </dependency>
  </dependencies>
</project>
"#;
    let pom_file = VersionFile::Xml {
        path: "pom.xml".into(),
        xpath: "/project/version".into(),
    };
    assert_eq!(read_version(&pom_file, pom).unwrap(), "1.2.3");
    let updated_pom = write_version(&pom_file, pom, "1.3.0").unwrap();
    assert_eq!(
        updated_pom,
        pom.replace("<version>1.2.3</version>", "<version>1.3.0</version>")
    );
    assert!(updated_pom.contains("<!-- <version>0.0.0</version> -->"));
    assert!(updated_pom.contains("<version>9.9.9</version>"));
    assert!(updated_pom.contains("<version>4.5.6</version>"));

    let csproj = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0</TargetFramework>
  </PropertyGroup>
  <PropertyGroup Condition="'$(Configuration)'=='Release'">
    <Version> 0.4.0 </Version>
  </PropertyGroup>
</Project>
"#;
    let csproj_file = VersionFile::Xml {
        path: "App.csproj".into(),
        xpath: "Project/PropertyGroup/Version".into(),
    };
    assert_eq!(read_version(&csproj_file, csproj).unwrap(), "0.4.0");
    let updated_csproj = write_version(&csproj_file, csproj, "0.5.0").unwrap();
    assert_eq!(
        updated_csproj,
        csproj.replace("<Version> 0.4.0 </Version>", "<Version> 0.5.0 </Version>")
    );

    let widget = r#"<?xml version="1.0"?>
<widget id="com.example.app" version='2.0.1' xmlns="http://www.w3.org/ns/widgets" />
"#;
    let attr_file = VersionFile::Xml {
        path: "config.xml".into(),
        xpath: "widget/@version".into(),
    };
    assert_eq!(read_version(&attr_file, widget).unwrap(), "2.0.1");
    let updated_widget = write_version(&attr_file, widget, "2.1.0").unwrap();
    assert_eq!(
        updated_widget,
        widget.replace("version='2.0.1'", "version='2.1.0'")
    );
}

#[test]
fn versions_tag_only_package_resolves_git_tags_and_skips_file_writes() {
    let dir = tempfile::tempdir().unwrap();
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    let pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["root"] = module.goModule(".")
  ["client"] = module.goModule("sdk/client")
}

release {
  mode = "deterministic"
}
"#;
    std::fs::write(dir.path().join("kazix.pkl"), pkl).unwrap();
    std::fs::create_dir_all(dir.path().join("sdk/client")).unwrap();
    std::fs::write(dir.path().join("go.mod"), "module example.com/root\n").unwrap();
    std::fs::write(
        dir.path().join("sdk/client/go.mod"),
        "module example.com/root/sdk/client\n",
    )
    .unwrap();

    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@example.com"]);
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "init"]);
    run_git(&["tag", "v1.2.0"]);
    run_git(&["tag", "v1.1.0"]);
    run_git(&["tag", "sdk/client/v0.3.1"]);

    let repo = Repository::open(dir.path()).unwrap();
    let cfg = repo.tree_config().unwrap();
    let tags = repo.reachable_tags("HEAD");

    let checked = check_versions_with_tags(&cfg, |p| repo.file_in_tree(p), &tags).unwrap();
    assert_eq!(checked["root"].as_deref(), Some("1.2.0"));
    assert_eq!(checked["client"].as_deref(), Some("0.3.1"));

    let notes = vec![
        Note {
            name: "feat-root".into(),
            summary: "Add root streaming.".into(),
            details: None,
            kind: NoteKind::Feature,
            changes: [("root".to_owned(), BumpLevel::Minor)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
        Note {
            name: "fix-client".into(),
            summary: "Fix retry timeout.".into(),
            details: None,
            kind: NoteKind::Fix,
            changes: [("client".to_owned(), BumpLevel::Patch)]
                .into_iter()
                .collect(),
            drops: vec![],
            release_as: Default::default(),
        },
    ];

    let opts = ReleasePlanOptions {
        tags: tags.clone(),
        ..Default::default()
    };
    let plan = plan_release_with(&cfg, |p| repo.file_in_tree(p), &notes, &opts).unwrap();
    assert!(plan.has_release);
    assert_eq!(plan.packages.len(), 2);
    assert_eq!(plan.packages[0].package, "root");
    assert_eq!(plan.packages[0].current_version, "1.2.0");
    assert_eq!(plan.packages[0].next_version, "1.3.0");
    assert_eq!(plan.packages[0].tag, "v1.3.0");
    assert_eq!(plan.packages[1].package, "client");
    assert_eq!(plan.packages[1].current_version, "0.3.1");
    assert_eq!(plan.packages[1].next_version, "0.3.2");
    assert_eq!(plan.packages[1].tag, "sdk/client/v0.3.2");

    let computed = compute_deterministic_release_full(
        &cfg,
        |p| repo.file_in_tree(p),
        &notes,
        "2026-12-10",
        &opts,
        &ChangelogMetadata::default(),
    )
    .unwrap();
    let written_paths: Vec<&str> = computed
        .changes
        .iter()
        .filter_map(|c| match c {
            FileChange::Write { path, .. } => Some(path.as_str()),
            FileChange::Remove { .. } => None,
        })
        .collect();
    assert_eq!(
        written_paths,
        vec!["CHANGELOG.md", "sdk/client/CHANGELOG.md"]
    );

    let FileChange::Write { text, .. } = &computed.changes[0] else {
        panic!("expected changelog write");
    };
    assert_eq!(latest_changelog_version(text).as_deref(), Some("1.3.0"));

    // Untracked/initial tag-only package with no git tags yet defaults to 0.0.0.
    let fresh_opts = ReleasePlanOptions::default();
    let fresh_plan =
        plan_release_with(&cfg, |p| repo.file_in_tree(p), &notes[..1], &fresh_opts).unwrap();
    assert_eq!(fresh_plan.packages[0].current_version, "0.0.0");
    assert_eq!(fresh_plan.packages[0].next_version, "0.1.0");
    assert_eq!(fresh_plan.packages[0].tag, "v0.1.0");
}

#[test]
fn cargo_package_preset_syncs_lockfile_when_present_and_skips_when_absent() {
    let pkl = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["with-lock"] = module.cargoPackage("crates/with-lock", "with-lock")
  ["without-lock"] = module.cargoPackage("crates/without-lock", "without-lock")
}

release {
  mode = "deterministic"
}
"#;
    let cfg = kazix_core::pkl::eval_pkl_source(pkl).unwrap();

    let mut files = std::collections::BTreeMap::from([
        (
            "crates/with-lock/Cargo.toml".to_owned(),
            "[package]\nname = \"with-lock\"\nversion = \"0.2.0\"\n".to_owned(),
        ),
        (
            "crates/with-lock/Cargo.lock".to_owned(),
            "[[package]]\nname = \"with-lock\"\nversion = \"0.2.0\"\n".to_owned(),
        ),
        (
            "crates/without-lock/Cargo.toml".to_owned(),
            "[package]\nname = \"without-lock\"\nversion = \"0.3.0\"\n".to_owned(),
        ),
    ]);

    let versions = kazix_core::versions::check_versions(&cfg, |p| files.get(p).cloned()).unwrap();
    assert_eq!(versions["with-lock"].as_deref(), Some("0.2.0"));
    assert_eq!(versions["without-lock"].as_deref(), Some("0.3.0"));

    files.insert(
        "crates/with-lock/Cargo.lock".to_owned(),
        "[[package]]\nname = \"with-lock\"\nversion = \"0.1.0\"\n".to_owned(),
    );
    let err = kazix_core::versions::check_versions(&cfg, |p| files.get(p).cloned()).unwrap_err();
    assert!(
        err.iter().any(|m| m.contains("version files disagree")),
        "expected disagreement error, got {err:?}"
    );

    files.insert(
        "crates/with-lock/Cargo.lock".to_owned(),
        "[[package]]\nname = \"with-lock\"\nversion = \"0.2.0\"\n".to_owned(),
    );
    let notes = vec![Note {
        name: "bump-both".into(),
        summary: "Bump both crates.".into(),
        details: None,
        kind: NoteKind::Fix,
        changes: IndexMap::from([
            ("with-lock".to_owned(), BumpLevel::Patch),
            ("without-lock".to_owned(), BumpLevel::Patch),
        ]),
        drops: Vec::new(),
        release_as: IndexMap::new(),
    }];
    let computed = compute_deterministic_release_full(
        &cfg,
        |p| files.get(p).cloned(),
        &notes,
        "2026-12-18",
        &ReleasePlanOptions::default(),
        &ChangelogMetadata::default(),
    )
    .unwrap();

    let by_path: std::collections::BTreeMap<&str, &str> = computed
        .changes
        .iter()
        .filter_map(|c| match c {
            FileChange::Write { path, text } => Some((path.as_str(), text.as_str())),
            FileChange::Remove { .. } => None,
        })
        .collect();
    assert!(by_path["crates/with-lock/Cargo.toml"].contains("version = \"0.2.1\""));
    assert!(by_path["crates/with-lock/Cargo.lock"].contains("version = \"0.2.1\""));
    assert!(by_path["crates/without-lock/Cargo.toml"].contains("version = \"0.3.1\""));
    assert!(!by_path.contains_key("crates/without-lock/Cargo.lock"));

    let all_optional_err = kazix_core::pkl::eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["broken"] {
    paths { "crates/broken/**" }
    version {
      bump = "release"
      files {
        new CargoLockVersionFile {
          path = "crates/broken/Cargo.lock"
          `package` = "broken"
          optional = true
        }
      }
    }
  }
}
"#,
    )
    .unwrap_err();
    assert!(
        all_optional_err.contains("at least one non-optional version file"),
        "expected non-optional error, got {all_optional_err}"
    );
}

#[test]
fn optional_lockfile_fails_loudly_when_present_but_unreadable_in_repository() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);

    let pkl_source = r#"
amends "kazix:/Kazix.pkl"

packages {
  ["crate-a"] = module.cargoPackage("crates/crate-a", "crate-a")
}
"#;
    std::fs::write(dir.path().join("kazix.pkl"), pkl_source).unwrap();
    let cfg = kazix_core::pkl::eval_pkl_source(pkl_source).unwrap();

    std::fs::create_dir_all(dir.path().join("crates/crate-a")).unwrap();
    std::fs::write(
        dir.path().join("crates/crate-a/Cargo.toml"),
        "[package]\nname = \"crate-a\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    let repo = kazix_core::repository::Repository::open(dir.path()).unwrap();
    assert!(repo.check_optional_version_files_readable(&cfg).is_ok());
    let rewritten_missing = repo
        .version_changes(&cfg, "crate-a", "0.2.0", &[])
        .unwrap();
    assert_eq!(rewritten_missing.len(), 1);
    assert_eq!(rewritten_missing[0].path(), "crates/crate-a/Cargo.toml");

    std::fs::write(
        dir.path().join("crates/crate-a/Cargo.lock"),
        [0xff, 0xfe, 0x00, 0x80],
    )
    .unwrap();

    let check_errs = repo
        .check_optional_version_files_readable(&cfg)
        .unwrap_err();
    assert!(
        check_errs
            .iter()
            .any(|e| e.contains("failed to read crates/crate-a/Cargo.lock")),
        "expected read failure, got {check_errs:?}"
    );

    let rewrite_errs = repo
        .version_changes(&cfg, "crate-a", "0.2.0", &[])
        .unwrap_err();
    assert!(
        rewrite_errs
            .iter()
            .any(|e| e.contains("failed to read crates/crate-a/Cargo.lock")),
        "expected rewrite read failure, got {rewrite_errs:?}"
    );
}

proptest! {
    #[test]
    fn versions_json_round_trip_preserves_formatting(
        major in 0u32..50,
        minor in 0u32..50,
        patch in 0u32..50,
        next_major in 0u32..50,
        next_minor in 0u32..50,
        next_patch in 0u32..50,
        indent in prop_oneof!["  ", "    ", "\t"]
    ) {
        let initial = format!("{major}.{minor}.{patch}");
        let next = format!("{next_major}.{next_minor}.{next_patch}");
        let file = VersionFile::Json { path: "package.json".into(), key: "nested.version".into() };
        let doc = format!("{{\n{indent}\"name\": \"pkg\",\n{indent}\"nested\": {{ \"version\": \"{initial}\" }},\n{indent}\"tail\": [1, 2, 3]\n}}\n");
        let rewritten = write_version(&file, &doc, &next).unwrap();
        prop_assert_eq!(read_version(&file, &rewritten).unwrap(), next.clone());
        let expected = format!("{{\n{indent}\"name\": \"pkg\",\n{indent}\"nested\": {{ \"version\": \"{next}\" }},\n{indent}\"tail\": [1, 2, 3]\n}}\n");
        prop_assert_eq!(rewritten, expected);
    }
}
