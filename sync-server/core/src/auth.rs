use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize)]
pub struct AuthToken {
    pub account_id: String,
    pub device_id: String,
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub nonce: String,
}

#[derive(Clone, Copy, Debug)]
pub struct RequestBinding<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
}

pub fn body_digest(body: &[u8]) -> String {
    Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn canonical(t: &AuthToken, req: &RequestBinding) -> Vec<u8> {
    format!(
        "aegis-auth-v2\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        t.account_id,
        t.device_id,
        t.issued_ms,
        t.expires_ms,
        t.nonce,
        req.method,
        req.path,
        req.query,
        body_digest(req.body)
    )
    .into_bytes()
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

pub fn is_canonical_hex(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub const MAX_TTL_MS: i64 = 5 * 60_000;
pub const MAX_FUTURE_SKEW_MS: i64 = 60_000;
pub const MAX_PAST_SKEW_MS: i64 = 5 * 60_000;
pub const MAX_SEEN_NONCES: usize = 250_000;

pub const MAX_SEEN_NONCES_PER_DEVICE: usize = 2_000;

pub const MAX_NONCE_HEX_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    NonCanonicalId,
    BadNonce,
    Expired,
    IssuedInFuture,
    IssuedTooLongAgo,
    TtlTooLong,
    BadDeviceKey,
    BadSignature,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub account_id: String,
    pub device_id: String,
    pub nonce: String,
    pub expires_ms: i64,
}

pub fn check_token(
    token: &AuthToken,
    req: &RequestBinding,
    now_ms: i64,
    sig_hex: &str,
) -> Result<Verified, AuthError> {
    if !is_canonical_hex(&token.account_id) || !is_canonical_hex(&token.device_id) {
        return Err(AuthError::NonCanonicalId);
    }
    if token.nonce.is_empty()
        || token.nonce.len() > MAX_NONCE_HEX_LEN
        || !token.nonce.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(AuthError::BadNonce);
    }
    let now = now_ms;
    if now > token.expires_ms {
        return Err(AuthError::Expired);
    }
    if token.issued_ms > now + MAX_FUTURE_SKEW_MS {
        return Err(AuthError::IssuedInFuture);
    }
    if token.issued_ms < now - MAX_PAST_SKEW_MS {
        return Err(AuthError::IssuedTooLongAgo);
    }
    if token.expires_ms.saturating_sub(token.issued_ms) > MAX_TTL_MS {
        return Err(AuthError::TtlTooLong);
    }
    let vk_bytes: [u8; 32] = unhex(&token.device_id)
        .and_then(|b| b.try_into().ok())
        .ok_or(AuthError::BadDeviceKey)?;
    let vk = VerifyingKey::from_bytes(&vk_bytes).map_err(|_| AuthError::BadDeviceKey)?;
    let sig_bytes: [u8; 64] = unhex(sig_hex)
        .and_then(|b| b.try_into().ok())
        .ok_or(AuthError::BadSignature)?;
    let sig = Signature::from_bytes(&sig_bytes);
    vk.verify_strict(&canonical(token, req), &sig)
        .map_err(|_| AuthError::BadSignature)?;
    Ok(Verified {
        account_id: token.account_id.clone(),
        device_id: token.device_id.clone(),
        nonce: token.nonce.clone(),
        expires_ms: token.expires_ms,
    })
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn verify_account_root(account_id: &str, device_id: &str, account_sig: &str) -> bool {
    let Some(vk_bytes) = unhex(account_id).and_then(|b| <[u8; 32]>::try_from(b).ok()) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&vk_bytes) else {
        return false;
    };
    let Some(sig_bytes) = unhex(account_sig).and_then(|b| <[u8; 64]>::try_from(b).ok()) else {
        return false;
    };
    let sig = Signature::from_bytes(&sig_bytes);
    let msg = format!("aegis-register-v1\n{account_id}\n{device_id}");
    vk.verify_strict(msg.as_bytes(), &sig).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    const NOW: i64 = 1_700_000_000_000;
    const REQ: RequestBinding<'static> = RequestBinding {
        method: "POST",
        path: "/v1/records",
        query: "",
        body: br#"{"ns":"bookmarks","records":[]}"#,
    };

    fn hx(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn signed(key: &SigningKey, issued: i64, expires: i64) -> (AuthToken, String) {
        let token = AuthToken {
            account_id: "abcd".into(),
            device_id: hx(&key.verifying_key().to_bytes()),
            issued_ms: issued,
            expires_ms: expires,
            nonce: "00ff".into(),
        };
        let sig = hx(&key.sign(&canonical(&token, &REQ)).to_bytes());
        (token, sig)
    }

    #[test]
    fn canonical_is_stable() {
        let t = AuthToken {
            account_id: "acct".into(),
            device_id: "dev".into(),
            issued_ms: 10,
            expires_ms: 20,
            nonce: "ab".into(),
        };
        let req = RequestBinding {
            method: "GET",
            path: "/v1/records",
            query: "ns=bookmarks&cursor=a%26b",
            body: b"",
        };
        assert_eq!(
            canonical(&t, &req),
            b"aegis-auth-v2\nacct\ndev\n10\n20\nab\nGET\n/v1/records\nns=bookmarks&cursor=a%26b\n\
              e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
                .to_vec()
        );
    }

    #[test]
    fn a_token_authorizes_only_the_request_it_was_signed_for() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (t, sig) = signed(&key, NOW, NOW + MAX_TTL_MS);
        assert!(check_token(&t, &REQ, NOW, &sig).is_ok());
        let others = [
            RequestBinding {
                method: "GET",
                ..REQ
            },
            RequestBinding {
                path: "/v1/devices/remove",
                ..REQ
            },
            RequestBinding {
                query: "ns=bookmarks",
                ..REQ
            },
            RequestBinding {
                body: br#"{"ns":"bookmarks","records":[1]}"#,
                ..REQ
            },
        ];
        for other in others {
            assert_eq!(
                check_token(&t, &other, NOW, &sig).unwrap_err(),
                AuthError::BadSignature,
                "{other:?}"
            );
        }
    }

    #[test]
    fn a_v1_token_is_refused() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (t, _) = signed(&key, NOW, NOW + MAX_TTL_MS);
        let v1 = format!(
            "aegis-auth-v1\n{}\n{}\n{}\n{}\n{}",
            t.account_id, t.device_id, t.issued_ms, t.expires_ms, t.nonce
        );
        let sig = hx(&key.sign(v1.as_bytes()).to_bytes());
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::BadSignature
        );
    }

    #[test]
    fn body_digest_is_sha256_hex() {
        assert_eq!(
            body_digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn unhex_and_canonical_hex() {
        assert_eq!(unhex("00ff10").unwrap(), vec![0x00, 0xff, 0x10]);
        assert_eq!(unhex("00FF").unwrap(), vec![0x00, 0xff]);
        assert!(unhex("xyz").is_none());
        assert!(unhex("abc").is_none());
        assert!(is_canonical_hex("00ff"));
        assert!(!is_canonical_hex("00FF"));
        assert!(!is_canonical_hex(""));
    }

    #[test]
    fn check_token_accepts_a_fresh_signed_token() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (t, sig) = signed(&key, NOW, NOW + MAX_TTL_MS);
        let v = check_token(&t, &REQ, NOW, &sig).unwrap();
        assert_eq!(v.account_id, "abcd");
        assert_eq!(v.device_id, t.device_id);
        assert_eq!(v.nonce, "00ff");
        assert_eq!(v.expires_ms, NOW + MAX_TTL_MS);
    }

    #[test]
    fn check_token_rejects_expired() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (t, sig) = signed(&key, NOW, NOW + 1_000);
        assert!(check_token(&t, &REQ, NOW + 1_000, &sig).is_ok());
        assert_eq!(
            check_token(&t, &REQ, NOW + 1_001, &sig).unwrap_err(),
            AuthError::Expired
        );
    }

    #[test]
    fn check_token_rejects_future_skew() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (ok, ok_sig) = signed(&key, NOW + MAX_FUTURE_SKEW_MS, NOW + MAX_FUTURE_SKEW_MS + 1);
        assert!(check_token(&ok, &REQ, NOW, &ok_sig).is_ok());
        let (t, sig) = signed(
            &key,
            NOW + MAX_FUTURE_SKEW_MS + 1,
            NOW + MAX_FUTURE_SKEW_MS + 2,
        );
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::IssuedInFuture
        );
    }

    #[test]
    fn check_token_rejects_stale_issue_and_overlong_span() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (t, sig) = signed(&key, NOW - MAX_PAST_SKEW_MS - 1, NOW + 1);
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::IssuedTooLongAgo
        );
        let (t, sig) = signed(&key, NOW, NOW + MAX_TTL_MS + 1);
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::TtlTooLong
        );
    }

    #[test]
    fn check_token_rejects_uppercase_hex() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let (mut t, _) = signed(&key, NOW, NOW + 1_000);
        t.device_id = t.device_id.to_uppercase();
        let sig = hx(&key.sign(&canonical(&t, &REQ)).to_bytes());
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::NonCanonicalId
        );
        let (mut t, _) = signed(&key, NOW, NOW + 1_000);
        t.account_id = "ABCD".into();
        let sig = hx(&key.sign(&canonical(&t, &REQ)).to_bytes());
        assert_eq!(
            check_token(&t, &REQ, NOW, &sig).unwrap_err(),
            AuthError::NonCanonicalId
        );
    }

    #[test]
    fn check_token_bounds_the_nonce() {
        let key = SigningKey::from_bytes(&[3; 32]);
        for (nonce, ok) in [
            ("a".repeat(MAX_NONCE_HEX_LEN), true),
            ("a".repeat(MAX_NONCE_HEX_LEN + 1), false),
            ("not-hex!".to_string(), false),
            (String::new(), false),
        ] {
            let (mut t, _) = signed(&key, NOW, NOW + 1_000);
            t.nonce = nonce;
            let sig = hx(&key.sign(&canonical(&t, &REQ)).to_bytes());
            match check_token(&t, &REQ, NOW, &sig) {
                Ok(_) => assert!(ok, "nonce {:?} should be refused", t.nonce),
                Err(e) => {
                    assert!(!ok, "nonce {:?} should pass", t.nonce);
                    assert_eq!(e, AuthError::BadNonce);
                }
            }
        }
    }

    #[test]
    fn check_token_rejects_a_bad_signature() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let other = SigningKey::from_bytes(&[4; 32]);
        let (t, _) = signed(&key, NOW, NOW + 1_000);
        let forged = hx(&other.sign(&canonical(&t, &REQ)).to_bytes());
        assert_eq!(
            check_token(&t, &REQ, NOW, &forged).unwrap_err(),
            AuthError::BadSignature
        );
        assert_eq!(
            check_token(&t, &REQ, NOW, "zz").unwrap_err(),
            AuthError::BadSignature
        );
    }

    #[test]
    fn account_root_and_constant_time_eq() {
        let account_key = SigningKey::from_bytes(&[7u8; 32]);
        let account_id = hx(&account_key.verifying_key().to_bytes());
        let msg = format!("aegis-register-v1\n{account_id}\ndeadbeef");
        let ok = hx(&account_key.sign(msg.as_bytes()).to_bytes());
        assert!(verify_account_root(&account_id, "deadbeef", &ok));
        assert!(!verify_account_root(&account_id, "other", &ok));
        assert!(constant_time_eq(b"secret", b"secret"));
        assert!(!constant_time_eq(b"secret", b"secreT"));
        assert!(!constant_time_eq(b"secret", b"secre"));
    }

    #[test]
    fn max_ttl_matches_the_clients_default() {
        assert_eq!(MAX_TTL_MS, 300_000);
    }
}
