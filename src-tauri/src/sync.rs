// Design notes: src-tauri/DESIGN-NOTES.md § src/sync.rs
use std::collections::HashMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ed25519_dalek::Signer;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, Runtime};
use zeroize::Zeroizing;

use crate::crypto::{self, hex, unhex, RootSecret};
use crate::sync_keystore;
use crate::{sync_auth, sync_stores};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Disabled,
    Idle,
    Syncing,
    Error,
}

impl Status {
    fn as_str(&self) -> &'static str {
        match self {
            Status::Disabled => "disabled",
            Status::Idle => "idle",
            Status::Syncing => "syncing",
            Status::Error => "error",
        }
    }
}

pub struct SyncState(pub Mutex<Inner>);

pub struct Inner {
    root: Option<RootSecret>,
    device_seed: Option<Zeroizing<[u8; 32]>>,
    enabled: bool,
    account_id: String,
    device_id: String,
    backing: String,
    status: Status,
    last_sync_ms: i64,
    last_error: String,
    generation: u64,
    rate_limit_until_ms: i64,
    pending_approval: bool,
    consecutive_rate_limits: u32,
}

impl Default for SyncState {
    fn default() -> Self {
        SyncState(Mutex::new(Inner {
            root: None,
            device_seed: None,
            enabled: false,
            account_id: String::new(),
            device_id: String::new(),
            backing: "none".into(),
            status: Status::Disabled,
            last_sync_ms: 0,
            last_error: String::new(),
            generation: 0,
            rate_limit_until_ms: 0,
            consecutive_rate_limits: 0,
            pending_approval: false,
        }))
    }
}

fn cancelled<R: Runtime>(app: &AppHandle<R>, gen: u64) -> bool {
    let st = app.try_state::<SyncState>();
    let Some(st) = st else { return true };
    let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    g.generation != gen || !g.enabled
}

fn disabled_flag_path<R: Runtime>(app: &AppHandle<R>) -> Option<std::path::PathBuf> {
    crate::app_data_dir(app)
        .ok()
        .map(|d| d.join("sync-disabled.flag"))
}
fn set_disabled_flag<R: Runtime>(app: &AppHandle<R>, disabled: bool) {
    if let Some(p) = disabled_flag_path(app) {
        if disabled {
            let _ = std::fs::write(&p, b"1");
        } else {
            let _ = std::fs::remove_file(&p);
        }
    }
}
fn is_disabled_flag<R: Runtime>(app: &AppHandle<R>) -> bool {
    disabled_flag_path(app).map(|p| p.exists()).unwrap_or(false)
}

pub fn is_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SyncState>()
        .map(|s| s.0.lock().unwrap_or_else(|e| e.into_inner()).enabled)
        .unwrap_or(false)
}

fn state_json<R: Runtime>(app: &AppHandle<R>) -> Value {
    let st = app.state::<SyncState>();
    let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
    json!({
        "enabled": g.enabled,
        "status": g.status.as_str(),
        "serverUrl": crate::settings::sync_server_url(app),
        "allowInsecure": crate::settings::sync_allow_insecure(app),
        "lastSyncMs": g.last_sync_ms,
        "lastError": g.last_error,
        "deviceId": g.device_id,
        "accountId": g.account_id,
        "vaultBacking": g.backing,
        "hasStoredRoot": sync_keystore::has_stored_root(app),
        "pendingApproval": g.pending_approval,
    })
}

fn emit_state<R: Runtime>(app: &AppHandle<R>) {
    crate::emit_event(app, "sync.state", state_json(app));
}

pub(crate) fn seal_wire(data_key: &[u8; 32], ns: &str, rec: &Value) -> Result<Value, String> {
    let uuid = rec
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("record missing uuid")?;
    let hlc = crate::sync_envelope::from_value(rec).ok_or("record missing hlc")?;
    let deleted = crate::jsonstore::is_deleted(rec);
    let plaintext = serde_json::to_vec(rec).map_err(|e| e.to_string())?;
    let (nonce, ct) = crypto::seal(data_key, ns, uuid, &hlc.bytes(), &plaintext)?;
    Ok(json!({
        "uuid": uuid,
        "hlc": rec.get("hlc").cloned().unwrap_or(Value::Null),
        "deleted": deleted,
        "nonce": hex(&nonce),
        "ct": hex(&ct),
    }))
}

pub(crate) fn open_wire(data_key: &[u8; 32], ns: &str, w: &Value) -> Result<Value, String> {
    let uuid = w
        .get("uuid")
        .and_then(Value::as_str)
        .ok_or("wire missing uuid")?;
    let hlc = crate::sync_envelope::from_value(w).ok_or("wire missing hlc")?;
    let nonce = w
        .get("nonce")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("wire bad nonce")?;
    let ct = w
        .get("ct")
        .and_then(Value::as_str)
        .and_then(unhex)
        .ok_or("wire bad ct")?;
    let pt = crypto::open(data_key, &nonce, &ct, ns, uuid, &hlc.bytes())?;
    let pt = zeroize::Zeroizing::new(pt);
    let mut rec: Value =
        serde_json::from_slice(&pt).map_err(|e| crate::crypto::redact_json_error(&e))?;
    if let Some(ord) = w
        .get("ord")
        .filter(|o| !o.is_null())
        .filter(|o| crate::sync_envelope::ord_is_adoptable(o, crate::jsonstore::now_ms()))
    {
        if Some(ord) != w.get("hlc") {
            if let Some(o) = rec.as_object_mut() {
                o.insert("hlc".to_string(), ord.clone());
            }
        }
    }
    Ok(rec)
}

const SYNC_TIMEOUT_SECS: u64 = 30;
const INTERACTIVE_TIMEOUT_SECS: u64 = 8;

const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

fn read_body_capped<R: Read>(reader: &mut R) -> Result<String, String> {
    let mut capped = reader.take(MAX_RESPONSE_BYTES + 1);
    let mut raw = Vec::new();
    capped
        .read_to_end(&mut raw)
        .map_err(|e| format!("could not read the sync server's response: {e}"))?;
    if raw.len() as u64 > MAX_RESPONSE_BYTES {
        return Err(format!(
            "the sync server's response is larger than the {MAX_RESPONSE_BYTES}-byte limit"
        ));
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

fn http(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    http_with(method, url, signer, &[], body, timeout_secs)
}

pub(crate) struct RequestSigner<'a> {
    pub base: &'a str,
    pub account_id: &'a str,
    pub device_seed: &'a [u8; 32],
}

pub(crate) fn signed_target(base: &str, url: &str) -> Result<(url::Url, String), String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad sync URL: {e}"))?;
    let base = url::Url::parse(base).map_err(|e| format!("bad sync server URL: {e}"))?;
    let prefix = base.path().trim_end_matches('/');
    let route = parsed
        .path()
        .strip_prefix(prefix)
        .filter(|r| r.starts_with('/'))
        .ok_or("sync request URL is not under the sync server URL")?
        .to_string();
    Ok((parsed, route))
}

