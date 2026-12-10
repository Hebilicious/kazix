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
fn rejects_duplicate_version_files_and_allows_distinct_targets_in_same_file() {
    let dup_json = r#"{
      "packages": {
        "cssforge": {
          "paths": ["packages/cssforge/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "json", "path": "packages/cssforge/package.json", "key": "version" },
              { "format": "json", "path": "packages/cssforge/package.json", "key": "version" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_json).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("packages/cssforge/package.json"),
        "{err}"
    );

    let dup_normalized_path = r#"{
      "packages": {
        "cssforge": {
          "paths": ["packages/cssforge/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "json", "path": "packages/cssforge/package.json", "key": "version" },
              { "format": "json", "path": "./packages/cssforge/package.json", "key": "version" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_normalized_path).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("packages/cssforge/package.json"),
        "{err}"
    );

    let dup_parent_path = r#"{
      "packages": {
        "core": {
          "paths": ["packages/core/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "json", "path": "packages/core/package.json", "key": "version" },
              { "format": "json", "path": "packages/../packages/core/package.json", "key": "version" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_parent_path).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("packages/core/package.json"),
        "{err}"
    );

    let dup_toml = r#"{
      "packages": {
        "core": {
          "paths": ["crates/core/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "toml", "path": "crates/core/Cargo.toml", "table": "package", "key": "version" },
              { "format": "toml", "path": "crates/core/Cargo.toml", "table": "package", "key": "version" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_toml).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("crates/core/Cargo.toml"),
        "{err}"
    );

    let dup_cargo_lock = r#"{
      "packages": {
        "core": {
          "paths": ["crates/core/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "cargo-lock", "path": "Cargo.lock", "package": "core" },
              { "format": "cargo-lock", "path": "Cargo.lock", "package": "core" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_cargo_lock).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("Cargo.lock"),
        "{err}"
    );

    let dup_pattern = r#"{
      "packages": {
        "core": {
          "paths": ["src/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "pattern", "path": "src/version.ts", "pattern": "V = \"(?<version>[^\"]+)\"" },
              { "format": "pattern", "path": "src/version.ts", "pattern": "V = \"(?<version>[^\"]+)\"" }
            ]
          }
        }
      }
    }"#;
    let err = parse_config(dup_pattern).unwrap_err();
    assert!(
        err.contains("duplicate") && err.contains("src/version.ts"),
        "{err}"
    );

    let distinct_targets = r#"{
      "packages": {
        "core": {
          "paths": ["packages/core/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "json", "path": "packages/core/package.json", "key": "version" },
              { "format": "json", "path": "packages/core/package.json", "key": "extra.version" },
              { "format": "cargo-lock", "path": "Cargo.lock", "package": "core-a" },
              { "format": "cargo-lock", "path": "Cargo.lock", "package": "core-b" },
              { "format": "yaml", "path": "Chart.yaml", "key": "version" },
              { "format": "yaml", "path": "Chart.yaml", "key": "appVersion" },
              { "format": "xml", "path": "pom.xml", "xpath": "project/version" },
              { "format": "xml", "path": "pom.xml", "xpath": "project/properties/revision" },
              { "format": "pattern", "path": "src/version.ts", "pattern": "A = \"(?<version>[^\"]+)\"" },
              { "format": "pattern", "path": "src/version.ts", "pattern": "B = \"(?<version>[^\"]+)\"" }
            ]
          }
        }
      }
    }"#;
    assert!(parse_config(distinct_targets).is_ok());

    let tag_only = r#"{
      "packages": {
        "go-sdk": {
          "paths": ["sdk/**"],
          "tag": "sdk/v{version}",
          "version": { "bump": "release", "files": [] }
        }
      }
    }"#;
    let parsed_tag_only = parse_config(tag_only).expect("empty version.files allowed for tag-only");
    assert!(parsed_tag_only.packages["go-sdk"].is_tag_only());
    assert!(parsed_tag_only.has_tag_only_packages());

    let dup_xml = r#"{
      "packages": {
        "svc": {
          "paths": ["svc/**"],
          "version": {
            "bump": "release",
            "files": [
              { "format": "xml", "path": "svc/pom.xml", "xpath": "/project/version" },
              { "format": "xml", "path": "svc/pom.xml", "xpath": "project/version" }
            ]
          }
        }
      }
    }"#;
    assert!(parse_config(dup_xml).unwrap_err().contains("duplicate"));

    let bad_xml_xpath = r#"{
      "packages": {
        "svc": {
          "paths": ["svc/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "xml", "path": "svc/pom.xml", "xpath": "@version" }]
          }
        }
      }
    }"#;
    assert!(parse_config(bad_xml_xpath).unwrap_err().contains("xpath"));

    let bad_yaml_key = r#"{
      "packages": {
        "chart": {
          "paths": ["chart/**"],
          "version": {
            "bump": "release",
            "files": [{ "format": "yaml", "path": "Chart.yaml", "key": "a..b" }]
          }
        }
      }
    }"#;
    assert!(parse_config(bad_yaml_key).unwrap_err().contains("yaml"));
}

#[test]
fn loads_kazix_pkl_and_refuses_retired_json_configs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pkl = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["sdk"] = module.jsrPackage(".")
}

release {
  mode = "deterministic"
  tag = "v{version}"
}

app {
  allowedRefs {
    "refs/heads/main"
  }
}
"#;
    std::fs::write(dir.path().join("kazix.pkl"), pkl).unwrap();
    let loaded = load_config_from_dir(dir.path()).expect("loads kazix.pkl natively");
    assert_eq!(
        loaded,
        parse_config(include_str!("fixtures/config/jsr-package.json")).unwrap()
    );

    std::fs::create_dir_all(dir.path().join(".kazix")).unwrap();
    std::fs::write(dir.path().join(".kazix/config.json"), "{}").unwrap();
    let snapshot_err = load_config_from_dir(dir.path()).unwrap_err();
    assert!(
        snapshot_err.contains(".kazix/config.json") && snapshot_err.contains("no longer supported"),
        "{snapshot_err}"
    );
    std::fs::remove_file(dir.path().join(".kazix/config.json")).unwrap();

    std::fs::write(dir.path().join("kazix.json"), "{}").unwrap();
    let json_err = load_config_from_dir(dir.path()).unwrap_err();
    assert!(
        json_err.contains("kazix.json") && json_err.contains("migrate to kazix.pkl"),
        "{json_err}"
    );

    std::fs::remove_file(dir.path().join("kazix.pkl")).unwrap();
    let json_only_err = load_config_from_dir(dir.path()).unwrap_err();
    assert!(
        json_only_err.contains("kazix.json") && json_only_err.contains("migrate to kazix.pkl"),
        "{json_only_err}"
    );
}
