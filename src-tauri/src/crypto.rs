// Design notes: src-tauri/DESIGN-NOTES.md § src/crypto.rs
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{Key as ChachaKey, KeyInit, XChaCha20Poly1305, XNonce};
use ed25519_dalek::SigningKey;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const HKDF_SALT: &[u8] = b"aegis-sync-v1";

#[derive(Zeroize, ZeroizeOnDrop, Clone)]
pub struct RootSecret(pub [u8; 32]);

pub fn generate_root() -> Result<RootSecret, String> {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
    Ok(RootSecret(b))
}

pub fn root_to_phrase(root: &RootSecret) -> Result<String, String> {
    bip39::Mnemonic::from_entropy(&root.0)
        .map(|m| m.to_string())
        .map_err(|e| e.to_string())
}

pub fn phrase_to_root(phrase: &str) -> Result<RootSecret, String> {
    let m = bip39::Mnemonic::parse(phrase.trim()).map_err(|e| e.to_string())?;
    let entropy = m.to_entropy();
    if entropy.len() != 32 {
        return Err("recovery phrase must be 24 words (256-bit)".into());
    }
    let mut b = [0u8; 32];
    b.copy_from_slice(&entropy);
    Ok(RootSecret(b))
}

fn expand(root: &[u8; 32], label: &[u8], out: &mut [u8]) {
    let hk = Hkdf::<Sha256>::new(Some(HKDF_SALT), root);
    hk.expand(label, out)
        .expect("HKDF output length is within the 255*HashLen limit");
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl KdfParams {
    pub const V1: KdfParams = KdfParams {
        m_kib: 19_456,
        t: 2,
        p: 1,
    };
    pub const V2: KdfParams = KdfParams {
        m_kib: 65_536,
        t: 3,
        p: 1,
    };

    pub fn from_json(v: Option<&serde_json::Value>) -> KdfParams {
        let Some(v) = v else {
            return KdfParams::V1;
        };
        let get = |k: &str| v.get(k).and_then(serde_json::Value::as_u64);
        match (get("m"), get("t"), get("p")) {
            (Some(m), Some(t), Some(p))
                if (8..=1_048_576).contains(&m)
                    && (1..=16).contains(&t)
                    && (1..=16).contains(&p) =>
            {
                KdfParams {
                    m_kib: m as u32,
                    t: t as u32,
                    p: p as u32,
                }
            }
            _ => KdfParams::V1,
        }
    }

    pub fn to_json(self) -> serde_json::Value {
        serde_json::json!({ "alg": "argon2id", "m": self.m_kib, "t": self.t, "p": self.p })
    }

    pub fn derive(self, secret: &[u8], salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
        let params =
            argon2::Params::new(self.m_kib, self.t, self.p, Some(32)).map_err(|e| e.to_string())?;
        let mut out = Zeroizing::new([0u8; 32]);
        argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
            .hash_password_into(secret, salt, &mut out[..])
            .map_err(|e| e.to_string())?;
        Ok(out)
    }
}

pub fn hex(b: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(LUT[(x >> 4) as usize] as char);
        s.push(LUT[(x & 0x0f) as usize] as char);
    }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn account_signing_key(root: &RootSecret) -> SigningKey {
    let mut seed = Zeroizing::new([0u8; 32]);
    expand(&root.0, b"account-sign", &mut *seed);
    SigningKey::from_bytes(&seed)
}

pub fn account_id(root: &RootSecret) -> String {
    hex(&account_signing_key(root).verifying_key().to_bytes())
}

pub fn data_key(root: &RootSecret, ns: &str) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    expand(&root.0, format!("data-key:{ns}").as_bytes(), &mut out[..]);
    out
}

pub fn device_signing_seed(root: &RootSecret, device_salt: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    let mut label = b"device-sign:".to_vec();
    label.extend_from_slice(device_salt);
    expand(&root.0, &label, &mut out[..]);
    out
}

fn aad_for(ns: &str, uuid: &str, hlc_bytes: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(12 + ns.len() + uuid.len() + hlc_bytes.len());
    for field in [ns.as_bytes(), uuid.as_bytes(), hlc_bytes] {
        aad.extend_from_slice(&(field.len() as u32).to_be_bytes());
        aad.extend_from_slice(field);
    }
    aad
}

fn cipher_for(data_key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(&ChachaKey::from(*data_key))
}

pub fn seal(
    data_key: &[u8; 32],
    ns: &str,
    uuid: &str,
    hlc_bytes: &[u8],
    plaintext: &[u8],
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let mut nonce = [0u8; 24];
    getrandom::getrandom(&mut nonce).map_err(|e| e.to_string())?;
    let aad = aad_for(ns, uuid, hlc_bytes);
    let ct = cipher_for(data_key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| "seal failed".to_string())?;
    Ok((nonce.to_vec(), ct))
}

