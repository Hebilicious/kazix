//! Disk management of generated TypeScript release modules.

use indexmap::IndexMap;

use crate::app_module::release_modules_of;
use crate::config::{Config, directory_of};
use crate::file_commit::FileChange;
use crate::media_size::media_size_of;
use crate::release::release_dir_of;
use crate::repository::Repository;

#[derive(Debug, Clone)]
pub struct AppModuleFiles {
    pub directory: String,
    pub expected: IndexMap<String, String>,
    pub stale: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum AppModuleReading {
    Unconfigured,
    Unreadable(Vec<String>),
    Read(AppModuleFiles),
}

pub fn read_app_modules(repo: &Repository, config: &Config) -> AppModuleReading {
    let Some(directory) = config.release.modules.as_deref() else {
        return AppModuleReading::Unconfigured;
    };
    let readings = repo.tree_releases(config);
    if !readings.problems.is_empty() {
        return AppModuleReading::Unreadable(readings.problems);
    }

    let expected = release_modules_of(config, directory, &readings.items, |pkg, version, file| {
        let rel_dir = release_dir_of(config, pkg, version);
        let bytes = repo.file_bytes_in_tree(&format!("{rel_dir}{file}"))?;
        media_size_of(file, &bytes)
    });

    let dir_prefix = directory_of(directory);
    let stale: Vec<String> = repo
        .files_beside(directory)
        .into_iter()
        .filter(|file| file.ends_with(".generated.ts"))
        .map(|file| format!("{dir_prefix}{file}"))
        .filter(|path| !expected.contains_key(path))
        .collect();

    AppModuleReading::Read(AppModuleFiles {
        directory: directory.to_owned(),
        expected,
        stale,
    })
}

pub fn app_module_changes(files: &AppModuleFiles) -> Vec<FileChange> {
    let mut changes: Vec<FileChange> = files
        .expected
        .iter()
        .map(|(path, text)| FileChange::Write {
            path: path.clone(),
            text: text.clone(),
        })
        .collect();
    for path in &files.stale {
        changes.push(FileChange::Remove { path: path.clone() });
    }
    changes
}

pub fn differing_app_modules(repo: &Repository, files: &AppModuleFiles) -> Vec<String> {
    let mut differing: Vec<String> = files
        .expected
        .iter()
        .filter(|(path, text)| repo.file_in_tree(path).as_deref() != Some(text.as_str()))
        .map(|(path, _)| path.clone())
        .collect();
    differing.extend(files.stale.iter().cloned());
    differing
}
