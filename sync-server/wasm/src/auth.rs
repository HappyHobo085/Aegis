use aegis_sync_core::auth::{
    AuthToken, MAX_FUTURE_SKEW_MS, MAX_TTL_MS, RequestBinding, check_token, unhex,
};
use aegis_sync_core::devices::{AccountFacts, is_member};

use crate::caps::MAX_SEEN_NONCES_PER_DEVICE;
use crate::keys;
use crate::meshnode::kv::local;
use crate::store;

pub struct Credentials<'a> {
    pub header: Option<&'a str>,
    pub request: RequestBinding<'a>,
}

pub struct Caller {
    pub account: String,
    pub device: String,
}

pub fn now_ms() -> i64 {
    let t = wasip2::clocks::wall_clock::now();
    let ms = u128::from(t.seconds) * 1000 + u128::from(t.nanoseconds / 1_000_000);
    i64::try_from(ms).unwrap_or(i64::MAX)
}

pub fn authenticate(
    cred: &Credentials,
    admit: impl FnOnce(&str, &str) -> Result<(), u16>,
) -> Result<Caller, u16> {
    let rest = cred
        .header
        .and_then(|h| h.strip_prefix("AegisSig "))
        .ok_or(401u16)?;
    let mut parts = rest.splitn(3, '.');
    let (Some(account), Some(token_hex), Some(sig_hex)) =
        (parts.next(), parts.next(), parts.next())
    else {
        return Err(401);
    };
    let token: AuthToken = unhex(token_hex)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or(401u16)?;
    if token.account_id != account {
        return Err(401);
    }
    let now = now_ms();
    let ok = check_token(&token, &cred.request, now, sig_hex).map_err(|_| 401u16)?;
    admit(&ok.account_id, &ok.device_id)?;

    let key = keys::nonce_key(&ok.device_id, &ok.nonce);
    if local::get(&key).is_some() {
        return Err(401);
    }
    if live_nonces(&ok.device_id, now) >= MAX_SEEN_NONCES_PER_DEVICE {
        eprintln!(
            "[aegis-sync] WARN device {} at its replay-nonce cap \
             ({MAX_SEEN_NONCES_PER_DEVICE}); rejecting further nonces for this device",
            ok.device_id
        );
        return Err(429);
    }
    let ttl = ok
        .expires_ms
        .saturating_sub(now)
        .saturating_add(1)
        .max(MAX_TTL_MS);
    local::set(&key, b"1", ttl as u64).map_err(|_| 429u16)?;
    count_nonce(&ok.device_id, now, now.saturating_add(ttl));
    Ok(Caller {
        account: ok.account_id,
        device: ok.device_id,
    })
}

pub fn authenticate_member(cred: &Credentials) -> Result<(Caller, AccountFacts), u16> {
    let mut read = None;
    let caller = authenticate(cred, |account, device| {
        let facts = store::account_facts(account);
        if !is_member(&facts, device) {
            return Err(403);
        }
        read = Some(facts);
        Ok(())
    })?;
    Ok((caller, read.expect("admit ran and passed")))
}

fn live_nonces(device: &str, now: i64) -> usize {
    let first = keys::nonce_bucket(now);
    let last = keys::nonce_bucket(now.saturating_add(MAX_FUTURE_SKEW_MS + MAX_TTL_MS + 1));
    (first..=last)
        .map(|b| read_count(&keys::nonce_count_key(device, b)))
        .sum()
}

fn count_nonce(device: &str, now: i64, expires_at: i64) {
    let bucket = keys::nonce_bucket(expires_at);
    let key = keys::nonce_count_key(device, bucket);
    let n = read_count(&key) + 1;
    let ttl = (bucket + 1) * keys::NONCE_BUCKET_MS - now;
    let _ = local::set(&key, n.to_string().as_bytes(), ttl.max(1) as u64);
}

fn read_count(key: &str) -> usize {
    local::get(key)
        .and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok())
        .unwrap_or(0)
}

pub fn member(account: &str, device: &str) -> Result<(), u16> {
    if is_member(&store::account_facts(account), device) {
        Ok(())
    } else {
        Err(403)
    }
}
