use aegis_sync_core::auth::{MAX_FUTURE_SKEW_MS, unhex};
use aegis_sync_core::order::order_bytes;

use crate::keys;
use crate::meshnode::kv::store as kv;
use crate::store::{self, PAGE};

pub const TOMBSTONE_RETENTION_PER_NS: usize = 500;
pub const TOMBSTONE_MIN_AGE_MS: i64 = 90 * 24 * 60 * 60 * 1_000;

#[derive(Clone, Copy, Debug, Default)]
pub struct Pruned {
    pub records: i64,
    pub ct_bytes: i64,
}

pub fn prune(acct: &str, ns: &str, now_ms: i64) -> Pruned {
    let mut pruned = Pruned::default();
    let prefix = keys::tomb_prefix(acct, ns);
    let mut candidates = count(&prefix).saturating_sub(TOMBSTONE_RETENTION_PER_NS);
    if candidates == 0 {
        return pruned;
    }
    let floor = now_ms.saturating_sub(TOMBSTONE_MIN_AGE_MS);
    let mut after: Option<String> = None;
    'walk: loop {
        let batch = kv::list_keys(&prefix, after.as_deref(), PAGE);
        let done = batch.len() < PAGE as usize;
        for key in &batch {
            if candidates == 0 {
                break 'walk;
            }
            candidates -= 1;
            let entry = key[prefix.len()..]
                .split_once('/')
                .and_then(|(order, uuid)| {
                    let order = unhex(order)?;
                    Some((wall_ms(&order)?, order, uuid))
                });
            let Some((wall, order, uuid)) = entry else {
                kv::delete(key);
                continue;
            };
            if wall.saturating_sub(MAX_FUTURE_SKEW_MS) > floor {
                break 'walk;
            }
            match first_stored(key) {
                Held::Gone => continue,
                Held::Unknown => {
                    kv::set(key, now_ms.to_string().as_bytes());
                    continue;
                }
                Held::Since(t) if t > floor => continue,
                Held::Since(_) => {}
            }
            let rec_key = keys::rec_key(acct, ns, uuid);
            match store::stored_meta(&rec_key) {
                Some(m) if m.deleted && order_bytes(&m.hlc) == order => {
                    kv::set_ordered(&rec_key, &order, None);
                    let idx = keys::hlcidx_key(acct, ns, &m.hlc, uuid);
                    if idx.len() <= keys::MAX_KEY {
                        kv::delete(&idx);
                    }
                    pruned.records += 1;
                    pruned.ct_bytes += m.ct_len as i64;
                }
                _ => {}
            }
            kv::delete(key);
        }
        if done {
            break;
        }
        after = batch.last().cloned();
    }
    if pruned.records > 0 {
        eprintln!(
            "[aegis-sync] pruned {} tombstone(s) of one namespace past both the \
             {TOMBSTONE_RETENTION_PER_NS}-per-namespace window and the \
             {TOMBSTONE_MIN_AGE_MS}ms age floor",
            pruned.records
        );
    }
    pruned
}

enum Held {
    Gone,
    Unknown,
    Since(i64),
}

fn first_stored(key: &str) -> Held {
    match kv::get(key) {
        None => Held::Gone,
        Some(v) => match std::str::from_utf8(&v).ok().and_then(|t| t.parse().ok()) {
            Some(t) => Held::Since(t),
            None => Held::Unknown,
        },
    }
}

fn count(prefix: &str) -> usize {
    let mut n = 0;
    let mut after: Option<String> = None;
    loop {
        let batch = kv::list_keys(prefix, after.as_deref(), PAGE);
        n += batch.len();
        if batch.len() < PAGE as usize {
            return n;
        }
        after = batch.last().cloned();
    }
}

fn wall_ms(order: &[u8]) -> Option<i64> {
    let head: [u8; 8] = order.get(..8)?.try_into().ok()?;
    Some((u64::from_be_bytes(head) ^ (1 << 63)) as i64)
}
