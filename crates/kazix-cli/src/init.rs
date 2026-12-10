//! `kazix init`: scaffold `kazix.pkl`, starter GitHub Actions workflow, and optional repo-local skill.

use std::path::Path;

use kazix_core::config::{
    CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH, ReleaseMode,
    retired_json_config_error, retired_snapshot_config_error,
};
use kazix_core::file_commit::{FileChange, commit_files};
use kazix_core::pkl::eval_pkl_source;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const DEFAULT_BASE: &str = "origin/main";
const DEFAULT_WORKFLOW_PATH: &str = ".github/workflows/kazix-release.yml";

const SKILL_FILES: &[(&str, &str)] = &[
    (
        ".agents/skills/kazix/SKILL.md",
        include_str!("../../../skills/kazix/SKILL.md"),
    ),
    (
        ".agents/skills/kazix/references/authored-releases.md",
        include_str!("../../../skills/kazix/references/authored-releases.md"),
    ),
    (
        ".agents/skills/kazix/references/config-reference.md",
        include_str!("../../../skills/kazix/references/config-reference.md"),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum InitPreset {
    #[default]
    Auto,
    Npm,
    Jsr,
    Cargo,
    WebApp,
    Tooling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolvedPreset {
    Npm,
    Jsr,
    Cargo,
    CargoWorkspace,
    WebApp,
    Tooling,
}

impl ResolvedPreset {
    fn as_str(self) -> &'static str {
        match self {
            Self::Npm => "npm",
            Self::Jsr => "jsr",
            Self::Cargo => "cargo",
            Self::CargoWorkspace => "cargo-workspace",
            Self::WebApp => "web-app",
            Self::Tooling => "tooling",
        }
    }

    fn is_versioned(self) -> bool {
        !matches!(self, Self::Tooling)
    }
}

#[derive(Debug, Clone)]
pub struct InitOptions {
    pub preset: InitPreset,
    pub mode: ReleaseMode,
    pub package: Option<String>,
    pub base: Option<String>,
    pub skip_workflow: bool,
    pub install_skill: bool,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct InitOutput {
    pub preset: String,
    pub mode: String,
    pub package: String,
    pub created: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_path: Option<String>,
    pub skill_installed: bool,
}

struct DetectedManifest {
    preset: ResolvedPreset,
    package_key: String,
    crate_name: Option<String>,
}

pub fn run_init(root: &Path, options: InitOptions) -> Result<InitOutput, Vec<String>> {
    if root.join(CONFIG_JSON_PATH).is_file() {
        return Err(vec![retired_json_config_error(&root.display().to_string())]);
    }
    if root.join(CONFIG_SNAPSHOT_PATH).is_file() {
        return Err(vec![retired_snapshot_config_error(
            &root.display().to_string(),
        )]);
    }

    let base = options
        .base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BASE);

    let detected = detect_manifest(
        root,
        options.preset,
        options.mode,
        options.package.as_deref(),
    )?;
    let pkl_text = render_kazix_pkl(&detected, options.mode, base);

    eval_pkl_source(&pkl_text).map_err(|err| {
        vec![format!(
            "generated {CONFIG_PKL_PATH} failed validation: {err}"
        )]
    })?;

    let mut changes = vec![FileChange::Write {
        path: CONFIG_PKL_PATH.to_owned(),
        text: pkl_text,
    }];

    let workflow_path = if options.skip_workflow {
        None
    } else {
        let branch = base.strip_prefix("origin/").unwrap_or(base);
        changes.push(FileChange::Write {
            path: DEFAULT_WORKFLOW_PATH.to_owned(),
            text: render_release_workflow(options.mode, branch),
        });
        Some(DEFAULT_WORKFLOW_PATH.to_owned())
    };

    if options.install_skill {
        for &(rel_path, content) in SKILL_FILES {
            changes.push(FileChange::Write {
                path: rel_path.to_owned(),
                text: content.to_owned(),
            });
        }
    }

    if !options.force {
        let existing: Vec<String> = changes
            .iter()
            .filter(|change| root.join(change.path()).exists())
            .map(|change| {
                format!(
                    "{} already exists; pass --force to overwrite",
                    change.path()
                )
            })
            .collect();
        if !existing.is_empty() {
            return Err(existing);
        }
    }

    commit_files(root, &changes).map_err(|err| vec![err])?;

    let created = changes
        .iter()
        .map(|change| change.path().to_owned())
        .collect();

    Ok(InitOutput {
        preset: detected.preset.as_str().to_owned(),
        mode: match options.mode {
            ReleaseMode::Authored => "authored",
            ReleaseMode::Deterministic => "deterministic",
        }
        .to_owned(),
        package: detected.package_key,
        created,
        workflow_path,
        skill_installed: options.install_skill,
    })
}

fn detect_manifest(
    root: &Path,
    preset: InitPreset,
    mode: ReleaseMode,
    package_override: Option<&str>,
) -> Result<DetectedManifest, Vec<String>> {
    let custom_pkg = match package_override {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(vec!["--package must not be empty".to_owned()]);
            }
            Some(trimmed.to_owned())
        }
        None => None,
    };

    let dir_fallback = root
        .file_name()
        .and_then(|n| n.to_str())
        .map(sanitize_package_key)
        .filter(|s| !s.is_empty());

    let pkg_json_name = read_json_manifest_name(&root.join("package.json"), true);
    let jsr_json_name = read_json_manifest_name(&root.join("jsr.json"), true);
    let cargo_name = read_cargo_package_name(&root.join("Cargo.toml"));
    let has_cargo_lock = root.join("Cargo.lock").is_file();

    match preset {
        InitPreset::Auto => {
            if let Some(raw_name) = pkg_json_name {
                let resolved = if mode == ReleaseMode::Authored {
                    ResolvedPreset::WebApp
                } else {
                    ResolvedPreset::Npm
                };
                let key = custom_pkg.unwrap_or_else(|| {
                    let sanitized = sanitize_package_key(&raw_name);
                    if sanitized.is_empty() {
                        dir_fallback.unwrap_or_else(|| "app".to_owned())
                    } else {
                        sanitized
                    }
                });
                Ok(DetectedManifest {
                    preset: resolved,
                    package_key: key,
                    crate_name: None,
                })
            } else if let Some(raw_name) = jsr_json_name {
                let key = custom_pkg.unwrap_or_else(|| {
                    let sanitized = sanitize_package_key(&raw_name);
                    if sanitized.is_empty() {
                        dir_fallback.unwrap_or_else(|| "pkg".to_owned())
                    } else {
                        sanitized
                    }
                });
                Ok(DetectedManifest {
                    preset: ResolvedPreset::Jsr,
                    package_key: key,
                    crate_name: None,
                })
            } else if let Some(crate_name) = cargo_name {
                let key = custom_pkg.unwrap_or_else(|| sanitize_package_key(&crate_name));
                let resolved = if has_cargo_lock {
                    ResolvedPreset::CargoWorkspace
                } else {
                    ResolvedPreset::Cargo
                };
                Ok(DetectedManifest {
                    preset: resolved,
                    package_key: if key.is_empty() {
                        crate_name.clone()
                    } else {
                        key
                    },
                    crate_name: Some(crate_name),
                })
            } else {
                Ok(DetectedManifest {
                    preset: ResolvedPreset::Tooling,
                    package_key: custom_pkg.unwrap_or_else(|| "tooling".to_owned()),
                    crate_name: None,
                })
            }
        }
        InitPreset::Npm => {
            let inferred = pkg_json_name
                .or_else(|| read_json_manifest_name(&root.join("package.json"), false))
                .map(|n| sanitize_package_key(&n))
                .filter(|s| !s.is_empty());
            let key = custom_pkg
                .or(inferred)
                .or(dir_fallback)
                .unwrap_or_else(|| "pkg".to_owned());
            Ok(DetectedManifest {
                preset: ResolvedPreset::Npm,
                package_key: key,
                crate_name: None,
            })
        }
        InitPreset::WebApp => {
            let inferred = pkg_json_name
                .or_else(|| read_json_manifest_name(&root.join("package.json"), false))
                .map(|n| sanitize_package_key(&n))
                .filter(|s| !s.is_empty());
            let key = custom_pkg.or(inferred).unwrap_or_else(|| "app".to_owned());
            Ok(DetectedManifest {
                preset: ResolvedPreset::WebApp,
                package_key: key,
                crate_name: None,
            })
        }
        InitPreset::Jsr => {
            let inferred = jsr_json_name
                .or_else(|| read_json_manifest_name(&root.join("jsr.json"), false))
                .map(|n| sanitize_package_key(&n))
                .filter(|s| !s.is_empty());
            let key = custom_pkg
                .or(inferred)
                .or(dir_fallback)
                .unwrap_or_else(|| "pkg".to_owned());
            Ok(DetectedManifest {
                preset: ResolvedPreset::Jsr,
                package_key: key,
                crate_name: None,
            })
        }
        InitPreset::Cargo => {
            let crate_name = cargo_name
                .or_else(|| custom_pkg.clone())
                .or_else(|| dir_fallback.clone())
                .unwrap_or_else(|| "crate".to_owned());
            let key = custom_pkg.unwrap_or_else(|| sanitize_package_key(&crate_name));
            let resolved = if has_cargo_lock {
                ResolvedPreset::CargoWorkspace
            } else {
                ResolvedPreset::Cargo
            };
            Ok(DetectedManifest {
                preset: resolved,
                package_key: if key.is_empty() {
                    crate_name.clone()
                } else {
                    key
                },
                crate_name: Some(crate_name),
            })
        }
        InitPreset::Tooling => Ok(DetectedManifest {
            preset: ResolvedPreset::Tooling,
            package_key: custom_pkg.unwrap_or_else(|| "tooling".to_owned()),
            crate_name: None,
        }),
    }
}

