// Design notes: src-tauri/DESIGN-NOTES.md § src/vault/dispatch.rs
use super::*;

pub fn dispatch<R: Runtime>(
    app: &AppHandle<R>,
    channel: &str,
    payload: &Value,
) -> Option<Result<Value, String>> {
    let pw = || {
        Zeroizing::new(
            payload
                .get("masterPassword")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        )
    };
    match channel {
        "vault.getState" => Some(Ok(state_json(app))),

        "vault.create" => {
            if vault_exists(app) {
                return Some(Err("a vault already exists".into()));
            }
            let password = pw();
            if password.is_empty() {
                return Some(Err("master password required".into()));
            }
            if password.len() < 8 {
                return Some(Err("master password must be at least 8 characters".into()));
            }
            let shared = crate::sync_vault::cached_salt(app);
            let (salt, version) = match shared {
                Some(s) => (s, KDF_V_SYNCED),
                None => {
                    let mut s = [0u8; 32];
                    if getrandom::getrandom(&mut s).is_err() {
                        return Some(Err("rng failed".into()));
                    }
                    (s.to_vec(), KDF_V_LOCAL)
                }
            };
            let kdf = crate::crypto::KdfParams::V2;
            let vk = match derive_vault_key_with(&password, &salt, kdf) {
                Ok(k) => k,
                Err(e) => return Some(Err(e)),
            };
            {
                let st = app.state::<VaultState>();
                let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.salt = salt;
                g.version = version;
                g.kdf = kdf;
                g.key = Some(vk);
                g.records = Vec::new();
                g.orphans = Vec::new();
                g.tombstones = Vec::new();
                g.created = true;
                if let Err(e) = persist(app, &g) {
                    return Some(Err(e));
                }
            }
            emit_state(app);
            emit_changed(app);
            Some(Ok(state_json(app)))
        }

        "vault.unlock" => {
            let Some(file) = read_file(app) else {
                return Some(Err("no vault to unlock".into()));
            };
            let wait = remaining_backoff_ms();
            if wait > 0 {
                return Some(Err(backoff_message(wait, false)));
            }
            let st = app.state::<VaultState>();
            if let Err(e) = st.unlock(Some(&file), &pw()) {
                FAILED_ATTEMPTS.fetch_add(1, Ordering::Relaxed);
                LAST_FAILURE_MS.store(now_ms() as u64, Ordering::Relaxed);
                let msg = backoff_message(remaining_backoff_ms(), true);
                return Some(Err(format!("{e} — {msg}")));
            }
            FAILED_ATTEMPTS.store(0, Ordering::Relaxed);
            LAST_FAILURE_MS.store(0, Ordering::Relaxed);
            match migrate_kdf(&file, &pw()) {
                Ok(Some(migrated)) => {
                    let written = vault_path(app)
                        .ok_or_else(|| "no app data dir".to_string())
                        .and_then(|p| {
                            crate::jsonstore::write_atomic_no_backup(
                                &p,
                                migrated.to_string().as_bytes(),
                            )
                            .map_err(|e| e.to_string())?;
                            let mut bak = p.into_os_string();
                            bak.push(".bak");
                            match std::fs::remove_file(&bak) {
                                Err(e) if e.kind() != std::io::ErrorKind::NotFound => eprintln!(
                                    "[aegis-vault] could not remove the pre-migration backup: {e}"
                                ),
                                _ => {}
                            }
                            Ok(())
                        });
                    match written {
                        Ok(()) => {
                            if let Err(e) = st.unlock(Some(&migrated), &pw()) {
                                return Some(Err(format!("vault migration did not reopen: {e}")));
                            }
                        }
                        Err(e) => eprintln!("[aegis-vault] KDF migration not written: {e}"),
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("[aegis-vault] KDF migration skipped: {e}"),
            }
            let mut adopt_note: Option<String> = None;
            if let Err(e) = crate::sync_vault::try_adopt(app, &pw()) {
                adopt_note = Some(e);
            }
            emit_state(app);
            emit_changed(app);
            let mut st = state_json(app);
            if let Some(note) = adopt_note {
                st["adoptionNote"] = json!(note);
            }
            Some(Ok(st))
        }

        "vault.lock" => {
            {
                let st = app.state::<VaultState>();
                let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.key = None;
                g.records.clear();
                g.orphans.clear();
                g.tombstones.clear();
            }
            emit_state(app);
            emit_changed(app);
            Some(Ok(state_json(app)))
        }

        "vault.list" => {
            let st = app.state::<VaultState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            Some(live_records(&g))
        }

        "vault.add" => {
            let input = payload.get("input").cloned().unwrap_or_else(|| json!({}));
            let site = input
                .get("site")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let username = input
                .get("username")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let password = input
                .get("password")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let notes = input
                .get("notes")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let st = app.state::<VaultState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.key.is_none() {
                return Some(Err("vault is locked".into()));
            }
            let before = g.records.clone();
            add_record(
                &mut g.records,
                &site,
                &username,
                &password,
                &notes,
                now_ms(),
            );
            if let Err(e) = persist(app, &g) {
                g.records = before;
                return Some(Err(e));
            }
            let out = live_records(&g);
            drop(g);
            emit_state(app);
            emit_changed(app);
            Some(out)
        }

        "vault.update" => {
            let uuid = payload
                .get("uuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let p = payload.get("partial").cloned().unwrap_or_else(|| json!({}));
            let opt_site_s = p.get("site").and_then(Value::as_str).map(str::to_string);
            let opt_username_s = p
                .get("username")
                .and_then(Value::as_str)
                .map(str::to_string);
            let opt_password_s = p
                .get("password")
                .and_then(Value::as_str)
                .map(str::to_string);
            let opt_notes_s = p.get("notes").and_then(Value::as_str).map(str::to_string);
            let st = app.state::<VaultState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.key.is_none() {
                return Some(Err("vault is locked".into()));
            }
            let before = g.records.clone();
            update_record(
                &mut g.records,
                &uuid,
                opt_site_s.as_deref(),
                opt_username_s.as_deref(),
                opt_password_s.as_deref(),
                opt_notes_s.as_deref(),
                now_ms(),
            );
            if let Err(e) = persist(app, &g) {
                g.records = before;
                return Some(Err(e));
            }
            let out = live_records(&g);
            drop(g);
            emit_state(app);
            emit_changed(app);
            Some(out)
        }

        "vault.remove" => {
            let uuid = payload
                .get("uuid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let st = app.state::<VaultState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.key.is_none() {
                return Some(Err("vault is locked".into()));
            }
            let removed_at = g
                .records
                .iter()
                .find(|c| c.uuid == uuid)
                .map(|c| c.updated_at);
            let before = (g.records.clone(), g.tombstones.clone());
            g.records.retain(|c| c.uuid != uuid);
            let at = now_ms().max(removed_at.map_or(i64::MIN, |a| a.saturating_add(1)));
            upsert_tombstone(&mut g.tombstones, uuid, at);
            if let Err(e) = persist(app, &g) {
                (g.records, g.tombstones) = before;
                return Some(Err(e));
            }
            let out = live_records(&g);
            drop(g);
            emit_state(app);
            emit_changed(app);
            Some(out)
        }

        "vault.search" => {
            let q = payload
                .get("q")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let st = app.state::<VaultState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            if g.key.is_none() {
                return Some(Err("vault is locked".into()));
            }
            let arr: Vec<Value> = search(&g.records, &q)
                .into_iter()
                .map(|c| {
                    json!({
                        "uuid": c.uuid, "updatedAt": c.updated_at, "site": c.site,
                        "username": c.username, "password": c.password, "notes": c.notes,
                    })
                })
                .collect();
            Some(Ok(json!(arr)))
        }

        "vault.autofill" => {
            let domain = payload.get("domain").and_then(Value::as_str).unwrap_or("");
            let want_user = payload.get("username").and_then(Value::as_str);
            let st = app.state::<VaultState>();
            match st.autofill_suggestions(domain) {
                Ok(creds) => {
                    let arr: Vec<Value> = creds
                        .into_iter()
                        .filter(|c| want_user.is_none_or(|u| c.username == u))
                        .map(|c| {
                            json!({
                                "uuid": c.uuid, "updatedAt": c.updated_at, "site": c.site,
                                "username": c.username, "password": c.password, "notes": c.notes,
                            })
                        })
                        .collect();
                    Some(Ok(json!(arr)))
                }
                Err(e) => Some(Err(e.to_string())),
            }
        }

        "vault.autofillSuggestions" => {
            let domain = payload
                .get("domain")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let st = app.state::<VaultState>();
            match st.autofill_suggestions(&domain) {
                Ok(creds) => {
                    let arr: Vec<Value> = creds
                        .into_iter()
                        .map(|c| {
                            json!({
                                "uuid": c.uuid, "updatedAt": c.updated_at, "site": c.site,
                                "username": c.username, "password": c.password, "notes": c.notes,
                            })
                        })
                        .collect();
                    Some(Ok(json!(arr)))
                }
                Err(e) => Some(Err(e.to_string())),
            }
        }

        _ => None,
    }
}
