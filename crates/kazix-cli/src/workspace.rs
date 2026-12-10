//! `kazix workspace sync` and `kazix workspace check`: explicit workspace discovery and drift checks for pnpm, npm, yarn, and Cargo.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use kazix_core::config::{
    CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH, Config, VersionFile, matches_glob,
    retired_json_config_error, retired_snapshot_config_error,
};
use kazix_core::config_loader::load_config_from_dir;
use kazix_core::file_commit::{FileChange, commit_files};
use kazix_core::pkl::eval_pkl_source_with_reader;
use saphyr::{LoadableYamlNode, Yaml};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const WORKSPACE_START_MARKER: &str = "// kazix:workspace:start";
const WORKSPACE_END_MARKER: &str = "// kazix:workspace:end";
const DEFAULT_BASE: &str = "origin/main";

const SKIP_DIRS: &[&str] = &[
    ".git",
    ".kazix",
    ".tmp",
    ".wrangler",
    ".next",
    ".nuxt",
    "node_modules",
    "target",
    "dist",
    "build",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WorkspacePackageKind {
    Npm,
    Cargo,
    CargoWorkspace,
    CargoInherited,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredPackage {
    pub key: String,
    pub raw_name: String,
    pub kind: WorkspacePackageKind,
    pub dir: String,
    pub manifest_path: String,
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSyncOutput {
    pub path: String,
    pub sources: Vec<String>,
    pub packages: Vec<DiscoveredPackage>,
    pub changed: bool,
    pub dry_run: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCheckOutput {
    pub sources: Vec<String>,
    pub packages: Vec<DiscoveredPackage>,
    pub in_sync: bool,
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceSyncOptions {
    pub base: Option<String>,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ecosystem {
    Js,
    Cargo,
}

struct RawDiscovered {
    ecosystem: Ecosystem,
    raw_name: String,
    kind: WorkspacePackageKind,
    dir: String,
    manifest_path: String,
    raw_deps: Vec<String>,
}

struct DiscoveredWorkspace {
    sources: Vec<String>,
    packages: Vec<DiscoveredPackage>,
    has_js_workspace: bool,
    has_cargo_workspace: bool,
}

pub fn run_workspace_sync(
    root: &Path,
    options: WorkspaceSyncOptions,
) -> Result<WorkspaceSyncOutput, Vec<String>> {
    refuse_retired_json_configs(root)?;

    let workspace = discover_workspace(root)?;
    if workspace.sources.is_empty() {
        return Err(vec![
            "no workspace manifest (pnpm-workspace.yaml, package.json workspaces, or Cargo.toml [workspace]) found"
                .to_owned(),
        ]);
    }
    if workspace.packages.is_empty() {
        return Err(vec![format!(
            "workspace manifests ({}) matched no versioned packages",
            workspace.sources.join(", ")
        )]);
    }

    let pkl_path = root.join(CONFIG_PKL_PATH);
    let existing = std::fs::read_to_string(&pkl_path).ok();
    let base = options
        .base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_BASE);

    let updated = match existing.as_deref() {
        Some(current) => update_existing_kazix_pkl(root, current, &workspace)?,
        None => render_fresh_kazix_pkl(&workspace, base),
    };

    validate_pkl_in_root(root, &updated)?;

    let changed = existing.as_deref() != Some(updated.as_str());
    if !options.dry_run && changed {
        commit_files(
            root,
            &[FileChange::Write {
                path: CONFIG_PKL_PATH.to_owned(),
                text: updated,
            }],
        )
        .map_err(|err| vec![err])?;
    }

    Ok(WorkspaceSyncOutput {
        path: CONFIG_PKL_PATH.to_owned(),
        sources: workspace.sources,
        packages: workspace.packages,
        changed,
        dry_run: options.dry_run,
    })
}

pub fn run_workspace_check(root: &Path) -> Result<WorkspaceCheckOutput, Vec<String>> {
    refuse_retired_json_configs(root)?;

    let config = load_config_from_dir(root).map_err(|err| vec![err])?;
    let workspace = discover_workspace(root)?;
    if workspace.sources.is_empty() {
        return Err(vec![
            "no workspace manifest (pnpm-workspace.yaml, package.json workspaces, or Cargo.toml [workspace]) found"
                .to_owned(),
        ]);
    }

    let problems = workspace_drift_problems(root, &config, &workspace);
    if !problems.is_empty() {
        return Err(problems);
    }

    Ok(WorkspaceCheckOutput {
        sources: workspace.sources,
        packages: workspace.packages,
        in_sync: true,
    })
}

fn refuse_retired_json_configs(root: &Path) -> Result<(), Vec<String>> {
    if root.join(CONFIG_JSON_PATH).is_file() {
        return Err(vec![retired_json_config_error(&root.display().to_string())]);
    }
    if root.join(CONFIG_SNAPSHOT_PATH).is_file() {
        return Err(vec![retired_snapshot_config_error(
            &root.display().to_string(),
        )]);
    }
    Ok(())
}

fn discover_workspace(root: &Path) -> Result<DiscoveredWorkspace, Vec<String>> {
    let mut sources = Vec::new();
    let mut raw_packages = Vec::new();
    let mut has_js_workspace = false;
    let mut has_cargo_workspace = false;

    if let Some((source_name, patterns)) = read_js_workspace_patterns(root)? {
        has_js_workspace = true;
        sources.push(source_name);
        raw_packages.extend(discover_js_packages(root, &patterns)?);
    }

    if let Some(cargo_ws) = read_cargo_workspace(root)? {
        has_cargo_workspace = true;
        sources.push("Cargo.toml".to_owned());
        raw_packages.extend(discover_cargo_packages(root, &cargo_ws)?);
    }

    let packages = finalize_packages(raw_packages);
    Ok(DiscoveredWorkspace {
        sources,
        packages,
        has_js_workspace,
        has_cargo_workspace,
    })
}

fn read_js_workspace_patterns(root: &Path) -> Result<Option<(String, Vec<String>)>, Vec<String>> {
    let pnpm_path = root.join("pnpm-workspace.yaml");
    if pnpm_path.is_file() {
        let text = std::fs::read_to_string(&pnpm_path)
            .map_err(|err| vec![format!("failed to read pnpm-workspace.yaml: {err}")])?;
        let docs = Yaml::load_from_str(&text)
            .map_err(|err| vec![format!("invalid pnpm-workspace.yaml: {err}")])?;
        if let Some(doc) = docs.first()
            && let Some(mapping) = doc.as_mapping()
        {
            for (key, value) in mapping {
                if key.as_str() == Some("packages")
                    && let Some(seq) = value.as_sequence()
                {
                    let patterns: Vec<String> = seq
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_owned))
                        .filter(|p| !p.trim().is_empty())
                        .collect();
                    return Ok(Some(("pnpm-workspace.yaml".to_owned(), patterns)));
                }
            }
        }
        return Ok(Some(("pnpm-workspace.yaml".to_owned(), Vec::new())));
    }

    let pkg_json_path = root.join("package.json");
    if pkg_json_path.is_file() {
        let text = std::fs::read_to_string(&pkg_json_path)
            .map_err(|err| vec![format!("failed to read package.json: {err}")])?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| vec![format!("invalid package.json: {err}")])?;
        if let Some(workspaces) = value.get("workspaces") {
            let arr = if let Some(list) = workspaces.as_array() {
                Some(list)
            } else {
                workspaces.get("packages").and_then(|p| p.as_array())
            };
            if let Some(list) = arr {
                let patterns: Vec<String> = list
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .filter(|p| !p.trim().is_empty())
                    .collect();
                return Ok(Some(("package.json".to_owned(), patterns)));
            }
        }
    }

    Ok(None)
}

fn discover_js_packages(
    root: &Path,
    patterns: &[String],
) -> Result<Vec<RawDiscovered>, Vec<String>> {
    let mut includes = Vec::new();
    let mut excludes = Vec::new();
    for raw in patterns {
        let trimmed = raw.trim();
        if let Some(neg) = trimmed.strip_prefix('!') {
            excludes.push(normalize_pattern(neg));
        } else {
            includes.push(normalize_pattern(trimmed));
        }
    }
    if includes.is_empty() {
        return Ok(Vec::new());
    }

    let dirs = collect_matching_dirs(root, &includes, &excludes)?;
    let mut out = Vec::new();
    for dir in dirs {
        let manifest_rel = join_rel(&dir, "package.json");
        let manifest_abs = root.join(&manifest_rel);
        if !manifest_abs.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest_abs)
            .map_err(|err| vec![format!("failed to read {manifest_rel}: {err}")])?;
        let value: serde_json::Value = serde_json::from_str(&text)
            .map_err(|err| vec![format!("invalid {manifest_rel}: {err}")])?;
        let Some(name) = value
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let has_version = value
            .get("version")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty());
        if !has_version {
            continue;
        }

        let mut raw_deps = BTreeSet::new();
        for section in ["dependencies", "optionalDependencies", "peerDependencies"] {
            if let Some(obj) = value.get(section).and_then(|v| v.as_object()) {
                for dep_name in obj.keys() {
                    raw_deps.insert(dep_name.clone());
                }
            }
        }

        out.push(RawDiscovered {
            ecosystem: Ecosystem::Js,
            raw_name: name.to_owned(),
            kind: WorkspacePackageKind::Npm,
            dir,
            manifest_path: manifest_rel,
            raw_deps: raw_deps.into_iter().collect(),
        });
    }
    Ok(out)
}

