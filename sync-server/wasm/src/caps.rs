use crate::keys;
use crate::meshnode::kv::store as kv;
use crate::store::PAGE;

pub use aegis_sync_core::wire::{MAX_PENDING_PER_ACCOUNT, MAX_RECORDS_PER_ACCOUNT};

#[cfg(not(feature = "test-caps"))]
pub use aegis_sync_core::{
    auth::MAX_SEEN_NONCES_PER_DEVICE,
    wire::{MAX_ACCOUNTS, MAX_TOTAL_CT_BYTES, MAX_TOTAL_RECORDS},
};

#[cfg(feature = "test-caps")]
pub const MAX_ACCOUNTS: usize = 1;
#[cfg(feature = "test-caps")]
pub const MAX_TOTAL_RECORDS: usize = 4;
#[cfg(feature = "test-caps")]
pub const MAX_TOTAL_CT_BYTES: u64 = 40;
#[cfg(feature = "test-caps")]
pub const MAX_SEEN_NONCES_PER_DEVICE: usize = 10;

pub const ACCOUNTS: &str = "accounts";
pub const RECORDS: &str = "records";
pub const CT_BYTES: &str = "ct_bytes";

pub fn node_hex() -> String {
    keys::hex(&kv::node_id())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Totals {
    pub accounts: i64,
    pub records: i64,
    pub ct_bytes: i64,
}

pub fn totals() -> Totals {
    let mut t = Totals::default();
    let mut after: Option<String> = None;
    loop {
        let batch = kv::list_keys(keys::COUNT_PREFIX, after.as_deref(), PAGE);
        let done = batch.len() < PAGE as usize;
        for key in &batch {
            let slot = match key.rsplit_once('/').map(|(_, m)| m) {
                Some(ACCOUNTS) => &mut t.accounts,
                Some(RECORDS) => &mut t.records,
                Some(CT_BYTES) => &mut t.ct_bytes,
                _ => continue,
            };
            *slot = slot.saturating_add(read(key));
        }
        if done {
            return t;
        }
        after = batch.last().cloned();
    }
}

fn read(key: &str) -> i64 {
    kv::get(key)
        .and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok())
        .unwrap_or(0)
}

pub fn add(metric: &str, delta: i64) {
    if delta == 0 {
        return;
    }
    let key = keys::count_key(&node_hex(), metric);
    let value = read(&key).saturating_add(delta);
    kv::set(&key, value.to_string().as_bytes());
}

pub fn fits(current: i64, more: u64, cap: u64) -> bool {
    i128::from(current) + i128::from(more) <= i128::from(cap)
}
