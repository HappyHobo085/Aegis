// Design notes: src-tauri/DESIGN-NOTES.md § src/vault/seal.rs
use super::*;

pub(crate) const NS: &str = "pwvault";
pub(super) const VERIFIER_UUID: &str = "verifier";
pub(super) const VERIFIER_PLAINTEXT: &[u8] = b"aegis-vault-verifier-v1";
pub(super) const VERIFIER_HLC: &[u8] = b"aegis-vault-verifier-v1";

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

pub(super) fn redacted(present: bool) -> &'static str {
    if present {
        "<redacted>"
    } else {
        "<empty>"
    }
}

#[cfg(test)]
pub(super) fn derive_vault_key(password: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    derive_vault_key_with(password, salt, crate::crypto::KdfParams::V1)
}

pub(super) fn derive_vault_key_with(
    password: &str,
    salt: &[u8],
    kdf: crate::crypto::KdfParams,
) -> Result<Zeroizing<[u8; 32]>, String> {
    kdf.derive(password.as_bytes(), salt)
}

pub(crate) fn file_kdf(file: &Value) -> crate::crypto::KdfParams {
    crate::crypto::KdfParams::from_json(file.get("kdfParams"))
}

pub(super) fn hlc_bytes(updated_at: i64) -> [u8; 8] {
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

pub(super) const TOMBSTONE_BODY: &[u8] = br#"{"t":1}"#;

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

pub(super) fn upsert_tombstone(list: &mut Vec<(String, i64)>, uuid: String, at: i64) -> bool {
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

pub(super) fn is_tombstoned(list: &[(String, i64)], uuid: &str, updated_at: i64) -> bool {
    list.iter().any(|(u, at)| u == uuid && *at >= updated_at)
}

pub(super) fn seal_verifier(vk: &[u8; 32]) -> Result<Value, String> {
    let (nonce, ct) = crate::crypto::seal(vk, NS, VERIFIER_UUID, VERIFIER_HLC, VERIFIER_PLAINTEXT)?;
    Ok(json!({ "nonce": hex(&nonce), "ct": hex(&ct) }))
}

pub(super) fn check_verifier(vk: &[u8; 32], v: &Value) -> Result<(), String> {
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

pub(super) fn file_json(salt: &[u8], verifier: Value, records: &[Value], v: u64) -> Value {
    json!({ "v": v, "kdf": "argon2id", "salt": hex(salt), "verifier": verifier, "records": records })
}

pub(super) fn file_json_kdf(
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