pub fn open(
    data_key: &[u8; 32],
    nonce: &[u8],
    ciphertext: &[u8],
    ns: &str,
    uuid: &str,
    hlc_bytes: &[u8],
) -> Result<Vec<u8>, String> {
    if nonce.len() != 24 {
        return Err("nonce must be 24 bytes".into());
    }
    let aad = aad_for(ns, uuid, hlc_bytes);
    cipher_for(data_key)
        .decrypt(
            &XNonce::try_from(nonce).map_err(|_| "nonce must be 24 bytes".to_string())?,
            Payload {
                msg: ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| "open failed: authentication error".to_string())
}

pub fn redact_json_error(e: &serde_json::Error) -> String {
    format!(
        "json error ({:?}) at line {} column {}",
        e.classify(),
        e.line(),
        e.column()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_serde_message_quotes_the_value_and_our_redaction_does_not() {
        #[derive(serde::Deserialize, Debug)]
        #[allow(dead_code)]
        struct Cred {
            #[allow(dead_code)]
            updated_at: i64,
        }
        let raw = r#"{"updated_at":"hunter2-correct-horse-battery-staple"}"#;
        let e = serde_json::from_str::<Cred>(raw).unwrap_err();
        assert!(
            e.to_string()
                .contains("hunter2-correct-horse-battery-staple"),
            "premise check: serde really does echo the value, or this whole helper is \\
             defending against nothing. Display was: {e}"
        );
        let safe = redact_json_error(&e);
        assert!(
            !safe.contains("hunter2"),
            "the redacted form must not carry any part of the value: {safe}"
        );
        assert!(
            safe.contains("line") && safe.contains("column") && safe.contains("Data"),
            "but it must keep the category and position, or a quarantined record is \\
             undiagnosable: {safe}"
        );
    }

    #[test]
    fn redaction_applies_to_syntax_errors_too() {
        let e = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
        let safe = redact_json_error(&e);
        assert!(!safe.is_empty());
        assert!(safe.contains("line"), "{safe}");
    }

    #[test]
    fn phrase_round_trips_and_is_24_words() {
        let root = generate_root().unwrap();
        let phrase = root_to_phrase(&root).unwrap();
        assert_eq!(phrase.split_whitespace().count(), 24);
        let back = phrase_to_root(&phrase).unwrap();
        assert_eq!(back.0, root.0);
    }

    #[test]
    fn phrase_to_root_rejects_garbage() {
        assert!(phrase_to_root("not a real recovery phrase at all nope").is_err());
        assert!(phrase_to_root("").is_err());
    }

    #[test]
    fn account_id_is_deterministic_and_root_specific() {
        let a = RootSecret([1u8; 32]);
        let b = RootSecret([2u8; 32]);
        assert_eq!(account_id(&a), account_id(&a));
        assert_ne!(account_id(&a), account_id(&b));
        assert_eq!(account_id(&a).len(), 64);
    }

    #[test]
    fn data_keys_differ_per_namespace_and_are_deterministic() {
        let r = RootSecret([7u8; 32]);
        assert_eq!(*data_key(&r, "favorites"), *data_key(&r, "favorites"));
        assert_ne!(*data_key(&r, "favorites"), *data_key(&r, "saved"));
        assert_ne!(&data_key(&r, "favorites")[..], account_id(&r).as_bytes());
    }

    #[test]
    fn device_seed_differs_per_install_salt() {
        let r = RootSecret([9u8; 32]);
        assert_ne!(
            *device_signing_seed(&r, b"salt-A"),
            *device_signing_seed(&r, b"salt-B")
        );
        assert_eq!(
            *device_signing_seed(&r, b"salt-A"),
            *device_signing_seed(&r, b"salt-A")
        );
    }

    #[test]
    fn seal_open_round_trips() {
        let key = data_key(&RootSecret([3u8; 32]), "favorites");
        let hlc = b"\x00\x00\x00\x01";
        let (nonce, ct) = seal(&key, "favorites", "uuid-1", hlc, b"hello world").unwrap();
        let pt = open(&key, &nonce, &ct, "favorites", "uuid-1", hlc).unwrap();
        assert_eq!(pt, b"hello world");
    }

    #[test]
    fn open_fails_on_aad_mismatch() {
        let key = data_key(&RootSecret([3u8; 32]), "favorites");
        let hlc = b"\x00\x00\x00\x01";
        let (nonce, ct) = seal(&key, "favorites", "uuid-1", hlc, b"secret").unwrap();
        assert!(open(&key, &nonce, &ct, "saved", "uuid-1", hlc).is_err());
        assert!(open(&key, &nonce, &ct, "favorites", "uuid-2", hlc).is_err());
        assert!(open(
            &key,
            &nonce,
            &ct,
            "favorites",
            "uuid-1",
            b"\xff\xff\xff\xff"
        )
        .is_err());
        let other = data_key(&RootSecret([4u8; 32]), "favorites");
        assert!(open(&other, &nonce, &ct, "favorites", "uuid-1", hlc).is_err());
    }

    #[test]
    fn generate_root_is_random() {
        assert_ne!(generate_root().unwrap().0, generate_root().unwrap().0);
    }

    #[test]
    fn account_key_is_root_derived_and_id_is_its_pubkey() {
        let r = RootSecret([11u8; 32]);
        let k = account_signing_key(&r);
        assert_eq!(k.to_bytes(), account_signing_key(&r).to_bytes());
        assert_eq!(account_id(&r), super::hex(&k.verifying_key().to_bytes()));
        assert_ne!(
            account_signing_key(&RootSecret([12u8; 32])).to_bytes(),
            k.to_bytes()
        );
    }

    #[test]
    fn aad_is_injective_across_delimiter_confusable_inputs() {
        assert_ne!(aad_for("ns", "u|", b"x"), aad_for("ns", "u", b"|x"));
    }
}
