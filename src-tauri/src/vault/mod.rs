// Design notes: src-tauri/DESIGN-NOTES.md § src/vault.rs
use crate::crypto::{hex, unhex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, Runtime};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

static FAILED_ATTEMPTS: AtomicU32 = AtomicU32::new(0);

static LAST_FAILURE_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

const BACKOFF_MAX_MS: u64 = 300_000;

fn backoff_ms(attempts: u32) -> u64 {
    if attempts < 3 {
        return 0;
    }
    let exp = (attempts - 3).min(20);
    1_000u64
        .saturating_mul(2u64.saturating_pow(exp))
        .min(BACKOFF_MAX_MS)
}

fn remaining_backoff_ms() -> u64 {
    let attempts = FAILED_ATTEMPTS.load(Ordering::Relaxed);
    let window = backoff_ms(attempts);
    if window == 0 {
        return 0;
    }
    let last = LAST_FAILURE_MS.load(Ordering::Relaxed);
    if last == 0 {
        return 0;
    }
    let elapsed = (now_ms().max(0) as u64).saturating_sub(last);
    if elapsed >= window {
        FAILED_ATTEMPTS.store(0, Ordering::Relaxed);
        LAST_FAILURE_MS.store(0, Ordering::Relaxed);
        return 0;
    }
    window - elapsed
}

fn backoff_message(wait_ms: u64, after_failure: bool) -> String {
    if wait_ms == 0 {
        return if after_failure {
            "incorrect master password".to_string()
        } else {
            String::new()
        };
    }
    let secs = (wait_ms as f64 / 1000.0).ceil() as u64;
    if after_failure {
        format!("too many failed attempts — try again in {secs}s")
    } else {
        format!("too many failed attempts — wait {secs}s before trying again")
    }
}

pub(crate) const NS: &str = "pwvault";
const VERIFIER_UUID: &str = "verifier";
const VERIFIER_PLAINTEXT: &[u8] = b"aegis-vault-verifier-v1";
const VERIFIER_HLC: &[u8] = b"aegis-vault-verifier-v1";

pub(crate) const KDF_V_LOCAL: u64 = 1;
pub(crate) const KDF_V_SYNCED: u64 = 2;

pub fn file_version(file: &Value) -> u64 {
    file.get("v").and_then(Value::as_u64).unwrap_or(KDF_V_LOCAL)
}

pub fn file_salt(file: &Value) -> Option<Vec<u8>> {
    file.get("salt").and_then(Value::as_str).and_then(unhex)
}

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop, PartialEq)]
pub struct Cred {
    pub uuid: String,
    #[zeroize(skip)]
    pub updated_at: i64,
    pub site: String,
    pub username: String,
    pub password: String,
    pub notes: String,
}

impl std::fmt::Debug for Cred {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cred")
            .field("uuid", &self.uuid)
            .field("updated_at", &self.updated_at)
            .field("site", &self.site)
            .field("username", &redacted(!self.username.is_empty()))
            .field("password", &redacted(!self.password.is_empty()))
            .field("notes", &redacted(!self.notes.is_empty()))
            .finish()
    }
}

fn redacted(present: bool) -> &'static str {
    if present {
        "<redacted>"
    } else {
        "<empty>"
    }
}

#[cfg(test)]
fn derive_vault_key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    derive_vault_key_with(password, salt, crate::crypto::KdfParams::V1)
}

fn derive_vault_key_with(
    password: &str,
    salt: &[u8],
    kdf: crate::crypto::KdfParams,
) -> Result<Zeroizing<[u8; 32]>, String> {
    kdf.derive(password.as_bytes(), salt)
}

pub(crate) fn file_kdf(file: &Value) -> crate::crypto::KdfParams {
    crate::crypto::KdfParams::from_json(file.get("kdfParams"))
}

fn hlc_bytes(updated_at: i64) -> [u8; 8] {
    updated_at.to_be_bytes()
}

pub(crate) fn seal_record(vk: &[u8; 32], c: &Cred) -> Result<Value, String> {
    let plaintext = Zeroizing::new(serde_json::to_vec(c).map_err(|e| e.to_string())?);
    let (nonce, ct) = crate::crypto::seal(vk, NS, &c.uuid, &hlc_bytes(c.updated_at), &plaintext)?;
    Ok(json!({ "uuid": c.uuid, "updatedAt": c.updated_at, "nonce": hex(&nonce), "ct": hex(&ct) }))
}

#[cfg(test)]
pub(crate) fn open_record(vk: &[u8; 32], w: &Value) -> Result<Cred, String> {
    match open_kind(vk, w)? {
        Opened::Cred(c) => Ok(c),
        Opened::Tombstone => Err("record is a tombstone".into()),
    }
}

