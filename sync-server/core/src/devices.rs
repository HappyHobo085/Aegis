use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceFacts {
    pub device_id: String,
    pub label: String,
    pub registered_ms: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountFacts {
    pub devices: Vec<DeviceFacts>,
    pub pending: BTreeSet<String>,
    pub approved: BTreeMap<String, i64>,
    pub revoked: BTreeSet<String>,
    pub labels: Vec<LabelFact>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovedFact {
    pub device_id: String,
    pub approved_ms: i64,
}

impl AccountFacts {
    pub fn approve(&mut self, fact: ApprovedFact) {
        let at = self
            .approved
            .entry(fact.device_id)
            .or_insert(fact.approved_ms);
        *at = (*at).min(fact.approved_ms);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelFact {
    pub device_id: String,
    pub label: String,
    pub at_ms: i64,
}

pub fn label<'a>(f: &'a AccountFacts, id: &str) -> Option<&'a str> {
    f.labels
        .iter()
        .filter(|l| l.device_id == id)
        .max_by_key(|l| (l.at_ms, l.label.as_str()))
        .map(|l| l.label.as_str())
        .or_else(|| {
            f.devices
                .iter()
                .find(|d| d.device_id == id)
                .map(|d| d.label.as_str())
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceRefusal {
    NotOwner,
    LastDevice,
}

impl DeviceRefusal {
    pub fn status(self) -> u16 {
        match self {
            DeviceRefusal::NotOwner => 403,
            DeviceRefusal::LastDevice => 409,
        }
    }
}

pub fn asked_to_join(f: &AccountFacts, id: &str) -> bool {
    f.pending.contains(id) || f.devices.iter().any(|d| d.device_id == id && d.joined)
}

pub fn is_pending(f: &AccountFacts, id: &str) -> bool {
    asked_to_join(f, id) && !f.approved.contains_key(id) && !f.revoked.contains(id)
}

fn members(f: &AccountFacts) -> impl Iterator<Item = &DeviceFacts> {
    f.devices
        .iter()
        .filter(|d| !f.revoked.contains(&d.device_id) && !is_pending(f, &d.device_id))
}

pub fn is_member(f: &AccountFacts, id: &str) -> bool {
    f.devices.iter().any(|d| d.device_id == id) && !f.revoked.contains(id) && !is_pending(f, id)
}

pub fn owner(f: &AccountFacts) -> Option<&str> {
    members(f)
        .min_by_key(|d| {
            let id = d.device_id.as_str();
            let joiner = asked_to_join(f, id);
            let since = if joiner {
                f.approved.get(id).copied().unwrap_or(i64::MAX)
            } else {
                d.registered_ms
            };
            (joiner, since, id)
        })
        .map(|d| d.device_id.as_str())
}

pub fn may_remove(f: &AccountFacts, actor: &str, target: &str) -> Result<(), DeviceRefusal> {
    if !is_member(f, actor) {
        return Err(DeviceRefusal::NotOwner);
    }
    if target != actor && owner(f) != Some(actor) {
        return Err(DeviceRefusal::NotOwner);
    }
    if is_pending(f, target) {
        return Ok(());
    }
    let ids: BTreeSet<&str> = members(f).map(|d| d.device_id.as_str()).collect();
    if ids.len() <= 1 && ids.contains(target) {
        return Err(DeviceRefusal::LastDevice);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn dev(id: &str, registered_ms: i64) -> DeviceFacts {
        DeviceFacts {
            device_id: id.into(),
            label: format!("label {id}"),
            registered_ms,
            joined: false,
        }
    }
    fn joiner(id: &str, registered_ms: i64) -> DeviceFacts {
        DeviceFacts {
            joined: true,
            ..dev(id, registered_ms)
        }
    }
    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }
    fn approved(ids: &[(&str, i64)]) -> BTreeMap<String, i64> {
        ids.iter().map(|(id, ms)| (id.to_string(), *ms)).collect()
    }
    fn facts(devices: Vec<DeviceFacts>) -> AccountFacts {
        AccountFacts {
            devices,
            ..AccountFacts::default()
        }
    }

    #[test]
    fn owner_is_earliest_registered() {
        let f = facts(vec![dev("b", 300), dev("a", 200), dev("c", 100)]);
        assert_eq!(owner(&f), Some("c"));
        assert_eq!(owner(&AccountFacts::default()), None);
    }

    #[test]
    fn owner_skips_revoked() {
        let mut f = facts(vec![dev("first", 1), dev("second", 2)]);
        f.revoked = set(&["first"]);
        assert_eq!(owner(&f), Some("second"));
        f.revoked = set(&["first", "second"]);
        assert_eq!(owner(&f), None);
    }

    #[test]
    fn owner_tie_breaks_by_id() {
        let f = facts(vec![dev("zz", 5), dev("aa", 5), dev("mm", 5)]);
        assert_eq!(owner(&f), Some("aa"));
    }

    #[test]
    fn owner_handoff_after_self_removal() {
        let mut f = facts(vec![dev("owner", 1), dev("waiting", 2), dev("member", 3)]);
        f.pending = set(&["waiting", "member"]);
        f.approved = approved(&[("member", 4)]);
        assert_eq!(owner(&f), Some("owner"));
        assert_eq!(may_remove(&f, "owner", "owner"), Ok(()));
        f.revoked.insert("owner".into());
        assert_eq!(
            owner(&f),
            Some("member"),
            "the pending device must not inherit"
        );
    }

    #[test]
    fn pending_until_approved() {
        let mut f = facts(vec![dev("owner", 1), dev("new", 2)]);
        f.pending = set(&["new"]);
        assert!(is_pending(&f, "new"));
        assert!(!is_pending(&f, "owner"));
        assert!(!is_pending(&f, "stranger"));
        f.approved = approved(&[("new", 3)]);
        assert!(!is_pending(&f, "new"), "approval ends pending");
        f.approved.clear();
        f.revoked = set(&["new"]);
        assert!(
            !is_pending(&f, "new"),
            "a rejection (revocation) ends pending"
        );
    }

    #[test]
    fn may_remove_last_device_is_409() {
        let f = facts(vec![dev("only", 1)]);
        let err = may_remove(&f, "only", "only").unwrap_err();
        assert_eq!(err, DeviceRefusal::LastDevice);
        assert_eq!(err.status(), 409);
        let mut f = facts(vec![dev("only", 1), dev("asking", 2), dev("gone", 0)]);
        f.pending = set(&["asking"]);
        f.revoked = set(&["gone"]);
        assert_eq!(
            may_remove(&f, "only", "only"),
            Err(DeviceRefusal::LastDevice)
        );
        assert_eq!(may_remove(&f, "only", "asking"), Ok(()));
    }

    #[test]
    fn may_remove_other_requires_owner() {
        let mut f = facts(vec![dev("owner", 1), dev("other", 2), dev("third", 3)]);
        f.approved = approved(&[("other", 4), ("third", 5)]);
        let err = may_remove(&f, "other", "third").unwrap_err();
        assert_eq!(err, DeviceRefusal::NotOwner);
        assert_eq!(err.status(), 403);
        assert_eq!(
            may_remove(&f, "other", "owner"),
            Err(DeviceRefusal::NotOwner)
        );
        assert_eq!(may_remove(&f, "owner", "third"), Ok(()));
        assert_eq!(
            may_remove(&f, "other", "other"),
            Ok(()),
            "signing yourself out is allowed"
        );
    }

    #[test]
    fn owner_ranks_a_never_pending_device_before_an_earlier_joiner() {
        let mut f = facts(vec![dev("creator", 2_000), dev("joiner", 1_000)]);
        f.pending = set(&["joiner"]);
        f.approved = approved(&[("joiner", 1_500)]);
        assert_eq!(owner(&f), Some("creator"));
        f.devices.push(dev("later", 3_000));
        f.devices.push(dev("same", 1_000));
        f.pending = set(&["joiner", "later", "same"]);
        f.approved = approved(&[("joiner", 5_000), ("later", 4_000), ("same", 4_000)]);
        f.revoked = set(&["creator"]);
        assert_eq!(owner(&f), Some("later"), "4_000 ties; `later` < `same`");
    }

    #[test]
    fn owner_stays_put_after_a_later_approval() {
        let mut f = facts(vec![dev("d1", 1), dev("d2", 10), dev("d3", 20)]);
        f.pending = set(&["d2", "d3"]);
        f.approve(ApprovedFact {
            device_id: "d3".into(),
            approved_ms: 30,
        });
        f.revoked = set(&["d1"]);
        assert_eq!(owner(&f), Some("d3"));
        f.approve(ApprovedFact {
            device_id: "d2".into(),
            approved_ms: 40,
        });
        assert!(is_member(&f, "d2"));
        assert_eq!(
            owner(&f),
            Some("d3"),
            "a later approval does not move the role"
        );
        assert_eq!(may_remove(&f, "d2", "d3"), Err(DeviceRefusal::NotOwner));
        assert_eq!(may_remove(&f, "d3", "d2"), Ok(()));
    }

    #[test]
    fn approve_keeps_the_earliest_approval() {
        let fact = |ms| ApprovedFact {
            device_id: "j".into(),
            approved_ms: ms,
        };
        let mut a = AccountFacts::default();
        a.approve(fact(50));
        a.approve(fact(20));
        a.approve(fact(70));
        let mut b = AccountFacts::default();
        b.approve(fact(70));
        b.approve(fact(20));
        b.approve(fact(50));
        assert_eq!(a.approved, approved(&[("j", 20)]));
        assert_eq!(a, b);
    }

    #[test]
    fn is_member_needs_registered_not_revoked_not_pending() {
        let mut f = facts(vec![dev("m", 1), dev("p", 2), dev("a", 3), dev("r", 4)]);
        f.pending = set(&["p", "a"]);
        f.approved = approved(&[("a", 5)]);
        f.revoked = set(&["r"]);
        assert!(is_member(&f, "m"));
        assert!(is_member(&f, "a"), "approved joiner");
        assert!(!is_member(&f, "p"), "still pending");
        assert!(!is_member(&f, "r"), "revoked");
        assert!(!is_member(&f, "stranger"), "never registered");
    }

    #[test]
    fn may_remove_refuses_an_actor_that_is_not_a_member() {
        let mut f = facts(vec![
            dev("owner", 1),
            dev("other", 2),
            dev("asking", 3),
            dev("gone", 4),
        ]);
        f.pending = set(&["asking"]);
        f.revoked = set(&["gone"]);
        for actor in ["asking", "gone", "stranger"] {
            assert_eq!(
                may_remove(&f, actor, actor),
                Err(DeviceRefusal::NotOwner),
                "{actor} removing itself"
            );
            assert_eq!(
                may_remove(&f, actor, "other"),
                Err(DeviceRefusal::NotOwner),
                "{actor} removing another"
            );
        }
        assert_eq!(may_remove(&f, "other", "other"), Ok(()));
    }

    #[test]
    fn label_is_the_newest_label_fact_else_the_registration_label() {
        let mut f = facts(vec![dev("a", 1)]);
        assert_eq!(label(&f, "a"), Some("label a"));
        assert_eq!(label(&f, "stranger"), None);
        let lf = |l: &str, at| LabelFact {
            device_id: "a".into(),
            label: l.into(),
            at_ms: at,
        };
        f.labels = vec![lf("new", 20), lf("old", 10)];
        assert_eq!(
            label(&f, "a"),
            Some("new"),
            "latest at_ms, whatever the order"
        );
        f.labels.push(lf("zz", 20));
        assert_eq!(
            label(&f, "a"),
            Some("zz"),
            "an at_ms tie picks the greatest label"
        );
    }

    #[test]
    fn a_joined_registration_is_pending_without_a_pending_set_entry() {
        let mut f = facts(vec![dev("a", 100), joiner("b", 50)]);
        assert!(f.pending.is_empty());
        assert!(asked_to_join(&f, "b"));
        assert!(is_pending(&f, "b"));
        assert!(!is_member(&f, "b"));
        assert_eq!(owner(&f), Some("a"));
        f.approve(ApprovedFact {
            device_id: "b".into(),
            approved_ms: 400,
        });
        assert!(!is_pending(&f, "b"));
        assert!(is_member(&f, "b"));
        assert_eq!(owner(&f), Some("a"));
    }

    #[test]
    fn the_legacy_pending_set_is_still_honoured() {
        let f = AccountFacts {
            devices: vec![dev("a", 100), dev("b", 200)],
            pending: set(&["b"]),
            ..AccountFacts::default()
        };
        assert!(asked_to_join(&f, "b"));
        assert!(is_pending(&f, "b"));
        assert!(!is_member(&f, "b"));
        assert!(!asked_to_join(&f, "a"));
    }

    #[test]
    fn joined_is_omitted_from_a_creators_json_and_defaults_to_false() {
        let creator = serde_json::to_string(&dev("a", 1)).unwrap();
        assert_eq!(
            creator,
            r#"{"device_id":"a","label":"label a","registered_ms":1}"#
        );
        let old: DeviceFacts = serde_json::from_str(&creator).unwrap();
        assert!(!old.joined);
        let j = serde_json::to_string(&joiner("b", 2)).unwrap();
        assert!(j.contains(r#""joined":true"#), "{j}");
    }
}
