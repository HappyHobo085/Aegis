use std::collections::BTreeSet;

use aegis_sync_core::devices::{AccountFacts, ApprovedFact, DeviceFacts, LabelFact};
use aegis_sync_core::order::order_bytes;
use aegis_sync_core::wire::{WireRecord, hlc_key};
use serde_json::Value;

use crate::keys;
use crate::meshnode::kv::store;

pub const PAGE: u32 = 1000;

fn members(set: &str) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    loop {
        let batch = store::set_members(set, out.last().map(Vec::as_slice), PAGE);
        let done = batch.len() < PAGE as usize;
        out.extend(batch);
        if done {
            return out;
        }
    }
}

fn id_set(set: &str) -> BTreeSet<String> {
    members(set)
        .into_iter()
        .filter_map(|m| String::from_utf8(m).ok())
        .collect()
}

pub fn account_facts(acct: &str) -> AccountFacts {
    let devices: Vec<DeviceFacts> = members(&keys::devices_set(acct))
        .into_iter()
        .filter_map(|m| serde_json::from_slice(&m).ok())
        .collect();
    let pending = id_set(&keys::pending_set(acct));
    let approvals: Vec<ApprovedFact> = members(&keys::approved_set(acct))
        .into_iter()
        .filter_map(|m| serde_json::from_slice(&m).ok())
        .collect();
    let revoked = id_set(&keys::revoked_set(acct));
    let mut facts = AccountFacts {
        devices,
        pending,
        revoked,
        ..AccountFacts::default()
    };
    for a in approvals {
        facts.approve(a);
    }
    facts
}

pub fn labels(acct: &str) -> Vec<LabelFact> {
    members(&keys::labels_set(acct))
        .into_iter()
        .filter_map(|m| serde_json::from_slice(&m).ok())
        .collect()
}

pub fn last_seen(acct: &str, device: &str) -> Option<i64> {
    let prefix = keys::seen_prefix(acct, device);
    let mut newest = None;
    let mut after: Option<String> = None;
    loop {
        let batch = store::list_keys(&prefix, after.as_deref(), PAGE);
        let done = batch.len() < PAGE as usize;
        for key in &batch {
            let ms = store::get(key).and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok());
            newest = newest.max(ms);
        }
        if done {
            return newest;
        }
        after = batch.last().cloned();
    }
}

pub fn touch_seen(acct: &str, device: &str, now_ms: i64) {
    let key = keys::seen_key(acct, device, &crate::caps::node_hex());
    store::set(&key, now_ms.to_string().as_bytes());
}

pub fn record(key: &str) -> Option<WireRecord> {
    store::get(key).map(|v| serde_json::from_slice(&v).unwrap_or_default())
}

pub fn stored_hlc(key: &str) -> Option<Value> {
    #[derive(serde::Deserialize)]
    struct HlcOnly {
        #[serde(default)]
        hlc: Value,
    }
    store::get(key).map(|v| {
        serde_json::from_slice::<HlcOnly>(&v)
            .map(|h| h.hlc)
            .unwrap_or(Value::Null)
    })
}

pub struct Stored {
    pub hlc: Value,
    pub deleted: bool,
    pub ct_len: usize,
}

pub fn stored_meta(key: &str) -> Option<Stored> {
    #[derive(serde::Deserialize, Default)]
    #[serde(default)]
    struct Meta {
        hlc: Value,
        deleted: bool,
        ct: String,
    }
    store::get(key).map(|v| {
        let m: Meta = serde_json::from_slice(&v).unwrap_or_default();
        Stored {
            hlc: m.hlc,
            deleted: m.deleted,
            ct_len: m.ct.len(),
        }
    })
}

pub fn put_record(
    acct: &str,
    ns: &str,
    rec: &WireRecord,
    old: Option<&Stored>,
    now_ms: i64,
) -> bool {
    let bytes = serde_json::to_vec(rec).expect("a WireRecord serializes");
    let tomb = keys::tomb_key(acct, ns, &rec.hlc, &rec.uuid);
    if rec.deleted && tomb.len() <= keys::MAX_KEY {
        let first = stored_ms(&tomb).map_or(now_ms, |t| t.min(now_ms));
        store::set(&tomb, first.to_string().as_bytes());
    }
    let idx = keys::hlcidx_key(acct, ns, &rec.hlc, &rec.uuid);
    let idx_fits = idx.len() <= keys::MAX_KEY;
    if idx_fits {
        store::set(&idx, keys::HLCIDX_VALUE);
    }
    store::set_ordered(
        &keys::rec_key(acct, ns, &rec.uuid),
        &order_bytes(&rec.hlc),
        Some(&bytes),
    );
    if old.is_none() {
        let want = hlc_key(&rec.hlc);
        let stored =
            stored_hlc(&keys::rec_key(acct, ns, &rec.uuid)).is_some_and(|h| hlc_key(&h) == want);
        if !stored {
            if rec.deleted && tomb.len() <= keys::MAX_KEY {
                store::delete(&tomb);
            }
            if idx_fits {
                store::delete(&idx);
            }
        }
        return stored;
    }
    if let Some(old) = old {
        let old_idx = keys::hlcidx_key(acct, ns, &old.hlc, &rec.uuid);
        if old_idx.len() <= keys::MAX_KEY {
            store::delete(&old_idx);
        }
        if old.deleted {
            let old_tomb = keys::tomb_key(acct, ns, &old.hlc, &rec.uuid);
            if old_tomb.len() <= keys::MAX_KEY {
                store::delete(&old_tomb);
            }
        }
    }
    true
}

pub fn stored_ms(key: &str) -> Option<i64> {
    store::get(key).and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok())
}

pub fn tied_below(acct: &str, ns: &str, rec: &WireRecord) -> bool {
    let prefix = keys::hlcidx_prefix(acct, ns, &rec.hlc);
    let want = hlc_key(&rec.hlc);
    let mut after: Option<String> = None;
    loop {
        let batch = store::list_keys(&prefix, after.as_deref(), PAGE);
        let done = batch.len() < PAGE as usize;
        for key in &batch {
            let uuid = &key[prefix.len()..];
            if uuid >= rec.uuid.as_str() {
                return false;
            }
            let current = stored_hlc(&keys::rec_key(acct, ns, uuid));
            if current.is_some_and(|h| hlc_key(&h) == want) {
                return true;
            }
        }
        if done {
            return false;
        }
        after = batch.last().cloned();
    }
}

pub fn count_keys(prefix: &str, cap: usize) -> usize {
    let mut n = 0;
    let mut after: Option<String> = None;
    while n < cap {
        let batch = store::list_keys(prefix, after.as_deref(), PAGE);
        n += batch.len();
        if batch.len() < PAGE as usize {
            break;
        }
        after = batch.last().cloned();
    }
    n.min(cap)
}

pub fn uuids(acct: &str, ns: &str) -> Vec<String> {
    let prefix = keys::rec_prefix(acct, ns);
    let mut out = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let batch = store::list_keys(&prefix, after.as_deref(), PAGE);
        let done = batch.len() < PAGE as usize;
        after = batch.last().cloned();
        out.extend(batch.into_iter().map(|k| k[prefix.len()..].to_string()));
        if done {
            return out;
        }
    }
}