const TOMBSTONE_BODY: &[u8] = br#"{"t":1}"#;

pub(crate) enum Opened {
    Cred(Cred),
    Tombstone,
}

pub(crate) fn seal_tombstone(vk: &[u8; 32], uuid: &str, updated_at: i64) -> Result<Value, String> {
    let (nonce, ct) = crate::crypto::seal(vk, NS, uuid, &hlc_bytes(updated_at), TOMBSTONE_BODY)?;
    Ok(json!({
        "uuid": uuid,
        "updatedAt": updated_at,
        "deleted": true,
        "nonce": hex(&nonce),
        "ct": hex(&ct),
    }))
}

pub(crate) fn open_kind(vk: &[u8; 32], w: &Value) -> Result<Opened, String> {
    let uuid = w
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("record missing uuid")?;
    let updated_at = w
        .get("updatedAt")
        .and_then(Value::as_i64)
        .ok_or("record missing updatedAt")?;
    let nonce = w
        .get("nonce")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("record bad nonce")?;
    let ct = w
        .get("ct")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("record bad ct")?;
    let pt = Zeroizing::new(crate::crypto::open(
        vk,
        &nonce,
        &ct,
        NS,
        uuid,
        &hlc_bytes(updated_at),
    )?);
    if pt.as_slice() == TOMBSTONE_BODY {
        return Ok(Opened::Tombstone);
    }
    serde_json::from_slice(&pt)
        .map(Opened::Cred)
        .map_err(|e| crate::crypto::redact_json_error(&e))
}

fn upsert_tombstone(list: &mut Vec<(String, i64)>, uuid: String, at: i64) -> bool {
    match list.iter_mut().find(|(u, _)| *u == uuid) {
        Some(slot) if at > slot.1 => {
            slot.1 = at;
            true
        }
        Some(_) => false,
        None => {
            list.push((uuid, at));
            true
        }
    }
}

fn is_tombstoned(list: &[(String, i64)], uuid: &str, updated_at: i64) -> bool {
    list.iter().any(|(u, at)| u == uuid && *at >= updated_at)
}

fn seal_verifier(vk: &[u8; 32]) -> Result<Value, String> {
    let (nonce, ct) = crate::crypto::seal(vk, NS, VERIFIER_UUID, VERIFIER_HLC, VERIFIER_PLAINTEXT)?;
    Ok(json!({ "nonce": hex(&nonce), "ct": hex(&ct) }))
}

fn check_verifier(vk: &[u8; 32], v: &Value) -> Result<(), String> {
    let nonce = v
        .get("nonce")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("bad verifier")?;
    let ct = v
        .get("ct")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("bad verifier")?;
    let pt = Zeroizing::new(
        crate::crypto::open(vk, &nonce, &ct, NS, VERIFIER_UUID, VERIFIER_HLC)
            .map_err(|_| "wrong master password".to_string())?,
    );
    if pt.as_slice() == VERIFIER_PLAINTEXT {
        Ok(())
    } else {
        Err("wrong master password".into())
    }
}

fn file_json(salt: &[u8], verifier: Value, records: &[Value], v: u64) -> Value {
    json!({ "v": v, "kdf": "argon2id", "salt": hex(salt), "verifier": verifier, "records": records })
}

fn file_json_kdf(
    salt: &[u8],
    verifier: Value,
    records: &[Value],
    v: u64,
    kdf: crate::crypto::KdfParams,
) -> Value {
    let mut f = file_json(salt, verifier, records, v);
    f["kdfParams"] = kdf.to_json();
    f
}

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

pub fn init_vault_with_salt(
    password: &str,
    salt: &[u8],
    version: u64,
) -> Result<(Value, Zeroizing<[u8; 32]>), VaultError> {
    let vk = derive_vault_key_with(password, salt, crate::crypto::KdfParams::V2)?;
    let verifier = seal_verifier(&vk)?;
    let file = file_json_kdf(salt, verifier, &[], version, crate::crypto::KdfParams::V2);
    Ok((file, vk))
}

pub fn init_vault(password: &str) -> Result<(Value, Zeroizing<[u8; 32]>), VaultError> {
    let mut salt = vec![0u8; 32];
    getrandom::getrandom(&mut salt).map_err(|e| VaultError::Crypto(e.to_string()))?;
    init_vault_with_salt(password, &salt, KDF_V_LOCAL)
}

#[derive(PartialEq)]
pub struct UnlockedVault {
    pub key: Zeroizing<[u8; 32]>,
    pub records: Vec<Cred>,
    pub orphans: Vec<Value>,
    pub tombstones: Vec<(String, i64)>,
}

