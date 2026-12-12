use std::collections::BTreeMap;
use std::path::PathBuf;

use kazix_core::config::parse_config;
use kazix_core::pkl::{
    PklPrefetchError, eval_pkl_path, eval_pkl_path_in_root, eval_pkl_source,
    eval_pkl_source_with_files, prefetch_relative_pkl_imports,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn pklr_evaluates_all_example_presets_identically_to_canonical_fixtures() {
    let root = workspace_root();
    let cases = [
        (
            "pkl/examples/single-release.pkl",
            include_str!("fixtures/config/single-release.json"),
        ),
        (
            "pkl/examples/multi-package-npm.pkl",
            include_str!("fixtures/config/multi-package-npm.json"),
        ),
        (
            "pkl/examples/cargo-workspace.pkl",
            include_str!("fixtures/config/cargo-workspace.json"),
        ),
        (
            "pkl/examples/jsr-package.pkl",
            include_str!("fixtures/config/jsr-package.json"),
        ),
    ];

    for (pkl_rel, expected_json) in cases {
        let pkl_config = eval_pkl_path_in_root(&root, &root.join(pkl_rel))
            .unwrap_or_else(|err| panic!("failed to evaluate {pkl_rel}: {err}"));
        let json_config = parse_config(expected_json)
            .unwrap_or_else(|err| panic!("failed to parse fixture for {pkl_rel}: {err}"));
        assert_eq!(pkl_config, json_config, "mismatch for {pkl_rel}");
    }
}

#[test]
fn pklr_rejects_invalid_schema_constraints() {
    let root = workspace_root();
    for rejected in [
        "pkl/rejected/empty-package-paths.pkl",
        "pkl/rejected/invalid-language.pkl",
    ] {
        let err = eval_pkl_path_in_root(&root, &root.join(rejected))
            .expect_err(&format!("expected {rejected} to fail Pkl type constraints"));
        assert!(!err.is_empty(), "empty error for {rejected}");
    }
}

#[test]
fn pklr_evaluates_python_go_yaml_and_xml_examples() {
    let root = workspace_root();
    let py_cfg = eval_pkl_path_in_root(&root, &root.join("pkl/examples/python-package.pkl"))
        .expect("evaluate python-package.pkl");
    assert_eq!(py_cfg.packages["sdk"].paths, vec!["packages/sdk/**"]);
    assert_eq!(
        py_cfg.packages["sdk"].changelog.as_deref(),
        Some("packages/sdk/CHANGELOG.md")
    );
    assert_eq!(
        py_cfg.packages["sdk"].version.as_ref().unwrap().files,
        vec![kazix_core::config::VersionFile::Toml {
            path: "packages/sdk/pyproject.toml".into(),
            table: "project".into(),
            key: "version".into(),
        }]
    );
    assert_eq!(
        py_cfg.packages["legacy"].version.as_ref().unwrap().files,
        vec![kazix_core::config::VersionFile::Toml {
            path: "packages/legacy/pyproject.toml".into(),
            table: "tool.poetry".into(),
            key: "version".into(),
        }]
    );

    let go_cfg = eval_pkl_path_in_root(&root, &root.join("pkl/examples/go-module.pkl"))
        .expect("evaluate go-module.pkl");
    assert!(go_cfg.packages["root"].is_tag_only());
    assert_eq!(go_cfg.packages["root"].tag.as_deref(), Some("v{version}"));
    assert!(go_cfg.packages["client"].is_tag_only());
    assert_eq!(
        go_cfg.packages["client"].tag.as_deref(),
        Some("sdk/client/v{version}")
    );
    assert_eq!(
        go_cfg.packages["chart"].version.as_ref().unwrap().files,
        vec![kazix_core::config::VersionFile::Yaml {
            path: "charts/app/Chart.yaml".into(),
            key: "version".into(),
        }]
    );
    assert_eq!(
        go_cfg.packages["service"].version.as_ref().unwrap().files,
        vec![kazix_core::config::VersionFile::Xml {
            path: "services/api/pom.xml".into(),
            xpath: "project/version".into(),
        }]
    );

    let strategy_cfg = eval_pkl_path_in_root(
        &root,
        &root.join("pkl/examples/per-package-release-branches.pkl"),
    )
    .expect("evaluate per-package-release-branches.pkl");
    assert_eq!(
        strategy_cfg.release.pr_strategy,
        kazix_core::config::PrStrategy::PerPackage
    );
    assert_eq!(strategy_cfg.app.release_branches, vec!["main", "release/*"]);
    assert!(strategy_cfg.app.is_release_branch("main", "main"));
    assert!(strategy_cfg.app.is_release_branch("release/1.x", "main"));
    assert!(!strategy_cfg.app.is_release_branch("feat/topic", "main"));
}

#[test]
fn pklr_evaluates_real_repository_config_in_memory_without_external_pkl() {
    let bdo_bartering = r##"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/bartering"

packages {
  ["solver"] = (module.cargoWorkspacePackage("packages/rust-wasm-solver", "rust-wasm-solver", "packages/rust-wasm-solver/Cargo.lock")) {
    changelog = null
    paths {
      "packages/rust-wasm-solver/Cargo.lock"
    }
    version {
      bump = "branch"
      files {
        new PatternVersionFile {
          path = "apps/web/src/generated/solver-version.ts"
          pattern = #"SOLVER_RELEASE_VERSION = "(?<version>[^"]+)""#
        }
      }
    }
  }
  ["tooling"] = module.toolingPackage(new Listing { ".github/**"; "docs/**" })
  ["app"] = (module.webApp("apps/web")) {
    paths = new { "**" }
  }
}

derived {
  ".moon/tasks/traced-inputs/"
}

release {
  `package` = "app"
  tag = "v{version}"
  modules = "apps/web/ui/src/whats-new/releases"
  areas {
    "Route solver"
    "Map"
  }
}
"##;
    let cfg = eval_pkl_source(bdo_bartering).expect("bdo-bartering kazix.pkl");
    assert_eq!(cfg.base, "origin/bartering");
    assert_eq!(cfg.release.package.as_deref(), Some("app"));
    assert!(cfg.packages["solver"].changelog.is_none());
    assert_eq!(
        cfg.packages["solver"].version.as_ref().unwrap().files.len(),
        3
    );
}

#[test]
fn pklr_resolves_repo_relative_imports_and_kazix_scheme_in_memory() {
    let entry = r#"
amends "./config/base.pkl"
import "config/shared.pkl"

packages {
  ["core"] = module.npmPackage(shared.coreDir)
}
"#;
    let mut files = BTreeMap::new();
    files.insert(
        "config/base.pkl".to_owned(),
        r#"
amends "kazix:/Kazix.pkl"

release {
  mode = "deterministic"
}
"#
        .to_owned(),
    );
    files.insert(
        "config/shared.pkl".to_owned(),
        "coreDir = \"packages/core\"\n".to_owned(),
    );

    let cfg = eval_pkl_source_with_files(entry, files).expect("eval relative imports");
    assert_eq!(cfg.packages["core"].paths, vec!["packages/core/**"]);
    assert_eq!(
        cfg.release.mode,
        Some(kazix_core::config::ReleaseMode::Deterministic)
    );
}

#[tokio::test]
async fn prefetch_relative_imports_collects_transitive_modules() {
    let entry = r#"
amends "config/base.pkl"
packages { ["core"] = module.npmPackage("packages/core") }
"#;
    let remote_tree: BTreeMap<String, String> = BTreeMap::from([
        (
            "config/base.pkl".to_owned(),
            r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"
import "./defs.pkl"
base = defs.defaultBase
"#
            .to_owned(),
        ),
        (
            "config/defs.pkl".to_owned(),
            "defaultBase = \"origin/develop\"\n".to_owned(),
        ),
    ]);

    let prefetched = prefetch_relative_pkl_imports(entry, |path| {
        let found = remote_tree.get(&path).cloned();
        async move { Ok::<_, String>(found) }
    })
    .await
    .unwrap();

    let cfg = eval_pkl_source_with_files(entry, prefetched).expect("eval prefetched");
    assert_eq!(cfg.base, "origin/develop");
}

#[test]
fn pklr_denies_env_and_network_reads() {
    let env_attempt = r#"
amends "kazix:/Kazix.pkl"
base = read("env:PATH")
packages { ["core"] = module.npmPackage(".") }
"#;
    assert!(eval_pkl_source(env_attempt).is_err());

    let net_attempt = r#"
amends "https://example.com/evil.pkl"
packages { ["core"] = module.npmPackage(".") }
"#;
    assert!(eval_pkl_source(net_attempt).is_err());

    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("escape.pkl"), "secret = \"nope\"\n").unwrap();
    let repo_dir = dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let escape_entry = repo_dir.join("kazix.pkl");
    std::fs::write(
        &escape_entry,
        "amends \"kazix:/Kazix.pkl\"\nimport \"../escape.pkl\"\nbase = escape.secret\npackages { [\"core\"] = module.npmPackage(\".\") }\n",
    )
    .unwrap();
    assert!(eval_pkl_path(&escape_entry).is_err());

    #[cfg(unix)]
    {
        let link_path = repo_dir.join("symlink-escape.pkl");
        std::os::unix::fs::symlink(outside.path().join("escape.pkl"), &link_path).unwrap();
        let sym_entry = repo_dir.join("sym.pkl");
        std::fs::write(
            &sym_entry,
            "amends \"kazix:/Kazix.pkl\"\nimport \"./symlink-escape.pkl\"\nbase = symlink.secret\npackages { [\"core\"] = module.npmPackage(\".\") }\n",
        )
        .unwrap();
        assert!(eval_pkl_path(&sym_entry).is_err());
    }

    let mut too_many = String::from("amends \"kazix:/Kazix.pkl\"\n");
    for i in 0..65 {
        too_many.push_str(&format!("import \"mods/m{i}.pkl\"\n"));
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let prefetch_err = runtime
        .block_on(prefetch_relative_pkl_imports(&too_many, |_| async {
            Ok::<_, ()>(None)
        }))
        .unwrap_err();
    assert_eq!(prefetch_err, PklPrefetchError::LimitExceeded(64));
}

#[test]
fn pklr_evaluates_extra_version_files_and_explicit_replacement_without_duplicates() {
    let root = workspace_root();
    let cfg = eval_pkl_path_in_root(
        &root,
        &root.join("pkl/examples/npm-extra-version-files.pkl"),
    )
    .expect("evaluate npm-extra-version-files.pkl");
    let files = &cfg.packages["cssforge"].version.as_ref().unwrap().files;
    let paths: Vec<&str> = files.iter().map(|f| f.path()).collect();
    assert_eq!(
        paths,
        vec![
            "packages/cssforge/package.json",
            "packages/cssforge/jsr.json",
            "packages/cssforge/src/version.ts",
        ]
    );

    let replaced = r##"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["cssforge"] = (module.npmPackage("packages/cssforge")) {
    version {
      files = new {
        new JsonVersionFile {
          path = "packages/cssforge/package.json"
          key = "version"
        }
        new JsonVersionFile {
          path = "packages/cssforge/jsr.json"
          key = "version"
        }
      }
    }
  }
}
"##;
    let cfg = eval_pkl_source(replaced).expect("explicit version.files replacement");
    let paths: Vec<&str> = cfg.packages["cssforge"]
        .version
        .as_ref()
        .unwrap()
        .files
        .iter()
        .map(|f| f.path())
        .collect();
    assert_eq!(
        paths,
        vec![
            "packages/cssforge/package.json",
            "packages/cssforge/jsr.json",
        ]
    );

    let duplicated = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

