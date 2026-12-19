// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_vault.rs
use serde_json::{json, Value};
use std::sync::Mutex;
use tauri::{AppHandle, Runtime};

use crate::crypto::{hex, unhex};
use crate::vault;

pub(crate) const NS_META: &str = "pwvault-meta";

const META_UUID: &str = "meta";

const META_NODE: &str = "vault";

const CACHE_FILE: &str = "vault-sync.json";

fn cache_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app).ok().map(|d| d.join(CACHE_FILE))
}

pub(crate) fn cached_salt<R: Runtime>(app: &AppHandle<R>) -> Option<Vec<u8>> {
    cached(app).and_then(|c| unhex(c.get("salt")?.as_str()?))
}

fn cached_hlc<R: Runtime>(app: &AppHandle<R>) -> Option<crate::sync_envelope::Hlc> {
    let v = cached(app)?;
    crate::sync_envelope::from_value(&v)
}

fn cached<R: Runtime>(app: &AppHandle<R>) -> Option<Value> {
    crate::jsonstore::read_value_with_backup(&cache_path(app)?)
}

pub(crate) fn set_cached_salt<R: Runtime>(
    app: &AppHandle<R>,
    salt: &[u8],
    hlc: Option<&crate::sync_envelope::Hlc>,
) -> Result<(), String> {
    let p = cache_path(app).ok_or("no app data dir")?;
    let mut body = json!({ "v": vault::KDF_V_SYNCED, "salt": hex(salt) });
    if let Some(h) = hlc {
        body["hlc"] = serde_json::to_value(h).map_err(|e| e.to_string())?;
    }
    let txt = serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())
}

pub fn read_for_sync<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    let Some(file) = vault::read_file(app) else {
        return Vec::new();
    };
    file.get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn local_meta_record<R: Runtime>(app: &AppHandle<R>, remote_published: bool) -> Option<Value> {
    let salt = vault::file_salt(&vault::read_file(app)?)?;
    if !vault::is_synced(app) && (remote_published || !vault_sync_opted_in(app)) {
        return None;
    }
    let hlc = match (cached_salt(app), cached_hlc(app)) {
        (Some(cached_salt), Some(h)) if cached_salt == salt => h,
        _ => crate::sync_envelope::tick(META_NODE, crate::jsonstore::now_ms()),
    };
    Some(json!({
        "uuid": META_UUID,
        "hlc": serde_json::to_value(&hlc).ok()?,
        "salt": hex(&salt),
        "v": vault::KDF_V_SYNCED,
    }))
}

pub(crate) fn try_adopt<R: Runtime>(app: &AppHandle<R>, password: &str) -> Result<(), String> {
    if !vault_sync_opted_in(app) {
        return Ok(());
    }
    let Some(shared) = cached_salt(app) else {
        return Ok(());
    };
    let Some(file) = vault::read_file(app) else {
        return Ok(());
    };
    let cur = vault::file_salt(&file);
    if cur.as_deref() == Some(shared.as_slice()) {
        if vault::file_version(&file) < vault::KDF_V_SYNCED {
            adopt(app, password, &file, &shared)?;
        }
        return Ok(());
    }
    adopt(app, password, &file, &shared)
}

fn adopt<R: Runtime>(
    app: &AppHandle<R>,
    password: &str,
    file: &Value,
    shared: &[u8],
) -> Result<(), String> {
    let next = vault::reseal_with_salt(file, password, shared).map_err(|e| e.to_string())?;
    let count = next
        .get("records")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    let p = vault::vault_path(app).ok_or("no app data dir")?;
    let txt = serde_json::to_string_pretty(&next).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())?;
    vault::adopt_resealed(app, &next, password)?;
    set_cached_salt(app, shared, None)?;
    eprintln!(
        "[aegis-vault] adopted the account's shared vault salt ({count} record(s) re-sealed)"
    );
    Ok(())
}

fn vault_sync_opted_in<R: Runtime>(app: &AppHandle<R>) -> bool {
    crate::settings::sync_vault(app) && crate::sync::is_enabled(app)
}

pub fn is_sync_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    if !vault_sync_opted_in(app) {
        return false;
    }
    if !vault::is_synced(app) {
        return false;
    }
    vault::unlocked_key(app).is_some()
}

