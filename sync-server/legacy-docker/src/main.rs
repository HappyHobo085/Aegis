use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use aegis_sync_core::auth::{
    check_token, constant_time_eq, unhex, verify_account_root, AuthToken, MAX_SEEN_NONCES,
    MAX_SEEN_NONCES_PER_DEVICE,
};
use aegis_sync_core::canon::{self, reject_client_poisoning_stamps};
use aegis_sync_core::env::{Clock, Entropy};
use aegis_sync_core::page::{page_sorted, Page};
use aegis_sync_core::wire::{
    hlc_key, hlc_well_formed, WireRecord, MAX_ACCOUNTS, MAX_BODY_BYTES, MAX_CT_LEN, MAX_FIELD_LEN,
    MAX_LABEL_LEN, MAX_PENDING_PER_ACCOUNT, MAX_RECORDS_PER_ACCOUNT, MAX_RECORDS_PER_REQUEST,
    MAX_RESPONSE_RECORDS, MAX_TOTAL_CT_BYTES, MAX_TOTAL_RECORDS,
};
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{timeout, Duration};

struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock is before UNIX epoch")
            .as_millis() as i64
    }
}

fn now_ms() -> i64 {
    SystemClock.now_ms()
}

fn verify_auth(
    headers: &HeaderMap,
    state: &AppState,
    admit: impl FnOnce(&str, &str) -> Result<(), StatusCode>,
) -> Result<(String, String), StatusCode> {
    let raw = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let rest = raw
        .strip_prefix("AegisSig ")
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let mut parts = rest.splitn(3, '.');
    let account = parts.next().ok_or(StatusCode::UNAUTHORIZED)?;
    let token_hex = parts.next().ok_or(StatusCode::UNAUTHORIZED)?;
    let sig_hex = parts.next().ok_or(StatusCode::UNAUTHORIZED)?;

    let token: AuthToken = unhex(token_hex)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if token.account_id != account {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let now = state.clock.now_ms();
    check_token(&token, now, sig_hex).map_err(|_| StatusCode::UNAUTHORIZED)?;
    admit(&token.account_id, &token.device_id)?;
    {
        let mut seen = state.seen_nonces.lock().unwrap_or_else(|e| e.into_inner());
        seen.sweep(now);
        let key = (token.device_id.clone(), token.nonce.clone());
        if seen.contains(&key) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        if seen.device_count(&token.device_id) >= MAX_SEEN_NONCES_PER_DEVICE {
            eprintln!(
                "[aegis-sync-server] WARN device {} at its replay-nonce cap \
                 ({MAX_SEEN_NONCES_PER_DEVICE}); rejecting further nonces for this device",
                token.device_id
            );
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        if seen.len() >= MAX_SEEN_NONCES {
            eprintln!(
                "[aegis-sync-server] WARN replay-nonce map at global cap ({MAX_SEEN_NONCES}); \
                 rejecting further nonces this window"
            );
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        seen.insert(key, token.expires_ms);
    }
    Ok((token.account_id, token.device_id))
}

type RecordKey = (String, String, String);

type TombstonesByNs<'a> = HashMap<(&'a str, &'a str), Vec<&'a RecordKey>>;

struct OsEntropy;

impl Entropy for OsEntropy {
    fn fill(&mut self, buf: &mut [u8]) {
        getrandom::getrandom(buf).expect("OS randomness unavailable");
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Device {
    #[serde(rename = "deviceId", default)]
    device_id: String,
    #[serde(default)]
    label: String,
    #[serde(rename = "lastSeenMs", default)]
    last_seen_ms: i64,
    #[serde(rename = "registeredMs", default)]
    registered_ms: i64,
}

#[derive(Default)]
struct Store {
    records: HashMap<RecordKey, WireRecord>,
    devices: HashMap<String, HashMap<String, Device>>,
    revoked: HashSet<(String, String)>,
    owner: HashMap<String, String>,
    pending: HashMap<String, HashMap<String, Device>>,
}

#[derive(Serialize, Deserialize)]
struct SnapRecord {
    #[serde(default)]
    account: String,
    #[serde(default)]
    ns: String,
    #[serde(default)]
    record: WireRecord,
}

#[derive(Serialize, Deserialize)]
struct SnapDevice {
    #[serde(default)]
    account: String,
    #[serde(default)]
    device: Device,
}

#[derive(Serialize, Deserialize)]
struct SnapRevoked {
    #[serde(default)]
    account: String,
    #[serde(rename = "deviceId", default)]
    device_id: String,
}

#[derive(Serialize, Deserialize)]
struct SnapOwner {
    #[serde(default)]
    account: String,
    #[serde(rename = "deviceId", default)]
    device_id: String,
}

const SNAPSHOT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Default)]
struct Snapshot {
    #[serde(default)]
    v: u32,
    #[serde(default)]
    records: Vec<SnapRecord>,
    #[serde(default)]
    devices: Vec<SnapDevice>,
    #[serde(default)]
    revoked: Vec<SnapRevoked>,
    #[serde(default)]
    owners: Vec<SnapOwner>,
    #[serde(default)]
    pending: Vec<SnapDevice>,
}

const TOMBSTONE_RETENTION_PER_NS: usize = 500;

const TOMBSTONE_MIN_AGE_MS: i64 = 90 * 24 * 60 * 60 * 1_000;

fn tombstones_past_retention(store: &Store, only_ns: Option<&str>) -> HashSet<RecordKey> {
    let age_floor = now_ms().saturating_sub(TOMBSTONE_MIN_AGE_MS);
    let mut by_ns: TombstonesByNs<'_> = HashMap::new();
    for (key @ (account, ns, _), rec) in store.records.iter() {
        if rec.deleted && only_ns.is_none_or(|want| want == ns.as_str()) {
            by_ns.entry((account, ns)).or_default().push(key);
        }
    }
    let mut doomed: HashSet<RecordKey> = HashSet::new();
    for (_ns_key, mut keys) in by_ns {
        if keys.len() <= TOMBSTONE_RETENTION_PER_NS {
            continue;
        }
        keys.sort_by(|a, b| {
            let ra = &store.records[*a];
            let rb = &store.records[*b];
            hlc_key(&rb.hlc).cmp(&hlc_key(&ra.hlc))
        });
        doomed.extend(
            keys.iter()
                .skip(TOMBSTONE_RETENTION_PER_NS)
                .filter(|k| hlc_key(&store.records[*k].hlc).0 < age_floor)
                .map(|k| (*k).clone()),
        );
    }
    doomed
}

fn prune_tombstones(store: &mut Store) -> usize {
    prune_tombstones_in(store, None)
}

fn prune_tombstones_in(store: &mut Store, only_ns: Option<&str>) -> usize {
    let doomed = tombstones_past_retention(store, only_ns);
    if doomed.is_empty() {
        return 0;
    }
    for key in &doomed {
        store.records.remove(key);
    }
    let dropped = doomed.len();
    eprintln!(
        "[aegis-sync-server] pruned {dropped} tombstone(s) past both the \
         {TOMBSTONE_RETENTION_PER_NS}-per-namespace window and the {TOMBSTONE_MIN_AGE_MS}ms \
         age floor; {} record(s) remain",
        store.records.len()
    );
    dropped
}

impl Snapshot {
    fn from_store_compacting(store: &Store) -> Snapshot {
        let doomed = tombstones_past_retention(store, None);
        let dropped = doomed.len();
        let snap = Snapshot::from_store_filtered(store, |key, _rec| !doomed.contains(key));
        if dropped > 0 {
            eprintln!(
                "[aegis-sync-server] compacted snapshot: dropped {dropped} tombstone(s) past \
                 both the {TOMBSTONE_RETENTION_PER_NS}-per-namespace window and the \
                 {TOMBSTONE_MIN_AGE_MS}ms age floor; {} record(s) remain",
                snap.records.len()
            );
        }
        snap
    }

    fn from_store_filtered(
        store: &Store,
        keep: impl Fn(&(String, String, String), &WireRecord) -> bool,
    ) -> Snapshot {
        let records = store
            .records
            .iter()
            .filter(|(key, _rec)| keep(key, _rec))
            .map(|(key, record)| SnapRecord {
                account: key.0.clone(),
                ns: key.1.clone(),
                record: Self::sealed_record(key, record),
            })
            .collect();
        Snapshot {
            v: SNAPSHOT_VERSION,
            records,
            devices: Self::devices_from(store),
            revoked: Self::revoked_from(store),
            owners: Self::owners_from(store),
            pending: Self::pending_from(store),
        }
    }

    fn sealed_record(key: &(String, String, String), record: &WireRecord) -> WireRecord {
        let mut out = record.clone();
        out.uuid = key.2.clone();
        out
    }

    #[cfg(test)]
    fn from_store(store: &Store) -> Snapshot {
        let records = store
            .records
            .iter()
            .map(|(key, record)| SnapRecord {
                account: key.0.clone(),
                ns: key.1.clone(),
                record: Self::sealed_record(key, record),
            })
            .collect();
        Snapshot {
            v: SNAPSHOT_VERSION,
            records,
            devices: Self::devices_from(store),
            revoked: Self::revoked_from(store),
            owners: Self::owners_from(store),
            pending: Self::pending_from(store),
        }
    }

    fn pending_from(store: &Store) -> Vec<SnapDevice> {
        let mut v: Vec<SnapDevice> = store
            .pending
            .iter()
            .flat_map(|(account, set)| {
                set.values().map(move |d| SnapDevice {
                    account: account.clone(),
                    device: d.clone(),
                })
            })
            .collect();
        v.sort_by(|a, b| (&a.account, &a.device.device_id).cmp(&(&b.account, &b.device.device_id)));
        v
    }

    fn devices_from(store: &Store) -> Vec<SnapDevice> {
        store
            .devices
            .iter()
            .flat_map(|(account, set)| {
                set.values().map(move |d| SnapDevice {
                    account: account.clone(),
                    device: d.clone(),
                })
            })
            .collect()
    }

    fn revoked_from(store: &Store) -> Vec<SnapRevoked> {
        let mut v: Vec<SnapRevoked> = store
            .revoked
            .iter()
            .map(|(account, device_id)| SnapRevoked {
                account: account.clone(),
                device_id: device_id.clone(),
            })
            .collect();
        v.sort_by(|a, b| (&a.account, &a.device_id).cmp(&(&b.account, &b.device_id)));
        v
    }

    fn owners_from(store: &Store) -> Vec<SnapOwner> {
        let mut v: Vec<SnapOwner> = store
            .owner
            .iter()
            .map(|(account, device_id)| SnapOwner {
                account: account.clone(),
                device_id: device_id.clone(),
            })
            .collect();
        v.sort_by(|a, b| (&a.account, &a.device_id).cmp(&(&b.account, &b.device_id)));
        v
    }

    fn into_store(self) -> Store {
        let mut store = Store::default();
        for sr in self.records {
            let key = (sr.account, sr.ns, sr.record.uuid.clone());
            store.records.insert(key, sr.record);
        }
        for sd in self.devices {
            let device_id = sd.device.device_id.clone();
            store
                .devices
                .entry(sd.account)
                .or_default()
                .insert(device_id, sd.device);
        }
        for r in self.revoked {
            store.revoked.insert((r.account, r.device_id));
        }
        for o in self.owners {
            store.owner.insert(o.account, o.device_id);
        }
        for sd in self.pending {
            let device_id = sd.device.device_id.clone();
            store
                .pending
                .entry(sd.account)
                .or_default()
                .insert(device_id, sd.device);
        }
        store
    }
}

#[cfg(test)]
static DIR_SYNCS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn save_snapshot(path: &Path, snap: &Snapshot) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(snap)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let mut tmp_os = path.as_os_str().to_owned();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
            #[cfg(test)]
            DIR_SYNCS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    Ok(())
}

fn load_store(path: &Path) -> std::io::Result<Store> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let snap: Snapshot = serde_json::from_slice(&bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
            Ok(snap.into_store())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(e),
    }
}

type Db = Arc<Mutex<Store>>;

#[derive(Default)]
struct SeenNonces {
    by_key: HashMap<(String, String), i64>,
    by_device: HashMap<String, usize>,
    by_expiry: BTreeMap<i64, Vec<(String, String)>>,
}

fn expiry_bucket(expires_ms: i64) -> i64 {
    expires_ms.div_euclid(1000) * 1000
}

impl SeenNonces {
    fn len(&self) -> usize {
        self.by_key.len()
    }

    fn contains(&self, key: &(String, String)) -> bool {
        self.by_key.contains_key(key)
    }

    fn device_count(&self, device_id: &str) -> usize {
        self.by_device.get(device_id).copied().unwrap_or(0)
    }

    fn sweep(&mut self, now: i64) {
        while let Some((&bucket, _)) = self.by_expiry.iter().next() {
            if bucket + 1000 > now {
                break;
            }
            let (_, keys) = self
                .by_expiry
                .pop_first()
                .expect("peeked key must still be present");
            for key in keys {
                if self.by_key.remove(&key).is_some() {
                    let (device, _) = &key;
                    if let Some(n) = self.by_device.get_mut(device) {
                        *n -= 1;
                        if *n == 0 {
                            self.by_device.remove(device);
                        }
                    }
                }
            }
        }
    }

    fn insert(&mut self, key: (String, String), expires_ms: i64) {
        let (device, _) = &key;
        *self.by_device.entry(device.clone()).or_insert(0) += 1;
        self.by_expiry
            .entry(expiry_bucket(expires_ms))
            .or_default()
            .push(key.clone());
        self.by_key.insert(key, expires_ms);
    }
}

#[derive(Clone)]
struct AppState {
    db: Db,
    data_path: Option<Arc<PathBuf>>,
    writer: Arc<Mutex<()>>,
    seen_nonces: Arc<Mutex<SeenNonces>>,
    registration_secret: Option<Arc<String>>,
    caps: Caps,
    dirty: Arc<std::sync::atomic::AtomicBool>,
    clock: Arc<dyn Clock + Send + Sync>,
}

#[derive(Clone, Copy)]
struct Caps {
    max_accounts: usize,
    max_total_records: usize,
    max_total_ct_bytes: u64,
    max_pending_per_account: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps {
            max_accounts: MAX_ACCOUNTS,
            max_total_records: MAX_TOTAL_RECORDS,
            max_total_ct_bytes: MAX_TOTAL_CT_BYTES,
            max_pending_per_account: MAX_PENDING_PER_ACCOUNT,
        }
    }
}

