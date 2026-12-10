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

#[test]
fn cascade_fixed_and_linked_version_groups_and_invalid_member_refusals() {
    let fixed_cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["sdk"] = module.npmPackage("packages/sdk")
  ["app"] = (module.npmPackage("packages/app")) {
    dependsOn { "sdk" }
  }
}

groups {
  ["npm"] {
    mode = "fixed"
    packages { "core"; "sdk" }
    tag = "npm/v{version}"
  }
}
"#,
    )
    .unwrap();
    let base = IndexMap::from([
        ("core".into(), "1.0.0".into()),
        ("sdk".into(), "1.2.0".into()),
        ("app".into(), "0.5.0".into()),
    ]);
    let direct = IndexMap::from([("core".into(), BumpLevel::Minor)]);
    let fixed_plan = resolve_bumps(&fixed_cfg, &direct, Some(BumpTiming::Release), &base).unwrap();
    assert_eq!(fixed_plan.levels["core"], BumpLevel::Minor);
    assert_eq!(fixed_plan.levels["sdk"], BumpLevel::Minor);
    assert_eq!(fixed_plan.next_versions["core"], "1.3.0");
    assert_eq!(fixed_plan.next_versions["sdk"], "1.3.0");
    assert_eq!(fixed_plan.levels["app"], BumpLevel::Patch);
    assert_eq!(fixed_plan.next_versions["app"], "0.5.1");

    let linked_cfg = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["a"] = module.npmPackage("packages/a")
  ["b"] = module.npmPackage("packages/b")
  ["c"] = module.npmPackage("packages/c")
}

groups {
  ["suite"] {
    mode = "linked"
    packages { "a"; "b"; "c" }
    tag = "suite/v{version}"
  }
}
"#,
    )
    .unwrap();
    let linked_base = IndexMap::from([
        ("a".into(), "1.0.0".into()),
        ("b".into(), "2.0.0".into()),
        ("c".into(), "1.0.0".into()),
    ]);
    let linked_direct = IndexMap::from([
        ("a".into(), BumpLevel::Patch),
        ("b".into(), BumpLevel::Minor),
    ]);
    let linked_plan = resolve_bumps(
        &linked_cfg,
        &linked_direct,
        Some(BumpTiming::Release),
        &linked_base,
    )
    .unwrap();
    assert_eq!(linked_plan.levels["a"], BumpLevel::Minor);
    assert_eq!(linked_plan.levels["b"], BumpLevel::Minor);
    assert_eq!(linked_plan.next_versions["a"], "1.1.0");
    assert_eq!(linked_plan.next_versions["b"], "2.1.0");
    assert!(!linked_plan.next_versions.contains_key("c"));

    let unknown_member = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

groups {
  ["npm"] {
    packages { "core"; "ghost" }
  }
}
"#,
    )
    .unwrap_err();
    assert!(
        unknown_member.contains("unknown package ghost"),
        "{unknown_member}"
    );

    let unversioned_member = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
  ["tooling"] = module.toolingPackage(new Listing { "scripts/**" })
}

groups {
  ["npm"] {
    packages { "core"; "tooling" }
  }
}
"#,
    )
    .unwrap_err();
    assert!(
        unversioned_member.contains("unversioned package tooling"),
        "{unversioned_member}"
    );

    let overlap = eval_pkl_source(
        r#"
amends "kazix:/Kazix.pkl"

packages {
  ["core"] = module.npmPackage("packages/core")
}

groups {
  ["g1"] { packages { "core" } }
  ["g2"] { packages { "core" } }
}
"#,
    )
    .unwrap_err();
    assert!(overlap.contains("more than one version group"), "{overlap}");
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
