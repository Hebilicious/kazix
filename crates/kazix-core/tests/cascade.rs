use indexmap::IndexMap;
use kazix_core::cascade::{DependencyUpdate, resolve_bumps, validate_dependency_graph};
use kazix_core::config::{BumpLevel, BumpTiming, Config, parse_config};
use kazix_core::pkl::eval_pkl_source;
use proptest::prelude::*;

fn workspace_config() -> Config {
    parse_config(
        r#"{
      "packages": {
        "core": {
          "paths": ["packages/core/**"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "packages/core/package.json", "key": "version" }] }
        },
        "mid": {
          "paths": ["packages/mid/**"],
          "dependsOn": ["core"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "packages/mid/package.json", "key": "version" }] }
        },
        "cli": {
          "paths": ["packages/cli/**"],
          "dependsOn": ["mid"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "packages/cli/package.json", "key": "version" }] }
        }
      }
    }"#,
    )
    .unwrap()
}

#[test]
fn cascade_propagates_patch_bumps_and_preserves_stronger_direct_bump() {
    let config = workspace_config();
    let base = IndexMap::from([
        ("core".into(), "1.0.0".into()),
        ("mid".into(), "2.0.0".into()),
        ("cli".into(), "3.0.0".into()),
    ]);
    let direct = IndexMap::from([
        ("core".into(), BumpLevel::Minor),
        ("cli".into(), BumpLevel::Major),
    ]);

    let plan = resolve_bumps(&config, &direct, Some(BumpTiming::Release), &base).unwrap();
    assert_eq!(plan.levels["core"], BumpLevel::Minor);
    assert_eq!(plan.levels["mid"], BumpLevel::Patch);
    assert_eq!(plan.levels["cli"], BumpLevel::Major);

    assert_eq!(plan.next_versions["core"], "1.1.0");
    assert_eq!(plan.next_versions["mid"], "2.0.1");
    assert_eq!(plan.next_versions["cli"], "4.0.0");

    assert_eq!(
        plan.updated_dependencies["mid"],
        vec![DependencyUpdate {
            package: "core".into(),
            version: "1.1.0".into(),
        }]
    );
    assert_eq!(
        plan.updated_dependencies["cli"],
        vec![DependencyUpdate {
            package: "mid".into(),
            version: "2.0.1".into(),
        }]
    );
}

#[test]
fn cascade_detects_dependency_cycles() {
    let cycle_config = parse_config(
        r#"{
      "packages": {
        "a": {
          "paths": ["a/**"],
          "dependsOn": ["b"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "a/package.json", "key": "version" }] }
        },
        "b": {
          "paths": ["b/**"],
          "dependsOn": ["c"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "b/package.json", "key": "version" }] }
        },
        "c": {
          "paths": ["c/**"],
          "dependsOn": ["a"],
          "version": { "bump": "release", "files": [{ "format": "json", "path": "c/package.json", "key": "version" }] }
        }
      }
    }"#,
    )
    .unwrap();

    let err = validate_dependency_graph(&cycle_config).unwrap_err();
    assert!(err.contains("cycle"), "{err}");
    assert!(err.contains("->"), "{err}");
}

#[test]
fn cascade_supports_global_and_per_package_patch_minor_and_none_levels() {
    let base = IndexMap::from([
        ("core".into(), "1.0.0".into()),
        ("mid".into(), "2.0.0".into()),
        ("cli".into(), "3.0.0".into()),
    ]);
    let direct = IndexMap::from([("core".into(), BumpLevel::Patch)]);

    let minor_global = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["mid"] = (module.npmPackage("packages/mid")) {
    dependsOn { "core" }
  }
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "mid" }
    cascadeBump = "patch"
  }
}

release {
  cascadeBump = "minor"
}
"#,
    )
    .unwrap();
    let plan = resolve_bumps(&minor_global, &direct, Some(BumpTiming::Release), &base).unwrap();
    assert_eq!(plan.levels["core"], BumpLevel::Patch);
    assert_eq!(plan.levels["mid"], BumpLevel::Minor);
    assert_eq!(plan.levels["cli"], BumpLevel::Patch);
    assert_eq!(plan.next_versions["mid"], "2.1.0");
    assert_eq!(plan.next_versions["cli"], "3.0.1");

    let none_mid = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["mid"] = (module.npmPackage("packages/mid")) {
    dependsOn { "core" }
    cascadeBump = "none"
  }
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "mid" }
  }
}
"#,
    )
    .unwrap();
    let plan_none = resolve_bumps(&none_mid, &direct, Some(BumpTiming::Release), &base).unwrap();
    assert_eq!(plan_none.next_versions["core"], "1.0.1");
    assert!(!plan_none.next_versions.contains_key("mid"));
    assert!(!plan_none.next_versions.contains_key("cli"));

    let global_none = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["mid"] = (module.npmPackage("packages/mid")) {
    dependsOn { "core" }
  }
  ["cli"] = (module.npmPackage("packages/cli")) {
    dependsOn { "core" }
    cascadeBump = "minor"
  }
}

release {
  cascadeBump = "none"
}
"#,
    )
    .unwrap();
    let plan_global_none =
        resolve_bumps(&global_none, &direct, Some(BumpTiming::Release), &base).unwrap();
    assert!(!plan_global_none.next_versions.contains_key("mid"));
    assert_eq!(plan_global_none.levels["cli"], BumpLevel::Minor);
    assert_eq!(plan_global_none.next_versions["cli"], "3.1.0");
}

proptest! {
    #[test]
    fn cascade_direct_bump_level_always_bounds_cascade_level(
        direct_core in prop_oneof![Just(None), Just(Some(BumpLevel::Patch)), Just(Some(BumpLevel::Minor)), Just(Some(BumpLevel::Major))],
        direct_mid in prop_oneof![Just(None), Just(Some(BumpLevel::Patch)), Just(Some(BumpLevel::Minor)), Just(Some(BumpLevel::Major))],
        direct_cli in prop_oneof![Just(None), Just(Some(BumpLevel::Patch)), Just(Some(BumpLevel::Minor)), Just(Some(BumpLevel::Major))],
    ) {
        let config = workspace_config();
        let base = IndexMap::from([
            ("core".into(), "1.0.0".into()),
            ("mid".into(), "2.0.0".into()),
            ("cli".into(), "3.0.0".into()),
        ]);
        let mut direct = IndexMap::new();
        if let Some(lvl) = direct_core { direct.insert("core".into(), lvl); }
        if let Some(lvl) = direct_mid { direct.insert("mid".into(), lvl); }
        if let Some(lvl) = direct_cli { direct.insert("cli".into(), lvl); }

        let plan = resolve_bumps(&config, &direct, Some(BumpTiming::Release), &base).unwrap();
        if let Some(lvl) = direct_core {
            prop_assert!(plan.levels.get("core").copied() >= Some(lvl));
            prop_assert!(plan.levels.get("mid").is_some());
            prop_assert!(plan.levels.get("cli").is_some());
        }
        if let Some(lvl) = direct_mid {
            prop_assert!(plan.levels.get("mid").copied() >= Some(lvl));
            prop_assert!(plan.levels.get("cli").is_some());
        }
        if let Some(lvl) = direct_cli {
            prop_assert!(plan.levels.get("cli").copied() >= Some(lvl));
        }
    }
}
