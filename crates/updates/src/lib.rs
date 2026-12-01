//! Signed update manifests (Ed25519) and semantic version ordering.

pub mod update;
pub mod version;

pub use update::{UpdateAsset, UpdateError, UpdateManifest, sha256_hex, verify_manifest};
pub use version::Version;

use base64::Engine;

pub const PRODUCT: &str = "dollyscope";

fn decode_key_file(text: &str) -> Option<[u8; 32]> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text.trim()).ok()?;
    bytes.try_into().ok()
}

/// Public key update manifests (`latest.json.sig`) are verified against.
pub fn update_public_key() -> Option<[u8; 32]> {
    decode_key_file(include_str!(concat!(env!("OUT_DIR"), "/update_pubkey.txt")))
}