struct CargoWorkspaceSpec {
    members: Vec<String>,
    excludes: Vec<String>,
    has_root_package: bool,
    has_workspace_version: bool,
    has_lockfile: bool,
    workspace_dep_renames: BTreeMap<String, String>,
}

fn read_cargo_workspace(root: &Path) -> Result<Option<CargoWorkspaceSpec>, Vec<String>> {
    let cargo_path = root.join("Cargo.toml");
    if !cargo_path.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&cargo_path)
        .map_err(|err| vec![format!("failed to read Cargo.toml: {err}")])?;
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| vec![format!("invalid Cargo.toml: {err}")])?;
    let Some(ws) = doc.get("workspace").and_then(|i| i.as_table()) else {
        return Ok(None);
    };

    let members = toml_string_array(ws.get("members"));
    let excludes = toml_string_array(ws.get("exclude"));
    let has_root_package = doc.get("package").and_then(|i| i.as_table()).is_some();
    let has_workspace_version = ws
        .get("package")
        .and_then(|i| i.as_table())
        .and_then(|pkg| pkg.get("version"))
        .and_then(|v| v.as_value())
        .and_then(|v| v.as_str())
        .is_some();

    let mut workspace_dep_renames = BTreeMap::new();
    if let Some(deps) = ws.get("dependencies").and_then(|i| i.as_table()) {
        for (dep_key, item) in deps.iter() {
            if let Some(real_pkg) = toml_dep_package_name(item) {
                workspace_dep_renames.insert(dep_key.to_owned(), real_pkg);
            }
        }
    }

    Ok(Some(CargoWorkspaceSpec {
        members,
        excludes,
        has_root_package,
        has_workspace_version,
        has_lockfile: root.join("Cargo.lock").is_file(),
        workspace_dep_renames,
    }))
}

