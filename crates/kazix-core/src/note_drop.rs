//! `notes.drop`: remove a pending note and record it in a branch note's `drops`.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::config::directory_of;
use crate::file_commit::{FileChange, commit_files};
use crate::notes::{note_path_of, rewrite_note_drops};
use crate::refusals::Refusable;
use crate::repository::{Repository, collect_note_set};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DroppedNote {
    pub removed: String,
    pub recorder: String,
    pub drops: Vec<String>,
}

pub fn drop_note(repo: &Repository, name: &str, into: Option<&str>) -> Refusable<DroppedNote> {
    let config = match repo.tree_config() {
        Ok(cfg) => cfg,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let fork_point = match repo.fork_point(&config.base, "HEAD") {
        Ok(fp) => fp,
        Err(err) => return Refusable::Refused(vec![err]),
    };
    let at_base = collect_note_set(&repo.ls_tree_names(&fork_point, &directory_of(&config.notes)));
    let readings = repo.tree_draft_notes(&config);
    if !readings.problems.is_empty() {
        return Refusable::NotesUnreadable(readings.problems);
    }

    let added: Vec<_> = readings
        .items
        .iter()
        .filter(|note| !at_base.contains(&note_path_of(&config, &note.name)) && note.name != name)
        .collect();

    let recorder = match into {
        None => {
            if added.len() == 1 {
                Some(added[0])
            } else {
                None
            }
        }
        Some(target) => added.iter().copied().find(|note| note.name == target),
    };

    let Some(recorder) = recorder else {
        let msg = match into {
            None => {
                let names: Vec<&str> = added.iter().map(|n| n.name.as_str()).collect();
                let available = if names.is_empty() {
                    "none, so write one first".to_owned()
                } else {
                    names.join(", ")
                };
                format!(
                    "name the note this branch adds that records the drop with --into; it adds {available}"
                )
            }
            Some(target) => format!("{target} is not a note this branch adds"),
        };
        return Refusable::Refused(vec![msg]);
    };

    if !readings.items.iter().any(|note| note.name == name) {
        return Refusable::Refused(vec![format!(
            "{name} is not a note in {}",
            directory_of(&config.notes)
        )]);
    }

    let note_path = note_path_of(&config, name);
    let recorder_path = note_path_of(&config, &recorder.name);
    let removal = FileChange::Remove {
        path: note_path.clone(),
    };

    if !at_base.contains(&note_path) {
        if let Err(err) = commit_files(&repo.root, &[removal]) {
            return Refusable::Refused(vec![err]);
        }
        return Refusable::Done(DroppedNote {
            removed: name.to_owned(),
            recorder: recorder_path,
            drops: recorder.drops.clone(),
        });
    }

    let mut drops_set: BTreeSet<String> = recorder.drops.iter().cloned().collect();
    drops_set.insert(name.to_owned());
    let drops: Vec<String> = drops_set.into_iter().collect();

    let Some(recorder_text) = repo.file_in_tree(&recorder_path) else {
        return Refusable::Refused(vec![format!("{recorder_path} does not exist")]);
    };
    let rewritten = match rewrite_note_drops(&recorder_text, &drops) {
        Ok(text) => text,
        Err(err) => return Refusable::Refused(vec![err]),
    };

    let changes = [
        FileChange::Write {
            path: recorder_path.clone(),
            text: rewritten,
        },
        removal,
    ];
    if let Err(err) = commit_files(&repo.root, &changes) {
        return Refusable::Refused(vec![err]);
    }

    Refusable::Done(DroppedNote {
        removed: name.to_owned(),
        recorder: recorder_path,
        drops,
    })
}
