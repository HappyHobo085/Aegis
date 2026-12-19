// Design notes: src-tauri/DESIGN-NOTES.md § src/vault/mod.rs
use crate::crypto::{hex, unhex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, Runtime};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

mod backoff;
mod dispatch;
mod seal;
mod sync_bridge;

use backoff::*;
pub use dispatch::*;
pub use seal::*;
pub use sync_bridge::*;

#[derive(Default)]
pub struct Inner {
    key: Option<Zeroizing<[u8; 32]>>,
    records: Vec<Cred>,
    orphans: Vec<Value>,
    tombstones: Vec<(String, i64)>,
    salt: Vec<u8>,
    version: u64,
    created: bool,
    kdf: crate::crypto::KdfParams,
}

pub struct VaultState(pub Mutex<Inner>);

impl Default for crate::crypto::KdfParams {
    fn default() -> Self {
        crate::crypto::KdfParams::V1
    }
}

impl Default for VaultState {
    fn default() -> Self {
        VaultState(Mutex::new(Inner::default()))
    }
}

#[derive(Debug, PartialEq)]
pub enum VaultError {
    Locked,
    WrongPassword,
    Crypto(String),
    NotCreated,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultError::Locked => write!(f, "vault is locked"),
            VaultError::WrongPassword => write!(f, "wrong master password"),
            VaultError::Crypto(e) => write!(f, "crypto error: {e}"),
            VaultError::NotCreated => write!(f, "vault not yet created"),
        }
    }
}

impl From<String> for VaultError {
    fn from(s: String) -> Self {
        VaultError::Crypto(s)
    }
}

#[allow(dead_code)]
impl VaultState {
    pub fn unlock(&self, file: Option<&Value>, password: &str) -> Result<(), VaultError> {
        let file = file.ok_or(VaultError::NotCreated)?;
        let unlocked = unlock_vault(file, password)?;
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.key = Some(unlocked.key);
        inner.records = unlocked.records;
        inner.orphans = unlocked.orphans;
        inner.tombstones = unlocked.tombstones;
        inner.created = true;
        if let Some(s) = file_salt(file) {
            inner.salt = s;
        }
        inner.version = file_version(file);
        inner.kdf = file_kdf(file);
        Ok(())
    }

    pub fn create(&self, password: &str) -> Result<Value, VaultError> {
        let (file, vk) = init_vault(password)?;
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let salt = file_salt(&file).unwrap_or_default();
        inner.key = Some(vk);
        inner.records = Vec::new();
        inner.salt = salt;
        inner.version = file_version(&file);
        inner.kdf = file_kdf(&file);
        inner.created = true;
        Ok(file)
    }

    pub fn lock(&self) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.key = None;
        inner.records.clear();
        inner.records.shrink_to_fit();
        inner.orphans.clear();
        inner.tombstones.clear();
    }

    pub fn is_unlocked(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .key
            .is_some()
    }

    pub fn list(&self) -> Result<Vec<Cred>, VaultError> {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.key.is_none() {
            return Err(VaultError::Locked);
        }
        Ok(inner.records.clone())
    }

    pub fn upsert(&self, cred: Cred) -> Result<Value, VaultError> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let vk = Zeroizing::new(*inner.key.as_deref().ok_or(VaultError::Locked)?);
        if let Some(pos) = inner.records.iter().position(|r| r.uuid == cred.uuid) {
            inner.records[pos] = cred;
        } else {
            inner.records.push(cred);
        }
        let file =
            seal_vault_versioned(&inner.salt, &vk, &inner.records, inner.version, inner.kdf)?;
        Ok(file)
    }

    pub fn remove(&self, uuid: &str) -> Result<Value, VaultError> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let vk = Zeroizing::new(*inner.key.as_deref().ok_or(VaultError::Locked)?);
        inner.records.retain(|r| r.uuid != uuid);
        let file =
            seal_vault_versioned(&inner.salt, &vk, &inner.records, inner.version, inner.kdf)?;
        Ok(file)
    }

    pub fn autofill_suggestions(&self, domain: &str) -> Result<Vec<Cred>, VaultError> {
        let inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.key.is_none() {
            return Err(VaultError::Locked);
        }
        let needle = domain.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(Vec::new());
        }
        Ok(inner
            .records
            .iter()
            .filter(|c| {
                let site = c.site.trim().to_lowercase();
                site == needle || (site.contains('.') && needle.ends_with(&format!(".{site}")))
            })
            .cloned()
            .collect())
    }
}

