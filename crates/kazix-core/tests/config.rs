use kazix_core::config::{ReleaseMode, matches_glob, parse_config};
use kazix_core::config_loader::load_config_from_dir;

#[test]
fn parses_single_release_config_and_ownership() {
    let json = include_str!("fixtures/config/single-release.json");
    let config = parse_config(json).expect("valid single-release config");
    assert!(config.is_single_release());
    assert_eq!(config.effective_release_mode(None), ReleaseMode::Authored);
    assert_eq!(config.release_tag_for("app", "0.2.0"), "v0.2.0");
    assert_eq!(
        config.package_of("packages/solver/src/lib.rs"),
        Some("solver")
    );
    assert_eq!(
        config.package_of(".github/workflows/ci.yml"),
        Some("tooling")
    );
    assert_eq!(config.package_of("apps/web/src/main.ts"), Some("app"));
    assert!(config.is_kazix_file(".kazix/notes/add-foo.json"));
    assert!(config.is_kazix_file(".moon/tasks/traced-inputs/app.yml"));
    assert!(config.is_kazix_file("kazix.pkl"));
}

#[test]
fn parses_multi_package_config_with_dependencies_and_branch_check_policy() {
    let json = include_str!("fixtures/config/multi-package-npm.json");
    let config = parse_config(json).expect("valid multi-package config");
    assert!(!config.is_single_release());
    assert_eq!(
        config.effective_release_mode(Some("cli")),
        ReleaseMode::Deterministic
    );
    assert_eq!(config.release_tag_for("cli", "1.2.3"), "cli@1.2.3");
    assert_eq!(config.packages["cli"].depends_on, vec!["core"]);
    assert_eq!(config.branch_check.enabled, Some(true));
    assert!(config.branch_check.skip_unversioned_only);
    assert!(!config.branch_check.pr_comment);
    assert!(matches_glob(
        "renovate/lodash-4.x",
        &config.branch_check.skip_branches[0]
    ));
}

#[test]
fn rejects_invalid_configs() {
    let bad_release_pkg = r#"{
      "packages": { "tooling": { "paths": ["**"] } },
      "release": { "package": "tooling", "tag": "v{version}" }
    }"#;
    assert!(
        parse_config(bad_release_pkg)
            .unwrap_err()
            .contains("release.package")
    );

    let duplicate_lang = r#"{
      "packages": {
        "app": {
          "paths": ["**"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "package.json", "key": "version" }] }
        }
      },
      "release": {
        "package": "app",
        "tag": "v{version}",
        "languages": [{ "tag": "fr", "since": "0.1.0" }, { "tag": "fr", "since": "0.2.0" }]
      }
    }"#;
    assert!(parse_config(duplicate_lang).unwrap_err().contains("twice"));

    let unknown_dep = r#"{
      "packages": {
        "cli": {
          "paths": ["packages/cli/**"],
          "dependsOn": ["missing"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "packages/cli/package.json", "key": "version" }] }
        }
      }
    }"#;
    assert!(
        parse_config(unknown_dep)
            .unwrap_err()
            .contains("unknown package")
    );

    let bad_pattern = r#"{
      "packages": {
        "app": {
          "paths": ["**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "pattern", "path": "ver.ts", "pattern": "V = (?<ver>\\d+)" }]
          }
        }
      }
    }"#;
    assert!(
        parse_config(bad_pattern)
            .unwrap_err()
            .contains("(?<version>")
    );

    let unknown_field = r#"{
      "packages": {
        "app": {
          "paths": ["**"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "package.json", "key": "version" }] }
        }
      },
      "typoField": true
    }"#;
    assert!(
        parse_config(unknown_field)
            .unwrap_err()
            .contains("typoField")
    );
}

#[test]
fn loads_kazix_json_without_pkl_and_rejects_ambiguous_configs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let json = include_str!("fixtures/config/jsr-package.json");
    std::fs::write(dir.path().join("kazix.json"), json).unwrap();
    let loaded = load_config_from_dir(dir.path()).expect("loads kazix.json");
    assert_eq!(loaded, parse_config(json).unwrap());

    std::fs::write(dir.path().join("kazix.pkl"), "base = \"main\"\n").unwrap();
    let err = load_config_from_dir(dir.path()).unwrap_err();
    assert!(err.contains("both kazix.json and kazix.pkl"), "{err}");
}
