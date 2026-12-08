//! Native configuration loading from `kazix.json` or `kazix.pkl` (`pkl eval -f json`).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::config::{CONFIG_JSON_PATH, CONFIG_PKL_PATH, Config, parse_config_named};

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
    let output = Command::new("pkl")
        .args(["eval", "-f", "json"])
        .arg(path)
        .output()
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                format!(
                    "{}: pkl binary is required to evaluate {CONFIG_PKL_PATH} (install pkl or switch to {CONFIG_JSON_PATH})",
                    path.display()
                )
            } else {
                format!("{}: failed to execute pkl: {err}", path.display())
            }
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "{}: pkl eval failed (exit {}): {}",
            path.display(),
            output
                .status
                .code()
                .map_or_else(|| "signal".to_owned(), |c| c.to_string()),
            stderr.trim()
        ));
    }

    String::from_utf8(output.stdout).map_err(|err| {
        format!(
            "{}: pkl eval output was not valid UTF-8: {err}",
            path.display()
        )
    })
}

pub fn eval_pkl_file(path: &Path) -> Result<Config, String> {
    let json = eval_pkl_to_json(path)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(CONFIG_PKL_PATH);
    parse_config_named(name, &json)
}

pub fn load_config_from_dir(dir: &Path) -> Result<Config, String> {
    match find_config_in(dir)? {
        Some(ConfigSource::Json(path)) => {
            let text = std::fs::read_to_string(&path)
                .map_err(|err| format!("{}: failed to read: {err}", path.display()))?;
            parse_config_named(CONFIG_JSON_PATH, &text)
        }
        Some(ConfigSource::Pkl(path)) => eval_pkl_file(&path),
        None => Err(format!(
            "no {CONFIG_JSON_PATH} or {CONFIG_PKL_PATH} in {}",
            dir.display()
        )),
    }
}