fn http_with(
    method: &'static str,
    url: String,
    signer: &RequestSigner,
    extra_headers: &[(&'static str, String)],
    body: Option<Value>,
    timeout_secs: u64,
) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .dns_resolver(Arc::new(MeshLocalhostResolver))
        .build()
        .map_err(|e| e.to_string())?;
    let (target, route) = signed_target(signer.base, &url)?;
    let body = body
        .map(|b| serde_json::to_vec(&b))
        .transpose()
        .map_err(|e| e.to_string())?;
    let auth = auth_header(
        signer,
        method,
        &route,
        target.query().unwrap_or(""),
        body.as_deref().unwrap_or_default(),
    )?;
    let mut req = match method {
        "GET" => client.get(target),
        "POST" => client.post(target),
        _ => return Err("bad method".into()),
    };
    req = req.header("Authorization", auth);
    for (name, value) in extra_headers {
        req = req.header(*name, value);
    }
    if let Some(b) = body {
        req = req
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(b);
    }
    let mut resp = req.send().map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = read_body_capped(&mut resp)?;
    if !status.is_success() {
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(format!("{RATE_LIMIT_ERR_PREFIX} ({text})"));
        }
        return Err(format!("HTTP {status}: {text}"));
    }
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

pub(crate) const RATE_LIMIT_ERR_PREFIX: &str = "rate limited by the sync server";

pub(crate) fn is_rate_limit_error(e: &str) -> bool {
    e.starts_with(RATE_LIMIT_ERR_PREFIX)
}

pub(crate) fn rate_limit_backoff(consecutive: u32) -> Duration {
    const BASE_SECS: u64 = 30;
    let shift = consecutive.saturating_sub(1).min(32);
    let secs = BASE_SECS
        .saturating_mul(1u64 << shift)
        .min(crate::sync_auth::DEFAULT_TTL_MS as u64 / 1_000);
    Duration::from_secs(secs)
}

fn auth_header(
    signer: &RequestSigner,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
) -> Result<String, String> {
    let (token, sig) = sync_auth::mint(
        signer.device_seed,
        signer.account_id,
        crate::jsonstore::now_ms(),
        sync_auth::DEFAULT_TTL_MS,
        &sync_auth::RequestBinding {
            method,
            path,
            query,
            body,
        },
    )?;
    let token_json = serde_json::to_vec(&token).map_err(|e| e.to_string())?;
    Ok(format!(
        "AegisSig {}.{}.{}",
        signer.account_id,
        hex(&token_json),
        sig
    ))
}

fn sync_once<R: Runtime>(app: &AppHandle<R>, gen: u64) -> Result<(), String> {
    let (root, account_id, device_seed) = {
        let st = app.state::<SyncState>();
        let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled {
            return Err("sync is not enabled".into());
        }
        match (&g.root, &g.device_seed) {
            (Some(r), Some(s)) => (r.clone(), g.account_id.clone(), Zeroizing::new(**s)),
            _ => return Err("sync is locked".into()),
        }
    };
    let server = crate::settings::sync_server_url(app);
    if server.trim().is_empty() {
        return Err("no sync server configured (set it in Settings → Sync)".into());
    }
    let base = validated_base_for(app, &server)?;

    let app_clone = app.clone();

    let array_stores_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<Vec<(String, Vec<String>)>, String> {
            let app = app_clone.clone();

            let mut changed_arrays = Vec::new();
            let mut first_err: Option<String> = None;
            for &ns in sync_stores::SYNCABLE {
                let dk = crypto::data_key(&root, ns);
                match sync_ns(
                    &app,
                    &base,
                    ns,
                    &dk,
                    &account_id,
                    &device_seed,
                    gen,
                    || sync_stores::read_all(&app, ns),
                    |remote| sync_stores::merge_into(&app, ns, remote),
                ) {
                    Ok(changed) => changed_arrays.push((ns.to_string(), changed)),
                    Err(e) => {
                        eprintln!("[aegis-sync] namespace {ns} failed: {e}");
                        if first_err.is_none() {
                            first_err = Some(format!("{ns}: {e}"));
                        }
                    }
                }
            }
            if changed_arrays.is_empty() {
                return Err(first_err.unwrap_or_else(|| "no namespaces synced".into()));
            }
            Ok(changed_arrays)
        }
    };

    let settings_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(String, Vec<String>), String> {
            let app = app_clone.clone();

            let dk = crypto::data_key(&root, "settings");
            let changed = sync_ns(
                &app,
                &base,
                "settings",
                &dk,
                &account_id,
                &device_seed,
                gen,
                || crate::settings::sync_records(&app),
                |remote| crate::settings::merge_remote_for_sync(&app, remote),
            )?;
            Ok(("settings".to_string(), changed))
        }
    };

    let custom_filters_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(String, Vec<String>), String> {
            let app = app_clone.clone();

            let dk = crypto::data_key(&root, "customFilters");
            let changed = sync_ns(
                &app,
                &base,
                "customFilters",
                &dk,
                &account_id,
                &device_seed,
                gen,
                || vec![crate::customfilters::sync_record(&app)],
                |remote| {
                    let mut ch = Vec::new();
                    for r in remote {
                        if crate::customfilters::merge_remote_for_sync(&app, r)? {
                            if let Some(u) = r.get("uuid").and_then(Value::as_str) {
                                ch.push(u.to_string());
                            }
                        }
                    }
                    Ok(ch)
                },
            )?;
            Ok(("customFilters".to_string(), changed))
        }
    };

    let vault_op = {
        let root = root.clone();
        let account_id = account_id.clone();
        let device_seed = device_seed.clone();
        let base = base.clone();
        let app_clone = app_clone.clone();
        move || -> Result<(Vec<String>, Vec<String>), String> {
            let app = app_clone.clone();
            crate::sync_vault::sync_vault_once(&app, &base, &account_id, &device_seed, &root, gen)
        }
    };

    let array_handles = std::thread::spawn(array_stores_op);
    let settings_handle = std::thread::spawn(settings_op);
    let custom_filters_handle = std::thread::spawn(custom_filters_op);
    let vault_handle = std::thread::spawn(vault_op);

    let array_results = array_handles
        .join()
        .map_err(|_| "Array stores thread panicked".to_string())?;
    let settings_result = settings_handle
        .join()
        .map_err(|_| "Settings thread panicked".to_string())?;
    let custom_filters_result = custom_filters_handle
        .join()
        .map_err(|_| "Custom filters thread panicked".to_string())?;
    let vault_result = vault_handle
        .join()
        .map_err(|_| "Vault thread panicked".to_string())?;

    let mut first_err: Option<String> = None;

    match array_results {
        Ok(results) => {
            for (ns, changed) in results {
                emit_changed(app, &ns, &changed);
            }
        }
        Err(e) => first_err = Some(e),
    }
    match settings_result {
        Ok((ns, changed)) => emit_changed(app, &ns, &changed),
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }
    match custom_filters_result {
        Ok((ns, changed)) => emit_changed(app, &ns, &changed),
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }
    match vault_result {
        Ok((changed, quarantined)) => {
            if !changed.is_empty() {
                crate::emit_event(
                    app,
                    "sync.changed",
                    json!({ "namespace": "pwvault", "changedUuids": changed }),
                );
            }
            if !quarantined.is_empty() {
                crate::emit_event(
                    app,
                    "sync.vaultQuarantined",
                    json!({ "count": quarantined.len(), "uuids": quarantined }),
                );
            }
        }
        Err(e) if first_err.is_none() => first_err = Some(e),
        Err(_) => {}
    }

    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

fn emit_changed<R: Runtime>(app: &AppHandle<R>, ns: &str, changed: &[String]) {
    if !changed.is_empty() {
        crate::emit_event(
            app,
            "sync.changed",
            json!({ "namespace": ns, "changedUuids": changed }),
        );
    }
}

#[allow(clippy::too_many_arguments)]
const PUSH_CHUNK: usize = 500;

pub(crate) fn push_batches(wire: &[Value]) -> Vec<&[Value]> {
    if wire.is_empty() {
        return vec![&[]];
    }
    wire.chunks(PUSH_CHUNK).collect()
}

const MAX_PULL_PAGES: usize = 64;

pub(crate) fn pull_url(base: &str, ns: &str, cursor: Option<&str>) -> String {
    let Some(c) = cursor else {
        return format!("{base}/v1/records?ns={ns}");
    };
    let enc = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("cursor", c)
        .finish();
    format!("{base}/v1/records?ns={ns}&{enc}")
}

