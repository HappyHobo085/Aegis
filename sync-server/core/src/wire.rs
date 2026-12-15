use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct WireRecord {
    #[serde(default)]
    pub uuid: String,
    #[serde(default)]
    pub hlc: Value,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub nonce: String,
    #[serde(default)]
    pub ct: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ord: Option<Value>,
}

pub fn hlc_key(hlc: &Value) -> (i64, u64, &str) {
    (
        hlc.get("wall_ms").and_then(Value::as_i64).unwrap_or(0),
        hlc.get("counter").and_then(Value::as_u64).unwrap_or(0),
        hlc.get("node").and_then(Value::as_str).unwrap_or(""),
    )
}

pub fn ord_key(rec: &WireRecord) -> (i64, u64, &str) {
    hlc_key(rec.ord.as_ref().unwrap_or(&rec.hlc))
}

pub const MAX_RECORDS_PER_REQUEST: usize = 1000;
pub const MAX_RECORDS_PER_ACCOUNT: usize = 50_000;
pub const MAX_FIELD_LEN: usize = 1024;
pub const MAX_CT_LEN: usize = 64 * 1024;
pub const MAX_LABEL_LEN: usize = 256;
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ACCOUNTS: usize = 10_000;
pub const MAX_TOTAL_RECORDS: usize = 2_000_000;
pub const MAX_TOTAL_CT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_PENDING_PER_ACCOUNT: usize = 16;
pub const MAX_RESPONSE_RECORDS: usize = 5_000;
pub const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;

pub fn wire_bytes(r: &WireRecord) -> usize {
    let json_len = |v: &Value| serde_json::to_vec(v).map_or(0, |b| b.len());
    r.ct.len()
        + r.uuid.len()
        + r.nonce.len()
        + json_len(&r.hlc)
        + r.ord.as_ref().map_or(0, json_len)
        + 64
}

pub const MAX_HLC_NODE_LEN: usize = 64;

pub fn hlc_well_formed(hlc: &Value) -> bool {
    let Some(obj) = hlc.as_object() else {
        return false;
    };
    obj.iter().all(|(k, v)| match k.as_str() {
        "wall_ms" => v.is_i64(),
        "counter" => v.is_u64(),
        "node" => v.as_str().is_some_and(|n| n.len() <= MAX_HLC_NODE_LEN),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rec(uuid: &str, ct: &str) -> WireRecord {
        WireRecord {
            ord: None,
            uuid: uuid.into(),
            hlc: json!({ "wall_ms": 1, "counter": 0, "node": "n" }),
            deleted: false,
            nonce: "n".into(),
            ct: ct.into(),
        }
    }

    #[test]
    fn hlc_well_formed_cases() {
        for bad in [
            json!("a string"),
            json!({ "wall_ms": 1, "counter": 0, "node": "n", "extra": "x" }),
            json!({ "wall_ms": 1, "counter": 0, "node": "n".repeat(MAX_HLC_NODE_LEN + 1) }),
            json!({ "wall_ms": "1", "counter": 0, "node": "n" }),
            json!({ "wall_ms": 1, "counter": -1, "node": "n" }),
            json!({ "wall_ms": 1, "counter": 0, "node": 5 }),
        ] {
            assert!(!hlc_well_formed(&bad), "{bad} must be refused");
        }
        for good in [
            json!({ "wall_ms": 1, "counter": 0, "node": "n" }),
            json!({ "counter": 0, "node": "n".repeat(MAX_HLC_NODE_LEN) }),
            json!({}),
        ] {
            assert!(hlc_well_formed(&good), "{good} must be accepted");
        }
    }

    #[test]
    fn wire_bytes_counts_hlc_and_ord() {
        let mut r = rec("u", "aa");
        assert_eq!(wire_bytes(&r), 104);
        r.ord = Some(r.hlc.clone());
        assert_eq!(wire_bytes(&r), 140);
        r.hlc = json!({ "wall_ms": 1, "counter": 0, "node": "n".repeat(10_000) });
        r.ord = Some(json!({ "wall_ms": 1, "counter": 0, "node": "o".repeat(10_000) }));
        assert!(wire_bytes(&r) >= 20_000, "got {}", wire_bytes(&r));
    }

    #[test]
    fn hlc_and_ord_keys() {
        let mut r = rec("u", "aa");
        r.hlc = json!({ "wall_ms": 5, "counter": 2, "node": "a" });
        assert_eq!(hlc_key(&r.hlc), (5, 2, "a"));
        assert_eq!(ord_key(&r), (5, 2, "a"));
        r.ord = Some(json!({ "wall_ms": 5, "counter": 3, "node": "a" }));
        assert_eq!(ord_key(&r), (5, 3, "a"));
        assert_eq!(hlc_key(&json!({})), (0, 0, ""));
    }

    #[test]
    fn wire_record_defaults_every_field_and_skips_absent_ord() {
        let r: WireRecord = serde_json::from_str("{}").unwrap();
        assert_eq!(r.uuid, "");
        assert!(r.ord.is_none());
        let out = serde_json::to_value(&r).unwrap();
        assert!(out.get("ord").is_none());
    }
}
