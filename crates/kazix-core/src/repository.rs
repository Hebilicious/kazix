//! Native Git and filesystem repository adapter for Kazix.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use indexmap::IndexMap;

use crate::changelog::{
    ChangelogMetadata, NoteMetadata, extract_pr_number, normalize_repository_url,
};
use crate::check::{
    BranchCheckOutcome, BranchView, ChangeStatus, ChangedFile, check_branch_with_tags,
};
use crate::config::{
    CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH, Config, ReleaseSource, directory_of,
    retired_json_config_error, retired_snapshot_config_error,
};
use crate::config_loader::{find_config_in, load_config_from_dir};
use crate::conventional::{
    CommitRecord, ResolvedReleaseNotes, is_virtual_note_name, resolve_notes_from_commits,
};
use crate::file_commit::FileChange;
use crate::notes::{
    Note, note_name_of, note_path_of, parse_draft_note, parse_note, rewrite_note_changes,
};
use crate::pkl::eval_pkl_source_with_reader;
use crate::release::{
    RELEASE_FILE_NAME, TranslatedRelease, parse_release, release_dir_of, release_path_for,
    translation_problems,
};
use crate::versions::write_version;

pub struct Repository {
    pub root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Readings<T> {
    pub items: Vec<T>,
    pub problems: Vec<String>,
}

impl<T> Default for Readings<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            problems: Vec::new(),
        }
    }
}

fn find_root(from: &Path) -> Result<PathBuf, String> {
    let start = if from.is_file() {
        from.parent().unwrap_or(from)
    } else {
        from
    };
    let mut current = start.to_path_buf();
    loop {
        if find_config_in(&current)?.is_some() {
            return Ok(current);
        }
        let Some(parent) = current.parent() else {
            return Err(format!(
                "no {CONFIG_PKL_PATH} in {} or any directory above it",
                from.display()
            ));
        };
        current = parent.to_path_buf();
    }
}

fn status_of(letter: Option<char>) -> ChangeStatus {
    match letter {
        Some('A') => ChangeStatus::Added,
        Some('D') => ChangeStatus::Deleted,
        _ => ChangeStatus::Modified,
    }
}

