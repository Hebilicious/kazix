//! Native filesystem configuration discovery and pure-Rust Pkl loading.

use std::path::{Path, PathBuf};

use crate::config::{
    CONFIG_JSON_PATH, CONFIG_PKL_PATH, CONFIG_SNAPSHOT_PATH, Config, retired_json_config_error,
    retired_snapshot_config_error,
};
use crate::pkl::eval_pkl_path;

pub fn find_config_in(dir: &Path) -> Result<Option<PathBuf>, String> {
    let json_path = dir.join(CONFIG_JSON_PATH);
    if json_path.is_file() {
        return Err(retired_json_config_error(&dir.display().to_string()));
    }
    let snapshot_path = dir.join(CONFIG_SNAPSHOT_PATH);
    if snapshot_path.is_file() {
        return Err(retired_snapshot_config_error(&dir.display().to_string()));
    }
    let pkl_path = dir.join(CONFIG_PKL_PATH);
    if pkl_path.is_file() {
        return Ok(Some(pkl_path));
    }
    Ok(None)
}

pub fn eval_pkl_file(path: &Path) -> Result<Config, String> {
    eval_pkl_path(path)
}

pub fn load_config_from_dir(dir: &Path) -> Result<Config, String> {
    match find_config_in(dir)? {
        Some(path) => eval_pkl_path(&path),
        None => Err(format!("no {CONFIG_PKL_PATH} in {}", dir.display())),
    }
}