fn read_json_manifest_name(path: &Path, require_version: bool) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    if require_version && value.get("version").and_then(|v| v.as_str()).is_none() {
        return None;
    }
    Some(
        value
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
    )
}

fn read_cargo_package_name(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let pkg = doc.get("package")?.as_table()?;
    let version_is_string = pkg
        .get("version")
        .and_then(|item| item.as_value())
        .and_then(|v| v.as_str())
        .is_some();
    if !version_is_string {
        return None;
    }
    let name = pkg
        .get("name")
        .and_then(|item| item.as_value())
        .and_then(|v| v.as_str())?;
    Some(name.to_owned())
}

fn sanitize_package_key(raw: &str) -> String {
    let unscoped = raw.rsplit_once('/').map_or(raw, |(_, tail)| tail);
    let mut out = String::with_capacity(unscoped.len());
    let mut prev_dash = false;
    for ch in unscoped.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn pkl_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

fn render_kazix_pkl(detected: &DetectedManifest, mode: ReleaseMode, base: &str) -> String {
    let schema_version = kazix_core::crate_version();
    let mut out = format!(
        "amends \"package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@{schema_version}#/Kazix.pkl\"\n\nbase = {}\n\npackages {{\n",
        pkl_string(base)
    );

    if detected.preset.is_versioned() {
        if detected.package_key != "tooling" {
            out.push_str(
                "  [\"tooling\"] = module.toolingPackage(new { \".github/**\"; \".agents/**\"; \"docs/**\"; \"*.md\" })\n",
            );
        }
        let key = pkl_string(&detected.package_key);
        match detected.preset {
            ResolvedPreset::Npm => {
                out.push_str(&format!("  [{key}] = module.npmPackage(\".\")\n"));
            }
            ResolvedPreset::Jsr => {
                out.push_str(&format!("  [{key}] = module.jsrPackage(\".\")\n"));
            }
            ResolvedPreset::Cargo => {
                let crate_name = detected
                    .crate_name
                    .as_deref()
                    .unwrap_or(&detected.package_key);
                out.push_str(&format!(
                    "  [{key}] = module.cargoPackage(\".\", {})\n",
                    pkl_string(crate_name)
                ));
            }
            ResolvedPreset::CargoWorkspace => {
                let crate_name = detected
                    .crate_name
                    .as_deref()
                    .unwrap_or(&detected.package_key);
                out.push_str(&format!(
                    "  [{key}] = module.cargoWorkspacePackage(\".\", {}, \"Cargo.lock\")\n",
                    pkl_string(crate_name)
                ));
            }
            ResolvedPreset::WebApp => {
                out.push_str(&format!("  [{key}] = module.webApp(\".\")\n"));
            }
            ResolvedPreset::Tooling => {}
        }
    } else {
        let key = pkl_string(&detected.package_key);
        out.push_str(&format!(
            "  [{key}] = module.toolingPackage(new {{ \"**\" }})\n"
        ));
    }

    out.push_str("}\n\nrelease {\n");
    match mode {
        ReleaseMode::Authored => {
            if detected.preset.is_versioned() {
                out.push_str(&format!(
                    "  `package` = {}\n",
                    pkl_string(&detected.package_key)
                ));
            }
            out.push_str("  mode = \"authored\"\n");
            out.push_str("  tag = \"v{version}\"\n");
        }
        ReleaseMode::Deterministic => {
            out.push_str("  mode = \"deterministic\"\n");
            out.push_str("  tag = \"v{version}\"\n");
        }
    }
    out.push_str("}\n\nbranchCheck {\n  enabled = true\n  skipUnversionedOnly = true\n}\n");
    out
}

fn render_release_workflow(mode: ReleaseMode, branch: &str) -> String {
    let version = kazix_core::crate_version();
    match mode {
        ReleaseMode::Deterministic => format!(
            r#"name: Kazix Release

on:
  push:
    branches:
      - {branch}

permissions:
  contents: write
  pull-requests: write
  id-token: write

jobs:
  release-pr:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: Hebilicious/kazix@v1
        with:
          version: "{version}"
          command: "ci release-pr"
          base: "{branch}"
          token: ${{{{ secrets.GITHUB_TOKEN }}}}
"#
        ),
        ReleaseMode::Authored => format!(
            r#"name: Kazix Release

on:
  push:
    branches:
      - {branch}

permissions:
  contents: write

jobs:
  github-release:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: Hebilicious/kazix@v1
        with:
          version: "{version}"
          command: "github release"
          token: ${{{{ secrets.GITHUB_TOKEN }}}}
"#
        ),
    }
}