pub(crate) fn next_cursor(page: &Value) -> Option<String> {
    page.get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(crate) fn pull_verdict(ns: &str, served: usize, opened: usize) -> Result<(), String> {
    if served > 0 && opened == 0 {
        return Err(format!(
            "namespace `{ns}`: all {served} record(s) the sync server returned failed to \
             decrypt. This is almost always a data-key mismatch (a re-key, a restored backup, or \
             an account restored before its key arrived). Nothing was merged and nothing was \
             uploaded — fix the key and sync again."
        ));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Held {
    by_uuid: HashMap<String, (i64, u32)>,
}

impl Held {
    fn see(&mut self, w: &Value) {
        let Some(uuid) = w.get("uuid").and_then(Value::as_str) else {
            return;
        };
        let Some(hlc) = crate::sync_envelope::from_value(w) else {
            return;
        };
        let stamp = (hlc.wall_ms, hlc.counter);
        self.by_uuid
            .entry(uuid.to_string())
            .and_modify(|cur| *cur = (*cur).max(stamp))
            .or_insert(stamp);
    }
}

pub(crate) fn push_is_redundant(held: &Held, local: &[Value]) -> bool {
    if local.is_empty() {
        return false;
    }
    local.iter().all(|r| {
        let Some(uuid) = r.get("uuid").and_then(Value::as_str) else {
            return false;
        };
        let Some(hlc) = crate::sync_envelope::from_value(r) else {
            return false;
        };
        held.by_uuid
            .get(uuid)
            .is_some_and(|held_stamp| (hlc.wall_ms, hlc.counter) <= *held_stamp)
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_ns<R: Runtime>(
    app: &AppHandle<R>,
    base: &str,
    ns: &str,
    data_key: &[u8; 32],
    account_id: &str,
    device_seed: &[u8; 32],
    gen: u64,
    read_local: impl Fn() -> Vec<Value>,
    merge: impl Fn(&[Value]) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    let mut decrypted: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    let mut served: usize = 0;
    let mut held = Held::default();
    let signer = RequestSigner {
        base,
        account_id,
        device_seed,
    };
    for page_no in 0..MAX_PULL_PAGES {
        let pulled = http(
            "GET",
            pull_url(base, ns, cursor.as_deref()),
            &signer,
            None,
            SYNC_TIMEOUT_SECS,
        )?;
        if let Some(arr) = pulled.get("records").and_then(Value::as_array) {
            served += arr.len();
            for w in arr {
                match open_wire(data_key, ns, w) {
                    Ok(rec) => {
                        held.see(w);
                        decrypted.push(rec)
                    }
                    Err(e) => eprintln!("[aegis-sync] skip undecryptable {ns} record: {e}"),
                }
            }
        }
        match next_cursor(&pulled) {
            Some(next) => cursor = Some(next),
            None => break,
        }
        if page_no + 1 == MAX_PULL_PAGES {
            eprintln!(
                "[aegis-sync] {ns}: stopped after {MAX_PULL_PAGES} pages without reaching the \
                 last one; keeping what was pulled rather than spinning or discarding it"
            );
        }
    }
    pull_verdict(ns, served, decrypted.len())?;
    let changed = merge(&decrypted)?;
    if cancelled(app, gen) {
        return Ok(changed);
    }
    let local = read_local();
    if push_is_redundant(&held, &local) {
        eprintln!(
            "[aegis-sync] {ns}: nothing to push, the server already holds all {} record(s)",
            local.len()
        );
    } else {
        let mut wire = Vec::with_capacity(local.len());
        for r in &local {
            match seal_wire(data_key, ns, r) {
                Ok(w) => wire.push(w),
                Err(e) => eprintln!("[aegis-sync] skip unsealable {ns} record: {e}"),
            }
        }
        let batches = push_batches(&wire);
        for (i, batch) in batches.iter().enumerate() {
            if cancelled(app, gen) {
                return Ok(changed);
            }
            http(
                "POST",
                format!("{base}/v1/records"),
                &signer,
                Some(json!({ "ns": ns, "records": batch })),
                SYNC_TIMEOUT_SECS,
            )
            .map_err(|e| format!("{ns}: push batch {}/{} failed: {e}", i + 1, batches.len()))?;
        }
    }
    if sync_stores::SYNCABLE.contains(&ns) {
        let reaped = sync_stores::gc_tombstones(app, ns, crate::jsonstore::now_ms());
        if reaped > 0 {
            eprintln!("[aegis-sync] reaped {reaped} expired {ns} tombstone(s)");
        }
    }
    Ok(changed)
}

fn register_device<R: Runtime>(
    app: &AppHandle<R>,
    account_id: &str,
    device_id: &str,
    device_seed: &[u8; 32],
    root: &RootSecret,
    registration_code: Option<&str>,
) -> Result<bool, String> {
    let server = crate::settings::sync_server_url(app);
    if server.trim().is_empty() {
        return Ok(false);
    }
    let base = match validated_base_for(app, &server) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[aegis-sync] skipping device registration: {e}");
            return Ok(false);
        }
    };
    let account_sig = {
        let sk = crypto::account_signing_key(root);
        let msg = format!("aegis-register-v1\n{account_id}\n{device_id}");
        hex(&sk.sign(msg.as_bytes()).to_bytes())
    };
    let signer = RequestSigner {
        base: &base,
        account_id,
        device_seed,
    };
    let label = format!("{} device", std::env::consts::OS);
    let headers: Vec<(&'static str, String)> = registration_code
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| vec![("x-aegis-registration-secret", c.to_string())])
        .unwrap_or_default();
    let reply = http_with(
        "POST",
        format!("{base}/v1/devices"),
        &signer,
        &headers,
        Some(json!({
            "accountId": account_id, "deviceId": device_id,
            "label": label, "accountSig": account_sig,
        })),
        SYNC_TIMEOUT_SECS,
    )?;
    Ok(reply
        .get("pending")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

fn note_registration<R: Runtime>(app: &AppHandle<R>, result: &Result<bool, String>) {
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(pending) => g.pending_approval = *pending,
            Err(e) => {
                g.pending_approval = false;
                g.status = Status::Error;
                g.last_error = format!("device registration failed: {e}");
            }
        }
    }
    emit_state(app);
}

fn sync_after_registration(result: &Result<bool, String>) -> bool {
    match result {
        Ok(pending) => !pending,
        Err(e) => !(e.starts_with("HTTP 403") || e.starts_with("HTTP 507")),
    }
}

fn enable_with_root<R: Runtime>(
    app: &AppHandle<R>,
    root: RootSecret,
    passphrase: Option<&str>,
    registration_code: Option<String>,
) {
    set_disabled_flag(app, false);
    let salt = match sync_keystore::device_local_salt(app) {
        Ok(salt) => salt,
        Err(e) => {
            eprintln!("[aegis] refusing to enable sync: {e}");
            let st = app.state::<SyncState>();
            let mut g = st.0.lock().unwrap_or_else(|err| err.into_inner());
            g.root = Some(root.clone());
            g.enabled = false;
            g.device_seed = None;
            g.status = Status::Error;
            g.last_error = e;
            return;
        }
    };
    let device_seed = crypto::device_signing_seed(&root, &salt);
    let device_id = sync_auth::device_id_for(&device_seed);
    let account_id = crypto::account_id(&root);
    let backing = sync_keystore::store_root(app, &root, passphrase);

    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.root = Some(root.clone());
        g.device_seed = Some(device_seed.clone());
        g.enabled = true;
        g.account_id = account_id.clone();
        g.device_id = device_id.clone();
        g.backing = backing.as_str().to_string();
        g.status = Status::Idle;
        g.last_error.clear();
    }
    emit_state(app);
    let app_bg = app.clone();
    let root_bg = root;
    let account_id_bg = account_id;
    let device_id_bg = device_id;
    let device_seed_bg = Zeroizing::new(*device_seed);
    std::thread::spawn(move || {
        let registered = register_device(
            &app_bg,
            &account_id_bg,
            &device_id_bg,
            &device_seed_bg,
            &root_bg,
            registration_code.as_deref(),
        );
        note_registration(&app_bg, &registered);
        if sync_after_registration(&registered) {
            nudge(&app_bg);
        }
    });
}

fn unlock_with_root<R: Runtime>(
    app: &AppHandle<R>,
    root: RootSecret,
    passphrase: Option<String>,
    registration_code: Option<String>,
) {
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.status = Status::Syncing;
        g.last_error.clear();
    }
    emit_state(app);
    enable_with_root(app, root, passphrase.as_deref(), registration_code);
}

pub fn nudge<R: Runtime>(app: &AppHandle<R>) {
    let gen;
    {
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if !g.enabled || g.status == Status::Syncing {
            return;
        }
        g.status = Status::Syncing;
        gen = g.generation;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let result =
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sync_once(&app, gen))) {
                Ok(r) => r,
                Err(_) => Err("sync task panicked".to_string()),
            };
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        if g.generation != gen {
            drop(g);
            emit_state(&app);
            return;
        }
        match result {
            Ok(()) => {
                g.status = Status::Idle;
                g.last_sync_ms = crate::jsonstore::now_ms();
                g.last_error.clear();
                g.pending_approval = false;
                g.rate_limit_until_ms = 0;
                g.consecutive_rate_limits = 0;
            }
            Err(e) => {
                g.status = Status::Error;
                if is_rate_limit_error(&e) {
                    g.consecutive_rate_limits = g.consecutive_rate_limits.saturating_add(1);
                    let wait = rate_limit_backoff(g.consecutive_rate_limits);
                    g.rate_limit_until_ms = crate::jsonstore::now_ms()
                        .saturating_add(i64::try_from(wait.as_millis()).unwrap_or(i64::MAX));
                    eprintln!(
                        "[aegis-sync] rate limited ({} consecutive); backing off {}s",
                        g.consecutive_rate_limits,
                        wait.as_secs()
                    );
                }
                g.last_error = e;
            }
        }
        drop(g);
        emit_state(&app);
    });
}

pub(crate) fn next_periodic_delay(
    secs: u64,
    now_ms: i64,
    rate_limit_until_ms: i64,
) -> Option<Duration> {
    let base = periodic_base(secs)?;
    let remaining = rate_limit_until_ms.saturating_sub(now_ms);
    Some(if remaining > base.as_millis() as i64 {
        Duration::from_millis(remaining as u64)
    } else {
        base
    })
}

fn periodic_base(secs: u64) -> Option<Duration> {
    if secs == 0 {
        None
    } else {
        Some(Duration::from_secs(secs))
    }
}

const PERIODIC_OFF_POLL_SECS: u64 = 30;

pub fn start<R: Runtime>(app: &AppHandle<R>) {
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            let rate_limit_until_ms = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.rate_limit_until_ms
            };
            match next_periodic_delay(
                crate::settings::sync_interval_sec(&app),
                crate::jsonstore::now_ms(),
                rate_limit_until_ms,
            ) {
                Some(d) => {
                    std::thread::sleep(d);
                    nudge(&app);
                }
                None => std::thread::sleep(Duration::from_secs(PERIODIC_OFF_POLL_SECS)),
            }
        });
    }
    if is_disabled_flag(app) {
        return;
    }
    if !sync_keystore::has_stored_root(app) {
        return;
    }
    if let Some(root) = sync_keystore::load_root(app, None) {
        enable_with_root(app, root, None, None);
    }
}

fn validated_base(raw: &str, allow_insecure: bool) -> Result<String, String> {
    let base = raw.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("sync server URL is not configured".into());
    }
    let lower = base.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(base.to_string());
    }
    if lower.starts_with("http://") {
        let is_loopback = match url::Url::parse(base).ok().as_ref().and_then(url::Url::host) {
            Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        };
        if is_loopback {
            return Ok(base.to_string());
        }
        if allow_insecure {
            return Ok(base.to_string());
        }
    }
    Err("sync server must be https:// — plain http:// is only allowed for localhost (or when you allow an unencrypted server in Settings → Sync)".into())
}

fn validated_base_for<R: Runtime>(app: &AppHandle<R>, raw: &str) -> Result<String, String> {
    validated_base(raw, crate::settings::sync_allow_insecure(app))
}

fn healthz_url(raw: &str, allow_insecure: bool) -> Option<String> {
    let base = validated_base(raw, allow_insecure).ok()?;
    Some(format!("{base}/healthz"))
}

