use std::collections::BTreeSet;
use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::auth::{canonical, AuthToken, RequestBinding, MAX_TTL_MS};
use crate::devices::AccountFacts;
use crate::wire::WireRecord;

pub const NOW_MS: i64 = 1_800_000_000_000;

pub const ACCOUNT_SEEDS: &[(&str, u8)] = &[("A", 0xa1), ("B", 0xb2)];
pub const DEVICE_SEEDS: &[(&str, u8)] = &[("D1", 0x11), ("D2", 0x12), ("D3", 0x13), ("D4", 0x14)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Native,
    Mesh,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vector {
    pub name: String,
    #[serde(default)]
    pub native_only: Option<String>,
    #[serde(default)]
    pub mesh_only: Option<String>,
    #[serde(default)]
    pub given: Given,
    pub request: Req,
    pub expect: Expect,
    #[serde(default)]
    pub then: Vec<Step>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Given {
    #[serde(default)]
    pub accounts: Vec<(String, AccountFacts)>,
    #[serde(default)]
    pub records: Vec<(String, String, WireRecord)>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Req {
    pub method: String,
    pub path: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: Option<Value>,
}

impl Req {
    pub fn body_bytes(&self) -> Vec<u8> {
        self.body
            .as_ref()
            .map(|b| serde_json::to_vec(b).expect("a JSON value serializes"))
            .unwrap_or_default()
    }

    pub fn split_path(&self) -> (&str, &str) {
        self.path.split_once('?').unwrap_or((&self.path, ""))
    }

    pub fn binding<'a>(&'a self, body: &'a [u8]) -> RequestBinding<'a> {
        let (path, query) = self.split_path();
        RequestBinding {
            method: &self.method,
            path,
            query,
            body,
        }
    }

    fn sign(&mut self) {
        let body = self.body_bytes();
        let mut headers = std::mem::take(&mut self.headers);
        for (_, value) in &mut headers {
            *value = expand_auth(value, &self.binding(&body));
        }
        self.headers = headers;
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub status: u16,
    #[serde(default)]
    pub body: Option<Value>,
    #[serde(default)]
    pub body_subset: Option<Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub request: Req,
    pub expect: Expect,
}

impl Vector {
    pub fn runs_on(&self, host: Host) -> bool {
        match host {
            Host::Native => self.mesh_only.is_none(),
            Host::Mesh => self.native_only.is_none(),
        }
    }

    pub fn steps(&self) -> impl Iterator<Item = (&Req, &Expect)> {
        std::iter::once((&self.request, &self.expect))
            .chain(self.then.iter().map(|s| (&s.request, &s.expect)))
    }
}

pub fn check(expect: &Expect, status: u16, body: Option<&Value>) -> Result<(), String> {
    if status != expect.status {
        return Err(format!(
            "status {status}, expected {} (body: {})",
            expect.status,
            body.map_or("<none>".into(), Value::to_string)
        ));
    }
    if let Some(want) = &expect.body {
        if body != Some(want) {
            return Err(format!(
                "body {}, expected exactly {want}",
                body.map_or("<none>".into(), Value::to_string)
            ));
        }
    }
    if let Some(want) = &expect.body_subset {
        if !body.is_some_and(|b| subset(want, b)) {
            return Err(format!(
                "body {}, expected a superset of {want}",
                body.map_or("<none>".into(), Value::to_string)
            ));
        }
    }
    Ok(())
}

pub fn subset(want: &Value, actual: &Value) -> bool {
    match (want, actual) {
        (Value::Object(w), Value::Object(a)) => w
            .iter()
            .all(|(k, wv)| a.get(k).is_some_and(|av| subset(wv, av))),
        (Value::Array(w), Value::Array(a)) => {
            if w.len() != a.len() {
                return false;
            }
            let mut used = vec![false; a.len()];
            w.iter().all(|wv| {
                let hit = a
                    .iter()
                    .enumerate()
                    .find(|(i, av)| !used[*i] && subset(wv, av))
                    .map(|(i, _)| i);
                match hit {
                    Some(i) => {
                        used[i] = true;
                        true
                    }
                    None => false,
                }
            })
        }
        _ => want == actual,
    }
}

pub fn load_all(dir: impl AsRef<Path>) -> Vec<Vector> {
    let dir = dir.as_ref();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    let mut names = BTreeSet::new();
    for file in files {
        let group = file
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("utf-8 file name")
            .to_string();
        let text = std::fs::read_to_string(&file)
            .unwrap_or_else(|e| panic!("read {}: {e}", file.display()));
        let raw: Vec<Value> = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{}: not a JSON array of vectors: {e}", file.display()));
        for v in raw {
            let label = v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("<unnamed>")
                .to_string();
            let mut vector: Vector = serde_json::from_value(expand(v))
                .unwrap_or_else(|e| panic!("{}: vector {label}: {e}", file.display()));
            vector.request.sign();
            for step in &mut vector.then {
                step.request.sign();
            }
            assert!(
                vector.name.starts_with(&format!("{group}_")),
                "{}: vector {} must be named {group}_*",
                file.display(),
                vector.name
            );
            assert!(
                names.insert(vector.name.clone()),
                "duplicate vector name {}",
                vector.name
            );
            assert!(
                vector.native_only.is_none() || vector.mesh_only.is_none(),
                "{}: native_only and mesh_only together run nowhere",
                vector.name
            );
            for reason in [&vector.native_only, &vector.mesh_only]
                .into_iter()
                .flatten()
            {
                assert!(
                    !reason.trim().is_empty(),
                    "{}: a host mark needs a reason",
                    vector.name
                );
            }
            out.push(vector);
        }
    }
    out
}

pub fn expand(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(expand_str(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(expand).collect()),
        Value::Object(m) if m.contains_key("$repeat") => {
            let n = m["$repeat"].as_u64().expect("$repeat takes a count") as usize;
            assert!(
                m.len() == 2 && m.contains_key("item"),
                "$repeat takes exactly a count and an `item`"
            );
            let item = expand(m["item"].clone());
            Value::Array(vec![item; n])
        }
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (expand_str(&k), expand(v)))
                .collect::<Map<_, _>>(),
        ),
        other => other,
    }
}

fn expand_str(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("{{") {
        let end = rest[start..]
            .find("}}")
            .unwrap_or_else(|| panic!("unterminated template in {s:?}"))
            + start;
        out.push_str(&rest[..start]);
        out.push_str(&template(&rest[start + 2..end]));
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

fn template(inner: &str) -> String {
    let parts: Vec<&str> = inner.split(':').collect();
    match parts.as_slice() {
        ["acct", a] => account_id(a),
        ["dev", d] => device_id(d),
        ["regsig", a, d] => register_sig(a, d),
        ["auth", ..] => format!("{{{{{inner}}}}}"),
        ["repeat", s, n] => s.repeat(n.parse().expect("repeat count")),
        _ => panic!("unknown template {{{{{inner}}}}}"),
    }
}

fn expand_auth(s: &str, req: &RequestBinding) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("{{auth:") {
        let end = rest[start..]
            .find("}}")
            .unwrap_or_else(|| panic!("unterminated template in {s:?}"))
            + start;
        out.push_str(&rest[..start]);
        let parts: Vec<&str> = rest[start + 2..end].split(':').collect();
        out.push_str(&match parts.as_slice() {
            ["auth", a, d, nonce] => auth_header(a, d, nonce, Tamper::None, req),
            ["auth", a, d, nonce, m] => {
                let tamper = match *m {
                    "expired" => Tamper::Expired,
                    "bad_sig" => Tamper::BadSig,
                    "upper_device" => Tamper::UpperDevice,
                    "other_request" => Tamper::OtherRequest,
                    other => panic!("unknown auth modifier {other:?}"),
                };
                auth_header(a, d, nonce, tamper, req)
            }
            _ => panic!("bad auth template in {s:?}"),
        });
        rest = &rest[end + 2..];
    }
    out.push_str(rest);
    out
}

fn seed(table: &[(&str, u8)], name: &str) -> SigningKey {
    let (_, b) = table
        .iter()
        .find(|(n, _)| *n == name)
        .unwrap_or_else(|| panic!("no test key named {name:?}"));
    SigningKey::from_bytes(&[*b; 32])
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn account_key(name: &str) -> SigningKey {
    seed(ACCOUNT_SEEDS, name)
}

pub fn device_key(name: &str) -> SigningKey {
    seed(DEVICE_SEEDS, name)
}

pub fn account_id(name: &str) -> String {
    hex(&account_key(name).verifying_key().to_bytes())
}

pub fn device_id(name: &str) -> String {
    hex(&device_key(name).verifying_key().to_bytes())
}

pub fn register_sig(account: &str, device: &str) -> String {
    let msg = format!(
        "aegis-register-v1\n{}\n{}",
        account_id(account),
        device_id(device)
    );
    hex(&account_key(account).sign(msg.as_bytes()).to_bytes())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tamper {
    None,
    Expired,
    BadSig,
    UpperDevice,
    OtherRequest,
}

pub fn auth_header(
    account: &str,
    device: &str,
    nonce: &str,
    tamper: Tamper,
    req: &RequestBinding,
) -> String {
    let key = device_key(device);
    let account_id = account_id(account);
    let (issued_ms, expires_ms) = match tamper {
        Tamper::Expired => (NOW_MS - MAX_TTL_MS, NOW_MS - 1),
        _ => (NOW_MS, NOW_MS + MAX_TTL_MS),
    };
    let mut device_id = hex(&key.verifying_key().to_bytes());
    if tamper == Tamper::UpperDevice {
        device_id = device_id.to_uppercase();
    }
    let token = AuthToken {
        account_id: account_id.clone(),
        device_id,
        issued_ms,
        expires_ms,
        nonce: nonce.to_string(),
    };
    let other_body = [req.body, b" "].concat();
    let signed_for = match tamper {
        Tamper::OtherRequest => RequestBinding {
            body: &other_body,
            ..*req
        },
        _ => *req,
    };
    let mut sig = key.sign(&canonical(&token, &signed_for)).to_bytes();
    if tamper == Tamper::BadSig {
        sig[0] ^= 1;
    }
    let token_hex = hex(&serde_json::to_vec(&token).expect("token serializes"));
    format!("AegisSig {account_id}.{token_hex}.{}", hex(&sig))
}
