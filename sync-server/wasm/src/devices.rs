use std::collections::BTreeMap;

use aegis_sync_core::auth::verify_account_root;
use aegis_sync_core::devices::{
    AccountFacts, ApprovedFact, DeviceFacts, LabelFact, is_member, is_pending, label, may_remove,
    owner,
};
use aegis_sync_core::wire::MAX_LABEL_LEN;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::caps::{self, MAX_ACCOUNTS, MAX_PENDING_PER_ACCOUNT};
use crate::http::{Resp, json, status};
use crate::meshnode::kv::store as kv;
use crate::{auth, keys, store};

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

pub fn post(body: &[u8], cred: &auth::Credentials) -> Resp {
    match register(body, cred) {
        Ok(pending) => json(&json!({ "ok": true, "pending": pending })),
        Err(code) => status(code),
    }
}

fn register(body: &[u8], cred: &auth::Credentials) -> Result<bool, u16> {
    let b: RegisterDevice = serde_json::from_slice(body).map_err(|_| 400u16)?;
    let mut read = None;
    let caller = auth::authenticate(cred, |account, device| {
        if account != b.account_id || device != b.device_id {
            return Err(403);
        }
        if b.label.len() > MAX_LABEL_LEN {
            return Err(413);
        }
        if !verify_account_root(&b.account_id, &b.device_id, &b.account_sig) {
            return Err(403);
        }
        let facts = store::account_facts(account);
        registration_refusal(&facts, device)?;
        read = Some(facts);
        Ok(())
    })?;
    let facts = read.expect("admit ran and passed");
    let (acct, dev) = (caller.account.as_str(), caller.device.as_str());
    let now = auth::now_ms();
    let relabel = |at_ms| {
        let fact = LabelFact {
            device_id: dev.to_string(),
            label: b.label.clone(),
            at_ms,
        };
        let member = serde_json::to_vec(&fact).expect("a LabelFact serializes");
        kv::set_add(&keys::labels_set(acct), &member);
    };
    if is_member(&facts, dev) {
        relabel(now);
        store::touch_seen(acct, dev, now);
        return Ok(false);
    }
    if has_members(&facts) {
        if is_pending(&facts, dev) {
            relabel(now);
        } else {
            add_device(acct, dev, &b.label, now, true);
        }
        store::touch_seen(acct, dev, now);
        return Ok(true);
    }
    add_device(acct, dev, &b.label, now, false);
    caps::add(caps::ACCOUNTS, 1);
    store::touch_seen(acct, dev, now);
    Ok(false)
}

fn add_device(acct: &str, dev: &str, label: &str, now: i64, joined: bool) {
    let fact = DeviceFacts {
        device_id: dev.to_string(),
        label: label.to_string(),
        registered_ms: now,
        joined,
    };
    let member = serde_json::to_vec(&fact).expect("a DeviceFacts serializes");
    kv::set_add(&keys::devices_set(acct), &member);
}

fn registration_refusal(facts: &AccountFacts, device: &str) -> Result<(), u16> {
    if facts.revoked.contains(device) {
        return Err(403);
    }
    if is_member(facts, device) {
        return Ok(());
    }
    if has_members(facts) {
        if !is_pending(facts, device) && pending_ids(facts).len() >= MAX_PENDING_PER_ACCOUNT {
            return Err(429);
        }
        return Ok(());
    }
    if !caps::fits(caps::totals().accounts, 1, MAX_ACCOUNTS as u64) {
        return Err(507);
    }
    Ok(())
}

fn has_members(facts: &AccountFacts) -> bool {
    facts.devices.iter().any(|d| is_member(facts, &d.device_id))
}

fn pending_ids(facts: &AccountFacts) -> Vec<&str> {
    distinct(facts)
        .into_keys()
        .filter(|id| is_pending(facts, id))
        .collect()
}

fn distinct(facts: &AccountFacts) -> BTreeMap<&str, i64> {
    let mut out: BTreeMap<&str, i64> = BTreeMap::new();
    for d in &facts.devices {
        let ms = out.entry(&d.device_id).or_insert(d.registered_ms);
        *ms = (*ms).min(d.registered_ms);
    }
    out
}

pub fn get(cred: &auth::Credentials) -> Resp {
    let (caller, mut facts) = match auth::authenticate_member(cred) {
        Ok(ok) => ok,
        Err(code) => return status(code),
    };
    facts.labels = store::labels(&caller.account);
    let shape = |id: &str, registered_ms: i64| {
        json!({
            "deviceId": id,
            "label": label(&facts, id).unwrap_or_default(),
            "lastSeenMs": store::last_seen(&caller.account, id).unwrap_or(registered_ms),
            "registeredMs": registered_ms,
        })
    };
    let ids = distinct(&facts);
    let devices: Vec<Value> = ids
        .iter()
        .filter(|(id, _)| is_member(&facts, id))
        .map(|(id, ms)| shape(id, *ms))
        .collect();
    let pending: Vec<Value> = ids
        .iter()
        .filter(|(id, _)| is_pending(&facts, id))
        .map(|(id, ms)| shape(id, *ms))
        .collect();
    json(&json!({ "devices": devices, "pending": pending, "ownerDeviceId": owner(&facts) }))
}

#[derive(Deserialize)]
struct Target {
    #[serde(rename = "deviceId")]
    device_id: String,
}

pub fn remove(body: &[u8], cred: &auth::Credentials) -> Resp {
    let result = (|| {
        let t: Target = serde_json::from_slice(body).map_err(|_| 400u16)?;
        let (caller, facts) = auth::authenticate_member(cred)?;
        may_remove(&facts, &caller.device, &t.device_id).map_err(|e| e.status())?;
        if is_pending(&facts, &t.device_id) || is_member(&facts, &t.device_id) {
            kv::set_add(&keys::revoked_set(&caller.account), t.device_id.as_bytes());
        }
        Ok(())
    })();
    match result {
        Ok(()) => json(&json!({ "ok": true })),
        Err(code) => status(code),
    }
}

pub fn approve(body: &[u8], cred: &auth::Credentials) -> Resp {
    let result = (|| {
        let t: Target = serde_json::from_slice(body).map_err(|_| 400u16)?;
        let (caller, facts) = auth::authenticate_member(cred)?;
        if owner(&facts) != Some(caller.device.as_str()) {
            return Err(403);
        }
        if !is_pending(&facts, &t.device_id) {
            return Err(404);
        }
        let now = auth::now_ms();
        let after_existing = facts
            .approved
            .values()
            .max()
            .map_or(i64::MIN, |ms| ms.saturating_add(1));
        let fact = ApprovedFact {
            device_id: t.device_id.clone(),
            approved_ms: now.max(after_existing),
        };
        let member = serde_json::to_vec(&fact).expect("an ApprovedFact serializes");
        kv::set_add(&keys::approved_set(&caller.account), &member);
        store::touch_seen(&caller.account, &t.device_id, now);
        Ok(())
    })();
    match result {
        Ok(()) => json(&json!({ "ok": true })),
        Err(code) => status(code),
    }
}