fn test_connection<R: Runtime>(app: &AppHandle<R>, raw_url: &str) -> Value {
    let allow_insecure = crate::settings::sync_allow_insecure(app);
    let Some(target) = healthz_url(raw_url, allow_insecure) else {
        return match validated_base(raw_url, allow_insecure) {
            Err(e) => json!({ "ok": false, "error": e }),
            Ok(_) => json!({ "ok": false, "error": "Enter a server URL first" }),
        };
    };
    let start = std::time::Instant::now();
    let probe = std::thread::spawn(move || -> Result<(), String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(8))
            .dns_resolver(Arc::new(MeshLocalhostResolver))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client.get(&target).send().map_err(|e| e.to_string())?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("HTTP {status}"));
        }
        Ok(())
    })
    .join()
    .map_err(|_| "probe thread panicked".to_string())
    .and_then(|r| r);
    match probe {
        Ok(()) => json!({ "ok": true, "latencyMs": start.elapsed().as_millis() as u64 }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

fn registration_code(payload: &Value) -> Option<String> {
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

fn mesh_localhost_addr(host: &str) -> Option<IpAddr> {
    let host = host.strip_suffix('.').unwrap_or(host).to_ascii_lowercase();
    if host == "mesh.localhost" || host.ends_with(".mesh.localhost") {
        Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
    } else {
        None
    }
}

fn mesh_localhost_addrs(
    host: &str,
) -> Result<reqwest::dns::Addrs, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(ip) = mesh_localhost_addr(host) {
        return Ok(Box::new(std::iter::once(SocketAddr::new(ip, 0))));
    }
    let addrs: Vec<SocketAddr> = (host, 0u16).to_socket_addrs()?.collect();
    if addrs.is_empty() {
        return Err(format!("no address for {host}").into());
    }
    Ok(Box::new(addrs.into_iter()))
}

struct MeshLocalhostResolver;

impl reqwest::dns::Resolve for MeshLocalhostResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        let result = mesh_localhost_addrs(&host);
        Box::pin(async move { result })
    }
}

