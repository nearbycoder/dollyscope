//! License keys.

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::{APP_MAJOR, KEY_PREFIX, PRODUCT};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct License {
    pub id: String,
    pub email: String,
    pub name: String,
    /// Major version the key covers (and every update within it).
    pub major: u32,
    /// Unix seconds.
    pub issued_at: i64,
    /// `standard` or `test`.
    pub kind: String,
    /// The key itself, normalized (whitespace removed).
    pub key: String,
}

impl License {
    /// `a•••@example.com`: enough to recognize your own key, not enough to read it off a screen.
    pub fn masked_email(&self) -> String {
        match self.email.split_once('@') {
            Some((user, domain)) => {
                let first: String = user.chars().take(1).collect();
                format!("{first}•••@{domain}")
            }
            None => "•••".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LicenseError {
    #[error("That doesn't look like a Dollyscope license key.")]
    Malformed,
    #[error("This license key isn't valid (its signature doesn't match).")]
    BadSignature,
    #[error("This key is for a different product.")]
    WrongProduct,
    #[error("This key is for Dollyscope {0}.x; this is version {APP_MAJOR}.")]
    WrongVersion(u32),
    #[error("This build can't verify licenses (no public key embedded).")]
    NoPublicKey,
    #[error("This is a test-mode license; it only works in pre-release builds.")]
    TestKey,
}

#[derive(Deserialize)]
struct Payload {
    v: u32,
    p: String,
    id: String,
    e: String,
    #[serde(default)]
    n: String,
    m: u32,
    t: i64,
    #[serde(default)]
    k: String,
}

/// Strips whitespace, surrounding quotes and a pasted deep link so users can paste whatever they
/// copied.
pub fn normalize(input: &str) -> String {
    let mut s: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if let Some(rest) = s.strip_prefix("dollyscope://activate?key=") {
        s = percent_decode(rest);
    }
    s.trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>').to_string()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Verifies a key against the embedded public key.
pub fn verify(input: &str) -> Result<License, LicenseError> {
    let pk = crate::license_public_key().ok_or(LicenseError::NoPublicKey)?;
    verify_with(input, &pk)
}

/// Verifies a key against `public_key` (raw 32 bytes).
pub fn verify_with(input: &str, public_key: &[u8; 32]) -> Result<License, LicenseError> {
    let key = normalize(input);
    let mut parts = key.split('.');
    let (Some(prefix), Some(payload_b64), Some(sig_b64), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return Err(LicenseError::Malformed);
    };
    if prefix != KEY_PREFIX {
        return Err(LicenseError::Malformed);
    }
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let payload = b64.decode(payload_b64).map_err(|_| LicenseError::Malformed)?;
    let sig: [u8; 64] = b64.decode(sig_b64).map_err(|_| LicenseError::Malformed)?.try_into().map_err(|_| LicenseError::Malformed)?;
    let vk = VerifyingKey::from_bytes(public_key).map_err(|_| LicenseError::NoPublicKey)?;
    let signed = format!("{prefix}.{payload_b64}");
    vk.verify_strict(signed.as_bytes(), &Signature::from_bytes(&sig)).map_err(|_| LicenseError::BadSignature)?;
    let p: Payload = serde_json::from_slice(&payload).map_err(|_| LicenseError::Malformed)?;
    if p.v != 1 {
        return Err(LicenseError::Malformed);
    }
    if p.p != PRODUCT {
        return Err(LicenseError::WrongProduct);
    }
    if p.m < APP_MAJOR {
        return Err(LicenseError::WrongVersion(p.m));
    }
    if p.k == "test" && crate::production_keys() {
        return Err(LicenseError::TestKey);
    }
    Ok(License { id: p.id, email: p.e, name: p.n, major: p.m, issued_at: p.t, kind: if p.k.is_empty() { "standard".into() } else { p.k }, key })
}

/// Signs a payload into a key. Only for tests and local tooling; the real keys are made by the
/// checkout service.
#[doc(hidden)]
pub fn sign_for_tests(signing: &ed25519_dalek::SigningKey, payload_json: &str) -> String {
    use ed25519_dalek::Signer;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let signed = format!("{KEY_PREFIX}.{}", b64.encode(payload_json.as_bytes()));
    let sig = signing.sign(signed.as_bytes());
    format!("{signed}.{}", b64.encode(sig.to_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    fn keypair() -> (SigningKey, [u8; 32]) {
        use std::sync::atomic::{AtomicU8, Ordering};
        static SEED: AtomicU8 = AtomicU8::new(1);
        let sk = SigningKey::from_bytes(&[SEED.fetch_add(1, Ordering::Relaxed); 32]);
        let pk = sk.verifying_key().to_bytes();
        (sk, pk)
    }

    const PAYLOAD: &str = r#"{"v":1,"p":"dollyscope","id":"lic_abc","e":"ada@example.com","n":"Ada","m":1,"t":1764547200,"k":"standard"}"#;

    #[test]
    fn verifies_a_good_key_and_normalizes_input() {
        let (sk, pk) = keypair();
        let key = sign_for_tests(&sk, PAYLOAD);
        let lic = verify_with(&key, &pk).unwrap();
        assert_eq!(lic.email, "ada@example.com");
        assert_eq!(lic.masked_email(), "a•••@example.com");
        // Wrapped across lines, quoted, or as a deep link.
        let wrapped = format!("  \"{}\n{}\"  ", &key[..40], &key[40..]);
        assert_eq!(verify_with(&wrapped, &pk).unwrap().id, "lic_abc");
        let link = format!("dollyscope://activate?key={}", key.replace('.', "%2E"));
        assert_eq!(verify_with(&link, &pk).unwrap().id, "lic_abc");
    }

    #[test]
    fn rejects_tampering_other_keys_and_other_products() {
        let (sk, pk) = keypair();
        let key = sign_for_tests(&sk, PAYLOAD);
        let (other, _) = keypair();
        assert_eq!(verify_with(&sign_for_tests(&other, PAYLOAD), &pk), Err(LicenseError::BadSignature));
        let mut parts: Vec<String> = key.split('.').map(String::from).collect();
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        parts[1] = b64.encode(PAYLOAD.replace("ada@", "eve@"));
        assert_eq!(verify_with(&parts.join("."), &pk), Err(LicenseError::BadSignature));
        let wrong = sign_for_tests(&sk, &PAYLOAD.replace("\"dollyscope\"", "\"other\""));
        assert_eq!(verify_with(&wrong, &pk), Err(LicenseError::WrongProduct));
        let old = sign_for_tests(&sk, &PAYLOAD.replace("\"m\":1", "\"m\":0"));
        assert_eq!(verify_with(&old, &pk), Err(LicenseError::WrongVersion(0)));
        assert_eq!(verify_with("hello", &pk), Err(LicenseError::Malformed));
        assert_eq!(verify_with(&key[..key.len() - 5], &pk), Err(LicenseError::Malformed));
        assert_eq!(verify_with(&key.replacen("DS1", "XX1", 1), &pk), Err(LicenseError::Malformed));
    }
}
