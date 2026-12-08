use std::path::PathBuf;

use kazix_core::config::parse_config;
use kazix_core::config_loader::{eval_pkl_file, load_config_from_dir};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn pkl_presets_evaluate_to_identical_configs_as_json() {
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
        let pkl_config = eval_pkl_file(&root.join(pkl_rel))
            .unwrap_or_else(|err| panic!("failed to evaluate {pkl_rel}: {err}"));
        let json_config = parse_config(expected_json)
            .unwrap_or_else(|err| panic!("failed to parse fixture for {pkl_rel}: {err}"));
        assert_eq!(pkl_config, json_config, "mismatch for {pkl_rel}");
    }
}

#[test]
fn loads_repo_root_kazix_pkl_via_directory_loader() {
    let dir = tempfile::tempdir().expect("tempdir");
    let schema_path = workspace_root().join("pkl/Kazix.pkl");
    let pkl_text = format!(
        "amends \"{}\"\n\npackages {{\n  [\"sdk\"] = module.jsrPackage(\".\")\n}}\n\nrelease {{\n  mode = \"deterministic\"\n  tag = \"v{{version}}\"\n}}\n\napp {{\n  allowedRefs {{\n    \"refs/heads/main\"\n  }}\n}}\n",
        schema_path.display()
    );
    std::fs::write(dir.path().join("kazix.pkl"), pkl_text).unwrap();
    let loaded = load_config_from_dir(dir.path()).expect("loads kazix.pkl via pkl eval");
    let expected = parse_config(include_str!("fixtures/config/jsr-package.json")).unwrap();
    assert_eq!(loaded, expected);
}