pub(crate) fn sync_vault_once<R: Runtime>(
    app: &AppHandle<R>,
    base: &str,
    account_id: &str,
    device_seed: &[u8; 32],
    root: &crate::crypto::RootSecret,
    gen: u64,
) -> Result<(Vec<String>, Vec<String>), String> {
    let remote_published = Mutex::new(false);
    let published: Mutex<Option<(Vec<u8>, crate::sync_envelope::Hlc)>> = Mutex::new(None);
    let meta_changed = crate::sync::sync_ns(
        app,
        base,
        NS_META,
        &crate::crypto::data_key(root, NS_META),
        account_id,
        device_seed,
        gen,
        || {
            let remote = *remote_published.lock().unwrap_or_else(|e| e.into_inner());
            let Some(rec) = local_meta_record(app, remote) else {
                return Vec::new();
            };
            if let Some((salt, hlc)) = rec
                .get("salt")
                .and_then(Value::as_str)
                .and_then(unhex)
                .zip(crate::sync_envelope::from_value(&rec))
            {
                if let Ok(mut p) = published.lock() {
                    *p = Some((salt, hlc));
                }
            }
            vec![rec]
        },
        |remote| {
            let mut ch = Vec::new();
            for r in remote {
                if r.get("uuid").and_then(Value::as_str) != Some(META_UUID) {
                    continue;
                }
                let Some(salt) = r.get("salt").and_then(Value::as_str).and_then(unhex) else {
                    eprintln!("[aegis-vault] published meta record has no usable salt");
                    continue;
                };
                if salt.len() != 32 {
                    eprintln!(
                        "[aegis-vault] published meta salt is {} bytes, want 32",
                        salt.len()
                    );
                    continue;
                }
                if let Ok(mut seen) = remote_published.lock() {
                    *seen = true;
                }
                if cached_salt(app).as_deref() == Some(salt.as_slice()) {
                    continue;
                }
                let hlc = crate::sync_envelope::from_value(r);
                match set_cached_salt(app, &salt, hlc.as_ref()) {
                    Ok(()) => ch.push(META_UUID.to_string()),
                    Err(e) => eprintln!("[aegis-vault] could not cache the shared salt: {e}"),
                }
            }
            Ok(ch)
        },
    )?;
    let mut changed = meta_changed;

    if let Some((salt, hlc)) = published.into_inner().unwrap_or(None) {
        if let Err(e) = set_cached_salt(app, &salt, Some(&hlc)) {
            eprintln!("[aegis-vault] could not cache the published vault salt: {e}");
        }
    }
    if let Some(shared) = cached_salt(app) {
        match vault::stamp_shared_salt(app, &shared) {
            Ok(true) => {
                eprintln!(
                    "[aegis-vault] this vault is the account's vault now (its records were \
                     already sealed under the published salt)"
                );
                vault::emit_state_after_external_change(app);
            }
            Ok(false) => {}
            Err(e) => eprintln!("[aegis-vault] could not mark the vault account-synced: {e}"),
        }
    }

    if !is_sync_enabled(app) {
        return Ok((changed, Vec::new()));
    }

    let quarantined: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let record_changed = crate::sync::sync_ns(
        app,
        base,
        vault::NS,
        &crate::crypto::data_key(root, vault::NS),
        account_id,
        device_seed,
        gen,
        || read_for_sync_with_hlc(app),
        |remote| match vault::merge_remote(app, remote) {
            Ok(outcome) => {
                if let Ok(mut q) = quarantined.lock() {
                    q.extend(outcome.quarantined);
                }
                Ok(outcome.changed)
            }
            Err(e) if vault::unlocked_key(app).is_none() => {
                eprintln!("[aegis-vault] record merge skipped: {e}");
                Ok(Vec::new())
            }
            Err(e) => Err(format!("vault merge could not be saved: {e}")),
        },
    )?;
    changed.extend(record_changed);

    let quarantined = quarantined.into_inner().unwrap_or_default();
    Ok((changed, quarantined))
}

fn uuid_digest(uuid: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in uuid.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn synth_hlc(rec: &Value) -> Value {
    let ts = rec.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    let counter = uuid_digest(rec.get("uuid").and_then(Value::as_str).unwrap_or(""));
    json!({ "wall_ms": ts, "counter": counter, "node": META_NODE })
}

fn read_for_sync_with_hlc<R: Runtime>(app: &AppHandle<R>) -> Vec<Value> {
    read_for_sync(app)
        .into_iter()
        .map(|mut r| {
            let hlc = synth_hlc(&r);
            if let Some(o) = r.as_object_mut() {
                o.entry("hlc".to_string()).or_insert_with(|| hlc);
            }
            r
        })
        .collect()
}

#[cfg(test)]
mod tests;