pub fn add_record(
    recs: &mut Vec<Cred>,
    site: &str,
    username: &str,
    password: &str,
    notes: &str,
    now: i64,
) -> Cred {
    let c = Cred {
        uuid: uuid::Uuid::new_v4().to_string(),
        updated_at: now,
        site: site.to_string(),
        username: username.to_string(),
        password: password.to_string(),
        notes: notes.to_string(),
    };
    recs.push(c.clone());
    c
}

pub fn update_record(
    recs: &mut [Cred],
    uuid: &str,
    site: Option<&str>,
    username: Option<&str>,
    password: Option<&str>,
    notes: Option<&str>,
    now: i64,
) -> bool {
    if let Some(c) = recs.iter_mut().find(|c| c.uuid == uuid) {
        if let Some(v) = site {
            c.site = v.to_string();
        }
        if let Some(v) = username {
            c.username = v.to_string();
        }
        if let Some(v) = password {
            c.password = v.to_string();
        }
        if let Some(v) = notes {
            c.notes = v.to_string();
        }
        c.updated_at = now.max(c.updated_at.saturating_add(1));
        true
    } else {
        false
    }
}

pub fn search<'a>(recs: &'a [Cred], q: &str) -> Vec<&'a Cred> {
    let needle = q.trim().to_lowercase();
    recs.iter()
        .filter(|c| {
            needle.is_empty()
                || c.site.to_lowercase().contains(&needle)
                || c.username.to_lowercase().contains(&needle)
        })
        .collect()
}

pub fn vault_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app).ok().map(|d| d.join("vault.json"))
}

pub fn vault_exists<R: Runtime>(app: &AppHandle<R>) -> bool {
    vault_path(app).map(|p| p.exists()).unwrap_or(false)
}

pub fn read_file<R: Runtime>(app: &AppHandle<R>) -> Option<Value> {
    vault_path(app)
        .and_then(|p| crate::jsonstore::read_with_backup(&p))
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
}

pub fn persist<R: Runtime>(app: &AppHandle<R>, g: &Inner) -> Result<(), String> {
    let vk = g.key.as_ref().ok_or("vault is locked")?;
    let verifier = seal_verifier(vk)?;
    let mut records = Vec::with_capacity(g.records.len() + g.tombstones.len() + g.orphans.len());
    for c in &g.records {
        records.push(seal_record(vk, c)?);
    }
    let cutoff = now_ms().saturating_sub(crate::sync_stores::TOMBSTONE_GC_AGE_MS);
    for (uuid, at) in g.tombstones.iter().filter(|(_, at)| *at >= cutoff) {
        records.push(seal_tombstone(vk, uuid, *at)?);
    }
    records.extend(g.orphans.iter().cloned());
    let file = file_json_kdf(&g.salt, verifier, &records, g.version, g.kdf);
    let p = vault_path(app).ok_or("no app data dir")?;
    let txt = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
    crate::jsonstore::write_atomic(&p, txt.as_bytes()).map_err(|e| e.to_string())
}

fn now_ms() -> i64 {
    crate::jsonstore::now_ms()
}

fn state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    let g = app.state::<VaultState>();
    let (created, unlocked, count, undecryptable) = {
        let g = g.0.lock().unwrap_or_else(|e| e.into_inner());
        (g.created, g.key.is_some(), g.records.len(), g.orphans.len())
    };
    json!({
        "exists": created || vault_exists(app),
        "unlocked": unlocked,
        "count": count,
        "undecryptable": undecryptable,
        "syncEnabled": crate::sync_vault::is_sync_enabled(app),
    })
}

fn emit_state<R: Runtime>(app: &AppHandle<R>) {
    crate::emit_event(app, "vault.state", state_json(app));
}

fn emit_changed<R: Runtime>(app: &AppHandle<R>) {
    crate::emit_event(app, "vault.changed", json!(null));
}

fn live_records(g: &Inner) -> Result<Value, String> {
    g.key
        .as_ref()
        .ok_or_else(|| "vault is locked".to_string())?;
    let arr: Vec<Value> = g
        .records
        .iter()
        .map(|c| {
            json!({
                "uuid": c.uuid, "updatedAt": c.updated_at, "site": c.site,
                "username": c.username, "password": c.password, "notes": c.notes,
            })
        })
        .collect();
    Ok(json!(arr))
}

#[cfg(test)]
mod tests;
