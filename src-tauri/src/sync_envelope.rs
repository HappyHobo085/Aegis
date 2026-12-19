// Design notes: src-tauri/DESIGN-NOTES.md § src/sync_envelope.rs
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hlc {
    pub wall_ms: i64,
    pub counter: u32,
    pub node: String,
}

impl Hlc {
    pub fn zero(node: &str) -> Self {
        Hlc {
            wall_ms: 0,
            counter: 0,
            node: node.to_string(),
        }
    }
    fn key(&self) -> (i64, u32, &str) {
        (self.wall_ms, self.counter, self.node.as_str())
    }
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.node.len());
        out.extend_from_slice(&self.wall_ms.to_be_bytes());
        out.extend_from_slice(&self.counter.to_be_bytes());
        out.extend_from_slice(self.node.as_bytes());
        out
    }
}

impl Ord for Hlc {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.key().cmp(&o.key())
    }
}
impl PartialOrd for Hlc {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

pub fn from_value(v: &serde_json::Value) -> Option<Hlc> {
    serde_json::from_value(v.get("hlc")?.clone()).ok()
}

static CLOCK: OnceLock<Mutex<(i64, u32)>> = OnceLock::new();
fn clock() -> &'static Mutex<(i64, u32)> {
    CLOCK.get_or_init(|| Mutex::new((0, 0)))
}

fn bump(wall: i64, counter: u32) -> (i64, u32) {
    match counter.checked_add(1) {
        Some(c) => (wall, c),
        None => (wall.saturating_add(1), 0),
    }
}

fn next_tick(prev: (i64, u32), now_ms: i64) -> (i64, u32) {
    if now_ms > prev.0 {
        (now_ms, 0)
    } else {
        bump(prev.0, prev.1)
    }
}

pub(crate) const MAX_REMOTE_SKEW_MS: i64 = 60_000;

fn next_observe(local: (i64, u32), now_ms: i64, remote: (i64, u32)) -> (i64, u32) {
    let remote = (
        remote.0.min(now_ms.saturating_add(MAX_REMOTE_SKEW_MS)),
        remote.1,
    );
    let max_wall = now_ms.max(local.0).max(remote.0);
    let counter = if max_wall == local.0 && max_wall == remote.0 {
        Some(local.1.max(remote.1))
    } else if max_wall == local.0 {
        Some(local.1)
    } else if max_wall == remote.0 {
        Some(remote.1)
    } else {
        None
    };
    match counter {
        Some(c) => bump(max_wall, c),
        None => (max_wall, 0),
    }
}

pub fn tick(node: &str, now_ms: i64) -> Hlc {
    let mut g = clock().lock().unwrap_or_else(|e| e.into_inner());
    *g = next_tick(*g, now_ms);
    Hlc {
        wall_ms: g.0,
        counter: g.1,
        node: node.to_string(),
    }
}

pub fn observe(node: &str, now_ms: i64, remote: &Hlc) -> Hlc {
    let mut g = clock().lock().unwrap_or_else(|e| e.into_inner());
    *g = next_observe(*g, now_ms, (remote.wall_ms, remote.counter));
    Hlc {
        wall_ms: g.0,
        counter: g.1,
        node: node.to_string(),
    }
}

pub fn within_remote_skew(wall_ms: i64, now_ms: i64) -> bool {
    let local = clock().lock().unwrap_or_else(|e| e.into_inner()).0;
    within_remote_skew_from(wall_ms, now_ms, local)
}

pub(crate) fn within_remote_skew_from(wall_ms: i64, now_ms: i64, local_wall_ms: i64) -> bool {
    let base = now_ms.max(local_wall_ms.min(now_ms.saturating_add(MAX_REMOTE_SKEW_MS)));
    wall_ms <= base.saturating_add(MAX_REMOTE_SKEW_MS)
}

pub fn ord_is_adoptable(ord: &serde_json::Value, now_ms: i64) -> bool {
    match serde_json::from_value::<Hlc>(ord.clone()) {
        Ok(h) => h.wall_ms <= now_ms.saturating_add(MAX_REMOTE_SKEW_MS),
        Err(_) => false,
    }
}

pub fn max_hlc(records: &[serde_json::Value]) -> Option<(i64, u32)> {
    records
        .iter()
        .filter_map(from_value)
        .map(|h| (h.wall_ms, h.counter))
        .max()
}

