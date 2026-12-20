//! `note.add`: create a structured note and auto-fill touched packages / branch versions atomically.

use indexmap::IndexMap;
use serde::Serialize;

use crate::check::{expected_versions_with_tags, touched_packages};
use crate::config::{BumpLevel, BumpTiming, directory_of};
use crate::file_commit::{FileChange, commit_files};
use crate::notes::{
    Note, NoteDocument, NoteKind, is_valid_note_slug, note_path_of, serialize_note_doc,
};
use crate::refusals::Refusable;
use crate::repository::{Repository, collect_note_set};
use crate::versions::parse_semver;

#[derive(Debug, Clone)]
pub struct AddNoteInput {
    pub name: String,
    pub kind: NoteKind,
    pub summary: String,
    pub details: Option<String>,
    pub base: Option<String>,
    pub changes: IndexMap<String, BumpLevel>,
    pub release_as: IndexMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedNote {
    pub path: String,
    pub note: Note,
    pub fork_point: String,
    pub filled: Vec<String>,
    pub raised: IndexMap<String, String>,
}

pub fn add_note(repo: &Repository, input: AddNoteInput) -> Refusable<AddedNote> {
    let config = match repo.tree_config() {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };

    if !is_valid_note_slug(&input.name) {
        return Refusable::Refused(vec![format!(
            "{}: a note's name is kebab-case",
            note_path_of(&config, &input.name)
        )]);
    }
    if input.summary.trim().is_empty() {
        return Refusable::Refused(vec!["summary must not be empty".to_owned()]);
    }
    if input
        .details
        .as_deref()
        .is_some_and(|d| d.trim().is_empty())
    {
        return Refusable::Refused(vec!["details must not be empty when provided".to_owned()]);
    }

    let path = note_path_of(&config, &input.name);
    if repo.file_in_tree(&path).is_some() {
        return Refusable::Refused(vec![format!("{path} already exists")]);
    }

    let unknown: Vec<&str> = input
        .changes
        .keys()
        .chain(input.release_as.keys())
        .filter(|pkg| !config.packages.contains_key(pkg.as_str()))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Refusable::Refused(vec![format!(
            "{path}: changes names {}, which config does not configure",
            unknown.join(", ")
        )]);
    }
    for (pkg, ver) in &input.release_as {
        if let Err(err) = parse_semver(ver) {
            return Refusable::Refused(vec![format!("{path}: releaseAs.{pkg}: {err}")]);
        }
    }

    let base_ref = input.base.as_deref().unwrap_or(&config.base);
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
    if !touched.unowned.is_empty() {
        return Refusable::Refused(
            touched
                .unowned
                .iter()
                .map(|p| format!("{p} belongs to no package in config"))
                .collect(),
        );
    }

    let mut final_changes = input.changes.clone();
    let mut filled = Vec::new();
    for pkg in &touched.packages {
        if !final_changes.contains_key(pkg) {
            final_changes.insert(pkg.clone(), BumpLevel::Patch);
            filled.push(pkg.clone());
        }
    }
    for pkg in input.release_as.keys() {
        final_changes.entry(pkg.clone()).or_insert(BumpLevel::Patch);
    }
    filled.sort();

    if final_changes.is_empty() {
        return Refusable::Refused(vec![format!(
            "{path}: the branch changes no package, so pass explicit changes or modify a package file"
        )]);
    }

    let note_doc = NoteDocument {
        summary: input.summary.clone(),
        details: input.details.clone(),
        kind: input.kind,
        changes: final_changes.clone(),
        drops: Vec::new(),
        release_as: input.release_as.clone(),
    };
    let note_text = match serialize_note_doc(&note_doc) {
        Ok(text) => text,
        Err(err) => return Refusable::Refused(vec![err]),
    };

    let new_note = Note {
        name: input.name.clone(),
        summary: input.summary,
        details: input.details,
        kind: input.kind,
        changes: final_changes,
        drops: Vec::new(),
        release_as: input.release_as,
    };

    let mut branch_notes: Vec<Note> = readings
        .items
        .into_iter()
        .filter(|n| !at_base.contains(&note_path_of(&config, &n.name)))
        .collect();
    branch_notes.push(new_note.clone());

    let tags_at_base = repo.reachable_tags(&fork_point);
    let mut problems = Vec::new();
    let expected = expected_versions_with_tags(
        &config,
        base_config.as_ref(),
        |p| repo.file_at(&fork_point, p),
        &tags_at_base,
        &branch_notes,
        None,
        &mut problems,
    );
    if !problems.is_empty() {
        return Refusable::Refused(problems);
    }

    let mut file_changes = vec![FileChange::Write {
        path: path.clone(),
        text: note_text,
    }];
    let mut raised = IndexMap::new();
    for (pkg_name, version) in expected {
        if config
            .packages
            .get(&pkg_name)
            .and_then(|p| p.version.as_ref())
            .is_none_or(|v| v.bump != BumpTiming::Branch)
        {
            continue;
        }
        match repo.version_changes(&config, &pkg_name, &version, &file_changes) {
            Ok(next_changes) => {
                file_changes = next_changes;
                raised.insert(pkg_name, version);
            }
            Err(errs) => return Refusable::Refused(errs),
        }
    }

    if let Err(err) = commit_files(&repo.root, &file_changes) {
        return Refusable::Refused(vec![err]);
    }

    Refusable::Done(AddedNote {
        path,
        note: new_note,
        fork_point,
        filled,
        raised,
    })
}
