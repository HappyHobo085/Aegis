// Design notes: src-tauri/DESIGN-NOTES.md § src/sync/dispatch.rs
use super::*;

pub(super) fn registration_code(payload: &Value) -> Option<String> {
    payload
        .get("registrationCode")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(String::from)
}

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    match channel {
        "sync.getState" => Some(Ok(state_json(app))),

        "sync.enableNew" => {
            let root = match crypto::generate_root() {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            let phrase = match crypto::root_to_phrase(&root) {
                Ok(p) => p,
                Err(e) => return Some(Err(e)),
            };
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .map(String::from);
            unlock_with_root(app, root, passphrase, registration_code(payload));
            Some(Ok(json!({ "recoveryPhrase": phrase })))
        }

        "sync.enableFromPhrase" => {
            let phrase = payload.get("phrase").and_then(Value::as_str).unwrap_or("");
            let root = match crypto::phrase_to_root(phrase) {
                Ok(r) => r,
                Err(e) => return Some(Err(e)),
            };
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .map(String::from);
            unlock_with_root(app, root, passphrase, registration_code(payload));
            Some(Ok(state_json(app)))
        }

        "sync.unlock" => {
            let passphrase = payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or("");
            if passphrase.trim().is_empty() {
                return Some(Err("passphrase required".into()));
            }
            let root = match sync_keystore::unlock_with_passphrase(app, passphrase) {
                Ok(root) => root,
                Err(e) => return Some(Err(e)),
            };
            unlock_with_root(app, root, Some(passphrase.to_string()), None);
            Some(Ok(state_json(app)))
        }

        "sync.disable" => {
            let forget = payload
                .get("forget")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            set_disabled_flag(app, true);
            {
                let st = app.state::<SyncState>();
                let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.root = None;
                g.device_seed = None;
                g.enabled = false;
                g.status = Status::Disabled;
                g.account_id.clear();
                g.device_id.clear();
            }
            if forget {
                sync_keystore::clear_root(app);
                let st = app.state::<SyncState>();
                st.0.lock().unwrap_or_else(|e| e.into_inner()).backing = "none".into();
            }
            emit_state(app);
            Some(Ok(state_json(app)))
        }

        "sync.syncNow" => {
            nudge(app);
            Some(Ok(state_json(app)))
        }

        "sync.testConnection" => {
            let url = payload.get("url").and_then(Value::as_str).unwrap_or("");
            Some(Ok(test_connection(app, url)))
        }

        "sync.getRecoveryPhrase" => {
            if !payload
                .get("confirm")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return Some(Err("confirmation required".into()));
            }
            let st = app.state::<SyncState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            match &g.root {
                Some(root) => match crypto::root_to_phrase(root) {
                    Ok(phrase) => Some(Ok(json!({ "recoveryPhrase": phrase }))),
                    Err(e) => Some(Err(e)),
                },
                None => Some(Err("sync is locked".into())),
            }
        }

        "sync.listDevices" => {
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Ok(json!([]))),
                }
            };
            let server = crate::settings::sync_server_url(app);
            if server.trim().is_empty() {
                return Some(Ok(json!([])));
            }
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            match http(
                "GET",
                format!("{base}/v1/devices"),
                &signer,
                None,
                INTERACTIVE_TIMEOUT_SECS,
            ) {
                Ok(v) => {
                    let this = app
                        .state::<SyncState>()
                        .0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .device_id
                        .clone();
                    let owner = v
                        .get("ownerDeviceId")
                        .and_then(Value::as_str)
                        .map(String::from);
                    let rows = |key: &str, pending: bool| -> Vec<Value> {
                        v.get(key)
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                            .into_iter()
                            .map(|mut d| {
                                let id =
                                    d.get("deviceId").and_then(Value::as_str).map(String::from);
                                let is_this = id.as_deref() == Some(this.as_str());
                                let is_owner = id.is_some() && id == owner;
                                if let Some(o) = d.as_object_mut() {
                                    o.insert("isThisDevice".into(), json!(is_this));
                                    o.insert("isOwner".into(), json!(is_owner));
                                    o.insert("pending".into(), json!(pending));
                                }
                                d
                            })
                            .collect()
                    };
                    let mut devices = rows("devices", false);
                    devices.extend(rows("pending", true));
                    Some(Ok(json!(devices)))
                }
                Err(e) => Some(Err(e)),
            }
        }

        "sync.removeDevice" => {
            let device_id = payload
                .get("deviceId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Err("sync is locked".into())),
                }
            };
            let server = crate::settings::sync_server_url(app);
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            let result = http(
                "POST",
                format!("{base}/v1/devices/remove"),
                &signer,
                Some(json!({ "deviceId": device_id })),
                INTERACTIVE_TIMEOUT_SECS,
            );
            if let Err(e) = result {
                return Some(Err(format!("failed to remove device: {e}")));
            }
            let is_self = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                !device_id.is_empty() && g.device_id == device_id
            };
            if is_self {
                if let Some(Err(e)) = dispatch(app, "sync.disable", &json!({ "forget": false })) {
                    return Some(Err(e));
                }
                return Some(Ok(json!([])));
            }
            dispatch(app, "sync.listDevices", &Value::Null)
        }

        "sync.approveDevice" => {
            let device_id = payload
                .get("deviceId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if device_id.is_empty() {
                return Some(Err("deviceId required".into()));
            }
            let (account_id, device_seed) = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                match &g.device_seed {
                    Some(s) => (g.account_id.clone(), Zeroizing::new(**s)),
                    None => return Some(Err("sync is locked".into())),
                }
            };
            let server = crate::settings::sync_server_url(app);
            let base = match validated_base_for(app, &server) {
                Ok(b) => b,
                Err(e) => return Some(Err(e)),
            };
            let signer = RequestSigner {
                base: &base,
                account_id: &account_id,
                device_seed: &device_seed,
            };
            if let Err(e) = http(
                "POST",
                format!("{base}/v1/devices/approve"),
                &signer,
                Some(json!({ "deviceId": device_id })),
                INTERACTIVE_TIMEOUT_SECS,
            ) {
                return Some(Err(format!("failed to approve device: {e}")));
            }
            dispatch(app, "sync.listDevices", &Value::Null)
        }

        _ => None,
    }
}
