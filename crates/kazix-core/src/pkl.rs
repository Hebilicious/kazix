//! Pure-Rust, WASM-compatible Pkl configuration evaluation backed by `pklr`.
//!
//! Resolves the canonical `Kazix.pkl` schema from memory (`include_str!`) and
//! repo-relative `.pkl` imports through either an in-memory/virtual reader or
//! the native filesystem, with all network, environment, and arbitrary resource
//! access disabled.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

use pklr::{Error as PklError, EvalCapabilities, Evaluator, Result as PklResult, Value};

use crate::config::{CONFIG_PKL_PATH, Config, parse_config_named};

pub const BUNDLED_KAZIX_SCHEMA: &str = include_str!("../../../pkl/Kazix.pkl");

pub fn bundled_schema_package_uri() -> String {
    format!(
        "package://pkg.pkl-lang.org/github.com/Hebilicious/kazix/kazix@{}#/Kazix.pkl",
        crate::crate_version()
    )
}

const VIRTUAL_REPO_ROOT: &str = "/kazix-repo";
const KAZIX_SCHEME: &str = "kazix";
const KAZIX_SCHEMA_URI: &str = "kazix:/Kazix.pkl";

fn is_bundled_kazix_schema_url(url: &str) -> bool {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    clean.starts_with("https://github.com/Hebilicious/kazix/") && clean.ends_with("/Kazix.pkl")
}