fn discover_cargo_packages(
    root: &Path,
    spec: &CargoWorkspaceSpec,
) -> Result<Vec<RawDiscovered>, Vec<String>> {
    let includes: Vec<String> = spec.members.iter().map(|p| normalize_pattern(p)).collect();
    let excludes: Vec<String> = spec.excludes.iter().map(|p| normalize_pattern(p)).collect();

    let mut dirs = BTreeSet::new();
    if !includes.is_empty() {
        for dir in collect_matching_dirs(root, &includes, &excludes)? {
            dirs.insert(dir);
        }
    }
    if spec.has_root_package {
        dirs.insert(".".to_owned());
    }

    let mut out = Vec::new();
    for dir in dirs {
        let manifest_rel = join_rel(&dir, "Cargo.toml");
        let manifest_abs = root.join(&manifest_rel);
        if !manifest_abs.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&manifest_abs)
            .map_err(|err| vec![format!("failed to read {manifest_rel}: {err}")])?;
        let doc = text
            .parse::<toml_edit::DocumentMut>()
            .map_err(|err| vec![format!("invalid {manifest_rel}: {err}")])?;
        let Some(pkg) = doc.get("package").and_then(|i| i.as_table()) else {
            continue;
        };
        let Some(crate_name) = pkg
            .get("name")
            .and_then(|i| i.as_value())
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        let kind = match pkg.get("version") {
            Some(item) if item.as_value().and_then(|v| v.as_str()).is_some() => {
                if spec.has_lockfile {
                    WorkspacePackageKind::CargoWorkspace
                } else {
                    WorkspacePackageKind::Cargo
                }
            }
            Some(item) if is_workspace_inherited(item) && spec.has_workspace_version => {
                WorkspacePackageKind::CargoInherited
            }
            _ => continue,
        };

        let raw_deps = collect_cargo_deps(&doc, &spec.workspace_dep_renames);
        out.push(RawDiscovered {
            ecosystem: Ecosystem::Cargo,
            raw_name: crate_name.to_owned(),
            kind,
            dir,
            manifest_path: manifest_rel,
            raw_deps,
        });
    }
    Ok(out)
}

fn is_workspace_inherited(item: &toml_edit::Item) -> bool {
    if let Some(table) = item.as_table() {
        return table
            .get("workspace")
            .and_then(|i| i.as_value())
            .and_then(|v| v.as_bool())
            == Some(true);
    }
    if let Some(inline) = item.as_value().and_then(|v| v.as_inline_table()) {
        return inline.get("workspace").and_then(|v| v.as_bool()) == Some(true);
    }
    false
}

