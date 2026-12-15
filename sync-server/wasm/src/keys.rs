use aegis_sync_core::order::order_bytes;
use serde_json::Value;

pub const MAX_KEY: usize = 512;
pub const MAX_ORDER: usize = 64;

pub fn enc_ns(ns: &str) -> String {
    let mut out = String::with_capacity(ns.len());
    for c in ns.chars() {
        match c {
            '%' => out.push_str("%25"),
            '/' => out.push_str("%2F"),
            '\0' => out.push_str("%00"),
            c => out.push(c),
        }
    }
    out
}

pub fn rec_prefix(acct: &str, ns: &str) -> String {
    format!("rec/{acct}/{}/", enc_ns(ns))
}

pub fn rec_key(acct: &str, ns: &str, uuid: &str) -> String {
    format!("{}{uuid}", rec_prefix(acct, ns))
}

pub fn account_prefix(acct: &str) -> String {
    format!("rec/{acct}/")
}

pub fn hlcidx_prefix(acct: &str, ns: &str, hlc: &Value) -> String {
    format!("hlcidx/{acct}/{}/{}/", enc_ns(ns), hex(&order_bytes(hlc)))
}

pub fn hlcidx_key(acct: &str, ns: &str, hlc: &Value, uuid: &str) -> String {
    format!("{}{uuid}", hlcidx_prefix(acct, ns, hlc))
}

pub const HLCIDX_VALUE: &[u8] = b"1";

pub fn devices_set(acct: &str) -> String {
    format!("devices/{acct}")
}

pub fn pending_set(acct: &str) -> String {
    format!("pending/{acct}")
}

pub fn approved_set(acct: &str) -> String {
    format!("approved/{acct}")
}

pub fn revoked_set(acct: &str) -> String {
    format!("revoked/{acct}")
}

pub fn labels_set(acct: &str) -> String {
    format!("labels/{acct}")
}

pub fn seen_prefix(acct: &str, device: &str) -> String {
    format!("seen/{acct}/{device}/")
}

pub fn seen_key(acct: &str, device: &str, node_hex: &str) -> String {
    format!("{}{node_hex}", seen_prefix(acct, device))
}

pub fn tomb_prefix(acct: &str, ns: &str) -> String {
    format!("tomb/{acct}/{}/", enc_ns(ns))
}

pub fn tomb_key(acct: &str, ns: &str, hlc: &Value, uuid: &str) -> String {
    format!("{}{}/{uuid}", tomb_prefix(acct, ns), hex(&order_bytes(hlc)))
}

pub const COUNT_PREFIX: &str = "count/";

pub fn count_key(node_hex: &str, metric: &str) -> String {
    format!("{COUNT_PREFIX}{node_hex}/{metric}")
}

pub fn nonce_key(device: &str, nonce: &str) -> String {
    format!("nonce/{device}/{nonce}")
}

pub fn nonce_count_key(device: &str, bucket: i64) -> String {
    format!("noncecount/{device}/{bucket}")
}

pub const NONCE_BUCKET_MS: i64 = 30_000;

pub fn nonce_bucket(expires_at_ms: i64) -> i64 {
    expires_at_ms.div_euclid(NONCE_BUCKET_MS)
}

pub const WARNED_OPEN_REGISTRATION: &str = "warned/open-registration";

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 0xf)] as char);
    }
    out
}
