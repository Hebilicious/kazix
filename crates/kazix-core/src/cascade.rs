//! Workspace dependency graph validation and patch-bump cascade resolution.

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::config::{BumpLevel, BumpTiming, Config};
use crate::versions::{
    BumpOptions, VersionTarget, bumped_version_with, parse_semver, stronger_level,
};

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResolveOptions {
    pub prerelease: Option<String>,
    pub graduate: bool,
    pub snapshot: Option<(String, String)>,
    pub version_overrides: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyUpdate {
    pub package: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CascadePlan {
    pub levels: IndexMap<String, BumpLevel>,
    pub next_versions: IndexMap<String, String>,
    pub updated_dependencies: IndexMap<String, Vec<DependencyUpdate>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VisitState {
    Visiting,
    Visited,
}

/// Validates that `dependsOn` across packages is acyclic and returns package names in
/// dependency-first topological order.
pub fn validate_dependency_graph(config: &Config) -> Result<Vec<String>, String> {
    let mut state: HashMap<&str, VisitState> = HashMap::new();
    let mut stack: Vec<&str> = Vec::new();
    let mut order: Vec<String> = Vec::with_capacity(config.packages.len());

    fn visit<'a>(
        node: &'a str,
        config: &'a Config,
        state: &mut HashMap<&'a str, VisitState>,
        stack: &mut Vec<&'a str>,
        order: &mut Vec<String>,
    ) -> Result<(), String> {
        match state.get(node).copied() {
            Some(VisitState::Visited) => return Ok(()),
            Some(VisitState::Visiting) => {
                let start = stack.iter().position(|&n| n == node).unwrap_or(0);
                let mut cycle: Vec<&str> = stack[start..].to_vec();
                cycle.push(node);
                return Err(format!("dependency cycle detected: {}", cycle.join(" -> ")));
            }
            None => {}
        }

        let Some(pkg) = config.packages.get(node) else {
            return Err(format!("unknown package {node}"));
        };
        state.insert(node, VisitState::Visiting);
        stack.push(node);

        for dep in &pkg.depends_on {
            if !config.packages.contains_key(dep.as_str()) {
                return Err(format!(
                    "packages.{node}.dependsOn references unknown package {dep}"
                ));
            }
            visit(dep.as_str(), config, state, stack, order)?;
        }

        stack.pop();
        state.insert(node, VisitState::Visited);
        order.push(node.to_owned());
        Ok(())
    }

    for name in config.packages.keys() {
        visit(name.as_str(), config, &mut state, &mut stack, &mut order)?;
    }

    Ok(order)
}

/// Resolves direct bumps plus transitive patch cascades to dependent packages.
///
/// Dependencies are processed before dependents. A package that already has a stronger
/// direct bump (`minor` or `major`) keeps its stronger level.
pub fn resolve_bumps(
    config: &Config,
    direct: &IndexMap<String, BumpLevel>,
    timing_filter: Option<BumpTiming>,
    base_versions: &IndexMap<String, String>,
) -> Result<CascadePlan, String> {
    resolve_bumps_with(
        config,
        direct,
        timing_filter,
        base_versions,
        &ResolveOptions::default(),
    )
}

pub fn resolve_bumps_with(
    config: &Config,
    direct: &IndexMap<String, BumpLevel>,
    timing_filter: Option<BumpTiming>,
    base_versions: &IndexMap<String, String>,
    options: &ResolveOptions,
) -> Result<CascadePlan, String> {
    let order = validate_dependency_graph(config)?;

    for (pkg, ver) in &options.version_overrides {
        let Some(cfg_pkg) = config.packages.get(pkg) else {
            return Err(format!("version override references unknown package {pkg}"));
        };
        if cfg_pkg.version.is_none() {
            return Err(format!(
                "version override references unversioned package {pkg}"
            ));
        }
        parse_semver(ver).map_err(|err| format!("invalid version override for {pkg}: {err}"))?;
    }

    let eligible = |name: &str| -> bool {
        let Some(ver) = config.packages.get(name).and_then(|p| p.version.as_ref()) else {
            return false;
        };
        timing_filter.is_none_or(|t| ver.bump == t)
    };

    let mut plan = CascadePlan::default();

    for name in order {
        if !eligible(&name) {
            continue;
        }
        let pkg = &config.packages[&name];
        let mut level = direct.get(&name).copied();
        if level.is_none() && options.version_overrides.contains_key(&name) {
            level = Some(BumpLevel::Patch);
        }
        let cascade_level = config.effective_cascade_bump(&name).as_bump_level();
        let mut dep_updates = Vec::new();

        for dep in &pkg.depends_on {
            if let Some(dep_next_ver) = plan.next_versions.get(dep) {
                if let Some(bump) = cascade_level {
                    level = Some(stronger_level(level, bump));
                }
                dep_updates.push(DependencyUpdate {
                    package: dep.clone(),
                    version: dep_next_ver.clone(),
                });
            }
        }

        if let Some(final_level) = level {
            let base_ver = base_versions.get(&name).ok_or_else(|| {
                format!("{name} needs a bump to {final_level:?} but has no base version")
            })?;
            let target = if let Some(explicit) = options.version_overrides.get(&name) {
                VersionTarget::Explicit(explicit.clone())
            } else if let Some(explicit) = config.effective_release_as(&name) {
                VersionTarget::Explicit(explicit.to_owned())
            } else if let Some((tag, id)) = &options.snapshot {
                VersionTarget::Snapshot {
                    tag: tag.clone(),
                    id: id.clone(),
                }
            } else if options.graduate {
                VersionTarget::Stable
            } else if let Some(channel) = options
                .prerelease
                .as_deref()
                .or_else(|| config.effective_prerelease(&name))
            {
                VersionTarget::Prerelease(channel.to_owned())
            } else {
                VersionTarget::Stable
            };
            let bump_opts = BumpOptions {
                pre_major: config.effective_pre_major(&name),
                target,
            };
            let next_ver = bumped_version_with(base_ver, Some(final_level), &bump_opts)?;
            plan.levels.insert(name.clone(), final_level);
            plan.next_versions.insert(name.clone(), next_ver);
            if !dep_updates.is_empty() {
                plan.updated_dependencies.insert(name, dep_updates);
            }
        }
    }

    Ok(plan)
}