#[cfg(test)]
pub(crate) fn set_enabled_for_test<R: Runtime>(app: &AppHandle<R>, enabled: bool, gen: u64) {
    if let Some(st) = app.try_state::<SyncState>() {
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.enabled = enabled;
        g.generation = gen;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingReader {
        remaining: usize,
    }
    impl std::io::Read for FailingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                return Err(std::io::Error::other("connection reset"));
            }
            let n = self.remaining.min(buf.len());
            for b in &mut buf[..n] {
                *b = b'x';
            }
            self.remaining -= n;
            Ok(n)
        }
    }

    #[test]
    fn a_response_body_is_refused_when_it_is_over_the_limit_and_accepted_when_it_is_not() {
        let at_cap = vec![b'a'; MAX_RESPONSE_BYTES as usize];
        let mut reader = &at_cap[..];
        let text = read_body_capped(&mut reader).expect("a body exactly at the cap is legitimate");
        assert_eq!(text.len(), MAX_RESPONSE_BYTES as usize);

        let over_cap = vec![b'a'; MAX_RESPONSE_BYTES as usize + 1];
        let mut reader = &over_cap[..];
        let err = read_body_capped(&mut reader)
            .expect_err("one byte over the cap must be refused, not truncated");
        assert!(
            err.contains("larger than") && err.contains(&MAX_RESPONSE_BYTES.to_string()),
            "the refusal must name the limit so the peer can be told why: {err}"
        );
    }

    #[test]
    fn a_read_failure_is_reported_rather_than_read_as_an_empty_body() {
        let mut reader = FailingReader { remaining: 8 };
        let err = read_body_capped(&mut reader).expect_err("a mid-read failure must surface");
        assert!(err.contains("connection reset"), "{err}");
        assert!(
            err.contains("could not read"),
            "the message must say the READ failed, not that the body was over-budget: {err}"
        );
    }

    #[test]
    fn an_empty_body_still_reads_as_empty() {
        let mut empty: &[u8] = &[];
        assert_eq!(read_body_capped(&mut empty).expect("empty"), "");
    }

    fn boot_restore<R: Runtime>(app: &AppHandle<R>) {
        if is_disabled_flag(app) {
            return;
        }
        if !sync_keystore::has_stored_root(app) {
            return;
        }
        if let Some(root) = sync_keystore::load_root(app, None) {
            enable_with_root(app, root, None, None);
        }
    }

    #[test]
    fn a_pull_where_nothing_decrypts_is_an_error_not_an_empty_success() {
        let e = super::pull_verdict("favorites", 12, 0).expect_err(
            "12 records served and 0 opened is a total decryption failure, which must surface \
             as an error rather than an empty success",
        );
        assert!(
            e.contains("favorites"),
            "the error must name the namespace the user can act on: {e}"
        );
    }

    #[test]
    fn a_pull_that_served_nothing_is_a_success() {
        super::pull_verdict("favorites", 0, 0).expect("an empty namespace is not a failure");
    }

    #[test]
    fn a_pull_where_some_records_open_is_still_a_success() {
        super::pull_verdict("history", 12, 11).expect("11 of 12 opened is a partial success");
        super::pull_verdict("history", 1, 1).expect("everything opened is a success");
    }

    #[test]
    fn open_wire_rejects_a_record_whose_hlc_was_rewritten() {
        let key = [7u8; 32];
        let rec = json!({
            "uuid": "u1",
            "name": "Fav",
            "hlc": { "wall_ms": 1000, "counter": 0, "node": "n1" },
        });
        let sealed = seal_wire(&key, "favorites", &rec).unwrap();

        let mut tampered = sealed.clone();
        tampered["hlc"] = json!({ "wall_ms": 9_999, "counter": 0, "node": "n1" });
        assert!(
            open_wire(&key, "favorites", &tampered).is_err(),
            "a rewritten hlc must fail the AEAD check, not open"
        );

        assert!(open_wire(&key, "favorites", &sealed).is_ok());
    }

    #[test]
    fn open_wire_adopts_the_servers_ordering_stamp() {
        let key = [7u8; 32];
        let rec = json!({
            "uuid": "u1",
            "name": "Fav",
            "hlc": { "wall_ms": 1000, "counter": 0, "node": "n1" },
        });
        let mut sealed = seal_wire(&key, "favorites", &rec).unwrap();
        let ord = json!({ "wall_ms": 1000, "counter": 3, "node": "n1" });
        sealed["ord"] = ord.clone();

        let opened = open_wire(&key, "favorites", &sealed).unwrap();
        assert_eq!(
            opened["hlc"], ord,
            "the server's ordering stamp must win so our merge matches its order"
        );
        assert_eq!(opened["name"], json!("Fav"));
        assert_eq!(opened["uuid"], json!("u1"));
    }

    #[test]
    fn open_wire_refuses_a_server_stamp_outside_the_skew_window() {
        let key = [7u8; 32];
        let now = crate::jsonstore::now_ms();
        let hlc = json!({ "wall_ms": now - 1_000, "counter": 4, "node": "n1" });
        let base = seal_wire(
            &key,
            "favorites",
            &json!({ "uuid": "u1", "name": "Fav", "hlc": hlc.clone() }),
        )
        .unwrap();
        let stamped = |ord: Value| {
            let mut w = base.clone();
            w["ord"] = ord;
            open_wire(&key, "favorites", &w).unwrap()
        };

        let poisoned = stamped(json!({ "wall_ms": i64::MAX, "counter": 0, "node": "srv" }));
        assert_eq!(
            poisoned["hlc"], hlc,
            "a server stamp far beyond the skew window must not be adopted; the record keeps \
             its authenticated wire hlc"
        );

        let malformed = stamped(json!({ "wall_ms": "soon", "counter": 9, "node": "srv" }));
        assert_eq!(
            malformed["hlc"], hlc,
            "an `ord` that is not a well-formed HLC must be ignored, not adopted"
        );

        for (delta, expect_adopted) in [(30_000i64, true), (-30_000i64, true), (120_000i64, false)]
        {
            let ord = json!({ "wall_ms": now + delta, "counter": 9, "node": "srv" });
            let got = stamped(ord.clone())["hlc"].clone();
            if expect_adopted {
                assert_eq!(
                    got, ord,
                    "a legitimate tie-break at {delta:+}ms must still be adopted"
                );
            } else {
                assert_eq!(
                    got, hlc,
                    "a tie-break {delta:+}ms out is poison, not a tie-break"
                );
            }
        }
    }

    #[test]
    fn the_ord_window_boundary_is_exact() {
        let now = 1_700_000_000_000i64;
        let ord = |wall: i64| json!({ "wall_ms": wall, "counter": 1, "node": "srv" });
        let skew = crate::sync_envelope::MAX_REMOTE_SKEW_MS;
        assert!(
            crate::sync_envelope::ord_is_adoptable(&ord(now + skew), now),
            "exactly at the window edge must be accepted — the window is inclusive, and a record \
             sitting exactly on it is a legitimate tie-break"
        );
        assert!(
            !crate::sync_envelope::ord_is_adoptable(&ord(now + skew + 1), now),
            "one millisecond past the window must be refused"
        );
        assert!(
            crate::sync_envelope::ord_is_adoptable(&ord(now - skew - 1), now),
            "a stamp in the past is harmless (LWW just loses) and must stay adoptable, or a \
             device whose clock runs slow could never merge anything"
        );
        assert!(
            !crate::sync_envelope::ord_is_adoptable(
                &json!({ "wall_ms": now, "counter": u32::MAX as u64 + 1, "node": "srv" }),
                now
            ),
            "a counter past u32::MAX must be refused — the client cannot deserialize it"
        );
    }

    #[test]
    fn open_wire_leaves_hlc_alone_when_the_server_sent_no_ord() {
        let key = [7u8; 32];
        let hlc = json!({ "wall_ms": 1000, "counter": 2, "node": "n1" });
        let sealed = seal_wire(
            &key,
            "favorites",
            &json!({ "uuid": "u1", "name": "Fav", "hlc": hlc.clone() }),
        )
        .unwrap();
        assert!(
            sealed.get("ord").is_none(),
            "seal_wire must not invent an ord"
        );
        assert_eq!(open_wire(&key, "favorites", &sealed).unwrap()["hlc"], hlc);
    }

    #[test]
    fn restart_restores_an_enabled_sync_state() {
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        if !crate::sync_keystore::keyring_available() {
            return;
        }
        crate::test_support::with_tmp_app(|app| {
            let enabled = dispatch(app, "sync.enableNew", &Value::Null)
                .unwrap()
                .unwrap();
            assert!(enabled["recoveryPhrase"].as_str().is_some());
            assert_eq!(state_json(app)["enabled"], json!(true));
            let account = state_json(app)["accountId"].as_str().unwrap().to_string();

            *app.state::<SyncState>()
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Inner {
                root: None,
                device_seed: None,
                enabled: false,
                account_id: String::new(),
                device_id: String::new(),
                backing: "none".into(),
                status: Status::Disabled,
                generation: 0,
                last_sync_ms: 0,
                last_error: String::new(),
                rate_limit_until_ms: 0,
                consecutive_rate_limits: 0,
                pending_approval: false,
            };

            boot_restore(app);
            let after = state_json(app);
            assert_eq!(after["enabled"], json!(true), "sync must re-enable at boot");
            assert_eq!(
                after["vaultBacking"],
                json!("keychain"),
                "the seed must be persisted in the OS keychain, not held in memory only"
            );
            assert_ne!(after["status"], json!("disabled"));
            assert_eq!(
                after["accountId"].as_str(),
                Some(account.as_str()),
                "the restored root must be the one the user enabled"
            );
            assert_eq!(after["hasStoredRoot"], json!(true));
        });
    }

    #[test]
    fn restart_respects_a_durable_disable() {
        crate::test_support::with_tmp_app(|app| {
            dispatch(app, "sync.enableNew", &Value::Null)
                .unwrap()
                .unwrap();
            let _ = dispatch(app, "sync.disable", &json!({ "forget": false })).unwrap();
            *app.state::<SyncState>()
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = Inner {
                root: None,
                device_seed: None,
                enabled: false,
                account_id: String::new(),
                device_id: String::new(),
                backing: "none".into(),
                status: Status::Disabled,
                generation: 0,
                last_sync_ms: 0,
                last_error: String::new(),
                rate_limit_until_ms: 0,
                consecutive_rate_limits: 0,
                pending_approval: false,
            };
            boot_restore(app);
            assert_eq!(state_json(app)["enabled"], json!(false));
        });
    }

    #[test]
    fn a_rate_limit_backoff_lengthens_the_periodic_wait() {
        let now = 1_700_000_000_000i64;
        let backoff_until = now + 120_000;
        assert_eq!(
            next_periodic_delay(1, now, backoff_until),
            Some(Duration::from_secs(120)),
            "a 1-second sync interval must NOT be the retry cadence while the server is refusing \
             this device; the backoff window has to win"
        );
        assert_eq!(
            next_periodic_delay(1, backoff_until, backoff_until),
            Some(Duration::from_secs(1)),
            "after the backoff expires the configured interval must resume, not stay lengthened"
        );
    }

    #[test]
    fn the_rate_limit_backoff_doubles_and_stops_at_the_token_ttl() {
        let ttl_secs = (crate::sync_auth::DEFAULT_TTL_MS / 1_000) as u64;
        let mut prev = rate_limit_backoff(1);
        assert_eq!(
            prev,
            Duration::from_secs(30),
            "the first refusal waits the base delay"
        );
        for n in 2..=8 {
            let now = rate_limit_backoff(n);
            assert!(
                now <= Duration::from_secs(ttl_secs),
                "refusal {n} waited {now:?}, longer than the {ttl_secs}s token TTL, which can \
                 never help — every nonce this device minted has expired by then"
            );
            if now < Duration::from_secs(ttl_secs) {
                assert!(
                    now > prev,
                    "refusal {n} must wait longer than refusal {} ({:?} -> {:?})",
                    n - 1,
                    prev,
                    now
                );
            } else {
                assert_eq!(
                    now,
                    Duration::from_secs(ttl_secs),
                    "refusal {n} reached the cap and must stay pinned there"
                );
            }
            prev = now;
        }
        assert_eq!(
            rate_limit_backoff(u32::MAX),
            Duration::from_secs(ttl_secs),
            "an absurdly long rate-limited streak must saturate at the cap, not overflow the shift"
        );
    }

    #[test]
    fn the_backoff_never_shortens_a_wait_or_resurrects_a_disabled_periodic_sync() {
        let now = 1_700_000_000_000i64;
        assert_eq!(
            next_periodic_delay(600, now, now - 5_000),
            Some(Duration::from_secs(600)),
            "an expired backoff must leave the configured interval completely alone"
        );
        assert_eq!(
            next_periodic_delay(0, now, now + 300_000),
            None,
            "periodic sync switched off must stay off even while a rate-limit backoff is in force"
        );
    }

    #[test]
    fn the_rate_limit_backoff_is_not_exposed_over_ipc() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            let st = app.state::<SyncState>();
            let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            g.rate_limit_until_ms = 1_700_000_000_000;
            g.consecutive_rate_limits = 7;
            drop(g);
            let s = state_json(app);
            assert!(
                s.get("rateLimitUntilMs").is_none() && s.get("consecutiveRateLimits").is_none(),
                "the backoff is retry bookkeeping, not user-visible state; exposing it would \
                 change the shared/types.ts contract for no reason: {s}"
            );
        });
    }

    #[test]
    fn a_zero_interval_disables_the_periodic_pass_instead_of_spinning() {
        assert_eq!(next_periodic_delay(0, 0, 0), None);
        assert_eq!(
            next_periodic_delay(300, 0, 0),
            Some(Duration::from_secs(300))
        );
        assert_eq!(next_periodic_delay(1, 0, 0), Some(Duration::from_secs(1)));
        const {
            assert!(
                PERIODIC_OFF_POLL_SECS >= 5 && PERIODIC_OFF_POLL_SECS <= 60,
                "the off-poll must stay responsive without spinning"
            )
        }
    }

    #[test]
    fn a_generation_change_cancels_an_in_flight_pass() {
        crate::test_support::with_tmp_app(|app| {
            let enabled = dispatch(app, "sync.enableNew", &Value::Null)
                .unwrap()
                .unwrap();
            assert_eq!(state_json(app)["enabled"], json!(true));
            let gen = {
                let st = app.state::<SyncState>();
                let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
                g.generation
            };
            assert!(!cancelled(app, gen), "a live pass must not cancel itself");
            assert!(cancelled(app, gen + 1), "a bumped generation must cancel");
            let _ = dispatch(app, "sync.disable", &Value::Null).unwrap();
            assert_eq!(state_json(app)["enabled"], json!(false));
            assert!(
                cancelled(app, gen),
                "disabling must cancel the pass that was already in flight"
            );
            let _ = enabled;
        });
    }

    #[test]
    fn healthz_url_builds_or_rejects() {
        assert_eq!(healthz_url("", false), None);
        assert_eq!(healthz_url("   ", false), None);
        assert_eq!(healthz_url("http://sync.example.com:8787", false), None);
        assert_eq!(
            healthz_url("http://127.0.0.1:8787", false),
            Some("http://127.0.0.1:8787/healthz".to_string())
        );
        assert_eq!(
            healthz_url("http://localhost:8787", false),
            Some("http://localhost:8787/healthz".to_string())
        );
        assert_eq!(
            healthz_url("http://[::1]:8787", false),
            Some("http://[::1]:8787/healthz".to_string())
        );
        assert_eq!(
            healthz_url("  https://sync.example.com/  ", false),
            Some("https://sync.example.com/healthz".to_string())
        );
        assert_eq!(
            healthz_url("http://127.0.0.1:8787//", false),
            Some("http://127.0.0.1:8787/healthz".to_string())
        );
        assert_eq!(
            healthz_url("http://sync.example.com:8787", true),
            Some("http://sync.example.com:8787/healthz".to_string())
        );
    }

    #[test]
    fn signed_target_measures_the_route_from_the_server_url() {
        let (u, route) = signed_target(
            "https://h.example",
            "https://h.example/v1/records?ns=bm&cursor=a%26b",
        )
        .unwrap();
        assert_eq!(route, "/v1/records");
        assert_eq!(u.query(), Some("ns=bm&cursor=a%26b"));
        let (_, route) = signed_target(
            "https://h.example/sync",
            "https://h.example/sync/v1/devices",
        )
        .unwrap();
        assert_eq!(route, "/v1/devices");
        assert!(signed_target("https://h.example/sync", "https://h.example/v1/devices").is_err());
        assert!(signed_target(
            "https://h.example/sync",
            "https://h.example/syncx/v1/devices"
        )
        .is_err());
    }

    #[test]
    fn auth_header_is_bound_to_its_request() {
        let seed = [7u8; 32];
        let signer = RequestSigner {
            base: "https://h.example",
            account_id: "abcd",
            device_seed: &seed,
        };
        let body = br#"{"deviceId":"ff"}"#;
        let header = auth_header(&signer, "POST", "/v1/devices/remove", "", body).unwrap();
        let rest = header.strip_prefix("AegisSig abcd.").unwrap();
        let (tok, sig) = rest.split_once('.').unwrap();
        let token: sync_auth::AuthToken =
            serde_json::from_slice(&crate::crypto::unhex(tok).unwrap()).unwrap();
        let now = token.issued_ms;
        let bound = sync_auth::RequestBinding {
            method: "POST",
            path: "/v1/devices/remove",
            query: "",
            body,
        };
        assert!(sync_auth::verify(&token, sig, now, &bound).is_ok());
        let other = sync_auth::RequestBinding {
            path: "/v1/devices/approve",
            ..bound
        };
        assert!(sync_auth::verify(&token, sig, now, &other).is_err());
        let other = sync_auth::RequestBinding {
            body: br#"{"deviceId":"ee"}"#,
            ..bound
        };
        assert!(sync_auth::verify(&token, sig, now, &other).is_err());
    }

    #[test]
    fn validated_base_requires_https_except_loopback() {
        assert_eq!(
            validated_base("https://sync.example.com/", false),
            Ok("https://sync.example.com".into())
        );
        assert_eq!(
            validated_base("  https://sync.example.com//  ", false),
            Ok("https://sync.example.com".into())
        );
        assert_eq!(
            validated_base("HTTPS://Sync.Example.com", false),
            Ok("HTTPS://Sync.Example.com".into())
        );

        for ok in [
            "http://localhost",
            "http://localhost:8787",
            "http://LOCALHOST:8787",
            "http://127.0.0.1:8787",
            "http://127.0.0.2",
            "http://[::1]:8787",
            "http://user:pw@localhost:8787",
        ] {
            assert!(
                validated_base(ok, false).is_ok(),
                "expected loopback http to be allowed: {ok}"
            );
        }

        for bad in [
            "http://sync.example.com",
            "http://sync.example.com:8787",
            "http://192.168.1.10:8787",
            "http://10.0.0.5",
            "http://169.254.169.254",
            "http://[::ffff:127.0.0.1]",
            "http://localhost.evil.com",
            "http://notlocalhost",
            "ftp://sync.example.com",
            "sync.example.com",
        ] {
            assert!(
                validated_base(bad, false).is_err(),
                "expected rejection for: {bad}"
            );
        }

        assert!(validated_base("", false).is_err());
        assert!(validated_base("    ", false).is_err());
        assert!(validated_base("///", false).is_err());
    }

    #[test]
    fn a_backslash_cannot_smuggle_a_remote_host_past_the_loopback_check() {
        for bad in [
            "http://evil.com\\@127.0.0.1:8787",
            "http://evil.com\\@localhost",
            "http://evil.com\\@[::1]:8787",
        ] {
            assert!(
                validated_base(bad, false).is_err(),
                "expected rejection for: {bad}"
            );
        }
        for ok in [
            "http://[::1]:8787",
            "http://127.0.0.1",
            "http://[::1]",
            "http://evil.com%5C@127.0.0.1",
        ] {
            assert!(validated_base(ok, false).is_ok(), "expected loopback: {ok}");
        }
    }

    #[test]
    fn allow_insecure_waiver_opens_plaintext_remote() {
        for ok in [
            "http://sync.example.com",
            "http://sync.example.com:8787",
            "http://192.168.1.10:8787",
            "http://localhost:8787",
            "https://sync.example.com/",
        ] {
            assert!(
                validated_base(ok, true).is_ok(),
                "expected the waiver to allow: {ok}"
            );
        }
        for bad in ["http://sync.example.com", "http://192.168.1.10:8787"] {
            assert!(validated_base(bad, false).is_err());
        }
        for still_bad in [
            "",
            "   ",
            "///",
            "ftp://sync.example.com",
            "sync.example.com",
        ] {
            assert!(
                validated_base(still_bad, true).is_err(),
                "waiver must not accept: {still_bad}"
            );
        }
    }

    #[test]
    fn push_batches_never_exceeds_the_servers_request_cap() {
        for n in [0usize, 1, 499, 500, 501, 1000, 1001, 5001] {
            let wire: Vec<Value> = (0..n).map(|i| json!({ "uuid": format!("r{i}") })).collect();
            let batches = push_batches(&wire);
            for b in &batches {
                assert!(
                    b.len() <= PUSH_CHUNK,
                    "n={n}: a batch carried {} records, over the {PUSH_CHUNK} cap",
                    b.len()
                );
            }
            let flat: Vec<&Value> = batches.iter().flat_map(|b| b.iter()).collect();
            assert_eq!(flat.len(), n, "n={n}: record count changed");
            for (i, r) in flat.iter().enumerate() {
                assert_eq!(
                    r["uuid"],
                    json!(format!("r{i}")),
                    "n={n}: record {i} out of order"
                );
            }
        }
    }

    #[test]
    fn push_batches_splits_just_past_the_cap_and_keeps_one_empty_batch() {
        let wire: Vec<Value> = (0..1001)
            .map(|i| json!({ "uuid": format!("r{i}") }))
            .collect();
        let batches = push_batches(&wire);
        assert_eq!(batches.len(), 3, "1001 records should split into 500+500+1");
        assert_eq!(batches[0].len(), PUSH_CHUNK);
        assert_eq!(batches[1].len(), PUSH_CHUNK);
        assert_eq!(batches[2].len(), 1);
        let empty = push_batches(&[]);
        assert_eq!(empty.len(), 1);
        assert!(empty[0].is_empty());
    }

    #[test]
    fn a_paged_pull_follows_the_servers_cursor() {
        let first = pull_url("http://h:8787", "favorites", None);
        assert_eq!(first, "http://h:8787/v1/records?ns=favorites");
        let second = pull_url("http://h:8787", "favorites", Some("ab&cd=ef"));
        assert!(
            second.contains("cursor="),
            "page 2 must ask for the next page, but the URL is {second:?} — the client is \
             re-fetching page 1 forever or stopping after one page"
        );
        assert!(
            !second.contains("cursor=ab&cd=ef"),
            "the cursor must be percent-encoded, not pasted raw: {second:?}"
        );
        let parsed = url::Url::parse(&second).expect("built URL must parse");
        assert_eq!(
            parsed
                .query_pairs()
                .find(|(k, _)| k == "cursor")
                .map(|(_, v)| v.into_owned()),
            Some("ab&cd=ef".to_string()),
            "the cursor must survive a URL round-trip unchanged"
        );

        assert_eq!(
            next_cursor(&json!({ "records": [], "next": "zz" })),
            Some("zz".to_string()),
            "a cursor in the response must continue the pull"
        );
        for last in [
            json!({ "records": [] }),
            json!({ "records": [], "next": null }),
            json!({ "records": [], "next": "" }),
            json!({ "records": [], "next": 7 }),
        ] {
            assert_eq!(
                next_cursor(&last),
                None,
                "no further page is implied by {last} — the pull must stop, not spin"
            );
        }
    }

    #[test]
    fn the_pull_page_bound_is_finite_and_bounded() {
        let pages = std::hint::black_box(MAX_PULL_PAGES);
        let per_page = std::hint::black_box(5_000usize);
        let account_ceiling = std::hint::black_box(50_000usize);
        assert!(pages > 0, "a zero bound would pull nothing at all");
        assert!(
            pages * per_page >= account_ceiling,
            "the bound must still let a client pull an account at the server's own ceiling of \
             {account_ceiling} records, or the dead-end just moves from `> 5000` to `> {}`",
            pages * per_page
        );
    }

    #[test]
    fn wire_seal_open_round_trips_a_record() {
        let key = crypto::data_key(&RootSecret([5u8; 32]), "favorites");
        let rec = json!({
            "id": 1, "name": "Example", "url": "https://example.com/",
            "uuid": "abc-123", "deleted": false,
            "hlc": { "wall_ms": 1234, "counter": 0, "node": "node-a" }
        });
        let wire = seal_wire(&key, "favorites", &rec).unwrap();
        assert_eq!(wire.get("uuid").and_then(Value::as_str), Some("abc-123"));
        assert_eq!(wire.get("deleted").and_then(Value::as_bool), Some(false));
        assert!(wire.get("ct").and_then(Value::as_str).is_some());
        let opened = open_wire(&key, "favorites", &wire).unwrap();
        assert_eq!(opened, rec);
    }

    #[test]
    fn wire_open_fails_with_the_wrong_namespace_key() {
        let key = crypto::data_key(&RootSecret([5u8; 32]), "favorites");
        let rec = json!({ "uuid": "u", "deleted": false, "hlc": { "wall_ms": 1, "counter": 0, "node": "n" } });
        let wire = seal_wire(&key, "favorites", &rec).unwrap();
        let saved_key = crypto::data_key(&RootSecret([5u8; 32]), "saved");
        assert!(open_wire(&saved_key, "saved", &wire).is_err());
    }

    fn local_rec(uuid: &str, wall_ms: i64) -> Value {
        json!({
            "id": 1, "url": format!("https://{uuid}/"), "uuid": uuid, "deleted": false,
            "hlc": { "wall_ms": wall_ms, "counter": 0, "node": "node-a" }
        })
    }

    fn held_wire(uuid: &str, wall_ms: i64) -> Value {
        json!({
            "uuid": uuid, "deleted": false,
            "hlc": { "wall_ms": wall_ms, "counter": 0, "node": "node-b" }
        })
    }

    fn held_of(wire: &[Value]) -> Held {
        let mut h = Held::default();
        for w in wire {
            h.see(w);
        }
        h
    }

    #[test]
    fn an_empty_namespace_is_never_redundant_because_its_empty_post_is_the_liveness_probe() {
        assert!(!push_is_redundant(&Held::default(), &[]));
    }

    #[test]
    fn a_record_the_server_never_served_is_pushed_again() {
        let local = vec![local_rec("u1", 1000)];
        assert!(!push_is_redundant(&Held::default(), &local));
    }

    #[test]
    fn a_local_edit_the_server_has_not_seen_yet_is_pushed_again() {
        let local = vec![local_rec("u1", 2000)];
        let held = held_of(&[held_wire("u1", 1000)]);
        assert!(!push_is_redundant(&held, &local));
    }

    #[test]
    fn a_record_the_server_holds_at_the_same_stamp_needs_no_push() {
        let local = vec![local_rec("u1", 1000)];
        let held = held_of(&[held_wire("u1", 1000)]);
        assert!(push_is_redundant(&held, &local));
    }

    #[test]
    fn a_record_the_server_holds_at_a_newer_stamp_needs_no_push() {
        let local = vec![local_rec("u1", 1000)];
        let held = held_of(&[held_wire("u1", 5000)]);
        assert!(push_is_redundant(&held, &local));
    }

    #[test]
    fn a_wiped_server_is_not_mistaken_for_an_idle_device() {
        let local = vec![local_rec("u1", 1000), local_rec("u2", 900)];
        assert!(!push_is_redundant(&Held::default(), &local));
    }

    #[test]
    fn one_record_the_server_lacks_forces_the_whole_namespace_to_push() {
        let local = vec![local_rec("u1", 1000), local_rec("u2", 900)];
        let held = held_of(&[held_wire("u1", 1000)]);
        assert!(!push_is_redundant(&held, &local));
    }

    #[test]
    fn a_record_the_server_holds_that_this_device_does_not_is_not_a_reason_to_push() {
        let local = vec![local_rec("u1", 1000)];
        let held = held_of(&[held_wire("u1", 1000), held_wire("u9", 800)]);
        assert!(push_is_redundant(&held, &local));
    }

    #[test]
    fn a_record_with_no_uuid_is_pushed_rather_than_assumed_present() {
        let local = vec![
            json!({ "url": "https://x/", "hlc": { "wall_ms": 1, "counter": 0, "node": "n" } }),
        ];
        assert!(!push_is_redundant(
            &held_of(&[held_wire("u1", 1000)]),
            &local
        ));
    }

    #[test]
    fn a_record_we_cannot_date_is_pushed_rather_than_assumed_present() {
        let undated = json!({ "uuid": "u1", "url": "https://u1/" });
        assert!(!push_is_redundant(
            &held_of(&[held_wire("u1", 1000)]),
            &[undated]
        ));
        let out_of_range = json!({
            "uuid": "u1", "url": "https://u1/",
            "hlc": { "wall_ms": 1, "counter": u64::from(u32::MAX) + 1, "node": "n" }
        });
        assert!(!push_is_redundant(
            &held_of(&[held_wire("u1", 1000)]),
            &[out_of_range]
        ));
    }

    #[test]
    fn a_wire_record_naming_no_uuid_or_no_stamp_is_not_indexed_as_held() {
        let mut h = held_of(&[json!({ "ct": "00" }), json!({ "uuid": "u1" })]);
        assert!(!push_is_redundant(&h, &[local_rec("u1", 1)]));
        h = held_of(&[held_wire("u1", 1000), held_wire("u1", 4000)]);
        assert!(!push_is_redundant(&h, &[local_rec("u1", 9000)]));
        assert!(push_is_redundant(&h, &[local_rec("u1", 4000)]));
    }

    struct EchoServer {
        base: String,
        held: std::sync::Arc<Mutex<HashMap<String, Vec<Value>>>>,
        pushes: std::sync::Arc<Mutex<Vec<String>>>,
    }

    impl EchoServer {
        fn start() -> Self {
            use std::io::{BufRead, BufReader, Read, Write};
            use std::net::TcpListener;
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let base = format!("http://{}", listener.local_addr().expect("local addr"));
            let held: std::sync::Arc<Mutex<HashMap<String, Vec<Value>>>> =
                std::sync::Arc::new(Mutex::new(HashMap::new()));
            let pushes: std::sync::Arc<Mutex<Vec<String>>> =
                std::sync::Arc::new(Mutex::new(Vec::new()));
            let sink = held.clone();
            let log = pushes.clone();
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    let mut reader = BufReader::new(match conn.try_clone() {
                        Ok(c) => c,
                        Err(_) => continue,
                    });
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).is_err() {
                        continue;
                    }
                    let mut content_length = 0usize;
                    loop {
                        let mut header = String::new();
                        if reader.read_line(&mut header).is_err()
                            || header == "\r\n"
                            || header == "\n"
                        {
                            break;
                        }
                        if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut body = vec![0u8; content_length];
                    if content_length > 0 && reader.read_exact(&mut body).is_err() {
                        continue;
                    }
                    let body: Value = if body.is_empty() {
                        Value::Null
                    } else {
                        serde_json::from_slice(&body).unwrap_or(Value::Null)
                    };
                    let path = request_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .to_string();
                    let response = if path.starts_with("/v1/records") {
                        if request_line.starts_with("GET") {
                            let ns = path
                                .split('?')
                                .nth(1)
                                .unwrap_or("")
                                .split('&')
                                .filter_map(|kv| kv.strip_prefix("ns="))
                                .find(|v| !v.is_empty())
                                .unwrap_or("")
                                .to_string();
                            let recs = sink
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get(&ns)
                                .cloned()
                                .unwrap_or_default();
                            json!({ "records": recs, "next": Value::Null })
                        } else {
                            let ns = body
                                .get("ns")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let recs = body
                                .get("records")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            sink.lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .entry(ns)
                                .or_default()
                                .extend(recs);
                            log.lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .push(request_line.clone());
                            json!({})
                        }
                    } else {
                        json!({})
                    };
                    let mut out = conn;
                    let b = serde_json::to_string(&response).unwrap_or_else(|_| "{}".into());
                    let _ = write!(
                        out,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    );
                    let _ = out.flush();
                }
            });
            EchoServer { base, held, pushes }
        }

        fn pushes(&self) -> usize {
            self.pushes.lock().unwrap_or_else(|e| e.into_inner()).len()
        }
    }

    fn unlocked_against<R: Runtime>(app: &AppHandle<R>, base: &str, device_id: &str) {
        crate::settings::dispatch(
            app,
            "settings.set",
            &json!({ "partial": { "syncServerUrl": base } }),
        )
        .expect("settings arm")
        .expect("set the server url");
        let st = app.state::<SyncState>();
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.root = Some(RootSecret([3u8; 32]));
        g.device_seed = Some(Zeroizing::new([7u8; 32]));
        g.enabled = true;
        g.account_id = "acct-1".into();
        g.device_id = device_id.into();
        g.status = Status::Idle;
    }

    #[test]
    fn removing_this_device_turns_sync_off() {
        use crate::test_support::with_tmp_app;
        let server = EchoServer::start();
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            dispatch(app, "sync.removeDevice", &json!({ "deviceId": "me" }))
                .expect("sync arm")
                .expect("the server accepted the removal");
            let st = app.state::<SyncState>();
            let g = st.0.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!g.enabled, "a self-removed device must stop syncing");
            assert!(g.status == Status::Disabled);
            assert!(g.device_seed.is_none());
            drop(g);
            assert!(
                is_disabled_flag(app),
                "and stay off across a restart rather than re-enabling into a revoked identity"
            );
        });
    }

    #[test]
    fn removing_another_device_keeps_this_one_syncing() {
        use crate::test_support::with_tmp_app;
        let server = EchoServer::start();
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            dispatch(app, "sync.removeDevice", &json!({ "deviceId": "other" }))
                .expect("sync arm")
                .expect("the server accepted the removal");
            let st = app.state::<SyncState>();
            assert!(st.0.lock().unwrap_or_else(|e| e.into_inner()).enabled);
            assert!(!is_disabled_flag(app));
        });
    }

    type Captured = (String, HashMap<String, String>, Value);

    struct CaptureServer {
        base: String,
        seen: std::sync::Arc<Mutex<Vec<Captured>>>,
    }

    impl CaptureServer {
        fn start(routes: Vec<(&'static str, Value)>) -> Self {
            use std::io::{BufRead, BufReader, Read, Write};
            use std::net::TcpListener;
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
            let base = format!("http://{}", listener.local_addr().expect("local addr"));
            let seen: std::sync::Arc<Mutex<Vec<Captured>>> =
                std::sync::Arc::new(Mutex::new(Vec::new()));
            let log = seen.clone();
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    let mut reader = BufReader::new(match conn.try_clone() {
                        Ok(c) => c,
                        Err(_) => continue,
                    });
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).is_err() {
                        continue;
                    }
                    let mut headers = HashMap::new();
                    loop {
                        let mut h = String::new();
                        if reader.read_line(&mut h).is_err() || h == "\r\n" || h == "\n" {
                            break;
                        }
                        if let Some((k, v)) = h.split_once(':') {
                            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                        }
                    }
                    let len: usize = headers
                        .get("content-length")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                    let mut body = vec![0u8; len];
                    if len > 0 && reader.read_exact(&mut body).is_err() {
                        continue;
                    }
                    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                    let path = request_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .to_string();
                    let response = routes
                        .iter()
                        .filter(|(prefix, _)| path.starts_with(prefix))
                        .max_by_key(|(prefix, _)| prefix.len())
                        .map(|(_, v)| v.clone())
                        .unwrap_or_else(|| json!({}));
                    log.lock().unwrap_or_else(|e| e.into_inner()).push((
                        request_line.trim().to_string(),
                        headers,
                        body,
                    ));
                    let b = response.to_string();
                    let mut out = conn;
                    let _ = write!(
                        out,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: \
                         {}\r\nconnection: close\r\n\r\n{}",
                        b.len(),
                        b
                    );
                    let _ = out.flush();
                }
            });
            CaptureServer { base, seen }
        }

        fn requests_to(&self, path: &str) -> Vec<Captured> {
            self.seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|(line, _, _)| line.split_whitespace().nth(1) == Some(path))
                .cloned()
                .collect()
        }
    }

    #[test]
    fn registration_sends_the_server_registration_code_only_when_given() {
        use crate::test_support::with_tmp_app;
        let server = CaptureServer::start(vec![("/v1/devices", json!({ "ok": true }))]);
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            let root = RootSecret([3u8; 32]);
            let seed = [7u8; 32];
            let pending = register_device(app, "acct-1", "dev-1", &seed, &root, Some("s3cret"))
                .expect("registration reached the server");
            assert!(!pending);
            let _ = register_device(app, "acct-1", "dev-1", &seed, &root, None);
            let regs = server.requests_to("/v1/devices");
            assert_eq!(regs.len(), 2);
            assert_eq!(
                regs[0]
                    .1
                    .get("x-aegis-registration-secret")
                    .map(String::as_str),
                Some("s3cret")
            );
            assert!(!regs[1].1.contains_key("x-aegis-registration-secret"));
        });
    }

    #[test]
    fn a_join_held_for_owner_approval_is_reported_as_pending() {
        use crate::test_support::with_tmp_app;
        let server = CaptureServer::start(vec![(
            "/v1/devices",
            json!({ "ok": true, "pending": true }),
        )]);
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            let r = register_device(
                app,
                "acct-1",
                "dev-1",
                &[7u8; 32],
                &RootSecret([3u8; 32]),
                None,
            );
            assert_eq!(r, Ok(true));
            note_registration(app, &r);
            assert_eq!(state_json(app)["pendingApproval"], json!(true));
        });
    }

    #[test]
    fn only_a_definitive_refusal_skips_the_first_sync_pass() {
        assert!(sync_after_registration(&Ok(false)));
        assert!(!sync_after_registration(&Ok(true)), "held for approval");
        assert!(!sync_after_registration(&Err(
            "HTTP 403 Forbidden: no".into()
        )));
        assert!(!sync_after_registration(&Err(
            "HTTP 507 Insufficient Storage: cap".into()
        )));
        assert!(sync_after_registration(&Err(
            "error sending request: connection refused".into()
        )));
        assert!(sync_after_registration(&Err(
            "HTTP 502 Bad Gateway: ".into()
        )));
    }

    #[test]
    fn a_refused_registration_is_reported_in_last_error() {
        use crate::test_support::with_tmp_app;
        with_tmp_app(|app| {
            note_registration(app, &Err("HTTP 403 Forbidden".into()));
            let st = state_json(app);
            assert!(
                st["lastError"].as_str().unwrap_or("").contains("403"),
                "got {st}"
            );
            assert_eq!(st["pendingApproval"], json!(false));
        });
    }

    #[test]
    fn the_device_list_includes_pending_requests_and_marks_the_owner() {
        use crate::test_support::with_tmp_app;
        let server = CaptureServer::start(vec![(
            "/v1/devices",
            json!({
                "devices": [{ "deviceId": "me", "label": "a" }, { "deviceId": "b", "label": "b" }],
                "pending": [{ "deviceId": "new", "label": "n" }],
                "ownerDeviceId": "me",
            }),
        )]);
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            let list = dispatch(app, "sync.listDevices", &Value::Null)
                .expect("sync arm")
                .expect("listed");
            let rows = list.as_array().expect("an array");
            let row = |id: &str| rows.iter().find(|r| r["deviceId"] == json!(id)).cloned();
            assert_eq!(rows.len(), 3);
            assert_eq!(row("new").unwrap()["pending"], json!(true));
            assert_eq!(row("b").unwrap()["pending"], json!(false));
            assert_eq!(row("me").unwrap()["isOwner"], json!(true));
            assert_eq!(row("b").unwrap()["isOwner"], json!(false));
            assert_eq!(row("me").unwrap()["isThisDevice"], json!(true));
        });
    }

    #[test]
    fn approving_a_device_posts_it_to_the_server_and_returns_the_refreshed_list() {
        use crate::test_support::with_tmp_app;
        let server = CaptureServer::start(vec![
            (
                "/v1/devices",
                json!({ "devices": [{ "deviceId": "me" }], "pending": [] }),
            ),
            ("/v1/devices/approve", json!({ "ok": true })),
        ]);
        with_tmp_app(|app| {
            unlocked_against(app, &server.base, "me");
            let list = dispatch(app, "sync.approveDevice", &json!({ "deviceId": "new" }))
                .expect("sync arm")
                .expect("approved");
            assert!(list.is_array());
            let posts = server.requests_to("/v1/devices/approve");
            assert_eq!(posts.len(), 1);
            assert!(posts[0].0.starts_with("POST"));
            assert_eq!(posts[0].2, json!({ "deviceId": "new" }));
        });
    }

    fn favorites_pass(app: &AppHandle<impl Runtime>, base: &str) -> Vec<String> {
        set_enabled_for_test(app, true, 1);
        let dk = crypto::data_key(&RootSecret([3u8; 32]), "favorites");
        sync_ns(
            app,
            base,
            "favorites",
            &dk,
            "acct-1",
            &[7u8; 32],
            1,
            || sync_stores::read_all(app, "favorites"),
            |remote| sync_stores::merge_into(app, "favorites", remote),
        )
        .expect("the namespace pass must succeed")
    }

    #[test]
    fn an_idle_namespace_uploads_once_and_then_stops_while_a_local_edit_uploads_again() {
        use crate::test_support::with_tmp_app;
        let server = EchoServer::start();
        with_tmp_app(|app| {
            crate::jsonstore::save(
                app,
                "favorites",
                &[local_rec("u1", 1000), local_rec("u2", 900)],
            )
            .expect("seed the store");

            favorites_pass(app, &server.base);
            assert_eq!(
                server.pushes(),
                1,
                "a server that has never seen the store gets it"
            );
            assert_eq!(
                server
                    .held
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get("favorites")
                    .map(Vec::len),
                Some(2),
                "both records really reached the server"
            );

            favorites_pass(app, &server.base);
            assert_eq!(
                server.pushes(),
                1,
                "an idle pass must not re-upload the namespace"
            );

            let mut items = crate::jsonstore::load(app, "favorites");
            crate::jsonstore::touch(&mut items[0], app);
            crate::jsonstore::save(app, "favorites", &items).expect("write the local edit");
            favorites_pass(app, &server.base);
            assert_eq!(
                server.pushes(),
                2,
                "a local edit must be uploaded, not suppressed"
            );
        });
    }

    #[test]
    fn a_mesh_localhost_host_resolves_to_this_machine() {
        let loopback = IpAddr::V4(Ipv4Addr::LOCALHOST);
        assert_eq!(
            mesh_localhost_addr("aegis-sync.mesh.localhost"),
            Some(loopback)
        );
        assert_eq!(mesh_localhost_addr("mesh.localhost"), Some(loopback));
        assert_eq!(
            mesh_localhost_addr("aegis-sync.mesh.localhost."),
            Some(loopback)
        );
        assert_eq!(mesh_localhost_addr("aegis-sync.mesh.localhost.."), None);
        assert_eq!(
            mesh_localhost_addr("Aegis-Sync.MESH.LocalHost"),
            Some(loopback)
        );
    }

    #[test]
    fn only_a_real_mesh_localhost_suffix_is_mapped_everything_else_is_delegated() {
        for host in [
            "localhost",
            "notmesh.localhost",
            "127.0.0.1",
            "example.com",
            "aegis-sync.mesh.localhost.evil.test",
            "evil.mesh.localhost.test",
        ] {
            assert_eq!(mesh_localhost_addr(host), None, "{host} must not be mapped");
        }
    }

    #[test]
    fn the_mesh_resolver_hands_out_loopback_and_delegates_a_plain_name() {
        let addrs: Vec<SocketAddr> = mesh_localhost_addrs("aegis-sync.mesh.localhost")
            .expect("a mesh name resolves")
            .collect();
        assert_eq!(
            addrs,
            vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0)]
        );
        assert!(mesh_localhost_addrs("127.0.0.1").is_ok());
    }

    #[test]
    fn both_sync_clients_resolve_the_mesh_name_themselves() {
        let src = crate::test_support::rust_production_source(include_str!("sync.rs"));
        let count = src
            .matches(".dns_resolver(Arc::new(MeshLocalhostResolver))")
            .count();
        assert_eq!(
            count, 2,
            "the http_with client and the healthz probe must BOTH set the mesh resolver"
        );
    }

    #[test]
    fn every_sync_client_builder_sets_the_mesh_resolver() {
        let src = crate::test_support::rust_production_source(include_str!("sync.rs"));
        let builders = src.matches("Client::builder()").count();
        let resolvers = src
            .matches(".dns_resolver(Arc::new(MeshLocalhostResolver))")
            .count();
        assert_eq!(builders, resolvers);
    }

    #[test]
    fn a_mesh_name_reaches_the_socket_instead_of_failing_at_dns() {
        crate::test_support::ensure_crypto_provider();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let base = format!("http://aegis-sync.mesh.localhost:{port}");
        let seed = [7u8; 32];
        let signer = RequestSigner {
            base: &base,
            account_id: "abcd",
            device_seed: &seed,
        };
        let err = http_with(
            "GET",
            format!("{base}/v1/records?ns=favorites"),
            &signer,
            &[],
            None,
            2,
        )
        .expect_err("a closed port cannot answer");
        assert!(
            !err.contains("dns error"),
            "the mesh name must resolve through the client, not the platform: {err}"
        );
    }
}
