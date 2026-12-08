use std::collections::HashMap;

use kazix_core::config::{BumpLevel, VersionFile, parse_config};
use kazix_core::versions::{bumped_version, check_versions, read_version, write_version};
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