impl std::fmt::Debug for UnlockedVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnlockedVault")
            .field("key", &redacted(!self.key.iter().all(|b| *b == 0)))
            .field("records", &self.records.len())
            .field("orphans", &self.orphans.len())
            .field("tombstones", &self.tombstones.len())
            .finish()
    }
}

pub fn unlock_vault(file: &Value, password: &str) -> Result<UnlockedVault, VaultError> {
    let salt_hex = file
        .get("salt")
        .and_then(Value::as_str)
        .ok_or_else(|| VaultError::Crypto("missing salt".into()))?;
    let salt = unhex(salt_hex).ok_or_else(|| VaultError::Crypto("bad salt hex".into()))?;
    let vk = derive_vault_key_with(password, &salt, file_kdf(file))?;

    let verifier = file
        .get("verifier")
        .ok_or_else(|| VaultError::Crypto("missing verifier".into()))?;
    check_verifier(&vk, verifier).map_err(|_| VaultError::WrongPassword)?;

    let mut records = Vec::new();
    let mut orphans = Vec::new();
    let mut tombstones: Vec<(String, i64)> = Vec::new();
    if let Some(arr) = file.get("records").and_then(Value::as_array) {
        for w in arr {
            match open_kind(&vk, w) {
                Ok(Opened::Cred(c)) => records.push(c),
                Ok(Opened::Tombstone) => {
                    if let (Some(uuid), Some(at)) = (
                        w.get("uuid").and_then(Value::as_str),
                        w.get("updatedAt").and_then(Value::as_i64),
                    ) {
                        upsert_tombstone(&mut tombstones, uuid.to_string(), at);
                    }
                }
                Err(_) => orphans.push(w.clone()),
            }
        }
    }

    Ok(UnlockedVault {
        key: vk,
        records,
        tombstones,
        orphans,
    })
}

pub fn reseal_with_salt(
    file: &Value,
    password: &str,
    new_salt: &[u8],
) -> Result<Value, VaultError> {
    let cur_salt = file_salt(file).ok_or_else(|| VaultError::Crypto("missing salt".into()))?;
    let unlocked = unlock_vault(file, password)?;
    if !unlocked.orphans.is_empty() {
        return Err(VaultError::Crypto(format!(
            "cannot adopt a shared vault: {} record(s) here are undecryptable and a re-seal \
             would drop them",
            unlocked.orphans.len()
        )));
    }
    if cur_salt == new_salt {
        let mut out = file.clone();
        if let Some(o) = out.as_object_mut() {
            o.insert("v".into(), json!(KDF_V_SYNCED));
        }
        return Ok(out);
    }
    let kdf = file_kdf(file);
    let vk = derive_vault_key_with(password, new_salt, kdf)?;
    let mut wire = Vec::with_capacity(unlocked.records.len());
    for c in &unlocked.records {
        wire.push(seal_record(&vk, c)?);
    }
    let verifier = seal_verifier(&vk)?;
    Ok(file_json_kdf(new_salt, verifier, &wire, KDF_V_SYNCED, kdf))
}

pub fn migrate_kdf(file: &Value, password: &str) -> Result<Option<Value>, VaultError> {
    if file_kdf(file) == crate::crypto::KdfParams::V2 {
        return Ok(None);
    }
    let unlocked = unlock_vault(file, password)?;
    let salt = file_salt(file).ok_or_else(|| VaultError::Crypto("missing salt".into()))?;
    let kdf = crate::crypto::KdfParams::V2;
    let vk = derive_vault_key_with(password, &salt, kdf)?;
    let mut wire = Vec::with_capacity(unlocked.records.len() + unlocked.tombstones.len());
    for c in &unlocked.records {
        let mut bumped = c.clone();
        bumped.updated_at = c.updated_at.saturating_add(1);
        wire.push(seal_record(&vk, &bumped)?);
    }
    for (uuid, at) in &unlocked.tombstones {
        wire.push(seal_tombstone(&vk, uuid, at.saturating_add(1))?);
    }
    wire.extend(unlocked.orphans.iter().cloned());
    let verifier = seal_verifier(&vk)?;
    Ok(Some(file_json_kdf(
        &salt,
        verifier,
        &wire,
        file_version(file),
        kdf,
    )))
}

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

pub fn seal_vault_versioned(
    salt: &[u8],
    vk: &[u8; 32],
    records: &[Cred],
    v: u64,
    kdf: crate::crypto::KdfParams,
) -> Result<Value, VaultError> {
    let verifier = seal_verifier(vk)?;
    let mut wire: Vec<Value> = Vec::with_capacity(records.len());
    for c in records {
        wire.push(seal_record(vk, c)?);
    }
    Ok(file_json_kdf(salt, verifier, &wire, v, kdf))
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

#[cfg(test)]
mod tests;
