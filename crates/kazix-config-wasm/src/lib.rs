//! Minimal WebAssembly bindings around `kazix-core`'s pure-Rust Pkl configuration evaluator.

use std::collections::BTreeMap;

use kazix_core::config::CONFIG_PKL_PATH;
use kazix_core::pkl::{eval_pkl_source_with_files_at, eval_pkl_source_with_reader};
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen(raw_module = "./host.js")]
extern "C" {
    fn kazix_read_file(rel_path: &str) -> Option<String>;
}

#[cfg(not(target_arch = "wasm32"))]
fn kazix_read_file(_rel_path: &str) -> Option<String> {
    None
}

pub fn eval_config_to_json(
    source: &str,
    entry_path: Option<&str>,
    files_json: Option<&str>,
) -> Result<String, String> {
    let entry = entry_path.unwrap_or(CONFIG_PKL_PATH);
    let config = match files_json {
        Some(raw) => {
            let files: BTreeMap<String, String> = serde_json::from_str(raw)
                .map_err(|err| format!("{entry}: invalid virtual files map: {err}"))?;
            eval_pkl_source_with_files_at(entry, source, files)?
        }
        None => eval_pkl_source_with_reader(entry, source, |_| None)?,
    };
    serde_json::to_string(&config).map_err(|err| format!("{entry}: {err}"))
}

#[wasm_bindgen]
pub fn schema_version() -> String {
    kazix_core::crate_version().to_owned()
}

#[wasm_bindgen]
pub fn eval_config_json(
    source: &str,
    entry_path: Option<String>,
    files_json: Option<String>,
) -> Result<String, JsValue> {
    eval_config_to_json(source, entry_path.as_deref(), files_json.as_deref())
        .map_err(|err| JsValue::from_str(&err))
}

#[wasm_bindgen]
pub fn eval_config_with_host_reader(entry_path: &str, source: &str) -> Result<String, JsValue> {
    let config = eval_pkl_source_with_reader(entry_path, source, kazix_read_file)
        .map_err(|err| JsValue::from_str(&err))?;
    serde_json::to_string(&config).map_err(|err| JsValue::from_str(&format!("{entry_path}: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_non_nullable_defaults_and_rejects_path_escape() {
        let json = eval_config_to_json(
            r#"
amends "kazix:/Kazix.pkl"
packages { ["core"] = module.npmPackage("packages/core") }
"#,
            None,
            None,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["base"], "origin/main");
        assert_eq!(value["groups"], serde_json::json!({}));
        assert_eq!(value["derived"], serde_json::json!([]));
        assert_eq!(
            value["packages"]["core"]["dependsOn"],
            serde_json::json!([])
        );
        assert_eq!(value["release"]["commitTypes"], serde_json::json!({}));
        assert_eq!(value["release"]["cascadeBump"], "patch");
        assert_eq!(value["release"]["prStrategy"], "combined");
        assert_eq!(value["app"]["releaseBranches"], serde_json::json!([]));

        let err = eval_config_to_json("packages {}", Some("../escape.pkl"), None).unwrap_err();
        assert!(err.contains("escapes repository root"), "{err}");
    }
}
