//! `versions.write`: fill added branch notes from git diff and raise branch-bumped packages.

use std::collections::BTreeSet;

use indexmap::IndexMap;
use serde::Serialize;

use crate::check::{expected_versions_with_tags, touched_packages};
use crate::config::{BumpLevel, BumpTiming, directory_of};
use crate::file_commit::{FileChange, commit_files};
use crate::notes::{Note, note_path_of};
use crate::refusals::Refusable;
use crate::repository::{Repository, collect_note_set};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RaisedVersions {
    pub fork_point: String,
    pub raised: IndexMap<String, String>,
    pub filled: IndexMap<String, Vec<String>>,
    pub untouched: IndexMap<String, Vec<String>>,
}

fn fill_note(mut note: Note, touched: &BTreeSet<String>) -> (Note, Vec<String>) {
    let mut filled = Vec::new();
    for pkg in touched {
        if !note.changes.contains_key(pkg) {
            note.changes.insert(pkg.clone(), BumpLevel::Patch);
            filled.push(pkg.clone());
        }
    }
    filled.sort();
    (note, filled)
}

pub fn write_versions(repo: &Repository, from: Option<&str>) -> Refusable<RaisedVersions> {
    let config = match repo.tree_config() {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    if let Err(errs) = repo.check_optional_version_files_readable(&config) {
        return Refusable::Refused(errs);
    }
    let base_ref = from.unwrap_or(&config.base);
    let fork_point = match repo.fork_point(base_ref, "HEAD") {
        Ok(fp) => fp,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let base_config = match repo.optional_config_at_revision(&fork_point) {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let at_base = collect_note_set(&repo.ls_tree_names(&fork_point, &directory_of(&config.notes)));
    let readings = repo.tree_draft_notes(&config);
    if !readings.problems.is_empty() {
        return Refusable::NotesUnreadable(readings.problems);
    }

    let changed = match repo.changed_in_tree(&fork_point) {
        Ok(c) => c,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let touched = touched_packages(
        &config,
        base_config.as_ref(),
        &changed,
        |p| repo.file_at(&fork_point, p),
        |p| repo.file_in_tree(p),
    );

    let mut filled_notes = Vec::new();
    for note in readings.items {
        if !at_base.contains(&note_path_of(&config, &note.name)) {
            filled_notes.push(fill_note(note, &touched.packages));
        }
    }

    let added: Vec<Note> = filled_notes.iter().map(|(n, _)| n.clone()).collect();
    let mut problems: Vec<String> = touched
        .unowned
        .iter()
        .map(|path| format!("{path} belongs to no package in config"))
        .collect();

    for note in &added {
        if note.changes.is_empty() {
            problems.push(format!(
                "{}: the branch changes no package, so name one in its changes",
                note_path_of(&config, &note.name)
            ));
        }
    }

    let tags_at_base = repo.reachable_tags(&fork_point);
    let expected = expected_versions_with_tags(
        &config,
        base_config.as_ref(),
        |p| repo.file_at(&fork_point, p),
        &tags_at_base,
        &added,
        None,
        &mut problems,
    );
    if !problems.is_empty() {
        return Refusable::Refused(problems);
    }

    let mut changes: Vec<FileChange> = Vec::new();
    let mut filled_map = IndexMap::new();
    for (note, filled) in &filled_notes {
        if !filled.is_empty() {
            match repo.note_changes(&config, &note.name, &note.changes) {
                Ok(change) => changes.push(change),
                Err(err) => return Refusable::Refused(vec![err]),
            }
            filled_map.insert(note.name.clone(), filled.clone());
        }
    }

    let mut untouched_map = IndexMap::new();
    for note in &added {
        let untouched: Vec<String> = note
            .changes
            .keys()
            .filter(|pkg| !touched.packages.contains(pkg.as_str()))
            .cloned()
            .collect();
        if !untouched.is_empty() {
            untouched_map.insert(note.name.clone(), untouched);
        }
    }

    let mut raised = IndexMap::new();
    for (name, value) in expected {
        if config
            .packages
            .get(&name)
            .and_then(|p| p.version.as_ref())
            .is_none_or(|v| v.bump != BumpTiming::Branch || v.files.is_empty())
        {
            continue;
        }
        match repo.version_changes(&config, &name, &value, &changes) {
            Ok(next_changes) => {
                changes = next_changes;
                raised.insert(name, value);
            }
            Err(errs) => return Refusable::Refused(errs),
        }
    }

    if let Err(err) = commit_files(&repo.root, &changes) {
        return Refusable::Refused(vec![err]);
    }

    Refusable::Done(RaisedVersions {
        fork_point,
        raised,
        filled: filled_map,
        untouched: untouched_map,
    })
}