impl AppState {
    fn new(store: Store, data_path: Option<PathBuf>) -> AppState {
        AppState {
            db: Arc::new(Mutex::new(store)),
            data_path: data_path.map(Arc::new),
            writer: Arc::new(Mutex::new(())),
            seen_nonces: Arc::new(Mutex::new(SeenNonces::default())),
            registration_secret: None,
            caps: Caps::default(),
            dirty: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            clock: Arc::new(SystemClock),
        }
    }

    #[cfg(test)]
    fn with_clock(mut self, clock: Arc<dyn Clock + Send + Sync>) -> AppState {
        self.clock = clock;
        self
    }

    fn with_registration_secret(mut self, secret: Option<String>) -> AppState {
        self.registration_secret = secret.filter(|s| !s.is_empty()).map(Arc::new);
        self
    }

    fn persist_blocking(&self) -> Result<(), String> {
        let Some(path) = self.data_path.clone() else {
            return Ok(());
        };
        let _w = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        let snap = {
            let g = self.db.lock().unwrap_or_else(|e| e.into_inner());
            Snapshot::from_store_compacting(&g)
        };
        use std::sync::atomic::Ordering;
        self.dirty.store(true, Ordering::SeqCst);
        save_snapshot(&path, &snap).map_err(|e| {
            let msg = format!("failed to persist snapshot to {}: {e}", path.display());
            eprintln!("[aegis-sync-server] WARN {msg}");
            msg
        })?;
        self.dirty.store(false, Ordering::SeqCst);
        Ok(())
    }

    async fn persist_if(&self, changed: bool) -> Result<(), String> {
        if changed || self.dirty.load(std::sync::atomic::Ordering::SeqCst) {
            self.persist().await
        } else {
            Ok(())
        }
    }

    async fn persist(&self) -> Result<(), String> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || this.persist_blocking())
            .await
            .map_err(|e| format!("persist task panicked: {e}"))?
    }
}

fn canonicalize_body(
    records: Vec<WireRecord>,
    ns: &str,
    account: &str,
    store: &Store,
) -> Vec<(String, WireRecord)> {
    let existing = store
        .records
        .iter()
        .filter(|((a, n, _), _)| a == account && n == ns)
        .map(|((_, _, uuid), r)| (uuid.as_str(), r));
    canon::canonicalize_body(records, ns, existing, &mut OsEntropy)
}

#[cfg(test)]
const MAX_HLC_TIE_BREAKS: u64 = 64;

