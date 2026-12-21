//! Publication identity and grouping are independent of the GitHub transport.

use crate::blocks::compare_versions;
use crate::config::{Config, Publish, VersionGroupMode};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Package,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Publication {
    pub target: String,
    pub kind: Kind,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_version: Option<String>,
    pub tag: String,
    pub policy: Publish,
    pub packages: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PublicationResult {
    #[serde(flatten)]
    pub publication: Publication,
    pub sha: String,
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_url: Option<String>,
}

impl Publication {
    pub fn outcome(&self, sha: &str, result: &str) -> PublicationResult {
        PublicationResult {
            publication: self.clone(),
            sha: sha.to_owned(),
            result: result.to_owned(),
            release_id: None,
            release_url: None,
        }
    }
}

pub struct Change {
    pub package: String,
    pub version: String,
    pub previous: Option<String>,
    pub sha: String,
}

pub struct Target {
    pub publication: Publication,
    pub members: Vec<usize>,
}

impl Target {
    pub fn body<'a>(&self, read: impl Fn(usize) -> &'a str) -> String {
        if self.publication.kind == Kind::Package {
            return read(self.members[0]).to_owned();
        }
        self.publication
            .packages
            .iter()
            .zip(&self.members)
            .map(|((pkg, v), i)| format!("### {pkg} ({v})\n\n{}", read(*i)))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

fn historical_group<'a>(
    cfg: &'a Config,
    name: &str,
    current_tag: Option<&str>,
) -> Option<&'a crate::config::VersionGroupConfig> {
    cfg.groups.get(name).or_else(|| {
        let expected_pattern = current_tag?.replace("{group}", name);
        cfg.groups.iter().find_map(|(old_name, old)| {
            old.tag
                .as_deref()
                .is_some_and(|tag| tag.replace("{group}", old_name) == expected_pattern)
                .then_some(old)
        })
    })
}

pub fn plan(config: &Config, changes: &[Change]) -> Result<Vec<Target>, String> {
    plan_with_configs(config, changes, |_| None)
}

pub fn plan_with_configs<'a>(
    config: &Config,
    changes: &[Change],
    config_at_sha: impl Fn(&str) -> Option<&'a Config>,
) -> Result<Vec<Target>, String> {
    let mut targets = Vec::new();
    let mut tags = BTreeSet::new();
    let mut add =
        |target: String, kind: Kind, tag: String, policy: Publish, members: Vec<usize>| {
            if policy != Publish::None && !tags.insert(tag.clone()) {
                return Err(format!("publication tag collision: {tag}"));
            }
            let items = members.iter().map(|&i| &changes[i]);
            let version = items
                .clone()
                .map(|c| &c.version)
                .max_by(|a, b| compare_versions(a, b))
                .unwrap()
                .clone();
            let previous_version = items
                .clone()
                .filter_map(|c| c.previous.as_ref())
                .max_by(|a, b| compare_versions(a, b))
                .cloned();
            let packages = items
                .map(|c| (c.package.clone(), c.version.clone()))
                .collect();
            targets.push(Target {
                publication: Publication {
                    target,
                    kind,
                    tag,
                    policy,
                    version,
                    previous_version,
                    packages,
                },
                members,
            });
            Ok(())
        };
    for (i, c) in changes.iter().enumerate() {
        if !config.packages.contains_key(&c.package) {
            return Err(format!("unknown publication package {}", c.package));
        }
        if config
            .group_of(&c.package)
            .is_some_and(|(_, g)| g.replace_package_tags)
        {
            continue;
        }
        add(
            c.package.clone(),
            Kind::Package,
            config.package_tag_for(&c.package, &c.version),
            config.package_publish(&c.package),
            vec![i],
        )?;
    }
    for (name, g) in &config.groups {
        if g.tag.is_none() {
            continue;
        }
        let mut batches: IndexMap<&str, Vec<usize>> = IndexMap::new();
        for pkg in &g.packages {
            for (i, c) in changes
                .iter()
                .enumerate()
                .filter(|(_, c)| &c.package == pkg)
            {
                batches.entry(&c.sha).or_default().push(i);
            }
        }
        for (sha, members) in batches {
            let (mode, expected_packages, members): (VersionGroupMode, Vec<&str>, Vec<usize>) =
                match config_at_sha(sha) {
                    Some(cfg_at_sha) => {
                        match historical_group(cfg_at_sha, name, g.tag.as_deref()) {
                            Some(g_at_sha) => {
                                let expected: Vec<&str> =
                                    g_at_sha.packages.iter().map(String::as_str).collect();
                                let filtered: Vec<usize> = expected
                                    .iter()
                                    .flat_map(|&pkg| {
                                        changes
                                            .iter()
                                            .enumerate()
                                            .filter(move |(_, c)| c.sha == sha && c.package == pkg)
                                            .map(|(i, _)| i)
                                    })
                                    .collect();
                                (g_at_sha.mode, expected, filtered)
                            }
                            None => continue,
                        }
                    }
                    None => (
                        g.mode,
                        g.packages.iter().map(String::as_str).collect(),
                        members,
                    ),
                };
            if members.is_empty() {
                continue;
            }
            let version = members
                .iter()
                .map(|&i| &changes[i].version)
                .max_by(|a, b| compare_versions(a, b))
                .unwrap();
            if mode == VersionGroupMode::Fixed
                && (members.len() != expected_packages.len()
                    || members
                        .iter()
                        .zip(&expected_packages)
                        .any(|(&i, &p)| &changes[i].version != version || changes[i].package != p))
            {
                return Err(format!("incomplete fixed group {name} at {version}"));
            }
            add(
                name.clone(),
                Kind::Group,
                config.group_tag_for(name, version).unwrap(),
                config.group_publish(name),
                members,
            )?;
        }
    }
    Ok(targets)
}

pub fn preview(
    config: &Config,
    packages: &[crate::changelog::PlannedPackageRelease],
) -> Result<Vec<Publication>, Vec<String>> {
    let changes = packages
        .iter()
        .map(|p| Change {
            package: p.package.clone(),
            version: p.next_version.clone(),
            previous: Some(p.current_version.clone()),
            sha: String::new(),
        })
        .collect::<Vec<_>>();
    Ok(plan(config, &changes)
        .map_err(|e| vec![e])?
        .into_iter()
        .map(|t| t.publication)
        .collect())
}