pub(crate) fn merge_clock(cur: (i64, u32), floor: (i64, u32)) -> (i64, u32) {
    if floor > cur {
        floor
    } else {
        cur
    }
}

pub fn seed_clock(max: (i64, u32)) {
    let mut g = clock().lock().unwrap_or_else(|e| e.into_inner());
    *g = merge_clock(*g, max);
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_remote_skew_window_follows_the_local_clock_but_cannot_be_ratcheted() {
        let now = 1_000_000_000i64;
        let w = MAX_REMOTE_SKEW_MS;
        assert!(within_remote_skew_from(now + w, now, 0));
        assert!(!within_remote_skew_from(now + w + 1, now, 0));
        assert!(within_remote_skew_from(now + w + 10, now, now + w));
        assert!(within_remote_skew_from(now + 2 * w, now, i64::MAX));
        assert!(!within_remote_skew_from(now + 2 * w + 1, now, i64::MAX));
        assert!(!within_remote_skew_from(
            now + 365 * 24 * 3_600_000,
            now,
            i64::MAX
        ));
    }
    use super::*;

    #[test]
    fn a_far_future_remote_stamp_cannot_poison_the_clock() {
        let now = 1_000i64;
        let (wall, counter) = next_observe((now, 0), now, (i64::MAX, 7));
        assert!(
            wall <= now + MAX_REMOTE_SKEW_MS,
            "clock adopted an absurd remote wall: {wall}"
        );
        assert!(wall < i64::MAX);
        assert!(counter > 0, "counter should still advance past the remote");
    }

    #[test]
    fn a_clamped_clock_recovers_once_real_time_passes_it() {
        let start = 1_000i64;
        let clamped = now_future_bound(start);
        let (poisoned_wall, poisoned_counter) = (clamped, 3u32);
        let later = start + 600_000;
        let (wall, _) = next_observe((poisoned_wall, poisoned_counter), later, (0, 0));
        assert!(
            wall > poisoned_wall,
            "clock must escape the clamp on its own once real time passes it"
        );
        assert!(wall <= later, "clock must not run ahead of real time");
    }

    #[test]
    fn an_in_window_remote_stamp_still_advances_the_clock() {
        let now = 1_000i64;
        let (wall, counter) = next_observe((now, 0), now, (now + 30_000, 4));
        assert_eq!(wall, now + 30_000, "an in-window stamp must be adopted");
        assert_eq!(counter, 5, "counter must be remote.counter + 1");
    }

    #[test]
    fn a_past_remote_stamp_does_not_move_the_clock_backwards() {
        let now = 1_000i64;
        let (wall, counter) = next_observe((now, 5), now, (1, 9));
        assert_eq!(wall, now, "the clock must never regress");
        assert_eq!(counter, 6, "counter must still advance past the remote");
    }

    fn now_future_bound(now: i64) -> i64 {
        now.saturating_add(MAX_REMOTE_SKEW_MS)
    }

    #[test]
    fn a_remote_counter_at_the_u32_ceiling_cannot_regress_the_clock() {
        let now = 1_000i64;
        let (wall, counter) = next_observe((now, 7), now, (now, u32::MAX));
        let produced = Hlc {
            wall_ms: wall,
            counter,
            node: "local".into(),
        };
        let hostile = Hlc {
            wall_ms: now,
            counter: u32::MAX,
            node: "evil".into(),
        };
        let local = Hlc {
            wall_ms: now,
            counter: 7,
            node: "local".into(),
        };
        assert!(
            produced > hostile,
            "the observed stamp must still dominate the remote one, but it is {produced:?} \
             vs {hostile:?} — the counter overflowed and the clock went backwards"
        );
        assert!(
            produced > local,
            "the observed stamp must still dominate the prior local state, but it is \
             {produced:?} vs {local:?}"
        );
    }

    #[test]
    fn a_local_tick_at_the_u32_ceiling_still_advances() {
        let parked = (1_000i64, u32::MAX);
        let (wall, counter) = next_tick(parked, 1_000);
        let produced = (wall, counter);
        assert!(
            produced > parked,
            "a local tick must be strictly greater than the prior state, but it produced \
             {produced:?} from {parked:?} — the counter overflowed"
        );
    }

    #[test]
    fn the_counter_resumes_growing_after_a_carry() {
        let (w1, c1) = next_tick((1_000, u32::MAX), 1_000);
        let (w2, c2) = next_tick((w1, c1), 1_000);
        assert_eq!(
            (w2, c2),
            (w1, 1),
            "the counter must resume from 0 on the carried wall"
        );
        assert!((w2, c2) > (w1, c1));
    }

    #[test]
    fn seeding_never_moves_the_clock_backwards() {
        assert_eq!(
            merge_clock((5_000, 9), (9_000, 1)),
            (9_000, 1),
            "a higher floor wins"
        );
        assert_eq!(
            merge_clock((9_000, 1), (5_000, 9)),
            (9_000, 1),
            "a lower floor must leave the clock exactly where it is — an HLC that moves backwards \
             breaks the monotonicity every stamp in this module relies on"
        );
        assert_eq!(
            merge_clock((5_000, 9), (5_000, 9)),
            (5_000, 9),
            "an equal floor is a no-op"
        );
    }

    #[test]
    fn max_hlc_skips_unreadable_stamps_without_aborting() {
        let recs = vec![
            serde_json::json!({ "hlc": { "wall_ms": 9_000i64, "counter": 1u32, "node": "a" } }),
            serde_json::json!({ "hlc": { "wall_ms": 1_000i64, "counter": (u32::MAX as u64) + 1, "node": "b" } }),
            serde_json::json!({ "hlc": { "wall_ms": 7_000i64, "counter": 2u32, "node": "c" } }),
        ];
        assert_eq!(
            max_hlc(&recs),
            Some((9_000, 1)),
            "the widest counter here is the one we CANNOT read; the two readable stamps must \
             still produce a maximum, and the unreadable one must not win"
        );
        assert_eq!(max_hlc(&[]), None, "no records, no stamps");
        assert_eq!(
            max_hlc(&[serde_json::json!({ "url": "https://x.test/" })]),
            None,
            "a record with no `hlc` at all contributes nothing"
        );
    }

    #[test]
    fn ordering_is_wall_then_counter_then_node() {
        let a = Hlc {
            wall_ms: 10,
            counter: 0,
            node: "a".into(),
        };
        let b = Hlc {
            wall_ms: 10,
            counter: 1,
            node: "a".into(),
        };
        let c = Hlc {
            wall_ms: 11,
            counter: 0,
            node: "a".into(),
        };
        let d = Hlc {
            wall_ms: 10,
            counter: 0,
            node: "b".into(),
        };
        assert!(a < b && b < c);
        assert!(a < d);
        assert!(d < b);
    }

    #[test]
    fn next_tick_is_strictly_monotonic_even_if_wall_stalls_or_regresses() {
        let s0 = (1000, 0);
        let s1 = next_tick(s0, 1000);
        let s2 = next_tick(s1, 999);
        let s3 = next_tick(s2, 2000);
        assert_eq!(s1, (1000, 1));
        assert_eq!(s2, (1000, 2));
        assert_eq!(s3, (2000, 0));
        assert!(s0 < s1 && s1 < s2 && s2 < s3);
    }

    #[test]
    fn next_observe_dominates_both_local_and_remote() {
        assert_eq!(next_observe((5_000, 3), 5_000, (9_999, 7)), (9_999, 8));
        assert_eq!(next_observe((10, 4), 10, (10, 9)), (10, 10));
        assert_eq!(next_observe((10, 4), 50, (20, 9)), (50, 0));
        assert_eq!(next_observe((100, 2), 50, (20, 9)), (100, 3));
    }

    #[test]
    fn bytes_is_deterministic_and_order_consistent() {
        let h = Hlc {
            wall_ms: 0x0102_0304_0506_0708,
            counter: 0x0900_000A,
            node: "xy".into(),
        };
        let b = h.bytes();
        assert_eq!(&b[0..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&b[8..12], &[0x09, 0x00, 0x00, 0x0A]);
        assert_eq!(&b[12..], b"xy");
        assert_eq!(h.bytes(), h.clone().bytes());
    }

    #[test]
    fn from_value_reads_the_hlc_field() {
        let rec = serde_json::json!({ "hlc": { "wall_ms": 3, "counter": 1, "node": "z" } });
        let h = from_value(&rec).unwrap();
        assert_eq!(
            h,
            Hlc {
                wall_ms: 3,
                counter: 1,
                node: "z".into()
            }
        );
        assert!(from_value(&serde_json::json!({})).is_none());
    }
}