impl Repository {
    pub fn open(from: &Path) -> Result<Self, String> {
        Ok(Self {
            root: find_root(from)?,
        })
    }

    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        let bytes = self.git_bytes(args)?;
        String::from_utf8(bytes)
            .map_err(|err| format!("git {} produced invalid UTF-8: {err}", args.join(" ")))
    }

    pub fn git_bytes(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .map_err(|err| format!("failed to run git {}: {err}", args.join(" ")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "git {} exited {}: {}",
                args.join(" "),
                output
                    .status
                    .code()
                    .map_or_else(|| "signal".to_owned(), |c| c.to_string()),
                stderr.trim()
            ));
        }
        Ok(output.stdout)
    }

    pub fn lines(text: &str) -> Vec<String> {
        text.lines()
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    pub fn file_at(&self, revision: &str, path: &str) -> Option<String> {
        let spec = format!("{revision}:{path}");
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["show", &spec])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8(output.stdout).ok()
    }

    pub fn file_bytes_at(&self, revision: &str, path: &str) -> Result<Vec<u8>, String> {
        let spec = format!("{revision}:{path}");
        self.git_bytes(&["show", &spec])
    }

    pub fn file_in_tree(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.root.join(path)).ok()
    }

    pub fn try_file_in_tree(&self, path: &str) -> Result<Option<String>, String> {
        match std::fs::read_to_string(self.root.join(path)) {
            Ok(text) => Ok(Some(text)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("failed to read {path}: {err}")),
        }
    }

    pub fn check_optional_version_files_readable(
        &self,
        config: &Config,
    ) -> Result<(), Vec<String>> {
        let mut problems = Vec::new();
        for pkg in config.packages.values() {
            if let Some(version) = &pkg.version {
                for file in &version.files {
                    if file.is_optional()
                        && let Err(err) = self.try_file_in_tree(file.path())
                    {
                        problems.push(err);
                    }
                }
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    pub fn file_bytes_in_tree(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.root.join(path)).ok()
    }

    pub fn files_beside(&self, directory: &str) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.root.join(directory)) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok().and_then(|e| e.file_name().into_string().ok()))
            .collect();
        names.sort();
        names
    }

    pub fn tree_config(&self) -> Result<Config, String> {
        load_config_from_dir(&self.root)
    }

    pub fn optional_config_at_revision(&self, revision: &str) -> Result<Option<Config>, String> {
        let listed = self.git(&["ls-tree", "--name-only", revision, "--", CONFIG_PKL_PATH])?;
        if listed.trim().is_empty() {
            return Ok(None);
        }
        let spec = format!("{revision}:{CONFIG_PKL_PATH}");
        let pkl = self.git(&["show", &spec])?;
        let root = self.root.clone();
        let rev = revision.to_owned();
        eval_pkl_source_with_reader(CONFIG_PKL_PATH, &pkl, move |rel_path| {
            let spec = format!("{rev}:{rel_path}");
            let output = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(["show", &spec])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout).ok()
        })
        .map(Some)
    }

    pub fn config_at_revision(&self, revision: &str) -> Result<Config, String> {
        if self.file_at(revision, CONFIG_JSON_PATH).is_some() {
            return Err(retired_json_config_error(revision));
        }
        if self.file_at(revision, CONFIG_SNAPSHOT_PATH).is_some() {
            return Err(retired_snapshot_config_error(revision));
        }
        self.optional_config_at_revision(revision)?
            .ok_or_else(|| format!("{revision}: no {CONFIG_PKL_PATH}"))
    }

    pub fn fork_point(&self, base: &str, head: &str) -> Result<String, String> {
        self.git(&["merge-base", base, head])
            .map(|s| s.trim().to_owned())
    }

    pub fn current_branch(&self) -> Option<String> {
        self.git(&["symbolic-ref", "--short", "HEAD"])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    fn changed_files_of(name_status: &str) -> Vec<ChangedFile> {
        Self::lines(name_status)
            .into_iter()
            .map(|line| {
                let mut parts = line.splitn(2, '\t');
                let letter = parts.next().and_then(|s| s.chars().next());
                let path = parts.next().unwrap_or("").to_owned();
                ChangedFile {
                    status: status_of(letter),
                    path,
                }
            })
            .collect()
    }

    pub fn changed_between(&self, base: &str, head: &str) -> Result<Vec<ChangedFile>, String> {
        let out = self.git(&["diff", "--name-status", "--no-renames", base, head])?;
        Ok(Self::changed_files_of(&out))
    }

    pub fn changed_in_tree(&self, base: &str) -> Result<Vec<ChangedFile>, String> {
        let tracked = self.git(&["diff", "--name-status", "--no-renames", base])?;
        let mut changed = Self::changed_files_of(&tracked);
        let untracked = self.git(&["ls-files", "--others", "--exclude-standard"])?;
        for path in Self::lines(&untracked) {
            changed.push(ChangedFile {
                status: ChangeStatus::Added,
                path,
            });
        }
        Ok(changed)
    }

    pub fn ls_tree_names(&self, revision: &str, directory: &str) -> Vec<String> {
        self.git(&["ls-tree", "--full-tree", "--name-only", revision, directory])
            .map(|out| Self::lines(&out))
            .unwrap_or_default()
    }

    pub fn run_branch_check(
        &self,
        base: &str,
        head: &str,
        strict: bool,
    ) -> Result<(String, String, BranchCheckOutcome), String> {
        let fork_point = self.fork_point(base, head)?;
        let config = if head == "HEAD" {
            self.tree_config()?
        } else {
            self.config_at_revision(head)?
        };
        let base_config = self.optional_config_at_revision(&fork_point)?;
        let changed = self.changed_between(&fork_point, head)?;
        let notes_dir = directory_of(&config.notes);
        let notes_at_base = self.ls_tree_names(&fork_point, &notes_dir);
        let branch_name = if head == "HEAD" {
            self.current_branch()
        } else {
            Some(head.to_owned())
        };
        let tags_at_base = self.reachable_tags(&fork_point);
        let outcome = {
            let view = BranchView {
                config: &config,
                base_config: base_config.as_ref(),
                changed,
                at_base: Box::new(|path| self.file_at(&fork_point, path)),
                at_head: Box::new(|path| self.file_at(head, path)),
                notes_at_base,
                files_at_head: Box::new(move |dir| {
                    self.ls_tree_names(head, dir)
                        .into_iter()
                        .filter_map(|p| p.strip_prefix(dir).map(str::to_owned))
                        .collect()
                }),
                branch_name,
                author: None,
                strict,
            };
            check_branch_with_tags(&view, &tags_at_base)
        };
        let range = format!("{base}..{head}");
        Ok((range, fork_point, outcome))
    }

    fn notes_in_tree(
        &self,
        config: &Config,
        parse_fn: impl Fn(&str, &str, &str) -> Result<Note, String>,
    ) -> Readings<Note> {
        let dir = directory_of(&config.notes);
        let mut readings = Readings::default();
        for file in self.files_beside(&dir) {
            let path = format!("{dir}{file}");
            let Some(name) = note_name_of(config, &path) else {
                continue;
            };
            let Some(text) = self.file_in_tree(&path) else {
                continue;
            };
            match parse_fn(&path, name, &text) {
                Ok(note) => readings.items.push(note),
                Err(problem) => readings.problems.push(problem),
            }
        }
        readings
    }

    pub fn tree_notes(&self, config: &Config) -> Readings<Note> {
        self.notes_in_tree(config, |path, name, text| {
            parse_note(path, name, text, None)
        })
    }

    pub fn tree_draft_notes(&self, config: &Config) -> Readings<Note> {
        self.notes_in_tree(config, parse_draft_note)
    }

    pub fn tree_releases(&self, config: &Config) -> Readings<TranslatedRelease> {
        let mut readings = Readings::default();
        let dir = directory_of(&config.releases);
        for entry in self.files_beside(&dir) {
            let direct_path = release_path_for(config, None, &entry);
            if let Some(text) = self.file_in_tree(&direct_path) {
                match parse_release(config, &direct_path, &text) {
                    Err(problem) => readings.problems.push(problem),
                    Ok(source) => {
                        let rel_dir = release_dir_of(config, None, &entry);
                        let beside = self.files_beside(&rel_dir);
                        let checked = translation_problems(
                            config,
                            &rel_dir,
                            &source,
                            |p| self.file_in_tree(p),
                            &beside,
                        );
                        readings.problems.extend(checked.problems);
                        if let Some(rel) = checked.release {
                            readings.items.push(rel);
                        }
                    }
                }
                continue;
            }
            if !config.is_single_release() && config.packages.contains_key(&entry) {
                let pkg_dir = format!("{dir}{entry}/");
                for ver in self.files_beside(&pkg_dir) {
                    let pkg_path = format!("{pkg_dir}{ver}/{RELEASE_FILE_NAME}");
                    if let Some(text) = self.file_in_tree(&pkg_path) {
                        match parse_release(config, &pkg_path, &text) {
                            Err(problem) => readings.problems.push(problem),
                            Ok(source) => {
                                let rel_dir = format!("{pkg_dir}{ver}/");
                                let beside = self.files_beside(&rel_dir);
                                let checked = translation_problems(
                                    config,
                                    &rel_dir,
                                    &source,
                                    |p| self.file_in_tree(p),
                                    &beside,
                                );
                                readings.problems.extend(checked.problems);
                                if let Some(rel) = checked.release {
                                    readings.items.push(rel);
                                }
                            }
                        }
                    }
                }
            }
        }
        readings
    }

    pub fn version_changes(
        &self,
        config: &Config,
        name: &str,
        version: &str,
        staged: &[FileChange],
    ) -> Result<Vec<FileChange>, Vec<String>> {
        let mut by_path: IndexMap<String, FileChange> = staged
            .iter()
            .map(|c| (c.path().to_owned(), c.clone()))
            .collect();
        let mut problems = Vec::new();
        let files = config
            .packages
            .get(name)
            .and_then(|p| p.version.as_ref())
            .map(|v| v.files.as_slice())
            .unwrap_or(&[]);

        for file in files {
            let existing = match by_path.get(file.path()) {
                Some(FileChange::Write { text, .. }) => Ok(Some(text.clone())),
                Some(FileChange::Remove { .. }) => Ok(None),
                None => self.try_file_in_tree(file.path()),
            };
            let text = match existing {
                Ok(Some(text)) => text,
                Ok(None) => {
                    if file.is_optional() {
                        continue;
                    }
                    problems.push(format!("{} does not exist", file.path()));
                    continue;
                }
                Err(err) => {
                    problems.push(err);
                    continue;
                }
            };
            match write_version(file, &text, version) {
                Ok(rewritten) => {
                    by_path.insert(
                        file.path().to_owned(),
                        FileChange::Write {
                            path: file.path().to_owned(),
                            text: rewritten,
                        },
                    );
                }
                Err(problem) => problems.push(problem),
            }
        }

        if problems.is_empty() {
            Ok(by_path.into_values().collect())
        } else {
            Err(problems)
        }
    }

    pub fn note_changes(
        &self,
        config: &Config,
        name: &str,
        changes: &IndexMap<String, crate::config::BumpLevel>,
    ) -> Result<FileChange, String> {
        let path = note_path_of(config, name);
        let text = self
            .file_in_tree(&path)
            .ok_or_else(|| format!("{path} does not exist"))?;
        let rewritten = rewrite_note_changes(&text, changes)?;
        Ok(FileChange::Write {
            path,
            text: rewritten,
        })
    }

    pub fn build_files(&self, build: &str) -> Result<Vec<String>, String> {
        let target = self.root.join(build);
        let entries = std::fs::read_dir(&target)
            .map_err(|_| format!("{build} does not exist: pass the build's output directory"))?;
        let mut files = Vec::new();
        for entry in entries.flatten() {
            if let Ok(name) = entry.file_name().into_string() {
                files.push(name);
            }
        }
        files.sort();
        Ok(files)
    }

    pub fn reachable_tags(&self, revision: &str) -> Vec<String> {
        self.git(&["tag", "--merged", revision])
            .map(|out| Self::lines(&out))
            .unwrap_or_default()
    }

    pub fn origin_repository_url(&self) -> Option<String> {
        self.git(&["remote", "get-url", "origin"])
            .ok()
            .and_then(|url| normalize_repository_url(&url))
    }

    pub fn changelog_metadata(&self, config: &Config, notes: &[Note]) -> ChangelogMetadata {
        let repository_url = self.origin_repository_url();
        let mut note_metadata = IndexMap::new();
        for note in notes {
            if is_virtual_note_name(&note.name) {
                continue;
            }
            let path = note_path_of(config, &note.name);
            if let Ok(out) = self.git(&[
                "log",
                "--diff-filter=A",
                "--format=%H%x1f%s",
                "-1",
                "--",
                &path,
            ]) {
                let trimmed = out.trim();
                if !trimmed.is_empty() {
                    let (sha, subject) = trimmed.split_once('\x1f').unwrap_or((trimmed, ""));
                    if !sha.is_empty() {
                        note_metadata.insert(
                            note.name.clone(),
                            NoteMetadata {
                                commit: Some(sha.to_owned()),
                                pr: extract_pr_number(subject),
                                ..Default::default()
                            },
                        );
                    }
                }
            }
        }
        let tags = self.reachable_tags("HEAD");
        let mut previous_tags = IndexMap::new();
        for (pkg_name, pkg_cfg) in &config.packages {
            if pkg_cfg.version.is_none() {
                continue;
            }
            if let Some(tag) = config.find_latest_package_tag(pkg_name, &tags) {
                previous_tags.insert(pkg_name.clone(), tag.to_owned());
            }
        }
        ChangelogMetadata {
            repository_url,
            note_metadata,
            previous_tags,
        }
    }

    pub fn commits_since(
        &self,
        cutoff: Option<&str>,
        revision: &str,
    ) -> Result<Vec<CommitRecord>, String> {
        let range = match cutoff {
            Some(base) => format!("{base}..{revision}"),
            None => revision.to_owned(),
        };
        let output = self
            .git(&["log", "--name-only", "--format=%x1e%H%x1f%B%x1f", &range])
            .map_err(|err| match cutoff {
                Some(base) => format!(
                    "failed reading commits since `{base}` (ensure full git history is fetched, e.g. `fetch-depth: 0`, or set `release.bootstrapSha`): {err}"
                ),
                None => format!("failed reading commits at `{revision}`: {err}"),
            })?;
        let mut commits = Vec::new();
        for chunk in output.split('\x1e') {
            if chunk.trim().is_empty() {
                continue;
            }
            let mut parts = chunk.splitn(3, '\x1f');
            let Some(sha) = parts.next().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let message = parts
                .next()
                .unwrap_or_default()
                .trim_end_matches(['\r', '\n'])
                .to_owned();
            let files_part = parts.next().unwrap_or_default();
            let files: Vec<String> = files_part
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
            commits.push(CommitRecord {
                sha: sha.to_owned(),
                message,
                files,
            });
        }
        Ok(commits)
    }

    pub fn resolve_release_notes(
        &self,
        config: &Config,
        revision: &str,
    ) -> Result<(ResolvedReleaseNotes, ChangelogMetadata), Vec<String>> {
        let explicit_notes = if config.release.source == ReleaseSource::Commits {
            Vec::new()
        } else {
            let readings = self.tree_notes(config);
            if !readings.problems.is_empty() {
                return Err(readings.problems);
            }
            readings.items
        };

        let mut metadata = self.changelog_metadata(config, &explicit_notes);
        if config.release.source == ReleaseSource::Notes {
            return Ok((
                ResolvedReleaseNotes {
                    notes: explicit_notes,
                    note_metadata: IndexMap::new(),
                },
                metadata,
            ));
        }

        let tags = self.reachable_tags(revision);
        let mut cache: HashMap<Option<String>, Vec<CommitRecord>> = HashMap::new();
        let mut commits_by_package: IndexMap<String, Vec<CommitRecord>> = IndexMap::new();

        for (pkg_name, pkg_cfg) in &config.packages {
            if pkg_cfg.version.is_none() {
                continue;
            }
            let cutoff = config
                .find_latest_package_tag(pkg_name, &tags)
                .map(str::to_owned)
                .or_else(|| config.release.bootstrap_sha.clone());
            let commits = if let Some(cached) = cache.get(&cutoff) {
                cached.clone()
            } else {
                let fetched = self
                    .commits_since(cutoff.as_deref(), revision)
                    .map_err(|err| vec![err])?;
                cache.insert(cutoff.clone(), fetched.clone());
                fetched
            };
            commits_by_package.insert(pkg_name.clone(), commits);
        }

        let resolved = resolve_notes_from_commits(config, &explicit_notes, &commits_by_package);
        for (name, meta) in &resolved.note_metadata {
            metadata.note_metadata.insert(name.clone(), meta.clone());
        }
        Ok((resolved, metadata))
    }
}

pub fn collect_note_set(paths: &[String]) -> BTreeSet<String> {
    paths.iter().cloned().collect()
}

pub fn index_changes(changes: Vec<FileChange>) -> HashMap<String, FileChange> {
    changes
        .into_iter()
        .map(|c| (c.path().to_owned(), c))
        .collect()
}
