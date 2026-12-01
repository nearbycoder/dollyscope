//! Licensing without a server: keys are Ed25519-signed by the checkout service and verified
//! offline against a public key compiled into the app. Also the 14-day trial clock and signed
//! update manifests.
//!
//! Key format v1: `DS1.<b64u(payload JSON)>.<b64u(signature)>`, the signature covering the ASCII
//! bytes of `DS1.<b64u(payload)>`. See `PAYMENTS.md`.

pub mod key;
pub mod trial;
pub mod update;
pub mod version;

pub use key::{License, LicenseError, verify, verify_with};
pub use trial::{Entitlement, TRIAL_DAYS, TrialState, entitlement};
pub use update::{UpdateAsset, UpdateError, UpdateManifest, verify_manifest};
pub use version::Version;

use base64::Engine;

/// The app's major version: keys cover a major version and every update within it.
pub const APP_MAJOR: u32 = 1;
pub const PRODUCT: &str = "dollyscope";
pub const KEY_PREFIX: &str = "DS1";

fn decode_key_file(text: &str) -> Option<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?;
    bytes.try_into().ok()
}

static KEY_OVERRIDE: std::sync::RwLock<Option<[u8; 32]>> = std::sync::RwLock::new(None);

/// Replaces the embedded license key (tests and debug builds only; release builds ignore it).
pub fn override_public_key(key: Option<[u8; 32]>) {
    if cfg!(debug_assertions)
        && let Ok(mut k) = KEY_OVERRIDE.write()
    {
        *k = key;
    }
}

/// Public key licenses are verified against.
pub fn license_public_key() -> Option<[u8; 32]> {
    if cfg!(debug_assertions)
        && let Some(k) = KEY_OVERRIDE.read().ok().and_then(|k| *k)
    {
        return Some(k);
    }
    decode_key_file(include_str!(concat!(env!("OUT_DIR"), "/license_pubkey.txt")))
}

/// Public key update manifests are verified against.
pub fn update_public_key() -> Option<[u8; 32]> {
    decode_key_file(include_str!(concat!(env!("OUT_DIR"), "/update_pubkey.txt")))
}

/// Whether this build embeds production keys (false: test keys; test licenses only).
pub fn production_keys() -> bool {
    include_str!(concat!(env!("OUT_DIR"), "/license_pubkey_production.txt")).trim() == "1"
}