packages {
  ["cssforge"] = (module.npmPackage("packages/cssforge")) {
    version {
      files {
        new JsonVersionFile {
          path = "packages/cssforge/package.json"
          key = "version"
        }
      }
    }
  }
}
"#;
    let err = eval_pkl_source(duplicated).expect_err("duplicate version file should fail");
    assert!(
        err.contains("duplicate version file entry") && err.contains("extraFiles"),
        "{err}"
    );
}

#[test]
fn publication_policies_and_baselines() {
    use kazix_core::config::Publish::*;
    let source = r#"amends "kazix:/Kazix.pkl"
packages { ["lib"] = (module.npmPackage("lib")) { publish = "tag" } }
groups { ["all"] { packages { "lib" }; tag = "all-{version}"; publish = "draft" } }
release { publish = "none" }
"#;
    let cfg = eval_pkl_source(source).unwrap();
    assert_eq!(cfg.default_publish(), None);
    assert_eq!(cfg.package_publish("lib").with_draft(true), Tag);
    assert_eq!(cfg.group_publish("all"), Draft);
    assert_eq!(None.with_draft(true), None);
    let legacy = source.replace("publish = \"none\"", "draft = true");
    assert_eq!(eval_pkl_source(&legacy).unwrap().default_publish(), Draft);
    assert_eq!(
        eval_pkl_source(&legacy.replace("true", "false"))
            .unwrap()
            .default_publish(),
        Release
    );
    assert!(eval_pkl_source(&source.replace("release {", "release { draft = false;")).is_err());
    assert!(eval_pkl_source(&source.replace("tag = \"all-{version}\";", "")).is_err());
    let missing = source
        .replace("\"tag\"", "\"none\"")
        .replace("\"draft\"", "\"none\"");
    assert!(eval_pkl_source(&missing.replace("npmPackage", "goModule")).is_err());
    assert!(
        eval_pkl_source(&missing.replace("release {", "release { source = \"commits\";")).is_err()
    );
}
