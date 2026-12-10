use std::collections::BTreeMap;
use std::path::PathBuf;

use kazix_core::config::parse_config;
use kazix_core::pkl::{
    eval_pkl_path, eval_pkl_source, eval_pkl_source_with_files, prefetch_relative_pkl_imports,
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
        let pkl_config = eval_pkl_path(&root.join(pkl_rel))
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
        "pkl/rejected/missing-version-files.pkl",
        "pkl/rejected/invalid-language.pkl",
        "pkl/rejected/duplicate-version-file.pkl",
    ] {
        let err = eval_pkl_path(&root.join(rejected))
            .expect_err(&format!("expected {rejected} to fail Pkl type constraints"));
        assert!(!err.is_empty(), "empty error for {rejected}");
    }
}

#[test]
fn pklr_evaluates_real_repository_configs_in_memory_without_external_pkl() {
    let gommage = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/main"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["cli"] = (module.npmPackage("apps/cli")) {
    dependsOn { "core" }
  }
  ["tooling"] = module.toolingPackage(new Listing {
    ".github/**"
    "*.md"
  })
}

release {
  mode = "deterministic"
}

app {
  enabled = true
  webhookReleasePr = false
  oidcToken = true
  allowedWorkflows {
    ".github/workflows/release.yml"
  }
}
"#;
    let cfg = eval_pkl_source(gommage).expect("gommage kazix.pkl");
    assert_eq!(cfg.base, "origin/main");
    assert!(cfg.packages.contains_key("core"));
    assert_eq!(cfg.packages["cli"].depends_on, vec!["core"]);
    assert!(!cfg.app.webhook_release_pr);
    assert_eq!(
        cfg.app.allowed_workflows,
        vec![".github/workflows/release.yml"]
    );

    let cssforge = r##"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/main"

packages {
  ["cssforge"] = (module.npmPackage("packages/cssforge")) {
    version {
      bump = "release"
      files {
        new JsonVersionFile {
          path = "packages/cssforge/jsr.json"
          key = "version"
        }
        new PatternVersionFile {
          path = "packages/cssforge/src/version.ts"
          pattern = #"export const version = "(?<version>[^"]+)""#
        }
      }
    }
  }
  ["unplugin"] = (module.npmPackage("packages/unplugin")) {
    dependsOn { "cssforge" }
  }
  ["tooling"] = module.toolingPackage(new Listing { ".github/**" })
}

release {
  mode = "deterministic"
}

app {
  enabled = true
  webhookReleasePr = false
  oidcToken = true
  allowedWorkflows {
    ".github/workflows/release.yaml"
  }
}
"##;
    let cfg = eval_pkl_source(cssforge).expect("cssforge kazix.pkl");
    assert_eq!(
        cfg.packages["cssforge"]
            .version
            .as_ref()
            .unwrap()
            .files
            .len(),
        3
    );
    assert_eq!(cfg.packages["unplugin"].depends_on, vec!["cssforge"]);

    let vue_switch_match = r#"
amends "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@0.1.1#/Kazix.pkl"

base = "origin/main"

packages {
  ["vue-switch-match"] = module.npmPackage("packages/vue-switch-match")
  ["nuxt-switch-match"] = (module.npmPackage("packages/nuxt-switch-match")) {
    dependsOn { "vue-switch-match" }
  }
  ["tooling"] = module.toolingPackage(new Listing { ".github/**" })
}

release {
  mode = "deterministic"
}

app {
  enabled = true
  webhookReleasePr = false
  oidcToken = true
  allowedWorkflows {
    ".github/workflows/release.yaml"
  }
}
"#;
    let cfg = eval_pkl_source(vue_switch_match).expect("vue-switch-match kazix.pkl");
    assert_eq!(
        cfg.packages["nuxt-switch-match"].depends_on,
        vec!["vue-switch-match"]
    );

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
}

#[test]
fn pklr_evaluates_extra_version_files_and_explicit_replacement_without_duplicates() {
    let root = workspace_root();
    let cfg = eval_pkl_path(&root.join("pkl/examples/npm-extra-version-files.pkl"))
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
}
