use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::{json, Value};

use crate::auth::MAX_FUTURE_SKEW_MS;
use crate::env::Entropy;
use crate::wire::{hlc_key, ord_key, WireRecord};

pub fn content_digest(parts: &[&str]) -> String {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let (mut h1, mut h2) = (OFFSET, OFFSET ^ 0x9e37_79b9_7f4a_7c15);
    for (i, p) in parts.iter().enumerate() {
        for b in p.as_bytes() {
            h1 ^= u64::from(*b).wrapping_add(i as u64);
            h1 = h1.wrapping_mul(PRIME);
            h2 ^= u64::from(*b).rotate_left(17).wrapping_add(h2);
            h2 = h2.wrapping_mul(PRIME);
        }
        h1 ^= PRIME;
        h2 = h1;
    }
    format!("{:016x}{:016x}", h1, h2)
}

pub fn content_pass(ns: &str, rec: &WireRecord, salt: &str) -> String {
    #[cfg(any(test, feature = "test-instrument"))]
    CONTENT_PASSES.with(|c| c.set(c.get() + 1));
    content_digest(&[ns, &rec.nonce, &rec.ct, salt])
}

pub fn unique_uuid(
    rec: &WireRecord,
    ns: &str,
    taken: &HashSet<String>,
    entropy: &mut dyn Entropy,
) -> String {
    if !rec.uuid.is_empty() {
        return rec.uuid.clone();
    }
    let base = content_pass(ns, rec, "0");
    if !taken.contains(&base) {
        return base;
    }
    let mut draws = 0u32;
    loop {
        let candidate = content_digest(&[&base, &format!("{}:{draws}", entropy_hex(entropy))]);
        if !taken.contains(&candidate) {
            return candidate;
        }
        draws = draws.wrapping_add(1);
    }
}

fn entropy_hex(entropy: &mut dyn Entropy) -> String {
    let mut bytes = [0u8; 16];
    entropy.fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(any(test, feature = "test-instrument"))]
thread_local! {
    pub static CONTENT_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn canonicalize_body<'a, I>(
    records: Vec<WireRecord>,
    ns: &str,
    existing: I,
    entropy: &mut dyn Entropy,
) -> Vec<(String, WireRecord)>
where
    I: Iterator<Item = (&'a str, &'a WireRecord)> + Clone,
{
    let mut taken: HashSet<String> = existing.clone().map(|(uuid, _)| uuid.to_string()).collect();
    let mut by_id: HashMap<String, WireRecord> = HashMap::new();
    let mut empty_slot = 0u32;
    for rec in records {
        let id = if rec.uuid.is_empty() {
            empty_slot += 1;
            format!("{EMPTY_ID_SLOT_PREFIX}{empty_slot}")
        } else {
            rec.uuid.clone()
        };
        match by_id.entry(id) {
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(rec);
            }
            std::collections::hash_map::Entry::Occupied(mut o) => {
                if hlc_key(&rec.hlc) > hlc_key(&o.get().hlc) {
                    o.insert(rec);
                }
            }
        }
    }
    let mut result: Vec<(String, WireRecord)> = Vec::new();
    for (id, rec) in by_id {
        let uuid = if id.starts_with(EMPTY_ID_SLOT_PREFIX) {
            let u = unique_uuid(&rec, ns, &taken, entropy);
            taken.insert(u.clone());
            u
        } else {
            id
        };
        result.push((uuid, rec));
    }
    let mut out: Vec<(String, WireRecord)> = Vec::new();
    let mut occupied: HashMap<(i64, String), BTreeSet<u64>> = HashMap::new();
    let mut holders: HashMap<(i64, u64, String), HashSet<String>> = HashMap::new();
    for (u, r) in existing {
        let (w, c, node) = ord_key(r);
        occupied.entry((w, node.to_string())).or_default().insert(c);
        holders
            .entry((w, c, node.to_string()))
            .or_default()
            .insert(u.to_string());
    }
    result.sort_by(|a, b| {
        let (aw, ac, an) = hlc_key(&a.1.hlc);
        let (bw, bc, bn) = hlc_key(&b.1.hlc);
        (aw, ac, an, a.0.as_str()).cmp(&(bw, bc, bn, b.0.as_str()))
    });
    for (uuid, mut rec) in result {
        let (wall, counter, node) = hlc_key(&rec.hlc);
        let node_owned = node.to_string();
        let bucket = (wall, node_owned.clone());
        let mut bumped = counter;
        while let Some(&c) = occupied.get(&bucket).and_then(|s| s.range(bumped..).next()) {
            let held_by_other = holders
                .get(&(wall, c, node_owned.clone()))
                .is_some_and(|us| us.iter().any(|u| u != &uuid));
            if !held_by_other {
                break;
            }
            match c.checked_add(1) {
                Some(next) => bumped = next,
                None => {
                    eprintln!(
                        "[aegis-sync-server] WARN cannot total-order record {uuid} in ns {ns:?}: \
                         the HLC counter space is exhausted at u64::MAX"
                    );
                    break;
                }
            }
        }
        if bumped != counter {
            eprintln!(
                "[aegis-sync-server] WARN HLC tie on (wall={wall}, node={node}) for record \
                 {uuid} in ns {ns:?}: reserved ordering counter {counter} -> {bumped} in `ord` \
                 to keep last-writer-wins total (`hlc` left untouched — it is AEAD-bound)"
            );
            rec.ord = Some(json!({
                "wall_ms": wall,
                "counter": bumped,
                "node": node,
            }));
        }
        occupied.entry(bucket).or_default().insert(bumped);
        holders
            .entry((wall, bumped, node_owned))
            .or_default()
            .insert(uuid.clone());
        out.push((uuid, rec));
    }
    out
}

