// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_identity.rs
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{json, Value};
use tauri::{AppHandle, Runtime};

static NODE_ID: OnceLock<String> = OnceLock::new();

fn path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-device.json"))
}

pub fn node_id<R: Runtime>(app: &AppHandle<R>) -> String {
    NODE_ID
        .get_or_init(|| {
            if let Some(p) = path(app) {
                if let Some(id) = crate::jsonstore::read_with_backup(&p)
                    .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    .and_then(|v| v.get("nodeId").and_then(Value::as_str).map(String::from))
                    .filter(|id| !id.is_empty())
                {
                    return id;
                }
                let id = uuid::Uuid::new_v4().to_string();
                let txt =
                    serde_json::to_string_pretty(&json!({ "nodeId": id })).unwrap_or_default();
                if let Err(e) = crate::jsonstore::write_atomic(&p, txt.as_bytes()) {
                    eprintln!(
                        "[aegis] failed to persist sync node id (it will change next launch): {e}"
                    );
                }
                return id;
            }
            uuid::Uuid::new_v4().to_string()
        })
        .clone()
}