fn persist_err(e: String) -> StatusCode {
    eprintln!("[aegis-sync-server] ERROR mutation not durable: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn require_registered(db: &Db, account: &str, device: &str) -> Result<(), StatusCode> {
    let g = db.lock().unwrap_or_else(|e| e.into_inner());
    match g.devices.get(account) {
        Some(set) if set.contains_key(device) => Ok(()),
        _ => Err(StatusCode::FORBIDDEN),
    }
}

const REGISTRATION_SECRET_HEADER: &str = "x-aegis-registration-secret";
const MAX_INFLIGHT_REQUESTS: usize = 64;
const REQUEST_TIMEOUT_SECS: u64 = 30;

#[derive(Deserialize)]
struct RecordsQuery {
    ns: String,
    cursor: Option<String>,
    limit: Option<usize>,
}

fn page_records(
    store: &Store,
    account: &str,
    ns: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Page {
    let mut matched: Vec<(&str, &WireRecord)> = store
        .records
        .iter()
        .filter(|((a, n, _), _)| a == account && n == ns)
        .map(|((_, _, uuid), r)| (uuid.as_str(), r))
        .collect();
    matched.sort_unstable_by_key(|(uuid, _)| *uuid);
    page_sorted(matched.into_iter().map(|(_, r)| r), cursor, limit)
}

async fn get_records(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<RecordsQuery>,
) -> Result<Json<Value>, StatusCode> {
    let (account, _device) =
        verify_auth(&headers, &state, |a, d| require_registered(&state.db, a, d))?;
    if q.ns.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if q.ns.len() > MAX_FIELD_LEN {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if let Some(c) = q.cursor.as_deref() {
        if c.len() > MAX_FIELD_LEN {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
    }
    let (page, pruned) = {
        let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let pruned = prune_tombstones_in(&mut g, Some(&q.ns));
        (
            page_records(
                &g,
                &account,
                &q.ns,
                q.cursor.as_deref(),
                q.limit.unwrap_or(MAX_RESPONSE_RECORDS),
            ),
            pruned,
        )
    };
    state.persist_if(pruned > 0).await.map_err(persist_err)?;
    Ok(Json(json!({ "records": page.records, "next": page.next })))
}

#[derive(Deserialize)]
struct PostRecords {
    ns: String,
    records: Vec<WireRecord>,
}

async fn post_records(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<PostRecords>,
) -> Result<Json<Value>, StatusCode> {
    let (account, _device) =
        verify_auth(&headers, &state, |a, d| require_registered(&state.db, a, d))?;
    if body.ns.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if body.records.len() > MAX_RECORDS_PER_REQUEST || body.ns.len() > MAX_FIELD_LEN {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let mut body = body;
    for r in &mut body.records {
        if r.uuid.len() > MAX_FIELD_LEN || r.nonce.len() > MAX_FIELD_LEN || r.ct.len() > MAX_CT_LEN
        {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if !hlc_well_formed(&r.hlc) {
            return Err(StatusCode::BAD_REQUEST);
        }
        r.ord = None;
    }
    let mut changed = false;
    {
        let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        prune_tombstones(&mut g);
        let current = g.records.keys().filter(|(a, _, _)| a == &account).count();
        let incoming = canonicalize_body(
            reject_client_poisoning_stamps(body.records, state.clock.now_ms()),
            &body.ns,
            &account,
            &g,
        );
        let new_keys = incoming
            .iter()
            .filter(|(uuid, _)| {
                !g.records
                    .contains_key(&(account.clone(), body.ns.clone(), uuid.clone()))
            })
            .count();
        if current + new_keys > MAX_RECORDS_PER_ACCOUNT {
            return Err(StatusCode::INSUFFICIENT_STORAGE);
        }
        if g.records.len() + new_keys > state.caps.max_total_records {
            return Err(StatusCode::INSUFFICIENT_STORAGE);
        }
        let growth: u64 = incoming
            .iter()
            .map(|(uuid, r)| {
                let old = g
                    .records
                    .get(&(account.clone(), body.ns.clone(), uuid.clone()))
                    .map_or(0, |e| e.ct.len());
                r.ct.len().saturating_sub(old) as u64
            })
            .sum();
        if growth > 0 {
            let total: u64 = g.records.values().map(|r| r.ct.len() as u64).sum();
            if total + growth > state.caps.max_total_ct_bytes {
                return Err(StatusCode::INSUFFICIENT_STORAGE);
            }
        }
        for (uuid, mut rec) in incoming {
            let key = (account.clone(), body.ns.clone(), uuid);
            let keep = match g.records.get(&key) {
                Some(existing) => hlc_key(&rec.hlc) > hlc_key(&existing.hlc),
                None => true,
            };
            if keep {
                rec.uuid = key.2.clone();
                g.records.insert(key, rec);
                changed = true;
            }
        }
        if prune_tombstones(&mut g) > 0 {
            changed = true;
        }
    }
    state.persist_if(changed).await.map_err(persist_err)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct RegisterDevice {
    #[serde(rename = "accountId")]
    account_id: String,
    #[serde(rename = "deviceId")]
    device_id: String,
    label: String,
    #[serde(rename = "accountSig")]
    account_sig: String,
}

fn registration_refusal(
    g: &Store,
    caps: &Caps,
    account: &str,
    device: &str,
    secret_ok: bool,
) -> Option<StatusCode> {
    if g.revoked
        .contains(&(account.to_string(), device.to_string()))
    {
        return Some(StatusCode::FORBIDDEN);
    }
    let set = g.devices.get(account);
    if set.is_some_and(|set| set.contains_key(device)) {
        return None;
    }
    let account_exists = set.is_some_and(|set| !set.is_empty());
    let owner = g.owner.get(account);
    if account_exists && owner.is_some_and(|o| o != device) {
        let pending = g.pending.get(account);
        let queued = pending.is_some_and(|p| p.contains_key(device));
        if !queued && pending.map_or(0, |p| p.len()) >= caps.max_pending_per_account {
            return Some(StatusCode::TOO_MANY_REQUESTS);
        }
        return None;
    }
    if !account_exists {
        if !secret_ok {
            return Some(StatusCode::FORBIDDEN);
        }
        let accounts = g.devices.values().filter(|set| !set.is_empty()).count();
        if accounts >= caps.max_accounts {
            return Some(StatusCode::INSUFFICIENT_STORAGE);
        }
    }
    None
}

async fn post_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterDevice>,
) -> Result<Json<Value>, StatusCode> {
    let secret_ok = match &state.registration_secret {
        None => true,
        Some(secret) => headers
            .get(REGISTRATION_SECRET_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|given| constant_time_eq(given.as_bytes(), secret.as_bytes())),
    };
    let (account, device) = verify_auth(&headers, &state, |a, d| {
        if a != body.account_id || d != body.device_id {
            return Err(StatusCode::FORBIDDEN);
        }
        if body.label.len() > MAX_LABEL_LEN {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if !verify_account_root(&body.account_id, &body.device_id, &body.account_sig) {
            return Err(StatusCode::FORBIDDEN);
        }
        let g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        match registration_refusal(&g, &state.caps, a, d, secret_ok) {
            Some(code) => Err(code),
            None => Ok(()),
        }
    })?;
    let pending = {
        let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(code) = registration_refusal(&g, &state.caps, &account, &device, secret_ok) {
            return Err(code);
        }
        let now = state.clock.now_ms();
        let account_exists = g.devices.get(&account).is_some_and(|set| !set.is_empty());
        let owner = g.owner.get(&account).cloned();
        if let Some(existing) = g
            .devices
            .get_mut(&account)
            .and_then(|set| set.get_mut(&device))
        {
            existing.label = body.label;
            existing.last_seen_ms = now;
            false
        } else if account_exists && owner.as_deref().is_some_and(|o| o != device) {
            let set = g.pending.entry(account.clone()).or_default();
            let registered_ms = set.get(&device).map_or(now, |d| d.registered_ms);
            set.insert(
                device.clone(),
                Device {
                    device_id: device.clone(),
                    label: body.label,
                    last_seen_ms: now,
                    registered_ms,
                },
            );
            true
        } else {
            g.devices.entry(account.clone()).or_default().insert(
                device.clone(),
                Device {
                    device_id: device.clone(),
                    label: body.label,
                    last_seen_ms: now,
                    registered_ms: now,
                },
            );
            g.owner.entry(account).or_insert_with(|| device.clone());
            false
        }
    };
    state.persist().await.map_err(persist_err)?;
    Ok(Json(json!({ "ok": true, "pending": pending })))
}

async fn get_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    let (account, _device) =
        verify_auth(&headers, &state, |a, d| require_registered(&state.db, a, d))?;
    let g = state.db.lock().unwrap_or_else(|e| e.into_inner());
    let devices: Vec<Device> = g
        .devices
        .get(&account)
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    let pending: Vec<Device> = g
        .pending
        .get(&account)
        .map(|m| m.values().cloned().collect())
        .unwrap_or_default();
    let owner = g.owner.get(&account).cloned();
    Ok(Json(
        json!({ "devices": devices, "pending": pending, "ownerDeviceId": owner }),
    ))
}

#[derive(Deserialize)]
struct RemoveDevice {
    #[serde(rename = "deviceId")]
    device_id: String,
}

async fn remove_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RemoveDevice>,
) -> Result<Json<Value>, StatusCode> {
    let (account, device) =
        verify_auth(&headers, &state, |a, d| require_registered(&state.db, a, d))?;
    let is_owner = {
        let g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        g.owner.get(&account).map(String::as_str) == Some(device.as_str())
    };
    if body.device_id != device && !is_owner {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut removed = false;
    {
        let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let rejected = g
            .pending
            .get_mut(&account)
            .is_some_and(|set| set.remove(&body.device_id).is_some());
        if rejected {
            if g.pending.get(&account).is_some_and(HashMap::is_empty) {
                g.pending.remove(&account);
            }
            g.revoked.insert((account.clone(), body.device_id.clone()));
            removed = true;
        } else {
            let remaining = g.devices.get(&account).map_or(0, HashMap::len);
            if remaining <= 1
                && g.devices
                    .get(&account)
                    .is_some_and(|s| s.contains_key(&body.device_id))
            {
                return Err(StatusCode::CONFLICT);
            }
            if let Some(set) = g.devices.get_mut(&account) {
                removed = set.remove(&body.device_id).is_some();
                if removed {
                    g.revoked.insert((account.clone(), body.device_id.clone()));
                }
            }
            if removed && g.owner.get(&account) == Some(&body.device_id) {
                let heir = g.devices.get(&account).and_then(|set| {
                    set.values()
                        .min_by(|a, b| {
                            (a.registered_ms, &a.device_id).cmp(&(b.registered_ms, &b.device_id))
                        })
                        .map(|d| d.device_id.clone())
                });
                if let Some(heir) = heir {
                    g.owner.insert(account.clone(), heir);
                }
            }
        }
    }
    state.persist_if(removed).await.map_err(persist_err)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ApproveDevice {
    #[serde(rename = "deviceId")]
    device_id: String,
}

async fn approve_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ApproveDevice>,
) -> Result<Json<Value>, StatusCode> {
    let (account, device) =
        verify_auth(&headers, &state, |a, d| require_registered(&state.db, a, d))?;
    {
        let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        if g.owner.get(&account).map(String::as_str) != Some(device.as_str()) {
            return Err(StatusCode::FORBIDDEN);
        }
        let Some(mut admitted) = g
            .pending
            .get_mut(&account)
            .and_then(|set| set.remove(&body.device_id))
        else {
            return Err(StatusCode::NOT_FOUND);
        };
        if g.pending.get(&account).is_some_and(HashMap::is_empty) {
            g.pending.remove(&account);
        }
        admitted.last_seen_ms = state.clock.now_ms();
        g.devices
            .entry(account)
            .or_default()
            .insert(body.device_id.clone(), admitted);
    }
    state.persist().await.map_err(persist_err)?;
    Ok(Json(json!({ "ok": true })))
}

async fn healthz() -> Json<Value> {
    Json(json!({ "ok": true }))
}

fn app(state: AppState) -> Router {
    Router::new()
        .route("/v1/records", get(get_records).post(post_records))
        .route("/v1/devices", get(get_devices).post(post_device))
        .route("/v1/devices/remove", post(remove_device))
        .route("/v1/devices/approve", post(approve_device))
        .route("/healthz", get(healthz))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(axum::middleware::from_fn_with_state(
            default_limits(),
            guard,
        ))
        .with_state(state)
}

#[derive(Clone)]
struct Limits {
    inflight: Arc<Semaphore>,
    timeout: Duration,
}

fn default_limits() -> Limits {
    Limits {
        inflight: Arc::new(Semaphore::new(MAX_INFLIGHT_REQUESTS)),
        timeout: Duration::from_secs(REQUEST_TIMEOUT_SECS),
    }
}

fn admit(inflight: &Arc<Semaphore>) -> Result<OwnedSemaphorePermit, StatusCode> {
    inflight
        .clone()
        .try_acquire_owned()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn guard(State(limits): State<Limits>, req: Request, next: Next) -> Response {
    let Ok(permit) = admit(&limits.inflight) else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "server is at its concurrent-request limit; retry shortly",
        )
            .into_response();
    };
    let res = match timeout(limits.timeout, next.run(req)).await {
        Ok(res) => res,
        Err(_) => {
            eprintln!(
                "[aegis-sync-server] WARN request exceeded the {}s budget and was cancelled",
                REQUEST_TIMEOUT_SECS
            );
            (
                StatusCode::GATEWAY_TIMEOUT,
                "request took too long and was cancelled",
            )
                .into_response()
        }
    };
    drop(permit);
    res
}

#[tokio::main]
async fn main() {
    let addr = std::env::var("AEGIS_SYNC_ADDR").unwrap_or_else(|_| "127.0.0.1:8787".to_string());
    let data_path = std::env::var("AEGIS_SYNC_DATA").ok().map(PathBuf::from);
    let store = match &data_path {
        Some(p) => load_store(p)
            .unwrap_or_else(|e| panic!("[aegis-sync-server] failed to load {}: {e}", p.display())),
        None => Store::default(),
    };
    let secret = std::env::var("AEGIS_SYNC_REGISTRATION_SECRET").ok();
    if secret.as_deref().is_none_or(str::is_empty) {
        eprintln!(
            "[aegis-sync-server] WARNING: AEGIS_SYNC_REGISTRATION_SECRET is not set — ANYONE who \
             can reach this server can create an account on it (bounded only by the global caps). \
             Set it to require a shared secret for new accounts."
        );
    }
    let state = AppState::new(store, data_path.clone()).with_registration_secret(secret);
    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    let storage = data_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "in-memory".to_string());
    println!(
        "[aegis-sync-server] listening on http://{addr} (storage: {storage}, ciphertext-only)"
    );
    axum::serve(listener, app(state)).await.expect("serve");
}

#[cfg(test)]
mod vectors_native;

#[cfg(test)]
mod tests {
    use super::*;
    use aegis_sync_core::auth::{canonical, MAX_FUTURE_SKEW_MS, MAX_TTL_MS};
    use aegis_sync_core::canon::{content_digest, unique_uuid, CONTENT_PASSES};
    use aegis_sync_core::wire::{ord_key, wire_bytes};

    fn key(device: &str, n: u32) -> (String, String) {
        (device.to_string(), format!("{n:032x}"))
    }

    #[test]
    fn sweeping_drops_expired_entries_and_keeps_live_ones() {
        let mut s = SeenNonces::default();
        s.insert(key("dev", 1), 1_000);
        s.insert(key("dev", 2), 90_000);
        assert_eq!(s.len(), 2);

        s.sweep(5_000);
        assert!(!s.contains(&key("dev", 1)), "expired entry must be gone");
        assert!(s.contains(&key("dev", 2)), "live entry must survive");
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn sweeping_keeps_the_per_device_reference_counts_exact() {
        let mut s = SeenNonces::default();
        for n in 0..5 {
            s.insert(key("a", n), 1_000);
            s.insert(key("b", n), 90_000);
        }
        assert_eq!(s.device_count("a"), 5);
        assert_eq!(s.device_count("b"), 5);

        s.sweep(5_000);
        assert_eq!(s.device_count("a"), 0, "all of a's entries expired");
        assert_eq!(s.device_count("b"), 5, "b is untouched");

        assert_eq!(s.device_count("a"), 0);
        assert_eq!(s.len(), 5);
    }

    #[test]
    fn a_device_at_its_cap_does_not_consume_another_devices_budget() {
        let mut s = SeenNonces::default();
        for n in 0..MAX_SEEN_NONCES_PER_DEVICE as u32 {
            s.insert(key("greedy", n), 90_000);
        }
        for n in 0..10u32 {
            s.insert(key("calm", n), 90_000);
        }
        assert!(s.device_count("greedy") >= MAX_SEEN_NONCES_PER_DEVICE);
        assert!(s.len() < MAX_SEEN_NONCES, "global cap not reached");

        assert!(s.device_count("greedy") >= MAX_SEEN_NONCES_PER_DEVICE);
        assert!(
            s.device_count("calm") < MAX_SEEN_NONCES_PER_DEVICE,
            "one device's flood must not make another device look full"
        );
        assert!(
            s.len() < MAX_SEEN_NONCES,
            "global backstop still not engaged"
        );
    }

    #[test]
    fn a_spent_nonce_is_reported_spent_until_it_expires() {
        let mut s = SeenNonces::default();
        let k = key("dev", 7);
        assert!(!s.contains(&k));
        s.insert(k.clone(), 90_000);
        assert!(s.contains(&k), "a replay must be caught");
        s.sweep(89_999);
        assert!(s.contains(&k), "must stay spent until the token dies");
        s.sweep(95_000);
        assert!(!s.contains(&k), "and become reusable once it does");
        assert_eq!(s.device_count("dev"), 0);
    }

    #[test]
    fn expiry_buckets_are_monotonic_and_second_aligned() {
        assert_eq!(expiry_bucket(0), 0);
        assert_eq!(expiry_bucket(999), 0);
        assert_eq!(expiry_bucket(1_000), 1_000);
        assert_eq!(expiry_bucket(1_999), 1_000);
        assert_eq!(expiry_bucket(2_000), 2_000);
        assert!(expiry_bucket(1) <= expiry_bucket(1_001));
        assert!(expiry_bucket(1_001) <= expiry_bucket(2_000));
    }

    #[test]
    fn a_bulk_sweep_frees_exactly_the_dead_entries() {
        let mut s = SeenNonces::default();
        let live: Vec<(String, String)> = (0..50u32).map(|n| key("d", n)).collect();
        for (i, k) in live.iter().enumerate() {
            let exp = if i % 2 == 0 { 2_000 } else { 200_000 };
            s.insert(k.clone(), exp);
        }
        assert_eq!(s.len(), 50);
        s.sweep(10_000);
        let survivors = (0..50u32).filter(|n| s.contains(&key("d", *n))).count();
        assert_eq!(
            survivors, 25,
            "exactly the odd (long-lived) entries survive"
        );
        assert_eq!(s.len(), 25);
        assert_eq!(s.device_count("d"), 25);
    }

    #[test]
    fn far_future_records_are_rejected_not_rewritten() {
        let now = 1_700_000_000_000i64;
        let recs = vec![
            body_rec("poison", i64::MAX, 0, "new"),
            body_rec("nearly", now + MAX_FUTURE_SKEW_MS + 1, 0, "new"),
            body_rec("edge", now + MAX_FUTURE_SKEW_MS, 0, "new"),
            body_rec("past", now - 1_000_000, 0, "new"),
        ];
        let kept = reject_client_poisoning_stamps(recs, now);
        let ids: Vec<_> = kept.iter().map(|r| r.uuid.as_str()).collect();
        assert_eq!(ids, ["edge", "past"], "only in-window/past records survive");
        assert_eq!(
            kept[0].hlc.get("wall_ms").and_then(Value::as_i64),
            Some(now + MAX_FUTURE_SKEW_MS)
        );
    }

    #[test]
    fn a_record_without_a_parseable_wall_is_kept() {
        let now = 1_700_000_000_000i64;
        let mut r = body_rec("nowall", 0, 0, "new");
        r.hlc = json!({ "counter": 3, "node": "n" });
        let kept = reject_client_poisoning_stamps(vec![r], now);
        assert_eq!(
            kept.len(),
            1,
            "a missing wall_ms must not be treated as far-future"
        );
    }

    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn a_counter_wider_than_u32_is_rejected_as_unopenable() {
        let now = 1_700_000_000_000i64;
        let recs = vec![
            body_rec("way-over", now, u32::MAX as u64 + 1, "new"),
            body_rec("over", now, u32::MAX as u64 + 9_999, "new"),
            body_rec("max", now, u32::MAX as u64, "new"),
            body_rec("normal", now, 7, "new"),
        ];
        let kept = reject_client_poisoning_stamps(recs, now);
        let ids: Vec<_> = kept.iter().map(|r| r.uuid.as_str()).collect();
        assert_eq!(
            ids,
            ["max", "normal"],
            "a counter past u32::MAX makes the record unopenable by every client, so it must \
             be refused at the door rather than stored; u32::MAX itself is in range and must \
             survive"
        );
    }

    fn hex_bytes(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn signed(key: &SigningKey, account: &str, nonce: &str, expires_ms: i64) -> HeaderMap {
        signed_raw(key, account, &hex_bytes(nonce.as_bytes()), expires_ms)
    }

    fn signed_raw(key: &SigningKey, account: &str, nonce: &str, expires_ms: i64) -> HeaderMap {
        let device_id = hex_bytes(&key.verifying_key().to_bytes());
        let token = AuthToken {
            account_id: account.into(),
            device_id,
            issued_ms: now_ms(),
            expires_ms,
            nonce: nonce.into(),
        };
        let token_hex = hex_bytes(&serde_json::to_vec(&token).unwrap());
        let sig_hex = hex_bytes(&key.sign(&canonical(&token)).to_bytes());
        let mut h = HeaderMap::new();
        h.insert(
            "authorization",
            format!("AegisSig {account}.{token_hex}.{sig_hex}")
                .parse()
                .unwrap(),
        );
        h
    }

    fn registered(seed: u8) -> (AppState, SigningKey, String) {
        let key = SigningKey::from_bytes(&[seed; 32]);
        let account = hex_bytes(format!("acct-{seed}").as_bytes());
        let device_id = hex_bytes(&key.verifying_key().to_bytes());
        let state = AppState::new(Store::default(), None);
        state
            .db
            .lock()
            .unwrap()
            .devices
            .entry(account.clone())
            .or_default()
            .insert(
                device_id.clone(),
                Device {
                    device_id,
                    label: "L".into(),
                    last_seen_ms: 0,
                    registered_ms: 0,
                },
            );
        (state, key, account)
    }

    fn rec(uuid: &str, wall: i64, ct: &str) -> WireRecord {
        WireRecord {
            ord: None,
            uuid: uuid.into(),
            hlc: json!({ "wall_ms": wall, "counter": 0, "node": "n" }),
            deleted: false,
            nonce: "n".into(),
            ct: ct.into(),
        }
    }

    #[tokio::test]
    async fn replayed_token_rejected_distinct_nonce_accepted() {
        let (state, key, account) = registered(20);
        let ttl = now_ms() + 300_000;
        let h1 = signed(&key, &account, "nonce-1", ttl);
        assert!(post_records(
            State(state.clone()),
            h1.clone(),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![]
            }),
        )
        .await
        .is_ok());
        let replay = post_records(
            State(state.clone()),
            h1,
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![],
            }),
        )
        .await;
        assert_eq!(replay.unwrap_err(), StatusCode::UNAUTHORIZED);
        let h2 = signed(&key, &account, "nonce-2", ttl);
        assert!(post_records(
            State(state),
            h2,
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![]
            }),
        )
        .await
        .is_ok());
    }

    #[tokio::test]
    async fn an_unregistered_caller_spends_no_replay_nonce() {
        let (state, _key, account) = registered(21);
        let stranger = SigningKey::from_bytes(&[77u8; 32]);
        let stranger_id = hex_bytes(&stranger.verifying_key().to_bytes());
        let ttl = now_ms() + 300_000;
        let r = get_records(
            State(state.clone()),
            signed(&stranger, &account, "g", ttl),
            Query(RecordsQuery {
                ns: "bm".into(),
                cursor: None,
                limit: None,
            }),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        let r = post_records(
            State(state.clone()),
            signed(&stranger, &account, "p", ttl),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![],
            }),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        let r = get_devices(State(state.clone()), signed(&stranger, &account, "d", ttl)).await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        let r = remove_device(
            State(state.clone()),
            signed(&stranger, &account, "r", ttl),
            Json(RemoveDevice {
                device_id: stranger_id,
            }),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        assert_eq!(
            state.seen_nonces.lock().unwrap().len(),
            0,
            "a refused, unregistered caller must leave the nonce map untouched"
        );
    }

    #[tokio::test]
    async fn a_registration_without_a_valid_root_signature_spends_no_replay_nonce() {
        let state = AppState::new(Store::default(), None);
        let ak = account_key();
        let account = account_id_for(&ak);
        let wrong_root = SigningKey::from_bytes(&[88u8; 32]);
        let dev = SigningKey::from_bytes(&[89u8; 32]);
        let r = post_device(
            State(state.clone()),
            signed(&dev, &account, "reg", now_ms() + 300_000),
            Json(register_body(&wrong_root, &account, &dev, "x")),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        assert_eq!(state.seen_nonces.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn an_oversized_or_non_hex_nonce_is_refused() {
        let (state, key, account) = registered(22);
        let ttl = now_ms() + 300_000;
        let push = |h: HeaderMap| {
            post_records(
                State(state.clone()),
                h,
                Json(PostRecords {
                    ns: "bm".into(),
                    records: vec![],
                }),
            )
        };
        assert_eq!(
            push(signed_raw(&key, &account, &"a".repeat(65), ttl))
                .await
                .unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            push(signed_raw(&key, &account, "not-hex!", ttl))
                .await
                .unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            push(signed_raw(&key, &account, "", ttl)).await.unwrap_err(),
            StatusCode::UNAUTHORIZED
        );
        assert!(push(signed_raw(&key, &account, &"a".repeat(64), ttl))
            .await
            .is_ok());
        assert_eq!(state.seen_nonces.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_namespace_larger_than_one_page_is_fully_pullable() {
        let total = MAX_RESPONSE_RECORDS + 250;
        let mut store = Store::default();
        for i in 0..total {
            let uuid = format!("uuid-{i:06}");
            store.records.insert(
                ("acct".to_string(), "bm".to_string(), uuid.clone()),
                body_rec(&uuid, 1, 0, "ct"),
            );
        }
        store.records.insert(
            ("acct".into(), "favorites".into(), "other-ns".into()),
            body_rec("other-ns", 1, 0, "ct"),
        );
        store.records.insert(
            ("someone-else".into(), "bm".into(), "other-acct".into()),
            body_rec("other-acct", 1, 0, "ct"),
        );

        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0usize;
        loop {
            let page = page_records(
                &store,
                "acct",
                "bm",
                cursor.as_deref(),
                MAX_RESPONSE_RECORDS,
            );
            pages += 1;
            assert!(
                page.records.len() <= MAX_RESPONSE_RECORDS,
                "a page must never exceed the response cap, got {}",
                page.records.len()
            );
            seen.extend(page.records.iter().map(|r| r.uuid.clone()));
            match page.next {
                Some(c) => {
                    assert_eq!(
                        Some(&c),
                        page.records.last().map(|w| &w.uuid),
                        "the cursor must be the last record served, not an arbitrary one"
                    );
                    cursor = Some(c);
                }
                None => break,
            }
            assert!(pages < 100, "pagination did not terminate");
        }
        assert_eq!(pages, 2, "5000 + 250 records should take two pages");
        assert!(
            seen.windows(2).all(|w| w[0] < w[1]),
            "the served uuids must be strictly increasing across pages — a repeat or a \
             backwards step means the cursor is not advancing"
        );
        assert_eq!(
            seen.len(),
            total,
            "every record in the namespace must be served exactly once across the pages"
        );
        assert!(!seen.iter().any(|u| u == "other-ns" || u == "other-acct"));
    }

    #[test]
    fn the_requested_page_size_is_clamped_to_the_cap() {
        let mut store = Store::default();
        for i in 0..50 {
            store.records.insert(
                ("acct".into(), "bm".into(), format!("u{i:03}")),
                body_rec(&format!("u{i:03}"), 1, 0, "ct"),
            );
        }
        assert_eq!(
            page_records(&store, "acct", "bm", None, usize::MAX)
                .records
                .len(),
            50,
            "an absurd limit must clamp to the cap, not to something larger"
        );
        let zero = page_records(&store, "acct", "bm", None, 0);
        assert_eq!(
            zero.records.len(),
            1,
            "a zero limit must still serve one record, or the client's cursor loop cannot advance"
        );
        let p = page_records(&store, "acct", "bm", None, 10);
        assert_eq!(p.records.len(), 10);
        assert!(p.next.is_some());
    }

    #[test]
    fn pages_are_stable_across_identical_requests() {
        let mut store = Store::default();
        for i in 0..200 {
            store.records.insert(
                ("acct".into(), "bm".into(), format!("u{i:03}")),
                body_rec(&format!("u{i:03}"), 1, 0, "ct"),
            );
        }
        let a: Vec<String> = page_records(&store, "acct", "bm", None, 50)
            .records
            .iter()
            .map(|r| r.uuid.clone())
            .collect();
        let b: Vec<String> = page_records(&store, "acct", "bm", None, 50)
            .records
            .iter()
            .map(|r| r.uuid.clone())
            .collect();
        assert_eq!(a, b, "an identical request must return an identical page");
    }

    #[tokio::test]
    async fn oversized_or_excessive_records_rejected() {
        let (state, key, account) = registered(21);
        let ttl = now_ms() + 300_000;
        let big = post_records(
            State(state.clone()),
            signed(&key, &account, "a1", ttl),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![rec("u", 1, &"a".repeat(MAX_CT_LEN + 1))],
            }),
        )
        .await;
        assert_eq!(big.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
        let many: Vec<WireRecord> = (0..=MAX_RECORDS_PER_REQUEST)
            .map(|i| rec(&format!("u{i}"), 1, "c"))
            .collect();
        let flood = post_records(
            State(state.clone()),
            signed(&key, &account, "a2", ttl),
            Json(PostRecords {
                ns: "bm".into(),
                records: many,
            }),
        )
        .await;
        assert_eq!(flood.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
        let ns = post_records(
            State(state),
            signed(&key, &account, "a3", ttl),
            Json(PostRecords {
                ns: "x".repeat(MAX_FIELD_LEN + 1),
                records: vec![],
            }),
        )
        .await;
        assert_eq!(ns.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn per_account_record_cap_enforced_but_updates_allowed() {
        let (state, key, account) = registered(22);
        let ttl = now_ms() + 300_000;
        {
            let mut g = state.db.lock().unwrap();
            for i in 0..MAX_RECORDS_PER_ACCOUNT {
                g.records.insert(
                    (account.clone(), "bm".into(), format!("u{i}")),
                    rec(&format!("u{i}"), 1, "c"),
                );
            }
        }
        let grow = post_records(
            State(state.clone()),
            signed(&key, &account, "b1", ttl),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![rec("brand-new", 1, "c")],
            }),
        )
        .await;
        assert_eq!(grow.unwrap_err(), StatusCode::INSUFFICIENT_STORAGE);
        let update = post_records(
            State(state),
            signed(&key, &account, "b2", ttl),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![rec("u0", 99, "updated")],
            }),
        )
        .await;
        assert!(update.is_ok(), "an update at capacity must not be blocked");
    }

    #[tokio::test]
    async fn oversized_device_label_rejected() {
        let (state, key, account) = registered(23);
        let device_id = hex_bytes(&key.verifying_key().to_bytes());
        let r = post_device(
            State(state),
            signed(&key, &account, "c1", now_ms() + 300_000),
            Json(RegisterDevice {
                account_id: account.clone(),
                device_id,
                label: "x".repeat(MAX_LABEL_LEN + 1),
                account_sig: "00".into(),
            }),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    fn account_key() -> SigningKey {
        SigningKey::from_bytes(&[9u8; 32])
    }

    fn account_id_for(key: &SigningKey) -> String {
        hex_bytes(&key.verifying_key().to_bytes())
    }

    fn register_body(
        acct_key: &SigningKey,
        account: &str,
        device: &SigningKey,
        label: &str,
    ) -> RegisterDevice {
        let device_id = hex_bytes(&device.verifying_key().to_bytes());
        let msg = format!("aegis-register-v1\n{account}\n{device_id}");
        RegisterDevice {
            account_id: account.into(),
            device_id,
            label: label.into(),
            account_sig: hex_bytes(&acct_key.sign(msg.as_bytes()).to_bytes()),
        }
    }

    async fn account_with(
        acct_key: &SigningKey,
        account: &str,
        devices: &[SigningKey],
    ) -> AppState {
        let state = AppState::new(Store::default(), None);
        for (i, d) in devices.iter().enumerate() {
            let r = post_device(
                State(state.clone()),
                signed(d, account, &format!("reg-{i}"), now_ms() + 300_000),
                Json(register_body(acct_key, account, d, &format!("dev-{i}"))),
            )
            .await;
            assert!(r.is_ok(), "device {i} must register: {:?}", r.err());
            if i > 0 {
                let r = approve_device(
                    State(state.clone()),
                    signed(
                        &devices[0],
                        account,
                        &format!("approve-{i}"),
                        now_ms() + 300_000,
                    ),
                    Json(ApproveDevice {
                        device_id: hex_bytes(&d.verifying_key().to_bytes()),
                    }),
                )
                .await;
                assert!(r.is_ok(), "owner must approve device {i}: {:?}", r.err());
            }
        }
        state
    }

    fn id_of(k: &SigningKey) -> String {
        hex_bytes(&k.verifying_key().to_bytes())
    }

    fn is_registered(state: &AppState, account: &str, device: &SigningKey) -> bool {
        state
            .db
            .lock()
            .unwrap()
            .devices
            .get(account)
            .is_some_and(|s| s.contains_key(&id_of(device)))
    }

    async fn register(
        state: &AppState,
        ak: &SigningKey,
        account: &str,
        dev: &SigningKey,
        nonce: &str,
        secret: Option<&str>,
    ) -> Result<Json<Value>, StatusCode> {
        let mut h = signed(dev, account, nonce, now_ms() + 300_000);
        if let Some(sec) = secret {
            h.insert(REGISTRATION_SECRET_HEADER, sec.parse().unwrap());
        }
        post_device(
            State(state.clone()),
            h,
            Json(register_body(ak, account, dev, "d")),
        )
        .await
    }

    async fn push_as(
        state: &AppState,
        key: &SigningKey,
        account: &str,
        nonce: &str,
        ns: &str,
        records: Vec<WireRecord>,
    ) -> Result<Json<Value>, StatusCode> {
        post_records(
            State(state.clone()),
            signed(key, account, nonce, now_ms() + 300_000),
            Json(PostRecords {
                ns: ns.into(),
                records,
            }),
        )
        .await
    }

    #[tokio::test]
    async fn a_client_sent_ord_is_discarded() {
        let (state, key, account) = registered(70);
        let mut r = rec("u1", 1, "aa");
        r.ord = Some(json!({ "wall_ms": i64::MAX, "counter": 0, "node": "x".repeat(5000) }));
        assert!(push_as(&state, &key, &account, "a", "bm", vec![r])
            .await
            .is_ok());
        let g = state.db.lock().unwrap();
        let stored = g
            .records
            .get(&(account.clone(), "bm".into(), "u1".into()))
            .unwrap();
        assert!(stored.ord.is_none(), "the client must not choose `ord`");
    }

    #[tokio::test]
    async fn a_malformed_hlc_is_refused_with_400() {
        let (state, key, account) = registered(71);
        let bad = [
            json!("a string"),
            json!({ "wall_ms": 1, "counter": 0, "node": "n", "extra": "x".repeat(10_000) }),
            json!({ "wall_ms": 1, "counter": 0, "node": "n".repeat(65) }),
            json!({ "wall_ms": "1", "counter": 0, "node": "n" }),
            json!({ "wall_ms": 1, "counter": -1, "node": "n" }),
            json!({ "wall_ms": 1, "counter": 0, "node": 5 }),
        ];
        for (i, h) in bad.into_iter().enumerate() {
            let mut r = rec("u", 1, "aa");
            r.hlc = h;
            assert_eq!(
                push_as(&state, &key, &account, &format!("b{i}"), "bm", vec![r])
                    .await
                    .unwrap_err(),
                StatusCode::BAD_REQUEST,
                "bad hlc #{i}"
            );
        }
        assert!(state.db.lock().unwrap().records.is_empty());
        let mut ok = rec("u", 1, "aa");
        ok.hlc = json!({ "counter": 0, "node": "n".repeat(64) });
        assert!(push_as(&state, &key, &account, "ok", "bm", vec![ok])
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn an_empty_namespace_is_a_400_on_push_and_pull() {
        let (state, key, account) = registered(72);
        assert_eq!(
            push_as(&state, &key, &account, "p", "", vec![])
                .await
                .unwrap_err(),
            StatusCode::BAD_REQUEST
        );
        let pulled = get_records(
            State(state.clone()),
            signed(&key, &account, "g", now_ms() + 300_000),
            Query(RecordsQuery {
                ns: String::new(),
                cursor: None,
                limit: None,
            }),
        )
        .await;
        assert_eq!(pulled.unwrap_err(), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn the_response_budget_counts_the_serialized_stamps() {
        let mut r = rec("u", 1, "aa");
        r.hlc = json!({ "wall_ms": 1, "counter": 0, "node": "n".repeat(10_000) });
        r.ord = Some(json!({ "wall_ms": 1, "counter": 0, "node": "o".repeat(10_000) }));
        assert!(wire_bytes(&r) >= 20_000, "got {}", wire_bytes(&r));
    }

    #[tokio::test]
    async fn a_retried_push_after_a_failed_persist_is_made_durable() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-dirty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("missing").join("data.json");
        let (base, key, account) = registered(73);
        let store = std::mem::take(&mut *base.db.lock().unwrap());
        let state = AppState::new(store, Some(path.clone()));

        let first = push_as(&state, &key, &account, "a", "bm", vec![rec("u1", 5, "aa")]).await;
        assert_eq!(first.unwrap_err(), StatusCode::INTERNAL_SERVER_ERROR);

        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let retry = push_as(&state, &key, &account, "b", "bm", vec![rec("u1", 5, "aa")]).await;
        assert!(retry.is_ok());
        let on_disk = load_store(&path).unwrap();
        assert!(
            on_disk
                .records
                .contains_key(&(account.clone(), "bm".into(), "u1".into())),
            "an `ok` must mean the record is on disk"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn save_snapshot_flushes_the_directory_after_the_rename() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-dirsync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let before = DIR_SYNCS.load(std::sync::atomic::Ordering::SeqCst);
        save_snapshot(&dir.join("data.json"), &Snapshot::default()).unwrap();
        assert!(DIR_SYNCS.load(std::sync::atomic::Ordering::SeqCst) > before);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_new_account_needs_the_registration_secret_when_one_is_configured() {
        let state =
            AppState::new(Store::default(), None).with_registration_secret(Some("s3cret".into()));
        let ak = account_key();
        let account = account_id_for(&ak);
        let dev = SigningKey::from_bytes(&[30u8; 32]);
        assert_eq!(
            register(&state, &ak, &account, &dev, "a", None)
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN,
            "no secret"
        );
        assert_eq!(
            register(&state, &ak, &account, &dev, "b", Some("wrong"))
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN,
            "wrong secret"
        );
        assert!(!is_registered(&state, &account, &dev));
        assert!(register(&state, &ak, &account, &dev, "c", Some("s3cret"))
            .await
            .is_ok());
        assert!(is_registered(&state, &account, &dev));
    }

    #[tokio::test]
    async fn a_refused_registration_spends_no_replay_nonce() {
        let nonces = |s: &AppState| s.seen_nonces.lock().unwrap().len();

        let state =
            AppState::new(Store::default(), None).with_registration_secret(Some("s3cret".into()));
        let ak = account_key();
        let account = account_id_for(&ak);
        let dev = SigningKey::from_bytes(&[32u8; 32]);
        let r = register(&state, &ak, &account, &dev, "a", None).await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        assert_eq!(nonces(&state), 0, "secret refusal");

        let mut state = AppState::new(Store::default(), None);
        state.caps.max_accounts = 0;
        let r = register(&state, &ak, &account, &dev, "a", None).await;
        assert_eq!(r.unwrap_err(), StatusCode::INSUFFICIENT_STORAGE);
        assert_eq!(nonces(&state), 0, "account-cap refusal");

        let owner = SigningKey::from_bytes(&[33u8; 32]);
        let mut state = account_with(&ak, &account, std::slice::from_ref(&owner)).await;
        state.caps.max_pending_per_account = 0;
        let before = nonces(&state);
        let joiner = SigningKey::from_bytes(&[34u8; 32]);
        let r = register(&state, &ak, &account, &joiner, "j", None).await;
        assert_eq!(r.unwrap_err(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(nonces(&state), before, "pending-cap refusal");

        let kicked = SigningKey::from_bytes(&[35u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), kicked.clone()]).await;
        let _ = remove_device(
            State(state.clone()),
            signed(&owner, &account, "kick", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: id_of(&kicked),
            }),
        )
        .await
        .unwrap();
        let before = nonces(&state);
        let r = register(&state, &ak, &account, &kicked, "back", None).await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        assert_eq!(nonces(&state), before, "revocation refusal");
    }

    #[tokio::test]
    async fn without_a_configured_secret_a_new_account_registers_as_before() {
        let state = AppState::new(Store::default(), None).with_registration_secret(Some("".into()));
        let ak = account_key();
        let account = account_id_for(&ak);
        let dev = SigningKey::from_bytes(&[31u8; 32]);
        assert!(register(&state, &ak, &account, &dev, "a", None)
            .await
            .is_ok());
        assert!(is_registered(&state, &account, &dev));
    }

    #[tokio::test]
    async fn the_global_account_cap_refuses_a_new_account_with_507() {
        let mut state = AppState::new(Store::default(), None);
        state.caps.max_accounts = 1;
        let ak1 = account_key();
        let a1 = account_id_for(&ak1);
        let ak2 = SigningKey::from_bytes(&[32u8; 32]);
        let a2 = account_id_for(&ak2);
        let d1 = SigningKey::from_bytes(&[33u8; 32]);
        let d2 = SigningKey::from_bytes(&[34u8; 32]);
        assert!(register(&state, &ak1, &a1, &d1, "a", None).await.is_ok());
        assert_eq!(
            register(&state, &ak2, &a2, &d2, "b", None)
                .await
                .unwrap_err(),
            StatusCode::INSUFFICIENT_STORAGE
        );
        assert!(register(&state, &ak1, &a1, &d1, "c", None).await.is_ok());
    }

    #[tokio::test]
    async fn the_global_record_and_byte_caps_refuse_growth_with_507() {
        let (mut state, key, account) = registered(35);
        state.caps.max_total_records = 2;
        let push = |state: AppState, n: &'static str, recs: Vec<WireRecord>| {
            let key = key.clone();
            let account = account.clone();
            async move {
                post_records(
                    State(state),
                    signed(&key, &account, n, now_ms() + 300_000),
                    Json(PostRecords {
                        ns: "bm".into(),
                        records: recs,
                    }),
                )
                .await
            }
        };
        assert!(push(
            state.clone(),
            "a",
            vec![rec("u1", 1, "aa"), rec("u2", 1, "bb")]
        )
        .await
        .is_ok());
        assert_eq!(
            push(state.clone(), "b", vec![rec("u3", 1, "cc")])
                .await
                .unwrap_err(),
            StatusCode::INSUFFICIENT_STORAGE
        );
        assert!(push(state.clone(), "c", vec![rec("u1", 2, "dd")])
            .await
            .is_ok());

        state.caps.max_total_records = 100;
        state.caps.max_total_ct_bytes = 10;
        assert_eq!(
            push(state.clone(), "d", vec![rec("u4", 1, &"x".repeat(16))])
                .await
                .unwrap_err(),
            StatusCode::INSUFFICIENT_STORAGE
        );
        assert!(push(state.clone(), "e", vec![rec("u5", 1, "ee")])
            .await
            .is_ok());
    }

    #[tokio::test]
    async fn a_new_device_on_an_existing_account_waits_for_the_owner() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[40u8; 32]);
        let newcomer = SigningKey::from_bytes(&[41u8; 32]);
        let state = account_with(&ak, &account, std::slice::from_ref(&owner)).await;

        let r = register(&state, &ak, &account, &newcomer, "join", None)
            .await
            .expect("a join request is accepted for review");
        assert_eq!(r.0["pending"], json!(true));
        assert!(!is_registered(&state, &account, &newcomer));

        let pull = get_records(
            State(state.clone()),
            signed(&newcomer, &account, "pull", now_ms() + 300_000),
            Query(RecordsQuery {
                ns: "bm".into(),
                cursor: None,
                limit: None,
            }),
        )
        .await;
        assert_eq!(pull.unwrap_err(), StatusCode::FORBIDDEN);

        let listed = get_devices(
            State(state.clone()),
            signed(&owner, &account, "list", now_ms() + 300_000),
        )
        .await
        .unwrap();
        let pending = listed.0["pending"].as_array().cloned().unwrap_or_default();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0]["deviceId"], json!(id_of(&newcomer)));

        let _ = approve_device(
            State(state.clone()),
            signed(&owner, &account, "ok", now_ms() + 300_000),
            Json(ApproveDevice {
                device_id: id_of(&newcomer),
            }),
        )
        .await
        .expect("owner approves");
        assert!(is_registered(&state, &account, &newcomer));
        let pull = get_records(
            State(state.clone()),
            signed(&newcomer, &account, "pull2", now_ms() + 300_000),
            Query(RecordsQuery {
                ns: "bm".into(),
                cursor: None,
                limit: None,
            }),
        )
        .await;
        assert!(pull.is_ok());
    }

    #[tokio::test]
    async fn only_the_owner_can_approve_a_pending_device() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[42u8; 32]);
        let member = SigningKey::from_bytes(&[43u8; 32]);
        let newcomer = SigningKey::from_bytes(&[44u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), member.clone()]).await;
        let _ = register(&state, &ak, &account, &newcomer, "join", None)
            .await
            .unwrap();
        let by_member = approve_device(
            State(state.clone()),
            signed(&member, &account, "m", now_ms() + 300_000),
            Json(ApproveDevice {
                device_id: id_of(&newcomer),
            }),
        )
        .await;
        assert_eq!(by_member.unwrap_err(), StatusCode::FORBIDDEN);
        let by_self = approve_device(
            State(state.clone()),
            signed(&newcomer, &account, "s", now_ms() + 300_000),
            Json(ApproveDevice {
                device_id: id_of(&newcomer),
            }),
        )
        .await;
        assert_eq!(by_self.unwrap_err(), StatusCode::FORBIDDEN);
        assert!(!is_registered(&state, &account, &newcomer));
        let none = approve_device(
            State(state.clone()),
            signed(&owner, &account, "o", now_ms() + 300_000),
            Json(ApproveDevice {
                device_id: "ab".repeat(32),
            }),
        )
        .await;
        assert_eq!(none.unwrap_err(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_owner_can_reject_a_pending_device_and_it_stays_out() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[45u8; 32]);
        let intruder = SigningKey::from_bytes(&[46u8; 32]);
        let state = account_with(&ak, &account, std::slice::from_ref(&owner)).await;
        let _ = register(&state, &ak, &account, &intruder, "join", None)
            .await
            .unwrap();
        let _ = remove_device(
            State(state.clone()),
            signed(&owner, &account, "rm", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: id_of(&intruder),
            }),
        )
        .await
        .expect("owner rejects the request");
        assert!(state
            .db
            .lock()
            .unwrap()
            .pending
            .get(&account)
            .is_none_or(|p| p.is_empty()));
        assert_eq!(
            register(&state, &ak, &account, &intruder, "again", None)
                .await
                .unwrap_err(),
            StatusCode::FORBIDDEN,
            "a rejected device is revoked, so it cannot ask again"
        );
    }

    #[tokio::test]
    async fn pending_requests_per_account_are_capped() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[47u8; 32]);
        let mut state = account_with(&ak, &account, std::slice::from_ref(&owner)).await;
        state.caps.max_pending_per_account = 2;
        for i in 0..2u8 {
            let d = SigningKey::from_bytes(&[100 + i; 32]);
            let _ = register(&state, &ak, &account, &d, "j", None)
                .await
                .unwrap();
        }
        let d = SigningKey::from_bytes(&[120u8; 32]);
        assert_eq!(
            register(&state, &ak, &account, &d, "j", None)
                .await
                .unwrap_err(),
            StatusCode::TOO_MANY_REQUESTS
        );
    }

    #[test]
    fn pending_devices_survive_a_snapshot_round_trip() {
        let mut store = Store::default();
        store.pending.entry("acct".into()).or_default().insert(
            "dev-p".into(),
            Device {
                device_id: "dev-p".into(),
                label: "P".into(),
                last_seen_ms: 0,
                registered_ms: 7,
            },
        );
        let back = Snapshot::from_store(&store).into_store();
        assert_eq!(
            back.pending
                .get("acct")
                .and_then(|p| p.get("dev-p"))
                .map(|d| d.registered_ms),
            Some(7)
        );
    }

    #[tokio::test]
    async fn a_revoked_device_cannot_return_under_an_upper_case_spelling_of_its_id() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[60u8; 32]);
        let kicked = SigningKey::from_bytes(&[61u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), kicked.clone()]).await;
        let _ = remove_device(
            State(state.clone()),
            signed(&owner, &account, "kick", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: id_of(&kicked),
            }),
        )
        .await
        .unwrap();
        let upper = id_of(&kicked).to_uppercase();
        let token = AuthToken {
            account_id: account.clone(),
            device_id: upper.clone(),
            issued_ms: now_ms(),
            expires_ms: now_ms() + 300_000,
            nonce: "abcd".into(),
        };
        let token_hex = hex_bytes(&serde_json::to_vec(&token).unwrap());
        let sig_hex = hex_bytes(&kicked.sign(&canonical(&token)).to_bytes());
        let mut h = HeaderMap::new();
        h.insert(
            "authorization",
            format!("AegisSig {account}.{token_hex}.{sig_hex}")
                .parse()
                .unwrap(),
        );
        let msg = format!("aegis-register-v1\n{account}\n{upper}");
        let r = post_device(
            State(state.clone()),
            h,
            Json(RegisterDevice {
                account_id: account.clone(),
                device_id: upper.clone(),
                label: "back".into(),
                account_sig: hex_bytes(&ak.sign(msg.as_bytes()).to_bytes()),
            }),
        )
        .await;
        assert!(r.is_err(), "a non-canonical id must be refused");
        let g = state.db.lock().unwrap();
        let back_in = g
            .devices
            .get(&account)
            .is_some_and(|s| s.keys().any(|k| k.eq_ignore_ascii_case(&upper)))
            || g.pending
                .get(&account)
                .is_some_and(|s| s.keys().any(|k| k.eq_ignore_ascii_case(&upper)));
        assert!(
            !back_in,
            "the revoked key must not be back under any spelling"
        );
    }

    #[tokio::test]
    async fn an_owner_signing_out_hands_ownership_to_the_oldest_remaining_device() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[50u8; 32]);
        let older = SigningKey::from_bytes(&[51u8; 32]);
        let newer = SigningKey::from_bytes(&[52u8; 32]);
        let state = account_with(
            &ak,
            &account,
            &[owner.clone(), older.clone(), newer.clone()],
        )
        .await;
        {
            let mut g = state.db.lock().unwrap();
            let set = g.devices.get_mut(&account).unwrap();
            set.get_mut(&id_of(&older)).unwrap().registered_ms = 1_000;
            set.get_mut(&id_of(&newer)).unwrap().registered_ms = 2_000;
        }
        let _ = remove_device(
            State(state.clone()),
            signed(&owner, &account, "bye", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: id_of(&owner),
            }),
        )
        .await
        .expect("the owner may sign itself out while others remain");
        assert_eq!(
            state.db.lock().unwrap().owner.get(&account).cloned(),
            Some(id_of(&older))
        );
        let r = remove_device(
            State(state.clone()),
            signed(&older, &account, "kick", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: id_of(&newer),
            }),
        )
        .await;
        assert!(r.is_ok(), "the inherited owner can remove another device");
    }

    #[tokio::test]
    async fn a_removed_device_cannot_re_register() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[1u8; 32]);
        let kicked = SigningKey::from_bytes(&[2u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), kicked.clone()]).await;
        let kicked_id = hex_bytes(&kicked.verifying_key().to_bytes());

        let r = remove_device(
            State(state.clone()),
            signed(&owner, &account, "kick", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: kicked_id.clone(),
            }),
        )
        .await;
        assert!(
            r.is_ok(),
            "owner must be able to remove another: {:?}",
            r.err()
        );

        let again = post_device(
            State(state.clone()),
            signed(&kicked, &account, "re-register", now_ms() + 300_000),
            Json(register_body(&ak, &account, &kicked, "kicked")),
        )
        .await;
        assert_eq!(
            again.unwrap_err(),
            StatusCode::FORBIDDEN,
            "a revoked device must not be able to re-register"
        );
        let still_gone = state
            .db
            .lock()
            .unwrap()
            .devices
            .get(&account)
            .is_some_and(|s| s.contains_key(&kicked_id));
        assert!(
            !still_gone,
            "the revoked device must not be back in the device set"
        );
    }

    #[tokio::test]
    async fn a_non_owner_cannot_remove_another_device() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[3u8; 32]);
        let other = SigningKey::from_bytes(&[4u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), other.clone()]).await;
        let owner_id = hex_bytes(&owner.verifying_key().to_bytes());

        let r = remove_device(
            State(state.clone()),
            signed(&other, &account, "evil", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: owner_id.clone(),
            }),
        )
        .await;
        assert_eq!(r.unwrap_err(), StatusCode::FORBIDDEN);
        assert!(
            state
                .db
                .lock()
                .unwrap()
                .devices
                .get(&account)
                .is_some_and(|s| s.contains_key(&owner_id)),
            "the owner must survive a non-owner's removal attempt"
        );
    }

    #[tokio::test]
    async fn a_device_can_remove_itself_but_not_the_last_one() {
        let ak = account_key();
        let account = account_id_for(&ak);
        let owner = SigningKey::from_bytes(&[5u8; 32]);
        let other = SigningKey::from_bytes(&[6u8; 32]);
        let state = account_with(&ak, &account, &[owner.clone(), other.clone()]).await;

        let self_rm = remove_device(
            State(state.clone()),
            signed(&other, &account, "self", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: hex_bytes(&other.verifying_key().to_bytes()),
            }),
        )
        .await;
        assert!(self_rm.is_ok(), "a device must be able to sign itself out");

        let last = remove_device(
            State(state.clone()),
            signed(&owner, &account, "last", now_ms() + 300_000),
            Json(RemoveDevice {
                device_id: hex_bytes(&owner.verifying_key().to_bytes()),
            }),
        )
        .await;
        assert_eq!(last.unwrap_err(), StatusCode::CONFLICT);
    }

    #[test]
    fn revocation_and_ownership_survive_a_snapshot_round_trip() {
        let mut store = Store::default();
        store.devices.entry("acct".into()).or_default().insert(
            "dev-a".into(),
            Device {
                device_id: "dev-a".into(),
                label: "A".into(),
                last_seen_ms: 0,
                registered_ms: 0,
            },
        );
        store.revoked.insert(("acct".into(), "dev-b".into()));
        store.owner.insert("acct".into(), "dev-a".into());

        let back = Snapshot::from_store(&store).into_store();
        assert!(
            back.revoked.contains(&("acct".into(), "dev-b".into())),
            "a revoked device must still be revoked after a restart"
        );
        assert_eq!(back.owner.get("acct").map(String::as_str), Some("dev-a"));
    }

    #[test]
    fn hlc_lww_keeps_the_dominant_record() {
        let older = json!({ "wall_ms": 1, "counter": 0, "node": "a" });
        let newer = json!({ "wall_ms": 5, "counter": 0, "node": "a" });
        assert!(hlc_key(&newer) > hlc_key(&older));
        let a = json!({ "wall_ms": 1, "counter": 0, "node": "a" });
        let b = json!({ "wall_ms": 1, "counter": 0, "node": "b" });
        assert!(hlc_key(&b) > hlc_key(&a));
    }

    #[test]
    fn canonical_matches_the_documented_shape() {
        let t = AuthToken {
            account_id: "acct".into(),
            device_id: "dev".into(),
            issued_ms: 10,
            expires_ms: 20,
            nonce: "ab".into(),
        };
        assert_eq!(
            canonical(&t),
            b"aegis-auth-v1\nacct\ndev\n10\n20\nab".to_vec()
        );
    }

    #[test]
    fn unhex_round_trips() {
        assert_eq!(unhex("00ff10").unwrap(), vec![0x00, 0xff, 0x10]);
        assert!(unhex("xyz").is_none());
        assert!(unhex("abc").is_none());
    }

    #[test]
    fn registration_requires_the_account_root_key() {
        use ed25519_dalek::{Signer, SigningKey};
        fn hx(b: &[u8]) -> String {
            b.iter().map(|x| format!("{x:02x}")).collect()
        }
        let account_key = SigningKey::from_bytes(&[7u8; 32]);
        let account_id = hx(&account_key.verifying_key().to_bytes());
        let device_id = "deadbeef";
        let msg = format!("aegis-register-v1\n{account_id}\n{device_id}");

        let ok = hx(&account_key.sign(msg.as_bytes()).to_bytes());
        assert!(verify_account_root(&account_id, device_id, &ok));

        let attacker = SigningKey::from_bytes(&[9u8; 32]);
        let forged = hx(&attacker.sign(msg.as_bytes()).to_bytes());
        assert!(!verify_account_root(&account_id, device_id, &forged));

        assert!(!verify_account_root(&account_id, "other", &ok));
    }

    #[test]
    fn save_then_load_yields_equal_store() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.json");

        let mut store = Store::default();
        store.devices.entry("acct".into()).or_default().insert(
            "dev1".into(),
            Device {
                device_id: "dev1".into(),
                label: "L".into(),
                last_seen_ms: 7,
                registered_ms: 0,
            },
        );
        store.records.insert(
            ("acct".into(), "bm".into(), "u1".into()),
            WireRecord {
                ord: None,
                uuid: "u1".into(),
                hlc: json!({ "wall_ms": 1, "counter": 0, "node": "a" }),
                deleted: false,
                nonce: "n".into(),
                ct: "c".into(),
            },
        );

        save_snapshot(&path, &Snapshot::from_store(&store)).unwrap();
        let loaded = load_store(&path).unwrap();

        assert_eq!(
            loaded
                .devices
                .get("acct")
                .unwrap()
                .get("dev1")
                .unwrap()
                .last_seen_ms,
            7
        );
        assert_eq!(loaded.records.len(), 1);
        assert_eq!(
            loaded
                .records
                .get(&("acct".into(), "bm".into(), "u1".into()))
                .unwrap()
                .ct,
            "c"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_loads_empty() {
        let path =
            std::env::temp_dir().join(format!("aegis-sync-absent-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = load_store(&path).unwrap();
        assert!(store.records.is_empty() && store.devices.is_empty());
    }

    #[test]
    fn corrupt_file_is_an_error() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.json");
        std::fs::write(&path, b"not json {").unwrap();
        assert!(load_store(&path).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    fn tomb(uuid: &str, wall: i64) -> WireRecord {
        WireRecord {
            ord: None,
            uuid: uuid.to_string(),
            hlc: json!({ "wall_ms": wall, "counter": 0, "node": "n" }),
            deleted: true,
            nonce: "x".to_string(),
            ct: "ct".to_string(),
        }
    }

    fn live(uuid: &str, wall: i64) -> WireRecord {
        WireRecord {
            deleted: false,
            ..tomb(uuid, wall)
        }
    }

    #[test]
    fn compaction_keeps_every_tombstone_below_the_retention_window() {
        let mut store = Store::default();
        for i in 0..TOMBSTONE_RETENTION_PER_NS {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        let snap = Snapshot::from_store_compacting(&store);
        assert_eq!(snap.records.len(), TOMBSTONE_RETENTION_PER_NS);
    }

    #[test]
    fn a_bulk_delete_inside_the_age_floor_keeps_every_tombstone() {
        let mut store = Store::default();
        let total = TOMBSTONE_RETENTION_PER_NS + 100;
        let fresh = now_ms() - 60_000;
        for i in 0..total {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), fresh + i as i64),
            );
        }
        let dropped = prune_tombstones(&mut store);
        assert_eq!(
            dropped, 0,
            "a bulk delete that happened a minute ago must keep every tombstone: a device \
             offline during the delete has seen none of them, so re-pushing its stale copies \
             would resurrect {total} rows the user just deleted"
        );
        assert_eq!(store.records.len(), total);
    }

    #[test]
    fn tombstones_past_both_bounds_are_still_reaped() {
        let mut store = Store::default();
        let total = TOMBSTONE_RETENTION_PER_NS + 100;
        let ancient = now_ms() - TOMBSTONE_MIN_AGE_MS - 60_000;
        for i in 0..total {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), ancient + i as i64),
            );
        }
        let dropped = prune_tombstones(&mut store);
        assert_eq!(
            dropped, 100,
            "tombstones older than the floor and outside the newest-N window must still be \
             reaped, or the store leaks again"
        );
        assert_eq!(store.records.len(), TOMBSTONE_RETENTION_PER_NS);
        assert!(!store.records.contains_key(&(
            "a".to_string(),
            "ns".to_string(),
            "t0".to_string()
        )));
        assert!(store.records.contains_key(&(
            "a".to_string(),
            "ns".to_string(),
            "t100".to_string()
        )));
    }

    #[test]
    fn pruning_reaps_the_live_store_not_just_the_snapshot() {
        let mut store = Store::default();
        let total = TOMBSTONE_RETENTION_PER_NS + 25;
        for i in 0..total {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        assert_eq!(
            store.records.len(),
            total,
            "precondition: the live store holds them all"
        );

        let dropped = prune_tombstones(&mut store);

        assert_eq!(dropped, 25);
        assert_eq!(store.records.len(), TOMBSTONE_RETENTION_PER_NS);
        assert!(!store
            .records
            .contains_key(&("a".into(), "ns".into(), "t0".into())));
        assert!(store
            .records
            .contains_key(&("a".into(), "ns".into(), "t500".into())));
    }

    #[test]
    fn pruning_keeps_live_records_and_is_idempotent() {
        let mut store = Store::default();
        for i in 0..TOMBSTONE_RETENTION_PER_NS {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        store
            .records
            .insert(("a".into(), "ns".into(), "live1".into()), live("live1", 1));

        assert_eq!(
            prune_tombstones(&mut store),
            0,
            "at the window, nothing is due"
        );
        assert_eq!(store.records.len(), TOMBSTONE_RETENTION_PER_NS + 1);
        assert!(store
            .records
            .contains_key(&("a".into(), "ns".into(), "live1".into())));

        assert_eq!(prune_tombstones(&mut store), 0);
        assert_eq!(store.records.len(), TOMBSTONE_RETENTION_PER_NS + 1);
    }

    #[test]
    fn pruning_is_scoped_per_account_and_namespace() {
        let mut store = Store::default();
        let total = TOMBSTONE_RETENTION_PER_NS + 25;
        for i in 0..total {
            store.records.insert(
                ("a".into(), "chatty".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        for i in 0..10 {
            store.records.insert(
                ("a".into(), "quiet".into(), format!("q{i}")),
                tomb(&format!("q{i}"), i as i64),
            );
            store.records.insert(
                ("b".into(), "chatty".into(), format!("u{i}")),
                tomb(&format!("u{i}"), i as i64),
            );
        }

        let dropped = prune_tombstones(&mut store);

        assert_eq!(dropped, 25, "only the chatty namespace is over its window");
        assert_eq!(
            store
                .records
                .keys()
                .filter(|(a, ns, _)| a == "a" && ns == "chatty")
                .count(),
            TOMBSTONE_RETENTION_PER_NS
        );
        for i in 0..10 {
            assert!(store
                .records
                .contains_key(&("a".into(), "quiet".into(), format!("q{i}"))));
            assert!(store
                .records
                .contains_key(&("b".into(), "chatty".into(), format!("u{i}"))));
        }
    }

    #[test]
    fn compaction_drops_the_oldest_tombstones_and_keeps_the_newest() {
        let mut store = Store::default();
        let total = TOMBSTONE_RETENTION_PER_NS + 25;
        for i in 0..total {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        let snap = Snapshot::from_store_compacting(&store);
        assert_eq!(snap.records.len(), TOMBSTONE_RETENTION_PER_NS);
        assert!(!snap.records.iter().any(|r| r.record.uuid == "t0"));
        assert!(snap
            .records
            .iter()
            .any(|r| r.record.uuid == format!("t{}", total - 1)));
    }

    #[test]
    fn compaction_never_drops_live_records() {
        let mut store = Store::default();
        for i in 0..(TOMBSTONE_RETENTION_PER_NS + 10) {
            store.records.insert(
                ("a".into(), "ns".into(), format!("l{i}")),
                live(&format!("l{i}"), i as i64),
            );
        }
        for i in 0..(TOMBSTONE_RETENTION_PER_NS + 10) {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        let snap = Snapshot::from_store_compacting(&store);
        let live_kept = snap.records.iter().filter(|r| !r.record.deleted).count();
        assert_eq!(live_kept, TOMBSTONE_RETENTION_PER_NS + 10);
    }

    #[test]
    fn compaction_is_per_namespace_so_one_ns_cannot_evict_anothers_tombstones() {
        let mut store = Store::default();
        for i in 0..(TOMBSTONE_RETENTION_PER_NS + 40) {
            store.records.insert(
                ("a".into(), "noisy".into(), format!("n{i}")),
                tomb(&format!("n{i}"), i as i64),
            );
        }
        for i in 0..10 {
            store.records.insert(
                ("a".into(), "quiet".into(), format!("q{i}")),
                tomb(&format!("q{i}"), i as i64),
            );
        }
        let snap = Snapshot::from_store_compacting(&store);
        let quiet = snap.records.iter().filter(|r| r.ns == "quiet").count();
        assert_eq!(quiet, 10, "quiet namespace lost tombstones to a noisy one");
    }

    #[test]
    fn compaction_leaves_the_in_memory_store_untouched() {
        let mut store = Store::default();
        for i in 0..(TOMBSTONE_RETENTION_PER_NS + 5) {
            store.records.insert(
                ("a".into(), "ns".into(), format!("t{i}")),
                tomb(&format!("t{i}"), i as i64),
            );
        }
        let before = store.records.len();
        let _ = Snapshot::from_store_compacting(&store);
        assert_eq!(
            store.records.len(),
            before,
            "compaction must only shrink the file"
        );
    }

    fn body_rec(uuid: &str, wall: i64, counter: u64, ct: &str) -> WireRecord {
        WireRecord {
            ord: None,
            uuid: uuid.to_string(),
            hlc: json!({ "wall_ms": wall, "counter": counter, "node": "n" }),
            deleted: false,
            nonce: format!("nonce-{ct}"),
            ct: ct.to_string(),
        }
    }

    #[test]
    fn duplicate_id_in_one_body_keeps_the_highest_hlc_regardless_of_order() {
        let empty = Store::default();
        for order in [
            vec![("r1", 10_i64), ("r1", 30)],
            vec![("r1", 30), ("r1", 10)],
        ] {
            let recs: Vec<WireRecord> = order
                .iter()
                .map(|(u, w)| body_rec(u, *w, 0, &format!("ct{w}")))
                .collect();
            let out = canonicalize_body(recs, "ns", "acct", &empty);
            assert_eq!(out.len(), 1, "duplicate id must collapse to one record");
            assert_eq!(
                hlc_key(&out[0].1.hlc).0,
                30,
                "highest HLC must win, not arrival order"
            );
        }
    }

    #[test]
    fn empty_ids_are_repaired_so_two_items_never_share_one_id() {
        let empty = Store::default();
        let recs = vec![
            body_rec("", 10, 0, "alpha"),
            body_rec("", 20, 0, "beta"),
            body_rec("", 30, 0, "gamma"),
        ];
        let out = canonicalize_body(recs, "ns", "acct", &empty);
        assert_eq!(out.len(), 3, "three distinct items must stay three records");
        let ids: HashSet<&String> = out.iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), 3, "synthesized ids collided: {ids:?}");
        assert!(ids.iter().all(|id| !id.is_empty()));
    }

    #[test]
    fn a_synthesized_id_never_lands_on_an_existing_id() {
        let mut store = Store::default();
        store.records.insert(
            ("acct".into(), "ns".into(), "taken".into()),
            live("taken", 1),
        );
        let recs = vec![body_rec("", 10, 0, "alpha")];
        let out = canonicalize_body(recs, "ns", "acct", &store);
        assert_ne!(out[0].0, "taken");
    }

    fn take_content_passes() -> usize {
        CONTENT_PASSES.with(|c| c.replace(0))
    }

    const PRECOMPUTED_IDS: u32 = 64;

    #[test]
    fn precomputed_digest_collisions_cost_one_pass_over_the_content_not_one_per_taken_id() {
        let victim = body_rec("", 10, 0, "victim");
        let taken: HashSet<String> = (0..PRECOMPUTED_IDS)
            .map(|salt| content_digest(&["ns", &victim.nonce, &victim.ct, &salt.to_string()]))
            .collect();
        assert_eq!(
            taken.len(),
            PRECOMPUTED_IDS as usize,
            "the setup must be a real collision set"
        );
        assert!(taken.contains(&content_digest(&["ns", &victim.nonce, &victim.ct, "0"])));

        let _ = take_content_passes();
        let uuid = unique_uuid(&victim, "ns", &taken, &mut OsEntropy);
        assert!(
            !taken.contains(&uuid),
            "the id must not land on one the caller already holds"
        );
        assert_eq!(
            take_content_passes(),
            1,
            "the victim's content must be hashed ONCE however many ids the caller pre-stored"
        );
    }

    #[test]
    fn an_uncontested_synthesized_id_is_the_same_id_the_salt_walk_produced() {
        let rec = body_rec("", 10, 0, "alpha");
        assert_eq!(
            unique_uuid(&rec, "ns", &HashSet::new(), &mut OsEntropy),
            content_digest(&["ns", &rec.nonce, &rec.ct, "0"])
        );
    }

    #[test]
    fn identical_content_still_yields_one_id_per_record() {
        let rec = body_rec("", 10, 0, "same");
        let mut taken = HashSet::new();
        let ids: HashSet<String> = (0..256)
            .map(|_| {
                let id = unique_uuid(&rec, "ns", &taken, &mut OsEntropy);
                assert!(
                    taken.insert(id.clone()),
                    "two identical records shared the id {id}"
                );
                id
            })
            .collect();
        assert_eq!(ids.len(), 256);
    }

    #[test]
    fn identical_hlc_on_different_ids_is_broken_so_lww_is_total() {
        let empty = Store::default();
        let recs = vec![
            body_rec("a", 500, 0, "one"),
            body_rec("b", 500, 0, "two"),
            body_rec("c", 500, 0, "three"),
        ];
        let out = canonicalize_body(recs, "ns", "acct", &empty);
        assert_eq!(out.len(), 3);
        let counters: HashSet<u64> = out.iter().map(|(_, r)| ord_key(r).1).collect();
        assert_eq!(counters.len(), 3, "counters collided: {counters:?}");
        for (_, r) in &out {
            assert_eq!(
                hlc_key(&r.hlc),
                (500, 0, "n"),
                "`hlc` is AEAD-bound and must never be rewritten by the server"
            );
            assert_eq!(ord_key(r).0, 500, "wall_ms must be preserved in `ord`");
        }
    }

    #[test]
    fn a_tie_against_an_already_stored_record_is_also_broken() {
        let mut store = Store::default();
        store.records.insert(
            ("acct".into(), "ns".into(), "old".into()),
            body_rec("old", 700, 4, "old"),
        );
        let out = canonicalize_body(vec![body_rec("new", 700, 4, "new")], "ns", "acct", &store);
        assert_eq!(out.len(), 1);
        assert_eq!(
            ord_key(&out[0].1).1,
            5,
            "must reserve an ordering counter above the stored 4"
        );
        assert_eq!(
            hlc_key(&out[0].1.hlc).1,
            4,
            "the client's `hlc` must pass through untouched"
        );
    }

    #[test]
    fn the_tie_break_is_a_function_of_the_body_not_of_hash_order() {
        let empty = Store::default();
        let build = || {
            vec![
                body_rec("a", 500, 0, "one"),
                body_rec("b", 500, 0, "two"),
                body_rec("c", 500, 0, "three"),
            ]
        };
        let first: HashMap<String, u64> = canonicalize_body(build(), "ns", "acct", &empty)
            .into_iter()
            .map(|(u, r)| (u, ord_key(&r).1))
            .collect();
        for attempt in 1..32 {
            let again: HashMap<String, u64> = canonicalize_body(build(), "ns", "acct", &empty)
                .into_iter()
                .map(|(u, r)| (u, ord_key(&r).1))
                .collect();
            assert_eq!(
                again, first,
                "call {attempt} assigned different ordering counters for the SAME body — the \
                 tie-break is following hash iteration order"
            );
        }
        assert_eq!(
            first.get("a").copied(),
            Some(0),
            "the smallest uuid must keep the client's original counter"
        );
        assert_eq!(first.get("b").copied(), Some(1));
        assert_eq!(first.get("c").copied(), Some(2));
    }

    #[test]
    fn a_cluster_larger_than_the_old_bump_cap_still_gets_a_total_order() {
        let empty = Store::default();
        let n = MAX_HLC_TIE_BREAKS + 5;
        let recs: Vec<WireRecord> = (0..n)
            .map(|i| body_rec(&format!("r{i:04}"), 500, 0, "ct"))
            .collect();
        let out = canonicalize_body(recs, "ns", "acct", &empty);
        assert_eq!(out.len(), n as usize);
        let counters: HashSet<u64> = out.iter().map(|(_, r)| ord_key(r).1).collect();
        assert_eq!(
            counters.len(),
            n as usize,
            "only {} of {n} records got a distinct ordering counter — the walk ran out and left \
             the rest colliding on the client's original counter",
            counters.len()
        );
        for (_, r) in &out {
            assert_eq!(
                hlc_key(&r.hlc),
                (500, 0, "n"),
                "`hlc` is AEAD-bound and must never be rewritten by the server"
            );
        }
    }

    #[test]
    fn updating_a_record_is_not_mistaken_for_a_cross_uuid_tie() {
        let mut store = Store::default();
        store.records.insert(
            ("acct".into(), "ns".into(), "a".into()),
            body_rec("a", 700, 4, "old"),
        );
        let out = canonicalize_body(vec![body_rec("a", 800, 0, "new")], "ns", "acct", &store);
        assert!(
            out[0].1.ord.is_none(),
            "a plain update must not reserve an ordering counter: {:?}",
            out[0].1.ord
        );
        assert_eq!(hlc_key(&out[0].1.hlc), (800, 0, "n"));
    }

    #[test]
    fn distinct_hlcs_are_left_untouched() {
        let empty = Store::default();
        let recs = vec![body_rec("a", 100, 1, "one"), body_rec("b", 200, 2, "two")];
        let out = canonicalize_body(recs, "ns", "acct", &empty);
        let mut got: Vec<_> = out.iter().map(|(_, r)| hlc_key(&r.hlc)).collect();
        got.sort();
        assert_eq!(got, vec![(100, 1, "n"), (200, 2, "n")]);
    }

    #[test]
    fn canonicalized_records_round_trip_through_post_and_get() {
        let mut store = Store::default();
        let recs = vec![body_rec("", 10, 0, "alpha"), body_rec("", 20, 0, "beta")];
        let out = canonicalize_body(recs, "ns", "acct", &store);
        for (uuid, rec) in out {
            let key = ("acct".to_string(), "ns".to_string(), uuid.clone());
            store.records.insert(key, rec);
        }
        assert_eq!(store.records.len(), 2);
        let ids: HashSet<&String> = store.records.keys().map(|(_, _, u)| u).collect();
        assert_eq!(ids.len(), 2, "two different items must not share an id");
        let snap = Snapshot::from_store_compacting(&store);
        let reloaded = snap.into_store();
        assert_eq!(reloaded.records.len(), 2);
    }

    #[test]
    fn max_ttl_matches_the_clients_default_so_honest_tokens_pass() {
        assert_eq!(MAX_TTL_MS, 300_000);
    }

    #[test]
    fn persist_holds_the_writer_lock_before_it_snapshots() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::new(Store::default(), Some(dir.join("data.json")));

        let db = state.db.lock().unwrap();
        let s = state.clone();
        let worker = std::thread::spawn(move || s.persist_blocking());
        std::thread::sleep(std::time::Duration::from_millis(150));

        let (tx, rx) = std::sync::mpsc::channel();
        let s2 = state.clone();
        std::thread::spawn(move || {
            let _w = s2.writer.lock().unwrap();
            let _ = tx.send(());
        });
        let probe_got_writer = rx
            .recv_timeout(std::time::Duration::from_millis(250))
            .is_ok();

        drop(db);
        let _ = worker.join();
        std::fs::remove_dir_all(&dir).ok();

        assert!(
            !probe_got_writer,
            "a persist must hold the writer lock BEFORE it snapshots; taking its snapshot first \
             and the writer lock second lets two concurrent persists roll the later one back \
             off disk, losing it for good if no further mutation arrives"
        );
    }

    #[tokio::test]
    async fn persist_writes_and_reloads_through_appstate() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-appstate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.json");

        let state = AppState::new(Store::default(), Some(path.clone()));
        state
            .db
            .lock()
            .unwrap()
            .devices
            .entry("acct".into())
            .or_default()
            .insert(
                "dev1".into(),
                Device {
                    device_id: "dev1".into(),
                    label: "laptop".into(),
                    last_seen_ms: 99,
                    registered_ms: 0,
                },
            );
        state.persist().await.unwrap();

        let reloaded = load_store(&path).unwrap();
        assert_eq!(
            reloaded
                .devices
                .get("acct")
                .unwrap()
                .get("dev1")
                .unwrap()
                .label,
            "laptop"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_reap_cannot_be_undone_by_a_restart_because_it_never_reached_the_file() {
        let dir = std::env::temp_dir().join(format!("aegis-sync-reap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.json");

        let key = SigningKey::from_bytes(&[77; 32]);
        let account = hex_bytes(b"acct-reap");
        let device_id = hex_bytes(&key.verifying_key().to_bytes());

        let mut store = Store::default();
        store.devices.entry(account.clone()).or_default().insert(
            device_id.clone(),
            Device {
                device_id,
                label: "L".into(),
                last_seen_ms: 0,
                registered_ms: 0,
            },
        );
        let seeded = TOMBSTONE_RETENTION_PER_NS + 100;
        for i in 0..seeded {
            let t = tomb(&format!("t{i}"), i as i64);
            store
                .records
                .insert((account.clone(), "bm".into(), t.uuid.clone()), t);
        }

        let state = AppState::new(store, Some(path.clone()));
        state.persist().await.unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            load_store(&path).unwrap().records.len(),
            TOMBSTONE_RETENTION_PER_NS,
            "the snapshot must already be compacted, so the doomed tombstones were never written \
             — which is the whole reason 3(4) is not a defect"
        );

        let pushed = post_records(
            State(state.clone()),
            signed(&key, &account, "reap-nonce", now_ms() + 300_000),
            Json(PostRecords {
                ns: "bm".into(),
                records: vec![],
            }),
        )
        .await;
        assert!(pushed.is_ok(), "an empty push must be accepted: {pushed:?}");

        assert_eq!(
            state.db.lock().unwrap().records.len(),
            TOMBSTONE_RETENTION_PER_NS,
            "the push's prune must have dropped the surplus from memory"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "not persisting after a reap must not change the file: every write already compacts \
             with the same predicate, so the reaped tombstones were never in it"
        );
        let mut reloaded = load_store(&path).unwrap();
        assert_eq!(
            prune_tombstones(&mut reloaded),
            0,
            "the reloaded store must have nothing left to reap, or the reap WAS undone by the \
             write path and 3(4) is a real defect"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_read_reaps_only_the_namespace_it_serves() {
        let (state, key, account) = registered(31);
        let seeded = TOMBSTONE_RETENTION_PER_NS + 100;
        {
            let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
            for i in 0..seeded {
                let t = tomb(&format!("bm{i}"), i as i64);
                g.records
                    .insert((account.clone(), "bm".into(), t.uuid.clone()), t);
            }
            g.records.insert(
                (account.clone(), "zz".into(), "live".into()),
                WireRecord {
                    ord: None,
                    uuid: "live".into(),
                    hlc: json!({ "wall_ms": now_ms(), "counter": 0, "node": "n" }),
                    deleted: false,
                    nonce: "nn".into(),
                    ct: "cc".into(),
                },
            );
        }
        let served = get_records(
            State(state.clone()),
            signed(&key, &account, "read-other-ns", now_ms() + 300_000),
            Query(RecordsQuery {
                ns: "zz".into(),
                cursor: None,
                limit: None,
            }),
        )
        .await
        .expect("the pull itself must succeed — it is the reap side effect that is under test");
        assert_eq!(
            served
                .0
                .get("records")
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1),
            "sanity: the pull served `zz`'s one live record"
        );
        let g = state.db.lock().unwrap_or_else(|e| e.into_inner());
        let bm_tombstones = g
            .records
            .iter()
            .filter(|((a, n, _), r)| a == &account && n == "bm" && r.deleted)
            .count();
        assert_eq!(
            bm_tombstones, seeded,
            "pulling one namespace reaped {seeded} -> {bm_tombstones} tombstones in an \
             UNRELATED namespace — the read path is doing O(total store) work it does not need"
        );
    }

    #[tokio::test]
    async fn a_read_still_reaps_the_namespace_it_serves() {
        let (state, key, account) = registered(32);
        let seeded = TOMBSTONE_RETENTION_PER_NS + 100;
        {
            let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
            for i in 0..seeded {
                let t = tomb(&format!("t{i}"), i as i64);
                g.records
                    .insert((account.clone(), "bm".into(), t.uuid.clone()), t);
            }
        }
        let body = get_records(
            State(state.clone()),
            signed(&key, &account, "read-own-ns", now_ms() + 300_000),
            Query(RecordsQuery {
                ns: "bm".into(),
                cursor: None,
                limit: None,
            }),
        )
        .await
        .unwrap();
        let remaining = state
            .db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .records
            .len();
        assert_eq!(
            remaining, TOMBSTONE_RETENTION_PER_NS,
            "pulling `bm` must still reap its own past-window tombstones, or they are served \
             forever"
        );
        let served = body.0.get("records").and_then(Value::as_array).unwrap();
        assert_eq!(
            served.len(),
            TOMBSTONE_RETENTION_PER_NS,
            "…and the response must not carry the ones that were past the window"
        );
    }

    #[tokio::test]
    async fn a_push_still_reaps_every_namespace() {
        let (state, key, account) = registered(33);
        let seeded = TOMBSTONE_RETENTION_PER_NS + 100;
        {
            let mut g = state.db.lock().unwrap_or_else(|e| e.into_inner());
            for i in 0..seeded {
                let t = tomb(&format!("t{i}"), i as i64);
                g.records
                    .insert((account.clone(), "bm".into(), t.uuid.clone()), t);
            }
        }
        let ok = post_records(
            State(state.clone()),
            signed(&key, &account, "push-other-ns", now_ms() + 300_000),
            Json(PostRecords {
                ns: "zz".into(),
                records: vec![],
            }),
        )
        .await
        .expect("the push itself must succeed — it is the reap side effect that is under test");
        assert_eq!(ok.0, json!({ "ok": true }), "sanity: the push was accepted");
        let remaining = state
            .db
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .records
            .len();
        assert_eq!(
            remaining, TOMBSTONE_RETENTION_PER_NS,
            "a push to any namespace must still reap every namespace's past-window tombstones — \
             this is what makes scoping the READ path safe"
        );
    }

    #[tokio::test]
    async fn healthz_returns_ok() {
        let Json(v) = healthz().await;
        assert_eq!(v, json!({ "ok": true }));
    }

    #[test]
    fn snapshot_round_trips_records_and_devices() {
        let mut store = Store::default();
        store.records.insert(
            ("acct".into(), "bookmarks".into(), "u1".into()),
            WireRecord {
                ord: None,
                uuid: "u1".into(),
                hlc: json!({ "wall_ms": 1, "counter": 0, "node": "a" }),
                deleted: false,
                nonce: "nn".into(),
                ct: "cc".into(),
            },
        );
        store.devices.entry("acct".into()).or_default().insert(
            "dev1".into(),
            Device {
                device_id: "dev1".into(),
                label: "phone".into(),
                last_seen_ms: 42,
                registered_ms: 0,
            },
        );

        let back = Snapshot::from_store(&store).into_store();

        assert_eq!(back.records.len(), 1);
        let r = back
            .records
            .get(&("acct".into(), "bookmarks".into(), "u1".into()))
            .unwrap();
        assert_eq!(r.ct, "cc");
        assert_eq!(
            back.devices.get("acct").unwrap().get("dev1").unwrap().label,
            "phone"
        );
        assert_eq!(
            back.devices
                .get("acct")
                .unwrap()
                .get("dev1")
                .unwrap()
                .last_seen_ms,
            42
        );
    }

    #[tokio::test]
    async fn admit_refuses_once_every_permit_is_held_and_recovers_when_one_is_released() {
        let inflight = Arc::new(Semaphore::new(3));
        let mut held: Vec<OwnedSemaphorePermit> = (0..3)
            .map(|_| admit(&inflight).expect("permit available while under the cap"))
            .collect();
        assert_eq!(held.len(), 3);
        let refused = |s: &Arc<Semaphore>| admit(s).err();
        assert_eq!(refused(&inflight), Some(StatusCode::SERVICE_UNAVAILABLE));
        drop(held.remove(0));
        let _recovered = admit(&inflight).expect("a released permit is reusable");
        assert_eq!(refused(&inflight), Some(StatusCode::SERVICE_UNAVAILABLE));
    }

    #[tokio::test]
    async fn a_request_that_outlives_its_budget_is_cancelled() {
        let budget = Duration::from_millis(30);
        let started = now_ms();
        let outcome = timeout(budget, tokio::time::sleep(Duration::from_secs(30))).await;
        assert!(
            outcome.is_err(),
            "the sleep must not have finished inside the budget"
        );
        assert!(
            now_ms() - started < 5_000,
            "timeout() should cancel at the budget, not wait for the inner future"
        );
    }
}