fn toml_dep_package_name(item: &toml_edit::Item) -> Option<String> {
    if let Some(table) = item.as_table() {
        return table
            .get("package")
            .and_then(|i| i.as_value())
            .and_then(|v| v.as_str())
            .map(str::to_owned);
    }
    if let Some(inline) = item.as_value().and_then(|v| v.as_inline_table()) {
        return inline
            .get("package")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
    }
    None
}

fn collect_cargo_deps(
    doc: &toml_edit::DocumentMut,
    workspace_dep_renames: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut deps = BTreeSet::new();
    let mut extract = |table: &toml_edit::Table| {
        for (dep_key, item) in table.iter() {
            let resolved = toml_dep_package_name(item)
                .or_else(|| {
                    if is_workspace_inherited(item) {
                        workspace_dep_renames.get(dep_key).cloned()
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| dep_key.to_owned());
            deps.insert(resolved);
        }
    };

    for section in ["dependencies", "build-dependencies"] {
        if let Some(table) = doc.get(section).and_then(|i| i.as_table()) {
            extract(table);
        }
    }
    if let Some(targets) = doc.get("target").and_then(|i| i.as_table()) {
        for (_, target_item) in targets.iter() {
            if let Some(target_table) = target_item.as_table() {
                for section in ["dependencies", "build-dependencies"] {
                    if let Some(table) = target_table.get(section).and_then(|i| i.as_table()) {
                        extract(table);
                    }
                }
            }
        }
    }
    deps.into_iter().collect()
}

fn toml_string_array(item: Option<&toml_edit::Item>) -> Vec<String> {
    let Some(arr) = item.and_then(|i| i.as_value()).and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .filter(|s| !s.trim().is_empty())
        .collect()
}

fn normalize_pattern(raw: &str) -> String {
    let mut cleaned = raw.trim().replace('\\', "/");
    while let Some(rest) = cleaned.strip_prefix("./") {
        cleaned = rest.to_owned();
    }
    while cleaned.ends_with('/') && cleaned.len() > 1 {
        cleaned.pop();
    }
    cleaned
}

fn collect_matching_dirs(
    root: &Path,
    includes: &[String],
    excludes: &[String],
) -> Result<Vec<String>, Vec<String>> {
    let mut all_dirs = Vec::new();
    walk_dirs(root, root, &mut all_dirs)?;

    let mut matched = Vec::new();
    for rel in all_dirs {
        let is_included = includes.iter().any(|pat| dir_matches_pattern(&rel, pat));
        if !is_included {
            continue;
        }
        let is_excluded = excludes.iter().any(|pat| dir_matches_pattern(&rel, pat));
        if !is_excluded {
            matched.push(rel);
        }
    }
    matched.sort();
    matched.dedup();
    Ok(matched)
}

fn dir_matches_pattern(dir: &str, pattern: &str) -> bool {
    if pattern == "." {
        return dir == ".";
    }
    if dir == "." {
        return false;
    }
    if matches_glob(dir, pattern) {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix("/**") {
        return dir == prefix || dir.starts_with(&format!("{prefix}/"));
    }
    false
}

fn walk_dirs(root: &Path, current: &Path, out: &mut Vec<String>) -> Result<(), Vec<String>> {
    let entries = std::fs::read_dir(current)
        .map_err(|err| vec![format!("failed to read {}: {err}", current.display())])?;
    for entry in entries {
        let entry = entry.map_err(|err| vec![format!("failed to read directory entry: {err}")])?;
        let file_type = entry.file_type().map_err(|err| {
            vec![format!(
                "failed to inspect {}: {err}",
                entry.path().display()
            )]
        })?;
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if SKIP_DIRS.contains(&name_str) {
            continue;
        }
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        out.push(rel);
        walk_dirs(root, &path, out)?;
    }
    Ok(())
}

fn join_rel(dir: &str, file: &str) -> String {
    if dir == "." || dir.is_empty() {
        file.to_owned()
    } else {
        format!("{dir}/{file}")
    }
}

fn sanitize_key(raw: &str, strip_scope: bool) -> String {
    let source = if strip_scope {
        raw.rsplit_once('/').map_or(raw, |(_, tail)| tail)
    } else {
        raw.trim_start_matches('@')
    };
    let mut out = String::with_capacity(source.len());
    let mut prev_dash = false;
    for ch in source.chars() {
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

fn finalize_packages(raws: Vec<RawDiscovered>) -> Vec<DiscoveredPackage> {
    let mut base_counts: BTreeMap<String, usize> = BTreeMap::new();
    for raw in &raws {
        let base = sanitize_key(&raw.raw_name, true);
        *base_counts.entry(base).or_default() += 1;
    }

    let mut assigned_keys: Vec<String> = Vec::with_capacity(raws.len());
    let mut used = BTreeSet::new();
    for raw in &raws {
        let short = sanitize_key(&raw.raw_name, true);
        let candidate = if !short.is_empty() && base_counts.get(&short).copied().unwrap_or(0) == 1 {
            short
        } else {
            let scoped = sanitize_key(&raw.raw_name, false);
            if !scoped.is_empty() && !used.contains(&scoped) {
                scoped
            } else {
                sanitize_key(&raw.dir, false)
            }
        };
        let mut final_key = if candidate.is_empty() {
            "pkg".to_owned()
        } else {
            candidate
        };
        if used.contains(&final_key) {
            let suffix = sanitize_key(&raw.dir, false);
            final_key = format!("{final_key}-{suffix}");
        }
        used.insert(final_key.clone());
        assigned_keys.push(final_key);
    }

    let mut js_name_to_key = BTreeMap::new();
    let mut cargo_name_to_key = BTreeMap::new();
    for (raw, key) in raws.iter().zip(assigned_keys.iter()) {
        match raw.ecosystem {
            Ecosystem::Js => {
                js_name_to_key.insert(raw.raw_name.clone(), key.clone());
            }
            Ecosystem::Cargo => {
                cargo_name_to_key.insert(raw.raw_name.clone(), key.clone());
            }
        }
    }

    let mut by_key: BTreeMap<String, DiscoveredPackage> = BTreeMap::new();
    for (raw, key) in raws.into_iter().zip(assigned_keys) {
        let lookup = match raw.ecosystem {
            Ecosystem::Js => &js_name_to_key,
            Ecosystem::Cargo => &cargo_name_to_key,
        };
        let mut depends_on: BTreeSet<String> = BTreeSet::new();
        for dep in raw.raw_deps {
            if let Some(dep_key) = lookup.get(&dep)
                && dep_key != &key
            {
                depends_on.insert(dep_key.clone());
            }
        }
        by_key.insert(
            key.clone(),
            DiscoveredPackage {
                key,
                raw_name: raw.raw_name,
                kind: raw.kind,
                dir: raw.dir,
                manifest_path: raw.manifest_path,
                depends_on: depends_on.into_iter().collect(),
            },
        );
    }

    toposort_packages(by_key)
}

fn toposort_packages(by_key: BTreeMap<String, DiscoveredPackage>) -> Vec<DiscoveredPackage> {
    let mut indegree: BTreeMap<String, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();

    for (key, pkg) in &by_key {
        indegree.insert(key.clone(), pkg.depends_on.len());
        for dep in &pkg.depends_on {
            dependents.entry(dep.clone()).or_default().push(key.clone());
        }
    }

    let mut ready: BTreeSet<String> = indegree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(k, _)| k.clone())
        .collect();

    let mut ordered = Vec::with_capacity(by_key.len());
    let mut emitted = BTreeSet::new();

    while let Some(key) = ready.pop_first() {
        emitted.insert(key.clone());
        if let Some(pkg) = by_key.get(&key) {
            ordered.push(pkg.clone());
        }
        if let Some(children) = dependents.get(&key) {
            for child in children {
                if let Some(deg) = indegree.get_mut(child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        ready.insert(child.clone());
                    }
                }
            }
        }
    }

    for (key, pkg) in by_key {
        if !emitted.contains(&key) {
            ordered.push(pkg);
        }
    }

    ordered
}

fn workspace_drift_problems(
    root: &Path,
    config: &Config,
    workspace: &DiscoveredWorkspace,
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut config_by_manifest: BTreeMap<String, String> = BTreeMap::new();
    let mut matched_config_keys: BTreeSet<String> = BTreeSet::new();

    for (cfg_key, pkg_cfg) in &config.packages {
        if let Some(manifest) = configured_manifest_path(pkg_cfg) {
            config_by_manifest.insert(manifest, cfg_key.clone());
        }
    }

    let mut ws_key_to_cfg_key: BTreeMap<&str, String> = BTreeMap::new();
    let mut discovered_manifests: BTreeSet<&str> = BTreeSet::new();

    for ws_pkg in &workspace.packages {
        discovered_manifests.insert(ws_pkg.manifest_path.as_str());
        if let Some(cfg_key) = config_by_manifest.get(&ws_pkg.manifest_path) {
            ws_key_to_cfg_key.insert(ws_pkg.key.as_str(), cfg_key.clone());
            matched_config_keys.insert(cfg_key.clone());
        } else {
            problems.push(format!(
                "workspace package `{}` ({}) is missing from {CONFIG_PKL_PATH}: run kazix workspace sync",
                ws_pkg.key, ws_pkg.dir
            ));
        }
    }

    for (cfg_key, pkg_cfg) in &config.packages {
        if matched_config_keys.contains(cfg_key) {
            continue;
        }
        let Some(manifest) = configured_manifest_path(pkg_cfg) else {
            continue;
        };
        if discovered_manifests.contains(manifest.as_str()) {
            continue;
        }
        let is_js_manifest = manifest == "package.json" || manifest.ends_with("/package.json");
        let is_cargo_manifest = manifest == "Cargo.toml" || manifest.ends_with("/Cargo.toml");
        let belongs_to_active_ws = (workspace.has_js_workspace && is_js_manifest)
            || (workspace.has_cargo_workspace && is_cargo_manifest);
        if belongs_to_active_ws || !root.join(&manifest).is_file() {
            problems.push(format!(
                "{CONFIG_PKL_PATH} configures `{cfg_key}` ({manifest}), which is not a current workspace member: run kazix workspace sync"
            ));
        }
    }

    for ws_pkg in &workspace.packages {
        let Some(cfg_key) = ws_key_to_cfg_key.get(ws_pkg.key.as_str()) else {
            continue;
        };
        let cfg_pkg = &config.packages[cfg_key];
        let expected_deps: BTreeSet<String> = ws_pkg
            .depends_on
            .iter()
            .filter_map(|dep| ws_key_to_cfg_key.get(dep.as_str()).cloned())
            .collect();
        let actual_ws_deps: BTreeSet<String> = cfg_pkg
            .depends_on
            .iter()
            .filter(|dep| matched_config_keys.contains(dep.as_str()))
            .cloned()
            .collect();

        for missing in expected_deps.difference(&actual_ws_deps) {
            problems.push(format!(
                "packages.{cfg_key}.dependsOn is missing workspace dependency `{missing}`: run kazix workspace sync"
            ));
        }
        for stale in actual_ws_deps.difference(&expected_deps) {
            problems.push(format!(
                "packages.{cfg_key}.dependsOn lists `{stale}`, which is no longer a workspace dependency: run kazix workspace sync"
            ));
        }
    }

    problems
}

fn configured_manifest_path(pkg: &kazix_core::config::PackageConfig) -> Option<String> {
    let version = pkg.version.as_ref()?;
    for file in &version.files {
        match file {
            VersionFile::Json { path, key } if key == "version" => {
                if path == "package.json" || path.ends_with("/package.json") {
                    return Some(path.clone());
                }
            }
            VersionFile::Toml { path, table, key } if table == "package" && key == "version" => {
                if path == "Cargo.toml" || path.ends_with("/Cargo.toml") {
                    return Some(path.clone());
                }
            }
            VersionFile::Toml { path, table, key }
                if path == "Cargo.toml" && table == "workspace.package" && key == "version" =>
            {
                for glob in &pkg.paths {
                    if glob == "Cargo.toml" || glob.ends_with("/Cargo.toml") {
                        return Some(glob.clone());
                    }
                    if let Some(prefix) = glob.strip_suffix("/src/**") {
                        return Some(format!("{prefix}/Cargo.toml"));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn pkl_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

fn render_workspace_entries(workspace: &DiscoveredWorkspace, has_cargo_lock: bool) -> String {
    let mut out = String::new();
    out.push_str(&format!("  {WORKSPACE_START_MARKER}\n"));
    for pkg in &workspace.packages {
        let key = pkl_string(&pkg.key);
        let dir = pkl_string(&pkg.dir);
        let crate_name = pkl_string(&pkg.raw_name);
        let has_deps = !pkg.depends_on.is_empty();

        match pkg.kind {
            WorkspacePackageKind::Npm => {
                if has_deps {
                    out.push_str(&format!("  [{key}] = (module.npmPackage({dir})) {{\n"));
                    push_depends_on(&mut out, &pkg.depends_on);
                    out.push_str("  }\n");
                } else {
                    out.push_str(&format!("  [{key}] = module.npmPackage({dir})\n"));
                }
            }
            WorkspacePackageKind::Cargo => {
                if has_deps {
                    out.push_str(&format!(
                        "  [{key}] = (module.cargoPackage({dir}, {crate_name})) {{\n"
                    ));
                    push_depends_on(&mut out, &pkg.depends_on);
                    out.push_str("  }\n");
                } else {
                    out.push_str(&format!(
                        "  [{key}] = module.cargoPackage({dir}, {crate_name})\n"
                    ));
                }
            }
            WorkspacePackageKind::CargoWorkspace => {
                if has_deps {
                    out.push_str(&format!(
                        "  [{key}] = (module.cargoWorkspacePackage({dir}, {crate_name}, \"Cargo.lock\")) {{\n"
                    ));
                    push_depends_on(&mut out, &pkg.depends_on);
                    out.push_str("  }\n");
                } else {
                    out.push_str(&format!(
                        "  [{key}] = module.cargoWorkspacePackage({dir}, {crate_name}, \"Cargo.lock\")\n"
                    ));
                }
            }
            WorkspacePackageKind::CargoInherited => {
                out.push_str(&format!(
                    "  [{key}] = (module.cargoPackage({dir}, {crate_name})) {{\n"
                ));
                if has_deps {
                    push_depends_on(&mut out, &pkg.depends_on);
                }
                out.push_str("    version {\n      files = new {\n");
                out.push_str("        new TomlVersionFile {\n          path = \"Cargo.toml\"\n          table = \"workspace.package\"\n          key = \"version\"\n        }\n");
                if has_cargo_lock {
                    out.push_str(&format!(
                        "        new CargoLockVersionFile {{\n          path = \"Cargo.lock\"\n          `package` = {crate_name}\n        }}\n"
                    ));
                }
                out.push_str("      }\n    }\n  }\n");
            }
        }
    }
    out.push_str(&format!("  {WORKSPACE_END_MARKER}\n"));
    out
}

fn push_depends_on(out: &mut String, deps: &[String]) {
    out.push_str("    dependsOn {\n");
    for dep in deps {
        out.push_str(&format!("      {}\n", pkl_string(dep)));
    }
    out.push_str("    }\n");
}

fn render_fresh_kazix_pkl(workspace: &DiscoveredWorkspace, base: &str) -> String {
    let schema_version = kazix_core::crate_version();
    let has_cargo_lock = workspace.packages.iter().any(|p| {
        matches!(
            p.kind,
            WorkspacePackageKind::CargoWorkspace | WorkspacePackageKind::CargoInherited
        )
    });
    let has_tooling_key = workspace.packages.iter().any(|p| p.key == "tooling");
    let mut out = format!(
        "amends \"package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@{schema_version}#/Kazix.pkl\"\n\nbase = {}\n\npackages {{\n",
        pkl_string(base)
    );
    if !has_tooling_key {
        out.push_str(
            "  [\"tooling\"] = module.toolingPackage(new { \".github/**\"; \".agents/**\"; \"docs/**\"; \"*.md\" })\n",
        );
    }
    out.push_str(&render_workspace_entries(workspace, has_cargo_lock));
    out.push_str(
        "}\n\nrelease {\n  mode = \"deterministic\"\n  tag = \"{package}@{version}\"\n}\n\nbranchCheck {\n  enabled = true\n  skipUnversionedOnly = true\n}\n",
    );
    out
}

fn update_existing_kazix_pkl(
    root: &Path,
    current: &str,
    workspace: &DiscoveredWorkspace,
) -> Result<String, Vec<String>> {
    let has_cargo_lock = root.join("Cargo.lock").is_file();
    let block = render_workspace_entries(workspace, has_cargo_lock);

    if let Some((start_idx, end_idx)) = find_marker_span(current) {
        let mut out = String::with_capacity(current.len() + block.len());
        out.push_str(&current[..start_idx]);
        out.push_str(&block);
        out.push_str(&current[end_idx..]);
        return Ok(out);
    }

    let existing_cfg = validate_pkl_in_root(root, current)?;
    let stale_or_ws_keys: BTreeSet<String> = existing_cfg
        .packages
        .iter()
        .filter_map(|(k, pkg)| {
            let manifest = configured_manifest_path(pkg)?;
            let is_js = manifest == "package.json" || manifest.ends_with("/package.json");
            let is_cargo = manifest == "Cargo.toml" || manifest.ends_with("/Cargo.toml");
            if (workspace.has_js_workspace && is_js)
                || (workspace.has_cargo_workspace && is_cargo)
                || workspace.packages.iter().any(|w| w.key == *k)
            {
                Some(k.clone())
            } else {
                None
            }
        })
        .collect();

    let Some((open_brace, close_brace)) = find_packages_block_span(current) else {
        let mut out = current.trim_end().to_owned();
        out.push_str("\n\npackages {\n");
        out.push_str(&block);
        out.push_str("}\n");
        return Ok(out);
    };

    let body = &current[open_brace + 1..close_brace];
    let preserved = filter_preserved_package_entries(body, &stale_or_ws_keys);

    let mut out = String::with_capacity(current.len() + block.len());
    out.push_str(&current[..open_brace + 1]);
    out.push('\n');
    if !preserved.trim().is_empty() {
        out.push_str(preserved.trim_end());
        out.push('\n');
    }
    out.push_str(&block);
    out.push_str(&current[close_brace..]);
    Ok(out)
}

fn find_marker_span(text: &str) -> Option<(usize, usize)> {
    let start_pos = text.find(WORKSPACE_START_MARKER)?;
    let line_start = text[..start_pos].rfind('\n').map_or(0, |i| i + 1);
    let after_start = start_pos + WORKSPACE_START_MARKER.len();
    let end_rel = text[after_start..].find(WORKSPACE_END_MARKER)?;
    let end_marker_end = after_start + end_rel + WORKSPACE_END_MARKER.len();
    let line_end = text[end_marker_end..]
        .find('\n')
        .map_or(text.len(), |i| end_marker_end + i + 1);
    Some((line_start, line_end))
}

fn find_packages_block_span(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut idx = 0;
    let mut depth = 0usize;

    while idx < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, idx) {
            idx = next;
            continue;
        }
        match bytes[idx] {
            b'{' => {
                depth += 1;
                idx += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                idx += 1;
            }
            _ => {
                if depth == 0 && text[idx..].starts_with("packages") {
                    let prev_ok = idx == 0
                        || !(bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_');
                    let after_kw = idx + "packages".len();
                    let next_ok = after_kw < bytes.len()
                        && !(bytes[after_kw].is_ascii_alphanumeric() || bytes[after_kw] == b'_');
                    if prev_ok && next_ok {
                        let mut scan = after_kw;
                        while scan < bytes.len() && bytes[scan].is_ascii_whitespace() {
                            scan += 1;
                        }
                        if scan < bytes.len() && bytes[scan] == b'{' {
                            let open = scan;
                            let mut block_depth = 1usize;
                            scan += 1;
                            while scan < bytes.len() && block_depth > 0 {
                                if let Some(next) = skip_string_or_comment(bytes, scan) {
                                    scan = next;
                                    continue;
                                }
                                match bytes[scan] {
                                    b'{' => block_depth += 1,
                                    b'}' => block_depth -= 1,
                                    _ => {}
                                }
                                scan += 1;
                            }
                            if block_depth == 0 {
                                return Some((open, scan - 1));
                            }
                        }
                    }
                }
                idx += 1;
            }
        }
    }
    None
}

fn skip_string_or_comment(bytes: &[u8], idx: usize) -> Option<usize> {
    if bytes.get(idx) == Some(&b'/') && bytes.get(idx + 1) == Some(&b'/') {
        let mut scan = idx + 2;
        while scan < bytes.len() && bytes[scan] != b'\n' {
            scan += 1;
        }
        return Some(scan);
    }
    if bytes.get(idx) == Some(&b'"') {
        let mut scan = idx + 1;
        while scan < bytes.len() {
            if bytes[scan] == b'\\' {
                scan += 2;
            } else if bytes[scan] == b'"' {
                return Some(scan + 1);
            } else {
                scan += 1;
            }
        }
        return Some(bytes.len());
    }
    None
}

fn filter_preserved_package_entries(body: &str, drop_keys: &BTreeSet<String>) -> String {
    let mut out = String::new();
    let mut lines = body.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(key) = extract_bracket_key(trimmed) {
            let mut entry = String::from(line);
            entry.push('\n');
            let mut depth = brace_delta(line);
            while depth > 0 {
                if let Some(next_line) = lines.next() {
                    entry.push_str(next_line);
                    entry.push('\n');
                    depth += brace_delta(next_line);
                } else {
                    break;
                }
            }
            if !drop_keys.contains(&key) {
                out.push_str(&entry);
            }
        } else if !trimmed.is_empty() {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn extract_bracket_key(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix("[\"")?;
    let end = rest.find("\"]")?;
    Some(rest[..end].to_owned())
}

fn brace_delta(line: &str) -> isize {
    let bytes = line.as_bytes();
    let mut idx = 0;
    let mut delta = 0isize;
    while idx < bytes.len() {
        if let Some(next) = skip_string_or_comment(bytes, idx) {
            idx = next;
            continue;
        }
        match bytes[idx] {
            b'{' => delta += 1,
            b'}' => delta -= 1,
            _ => {}
        }
        idx += 1;
    }
    delta
}

fn validate_pkl_in_root(root: &Path, source: &str) -> Result<Config, Vec<String>> {
    let root_owned = root.to_path_buf();
    eval_pkl_source_with_reader(CONFIG_PKL_PATH, source, move |rel| {
        let canon_root = std::fs::canonicalize(&root_owned).ok()?;
        let canon_file = std::fs::canonicalize(canon_root.join(rel)).ok()?;
        if !canon_file.starts_with(&canon_root) {
            return None;
        }
        std::fs::read_to_string(&canon_file).ok()
    })
    .map_err(|err| vec![err])
}
