//! Atomic multi-file writes and removals with full rollback on failure.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
    Write { path: String, text: String },
    Remove { path: String },
}

impl FileChange {
    pub fn path(&self) -> &str {
        match self {
            Self::Write { path, .. } | Self::Remove { path } => path,
        }
    }
}

#[cfg(feature = "native")]
mod native {
    use std::io::ErrorKind;
    use std::path::Path;

    use super::FileChange;

    struct Replaced {
        path: String,
        previous: Option<Vec<u8>>,
    }

    fn put_back(root: &Path, replaced: &[Replaced]) {
        for entry in replaced.iter().rev() {
            let absolute = root.join(&entry.path);
            match &entry.previous {
                None => {
                    let _ = std::fs::remove_file(&absolute);
                }
                Some(bytes) => {
                    if let Some(parent) = absolute.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&absolute, bytes);
                }
            }
        }
    }

    pub fn commit_files(root: &Path, changes: &[FileChange]) -> Result<(), String> {
        commit_files_with(root, changes, |absolute, text| {
            std::fs::write(absolute, text)
        })
    }

    pub fn commit_files_with<F>(
        root: &Path,
        changes: &[FileChange],
        mut write_fn: F,
    ) -> Result<(), String>
    where
        F: FnMut(&Path, &str) -> std::io::Result<()>,
    {
        let mut replaced = Vec::with_capacity(changes.len());
        for change in changes {
            let absolute = root.join(change.path());
            let previous = match std::fs::read(&absolute) {
                Ok(bytes) => Some(bytes),
                Err(err) if err.kind() == ErrorKind::NotFound => None,
                Err(err) => {
                    put_back(root, &replaced);
                    let verb = match change {
                        FileChange::Write { .. } => "written",
                        FileChange::Remove { .. } => "removed",
                    };
                    return Err(format!(
                        "{} could not be {verb} ({err}), so kazix put back every file it had changed",
                        change.path()
                    ));
                }
            };
            replaced.push(Replaced {
                path: change.path().to_owned(),
                previous,
            });

            let step = match change {
                FileChange::Remove { .. } => std::fs::remove_file(&absolute),
                FileChange::Write { text, .. } => {
                    if let Some(parent) = absolute.parent()
                        && let Err(err) = std::fs::create_dir_all(parent)
                    {
                        put_back(root, &replaced);
                        return Err(format!(
                            "{} could not be written ({err}), so kazix put back every file it had changed",
                            change.path()
                        ));
                    }
                    write_fn(&absolute, text)
                }
            };

            if let Err(err) = step {
                put_back(root, &replaced);
                let verb = match change {
                    FileChange::Write { .. } => "written",
                    FileChange::Remove { .. } => "removed",
                };
                return Err(format!(
                    "{} could not be {verb} ({err}), so kazix put back every file it had changed",
                    change.path()
                ));
            }
        }
        Ok(())
    }
}

#[cfg(feature = "native")]
pub use native::{commit_files, commit_files_with};
