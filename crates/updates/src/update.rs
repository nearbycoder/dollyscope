//! Signed update manifests. Each GitHub release carries `latest.json` and `latest.json.sig` (base64
//! Ed25519 signature over the exact bytes of `latest.json`); the app checks the signature against
//! a key compiled in before trusting anything the manifest says, and checks each installer's
//! SHA-256 after downloading it.

use base64::Engine;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::Version;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAsset {
    pub name: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub product: String,
    pub version: String,
    pub date: String,
    #[serde(default)]
    pub notes: String,
    /// Keyed by platform: `macos`, `windows`, `windows_zip`, `linux_appimage`, `linux_deb`.
    pub assets: std::collections::BTreeMap<String, UpdateAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("the update manifest's signature is invalid")]
    BadSignature,
    #[error("the update manifest is malformed: {0}")]
    Malformed(String),
    #[error("this build has no update key")]
    NoKey,
}

pub fn verify_manifest(json: &[u8], signature_b64: &str, public_key: &[u8; 32]) -> Result<UpdateManifest, UpdateError> {
    let sig: [u8; 64] = base64::engine::general_purpose::STANDARD
        .decode(signature_b64.trim())
        .map_err(|_| UpdateError::BadSignature)?
        .try_into()
        .map_err(|_| UpdateError::BadSignature)?;
    let vk = VerifyingKey::from_bytes(public_key).map_err(|_| UpdateError::NoKey)?;
    vk.verify_strict(json, &Signature::from_bytes(&sig)).map_err(|_| UpdateError::BadSignature)?;
    let m: UpdateManifest = serde_json::from_slice(json).map_err(|e| UpdateError::Malformed(e.to_string()))?;
    if m.product != crate::PRODUCT {
        return Err(UpdateError::Malformed("wrong product".into()));
    }
    Version::parse(&m.version).ok_or_else(|| UpdateError::Malformed(format!("bad version {}", m.version)))?;
    Ok(m)
}

impl UpdateManifest {
    /// Whether this manifest offers a newer version than `current`.
    pub fn is_newer_than(&self, current: &str) -> bool {
        match (Version::parse(&self.version), Version::parse(current)) {
            (Some(a), Some(b)) => a > b,
            _ => false,
        }
    }

    /// The asset for this platform.
    pub fn asset_for_this_platform(&self) -> Option<&UpdateAsset> {
        let key = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "linux_appimage"
        };
        self.assets.get(key)
    }
}

/// Lowercase hex SHA-256 of `bytes`, for checking a downloaded installer.
pub fn sha256_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = sha2::Sha256::digest(bytes);
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn manifest(version: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "product": "dollyscope", "version": version, "date": "2026-12-01", "notes": "Fixes",
            "assets": {"macos": {"name": "Dollyscope.dmg", "url": "https://example.com/d.dmg", "sha256": "ab", "size": 1}}
        }))
        .unwrap()
    }

    #[test]
    fn verifies_signed_manifests_and_compares_versions() {
        let sk = SigningKey::from_bytes(&[7; 32]);
        let pk = sk.verifying_key().to_bytes();
        let json = manifest("1.0.1");
        let sig = base64::engine::general_purpose::STANDARD.encode(sk.sign(&json).to_bytes());
        let m = verify_manifest(&json, &sig, &pk).unwrap();
        assert!(m.is_newer_than("1.0.0"));
        assert!(m.is_newer_than("1.0.1-beta.3"));
        assert!(!m.is_newer_than("1.0.1"));
        let mut tampered = json.clone();
        let i = tampered.iter().position(|&b| b == b'1').unwrap();
        tampered[i] = b'9';
        assert_eq!(verify_manifest(&tampered, &sig, &pk), Err(UpdateError::BadSignature));
        assert_eq!(verify_manifest(&json, "nope", &pk), Err(UpdateError::BadSignature));
    }

    #[test]
    fn hashes_downloads() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