pub fn reject_client_poisoning_stamps(records: Vec<WireRecord>, now_ms: i64) -> Vec<WireRecord> {
    records
        .into_iter()
        .filter(|rec| {
            let wall = rec.hlc.get("wall_ms").and_then(Value::as_i64).unwrap_or(0);
            if wall > now_ms.saturating_add(MAX_FUTURE_SKEW_MS) {
                eprintln!(
                    "[aegis-sync-server] WARN rejected record {}: wall_ms {} is more than \
                     {}ms ahead of server time — refusing rather than clamping, because \
                     `wall_ms` is AEAD-bound",
                    rec.uuid, wall, MAX_FUTURE_SKEW_MS
                );
                return false;
            }
            let counter = rec.hlc.get("counter").and_then(Value::as_u64).unwrap_or(0);
            if counter > u32::MAX as u64 {
                eprintln!(
                    "[aegis-sync-server] WARN rejected record {}: counter {counter} exceeds \
                     u32::MAX — no client could deserialize it, so storing it would make this \
                     uuid permanently unopenable",
                    rec.uuid
                );
                return false;
            }
            true
        })
        .collect()
}

const EMPTY_ID_SLOT_PREFIX: &str = "\u{0}empty:";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::Entropy;
    use crate::wire::{hlc_key, ord_key, WireRecord};
    use serde_json::json;
    use std::collections::HashSet;

    struct Counting(u8);
    impl Entropy for Counting {
        fn fill(&mut self, buf: &mut [u8]) {
            for b in buf {
                *b = self.0;
                self.0 = self.0.wrapping_add(1);
            }
        }
    }

    fn rec(uuid: &str, wall: i64, counter: u64, ct: &str) -> WireRecord {
        WireRecord {
            uuid: uuid.into(),
            hlc: json!({ "wall_ms": wall, "counter": counter, "node": "n" }),
            nonce: format!("nonce-{ct}"),
            ct: ct.into(),
            ..WireRecord::default()
        }
    }

    #[test]
    fn unique_uuid_uses_the_injected_entropy_only_on_a_collision() {
        let r = rec("", 1, 0, "same");
        let base = unique_uuid(&r, "ns", &HashSet::new(), &mut Counting(0));
        assert_eq!(base, content_digest(&["ns", &r.nonce, &r.ct, "0"]));
        let taken: HashSet<String> = [base.clone()].into();
        let a = unique_uuid(&r, "ns", &taken, &mut Counting(0));
        let b = unique_uuid(&r, "ns", &taken, &mut Counting(0));
        assert_eq!(a, b, "same entropy, same id");
        assert_ne!(a, base);
        assert_ne!(a, unique_uuid(&r, "ns", &taken, &mut Counting(100)));
        assert_eq!(
            unique_uuid(&rec("given", 1, 0, "x"), "ns", &taken, &mut Counting(0)),
            "given"
        );
    }

    #[test]
    fn canonicalize_body_breaks_ties_against_existing_records_in_ord() {
        let stored = rec("old", 700, 4, "old");
        let out = canonicalize_body(
            vec![rec("new", 700, 4, "new"), rec("", 1, 0, "e")],
            "ns",
            [("old", &stored)].into_iter(),
            &mut Counting(0),
        );
        assert_eq!(out.len(), 2);
        let new = &out.iter().find(|(u, _)| u == "new").unwrap().1;
        assert_eq!(ord_key(new).1, 5);
        assert_eq!(hlc_key(&new.hlc), (700, 4, "n"));
        assert!(out.iter().all(|(u, _)| !u.is_empty()));
    }

    #[test]
    fn poisoning_stamps_are_rejected() {
        let now = 1_000_000;
        let skew = crate::auth::MAX_FUTURE_SKEW_MS;
        let future = rec("f", now + skew + 1, 0, "x");
        let edge = rec("e", now + skew, u32::MAX as u64, "x");
        let wide = rec("w", now, u32::MAX as u64 + 1, "x");
        let kept = reject_client_poisoning_stamps(vec![future, edge, wide], now);
        assert_eq!(
            kept.iter().map(|r| r.uuid.as_str()).collect::<Vec<_>>(),
            ["e"]
        );
    }
}
