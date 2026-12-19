// Design notes: src-tauri/DESIGN-NOTES.md § src/vault/sync_bridge.rs
use super::*;

pub(crate) fn adopt_resealed<R: Runtime>(
    app: &AppHandle<R>,
    new_file: &Value,
    password: &str,
) -> Result<(), String> {
    let salt = file_salt(new_file).ok_or("re-sealed vault is missing its salt")?;
    let version = file_version(new_file);
    let kdf = file_kdf(new_file);
    let vk = derive_vault_key_with(password, &salt, kdf)?;
    let st = app
        .try_state::<VaultState>()
        .ok_or("vault state unavailable")?;
    let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    g.salt = salt;
    g.version = version;
    g.kdf = kdf;
    g.key = Some(vk);
    persist(app, &g)
}

#[derive(Debug, Default, PartialEq)]
pub struct MergeOutcome {
    pub changed: Vec<String>,
    pub quarantined: Vec<String>,
}

pub(crate) fn merge_remote<R: Runtime>(
    app: &AppHandle<R>,
    remote: &[Value],
) -> Result<MergeOutcome, String> {
    let st = app
        .try_state::<VaultState>()
        .ok_or("vault state unavailable")?;
    let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    let vk = g.key.clone().ok_or("vault is locked")?;
    let mut out = MergeOutcome::default();
    let mut tombstone_dirty = false;
    let now = now_ms();
    let before = (g.records.clone(), g.tombstones.clone());

    for r in remote {
        let Some(uuid) = r.get("uuid").and_then(Value::as_str) else {
            out.quarantined.push("<no-uuid>".into());
            continue;
        };
        if let Some(at) = r.get("updatedAt").and_then(Value::as_i64) {
            if !crate::sync_envelope::within_remote_skew(at, now) {
                eprintln!("[aegis-vault] deferring {uuid}: its stamp is too far in the future");
                continue;
            }
        }
        let cred = match open_kind(&vk, r) {
            Ok(Opened::Cred(c)) => c,
            Ok(Opened::Tombstone) => {
                let Some(at) = r.get("updatedAt").and_then(Value::as_i64) else {
                    out.quarantined.push(uuid.to_string());
                    continue;
                };
                if g.records
                    .iter()
                    .any(|c| c.uuid == uuid && c.updated_at > at)
                {
                    continue;
                }
                tombstone_dirty |= upsert_tombstone(&mut g.tombstones, uuid.to_string(), at);
                let before = g.records.len();
                g.records.retain(|c| c.uuid != uuid);
                if g.records.len() != before {
                    out.changed.push(uuid.to_string());
                }
                continue;
            }
            Err(e) => {
                eprintln!("[aegis-vault] quarantined {uuid} from sync: {e}");
                out.quarantined.push(uuid.to_string());
                continue;
            }
        };
        debug_assert_eq!(cred.uuid, uuid);
        if is_tombstoned(&g.tombstones, &cred.uuid, cred.updated_at) {
            eprintln!(
                "[aegis-vault] dropped {} — deleted at/after this edit",
                cred.uuid
            );
            let before = g.records.len();
            g.records.retain(|c| c.uuid != cred.uuid);
            if g.records.len() != before {
                out.changed.push(cred.uuid.clone());
            }
            continue;
        }
        g.tombstones.retain(|(u, _)| *u != cred.uuid);
        match g.records.iter_mut().find(|c| c.uuid == cred.uuid) {
            Some(local) => {
                if cred.updated_at > local.updated_at {
                    *local = cred;
                    out.changed.push(uuid.to_string());
                }
            }
            None => {
                g.records.push(cred);
                out.changed.push(uuid.to_string());
            }
        }
    }

    if !out.changed.is_empty() || tombstone_dirty {
        if let Err(e) = persist(app, &g) {
            (g.records, g.tombstones) = before;
            return Err(e);
        }
    }
    Ok(out)
}

pub fn unlocked_key<R: Runtime>(app: &AppHandle<R>) -> Option<Zeroizing<[u8; 32]>> {
    app.try_state::<VaultState>()?
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .key
        .clone()
}

pub fn is_synced<R: Runtime>(app: &AppHandle<R>) -> bool {
    match read_file(app) {
        Some(f) => file_version(&f) >= KDF_V_SYNCED,
        None => false,
    }
}

pub(crate) fn stamp_shared_salt<R: Runtime>(
    app: &AppHandle<R>,
    shared: &[u8],
) -> Result<bool, String> {
    let st = app
        .try_state::<VaultState>()
        .ok_or("vault state unavailable")?;
    let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    let Some(file) = read_file(app) else {
        return Ok(false);
    };
    if file_salt(&file).as_deref() != Some(shared) {
        return Ok(false);
    }
    if file_version(&file) >= KDF_V_SYNCED {
        return Ok(false);
    }
    if g.key.is_some() {
        if g.salt.as_slice() != shared {
            return Err(format!(
                "the live vault is sealed under a different salt than its file ({} bytes vs {} \
                 bytes); refusing to stamp it as account-synced",
                g.salt.len(),
                shared.len()
            ));
        }
        g.version = KDF_V_SYNCED;
        persist(app, &g)?;
        return Ok(true);
    }
    let mut out = file;
    let Some(o) = out.as_object_mut() else {
        return Err("vault file is not a JSON object".into());
    };
    o.insert("v".into(), json!(KDF_V_SYNCED));
    let p = vault_path(app).ok_or("no app data dir")?;
    let txt = serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())?;
    Ok(true)
}

pub(crate) fn emit_state_after_external_change<R: Runtime>(app: &AppHandle<R>) {
    emit_state(app);
}
