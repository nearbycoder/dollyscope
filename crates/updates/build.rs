//! Embeds the Ed25519 public key used to verify signed update manifests (`latest.json.sig`).
//!
//! Reads `DOLLYSCOPE_UPDATE_PUBKEY` (base64 of the raw 32-byte Ed25519 public key) or falls back
//! to the committed `keys/update.pub`. See RELEASE.md → Update signing.

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-env-changed=DOLLYSCOPE_UPDATE_PUBKEY");
    let pub_path = root.join("keys/update.pub");
    println!("cargo:rerun-if-changed={}", pub_path.display());

    let value = match std::env::var("DOLLYSCOPE_UPDATE_PUBKEY") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => std::fs::read_to_string(&pub_path).ok().map(|s| s.trim().to_string()).unwrap_or_default(),
    };
    std::fs::write(Path::new(&out).join("update_pubkey.txt"), value).unwrap();
}
