//! Native configuration loading from `kazix.json` or `kazix.pkl` (`pkl eval -f json`).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{
    CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH, Config, parse_config_named,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigSource {
    Json(PathBuf),
    Pkl(PathBuf),
}

impl ConfigSource {
    pub fn path(&self) -> &Path {
        match self {
            Self::Json(path) | Self::Pkl(path) => path,
        }
    }

    pub fn file_name(&self) -> &'static str {
        match self {
            Self::Json(_) => CONFIG_JSON_PATH,
            Self::Pkl(_) => CONFIG_PKL_PATH,
        }
    }
}

pub fn find_config_in(dir: &Path) -> Result<Option<ConfigSource>, String> {
    let json_path = dir.join(CONFIG_JSON_PATH);
    let pkl_path = dir.join(CONFIG_PKL_PATH);
    match (json_path.is_file(), pkl_path.is_file()) {
        (true, true) => Err(format!(
            "{}: found both {CONFIG_JSON_PATH} and {CONFIG_PKL_PATH}; keep only one configuration file",
            dir.display()
        )),
        (true, false) => Ok(Some(ConfigSource::Json(json_path))),
        (false, true) => Ok(Some(ConfigSource::Pkl(pkl_path))),
        (false, false) => Ok(None),
    }
}

pub fn eval_pkl_to_json(path: &Path) -> Result<String, String> {
    eval_pkl_to_json_with_binary("pkl", path).map_err(|err| err.message(path))
}

enum PklEvalError {
    NotFound,
    Message(String),
}

impl PklEvalError {
    fn message(self, path: &Path) -> String {
        match self {
            Self::NotFound => format!(
                "{}: pkl binary is required to evaluate {CONFIG_PKL_PATH} (install pkl or switch to {CONFIG_JSON_PATH})",
                path.display()
            ),
            Self::Message(msg) => msg,
        }
    }
}

fn eval_pkl_to_json_with_binary(bin: &str, path: &Path) -> Result<String, PklEvalError> {
    let output = Command::new(bin)
        .args(["eval", "-f", "json"])
        .arg(path)
        .output()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                PklEvalError::NotFound
            } else {
                PklEvalError::Message(format!("{}: failed to execute pkl: {err}", path.display()))
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(PklEvalError::Message(format!(
            "{}: pkl eval failed (exit {}): {}",
            path.display(),
            output
                .status
                .code()
                .map_or_else(|| "signal".to_owned(), |c| c.to_string()),
            stderr.trim()
        )));
    }

    String::from_utf8(output.stdout).map_err(|err| {
        PklEvalError::Message(format!(
            "{}: pkl eval output was not valid UTF-8: {err}",
            path.display()
        ))
    })
}

pub fn eval_pkl_file(path: &Path) -> Result<Config, String> {
    eval_pkl_with_snapshot(path, None)
}

pub fn eval_pkl_with_snapshot(path: &Path, snapshot_json: Option<&str>) -> Result<Config, String> {
    eval_pkl_with_binary("pkl", path, snapshot_json)
}

fn eval_pkl_with_binary(
    bin: &str,
    path: &Path,
    snapshot_json: Option<&str>,
) -> Result<Config, String> {
    match eval_pkl_to_json_with_binary(bin, path) {
        Ok(json) => {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(CONFIG_PKL_PATH);
            parse_config_named(name, &json)
        }
        Err(PklEvalError::NotFound) => {
            if let Some(snapshot) = snapshot_json {
                parse_config_named(CONFIG_SNAPSHOT_PATH, snapshot)
            } else {
                Err(PklEvalError::NotFound.message(path))
            }
        }
        Err(err) => Err(err.message(path)),
    }
}

pub fn load_config_from_dir(dir: &Path) -> Result<Config, String> {
    match find_config_in(dir)? {
        Some(ConfigSource::Json(path)) => {
            let text = std::fs::read_to_string(&path)
                .map_err(|err| format!("{}: failed to read: {err}", path.display()))?;
            parse_config_named(CONFIG_JSON_PATH, &text)
        }
        Some(ConfigSource::Pkl(path)) => {
            let snapshot_path = dir.join(CONFIG_SNAPSHOT_PATH);
            let snapshot_json =
                if snapshot_path.is_file() {
                    Some(std::fs::read_to_string(&snapshot_path).map_err(|err| {
                        format!("{}: failed to read: {err}", snapshot_path.display())
                    })?)
                } else {
                    None
                };
            eval_pkl_with_snapshot(&path, snapshot_json.as_deref())
        }
        None => Err(format!(
            "no {CONFIG_JSON_PATH} or {CONFIG_PKL_PATH} in {}",
            dir.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse_config;

    #[test]
    fn falls_back_to_snapshot_when_pkl_binary_missing() {
        let dir = tempfile::tempdir().unwrap();
        let pkl_path = dir.path().join(CONFIG_PKL_PATH);
        std::fs::write(&pkl_path, "base = \"origin/main\"\n").unwrap();
        let snapshot =
            r#"{"base":"origin/main","packages":{"core":{"paths":["packages/core/**"]}}}"#;

        let cfg = eval_pkl_with_binary("definitely-missing-pkl-binary", &pkl_path, Some(snapshot))
            .expect("expected snapshot fallback when pkl binary is absent");
        assert!(cfg.packages.contains_key("core"));
    }

    #[test]
    fn errors_when_pkl_binary_missing_and_no_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let pkl_path = dir.path().join(CONFIG_PKL_PATH);
        std::fs::write(&pkl_path, "base = \"origin/main\"\n").unwrap();

        let err = eval_pkl_with_binary("definitely-missing-pkl-binary", &pkl_path, None)
            .expect_err("expected missing pkl binary error");
        assert!(err.contains("pkl binary is required"));
    }

    #[test]
    fn snapshot_path_counts_as_kazix_file() {
        let cfg = parse_config(r#"{"packages":{"core":{"paths":["packages/core/**"]}}}"#).unwrap();
        assert!(cfg.is_kazix_file(CONFIG_SNAPSHOT_PATH));
    }
}
