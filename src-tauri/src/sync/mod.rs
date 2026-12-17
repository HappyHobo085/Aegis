// Design notes: src-tauri/DESIGN-NOTES.md § src/sync/mod.rs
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

mod device;
mod dispatch;
mod pass;
mod transport;

use device::*;
pub use dispatch::*;
pub(crate) use pass::*;
pub(crate) use transport::*;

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

#[cfg(test)]
pub(crate) fn set_enabled_for_test<R: Runtime>(app: &AppHandle<R>, enabled: bool, gen: u64) {
    if let Some(st) = app.try_state::<SyncState>() {
        let mut g = st.0.lock().unwrap_or_else(|e| e.into_inner());
        g.enabled = enabled;
        g.generation = gen;
    }
}

#[cfg(test)]
mod tests;