fn normalize_virtual_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push("..");
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn virtual_repo_rel_path(path: &Path) -> Result<String, PklError> {
    let root = Path::new(VIRTUAL_REPO_ROOT);
    let normalized = normalize_virtual_path(path);
    let rel = normalized.strip_prefix(root).map_err(|_| {
        PklError::Eval(format!(
            "Pkl import `{}` escapes repository root",
            path.display()
        ))
    })?;
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or_else(|| {
                    PklError::Eval(format!("non-UTF-8 Pkl import path: {}", path.display()))
                })?;
                parts.push(s);
            }
            _ => {
                return Err(PklError::Eval(format!(
                    "Pkl import `{}` escapes repository root",
                    path.display()
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(PklError::Eval(format!(
            "invalid empty Pkl import path: {}",
            path.display()
        )));
    }
    Ok(parts.join("/"))
}

struct VirtualRepoCapabilities<F> {
    read_file: F,
}

impl<F> EvalCapabilities for VirtualRepoCapabilities<F>
where
    F: Fn(&str) -> Option<String> + Send + Sync,
{
    fn read_to_string(&mut self, path: &Path) -> PklResult<String> {
        let rel = virtual_repo_rel_path(path)?;
        (self.read_file)(&rel).ok_or(PklError::ImportNotFound(rel))
    }

    fn path_exists(&mut self, path: &Path) -> PklResult<bool> {
        let Ok(rel) = virtual_repo_rel_path(path) else {
            return Ok(false);
        };
        Ok((self.read_file)(&rel).is_some())
    }

    fn canonicalize(&mut self, path: &Path) -> PklResult<PathBuf> {
        let rel = virtual_repo_rel_path(path)?;
        Ok(Path::new(VIRTUAL_REPO_ROOT).join(rel))
    }

    fn read_bytes(&mut self, path: &Path) -> PklResult<Vec<u8>> {
        self.read_to_string(path).map(String::into_bytes)
    }

    fn create_dir_all(&mut self, path: &Path) -> PklResult<()> {
        Err(PklError::Unsupported(format!(
            "filesystem writes are disabled during Pkl evaluation: {}",
            path.display()
        )))
    }

    fn write_atomic(&mut self, path: &Path, _bytes: &[u8]) -> PklResult<()> {
        Err(PklError::Unsupported(format!(
            "filesystem writes are disabled during Pkl evaluation: {}",
            path.display()
        )))
    }

    fn remove_file(&mut self, path: &Path) -> PklResult<()> {
        Err(PklError::Unsupported(format!(
            "filesystem writes are disabled during Pkl evaluation: {}",
            path.display()
        )))
    }

    fn read_env(&mut self, _name: &str) -> PklResult<Option<String>> {
        Ok(None)
    }

    fn fetch_text(&mut self, url: &str) -> PklResult<String> {
        if is_bundled_kazix_schema_url(url) {
            return Ok(BUNDLED_KAZIX_SCHEMA.to_owned());
        }
        Err(PklError::Unsupported(format!(
            "network imports are disabled during Kazix Pkl evaluation: {url}"
        )))
    }

    fn fetch_bytes(&mut self, url: &str) -> PklResult<Vec<u8>> {
        if is_bundled_kazix_schema_url(url) {
            return Ok(BUNDLED_KAZIX_SCHEMA.as_bytes().to_vec());
        }
        Err(PklError::Unsupported(format!(
            "network imports are disabled during Kazix Pkl evaluation: {url}"
        )))
    }

    fn temp_dir(&mut self, _prefix: &str) -> PklResult<PathBuf> {
        Err(PklError::Unsupported(
            "temporary directories are disabled during Kazix Pkl evaluation".to_owned(),
        ))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PklPrefetchError<E> {
    Fetch(E),
    LimitExceeded(usize),
}

fn configure_evaluator(caps: impl EvalCapabilities + 'static) -> Result<Evaluator, String> {
    let mut evaluator = Evaluator::with_capabilities(caps);
    evaluator.set_allowed_resources(Vec::new());
    evaluator
        .set_module_reader(KAZIX_SCHEME, |uri: &str| {
            if uri == KAZIX_SCHEMA_URI {
                Ok(Some(BUNDLED_KAZIX_SCHEMA.to_owned()))
            } else {
                Ok(None)
            }
        })
        .map_err(|err| format!("failed to register bundled Kazix Pkl reader: {err}"))?;
    Ok(evaluator)
}

fn strip_null_object_properties(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            for v in map.values_mut() {
                strip_null_object_properties(v);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                strip_null_object_properties(item);
            }
        }
        _ => {}
    }
}

fn value_to_config(
    source_name: &str,
    evaluator: &mut Evaluator,
    value: Value,
) -> Result<Config, String> {
    let converted = evaluator
        .apply_converters(value)
        .map_err(|err| format!("{source_name}: {err}"))?;
    let mut json = converted
        .try_to_json()
        .map_err(|err| format!("{source_name}: {err}"))?;
    strip_null_object_properties(&mut json);
    let json_text = serde_json::to_string(&json).map_err(|err| format!("{source_name}: {err}"))?;
    parse_config_named(source_name, &json_text)
}

pub fn normalize_repo_rel_path(raw: &str) -> Result<String, String> {
    let posix = raw.replace('\\', "/");
    if posix.starts_with('/') {
        return Err(format!("Pkl path `{raw}` escapes repository root"));
    }
    let candidate = Path::new(VIRTUAL_REPO_ROOT).join(&posix);
    virtual_repo_rel_path(&candidate).map_err(|err| err.to_string())
}

pub fn eval_pkl_source_with_reader<F>(
    source_name: &str,
    source: &str,
    read_file: F,
) -> Result<Config, String>
where
    F: Fn(&str) -> Option<String> + Send + Sync + 'static,
{
    let normalized_source = normalize_repo_rel_path(source_name)?;
    let mut evaluator = configure_evaluator(VirtualRepoCapabilities { read_file })?;
    let root = Path::new(VIRTUAL_REPO_ROOT);
    evaluator.set_base_path(root);
    let entry_path = root.join(&normalized_source);
    let value = evaluator
        .eval_source(source, &entry_path)
        .map_err(|err| format!("{normalized_source}: {err}"))?;
    value_to_config(&normalized_source, &mut evaluator, value)
}

pub fn eval_pkl_source(source: &str) -> Result<Config, String> {
    eval_pkl_source_with_reader(CONFIG_PKL_PATH, source, |_| None)
}

pub fn eval_pkl_source_with_files(
    source: &str,
    files: BTreeMap<String, String>,
) -> Result<Config, String> {
    eval_pkl_source_with_files_at(CONFIG_PKL_PATH, source, files)
}

pub fn eval_pkl_source_with_files_at(
    entry_path: &str,
    source: &str,
    files: BTreeMap<String, String>,
) -> Result<Config, String> {
    let normalized_entry = normalize_repo_rel_path(entry_path)?;
    let mut normalized_files = BTreeMap::new();
    for (key, value) in files {
        let normalized_key = normalize_repo_rel_path(&key)?;
        if normalized_files
            .insert(normalized_key.clone(), value)
            .is_some()
        {
            return Err(format!(
                "duplicate Pkl virtual file path after normalization: `{normalized_key}`"
            ));
        }
    }
    eval_pkl_source_with_reader(&normalized_entry, source, move |rel| {
        normalized_files.get(rel).cloned()
    })
}

#[cfg(feature = "native")]
pub fn eval_pkl_path_in_root(root: &Path, path: &Path) -> Result<Config, String> {
    let canonical_root = std::fs::canonicalize(root)
        .map_err(|err| format!("failed to resolve Pkl root {}: {err}", root.display()))?;
    let canonical_entry = std::fs::canonicalize(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let rel = canonical_entry.strip_prefix(&canonical_root).map_err(|_| {
        format!(
            "Pkl config `{}` escapes repository root `{}`",
            path.display(),
            root.display()
        )
    })?;
    let mut parts = Vec::new();
    for component in rel.components() {
        match component {
            Component::Normal(seg) => {
                let s = seg
                    .to_str()
                    .ok_or_else(|| format!("non-UTF-8 Pkl config path: {}", path.display()))?;
                parts.push(s);
            }
            _ => {
                return Err(format!(
                    "Pkl config `{}` escapes repository root `{}`",
                    path.display(),
                    root.display()
                ));
            }
        }
    }
    let source_name = if parts.is_empty() {
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(CONFIG_PKL_PATH)
            .to_owned()
    } else {
        parts.join("/")
    };
    let source = std::fs::read_to_string(&canonical_entry)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    eval_pkl_source_with_reader(&source_name, &source, move |rel_import| {
        let canon = std::fs::canonicalize(canonical_root.join(rel_import)).ok()?;
        if !canon.starts_with(&canonical_root) {
            return None;
        }
        std::fs::read_to_string(&canon).ok()
    })
}

#[cfg(feature = "native")]
pub fn eval_pkl_path(path: &Path) -> Result<Config, String> {
    let root = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    eval_pkl_path_in_root(root, path)
}

/// Collect normalized repo-relative `.pkl` import paths declared in `source`
/// at `module_rel_path` (for example `"kazix.pkl"` or `"config/base.pkl"`).
///
/// Remote/scheme URIs (`package://`, `pkl:`, `kazix:`, `https://`, etc.) are
/// skipped; relative paths that climb above the repository root return an error.
pub fn collect_relative_pkl_imports(
    source: &str,
    module_rel_path: &str,
) -> Result<Vec<String>, String> {
    let normalized_module = normalize_repo_rel_path(module_rel_path)?;
    let tokens = pklr::lexer::lex_named(source, &normalized_module)
        .map_err(|err| format!("{normalized_module}: {err}"))?;
    let imports = pklr::parser::collect_imports(&tokens);
    let module_virtual = Path::new(VIRTUAL_REPO_ROOT).join(&normalized_module);
    let base_dir = module_virtual
        .parent()
        .unwrap_or_else(|| Path::new(VIRTUAL_REPO_ROOT));

    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for uri in imports {
        if has_uri_scheme(&uri) || uri.starts_with("...") || uri.contains('*') {
            continue;
        }
        let candidate = base_dir.join(&uri);
        let rel = virtual_repo_rel_path(&candidate)
            .map_err(|err| format!("{normalized_module}: {err}"))?;
        if seen.insert(rel.clone()) {
            out.push(rel);
        }
    }
    Ok(out)
}

/// Resolve all transitive repo-relative `.pkl` imports reachable from
/// `entry_source` at `CONFIG_PKL_PATH` using an async fetcher (for example
/// GitHub API reads in `kazix-app`).
pub async fn prefetch_relative_pkl_imports<F, Fut, E>(
    entry_source: &str,
    mut fetch: F,
) -> Result<BTreeMap<String, String>, PklPrefetchError<E>>
where
    F: FnMut(String) -> Fut,
    Fut: std::future::Future<Output = Result<Option<String>, E>>,
{
    const MAX_IMPORTED_FILES: usize = 64;

    let mut files = BTreeMap::new();
    files.insert(CONFIG_PKL_PATH.to_owned(), entry_source.to_owned());

    let mut queue = VecDeque::new();
    let mut visited = BTreeSet::new();
    visited.insert(CONFIG_PKL_PATH.to_owned());

    if let Ok(initial) = collect_relative_pkl_imports(entry_source, CONFIG_PKL_PATH) {
        for rel in initial {
            if visited.insert(rel.clone()) {
                if visited.len() > MAX_IMPORTED_FILES {
                    return Err(PklPrefetchError::LimitExceeded(MAX_IMPORTED_FILES));
                }
                queue.push_back(rel);
            }
        }
    }

    while let Some(rel) = queue.pop_front() {
        let Some(content) = fetch(rel.clone()).await.map_err(PklPrefetchError::Fetch)? else {
            continue;
        };
        if let Ok(nested) = collect_relative_pkl_imports(&content, &rel) {
            for next in nested {
                if visited.insert(next.clone()) {
                    if visited.len() > MAX_IMPORTED_FILES {
                        return Err(PklPrefetchError::LimitExceeded(MAX_IMPORTED_FILES));
                    }
                    queue.push_back(next);
                }
            }
        }
        files.insert(rel, content);
    }

    Ok(files)
}

fn has_uri_scheme(uri: &str) -> bool {
    let Some((scheme, _)) = uri.split_once(':') else {
        return false;
    };
    !scheme.is_empty()
        && scheme
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}
