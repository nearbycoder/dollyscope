//! Embeds the license-verification and update-signing public keys.
//!
//! Release builds take the production keys from `DOLLYSCOPE_LICENSE_PUBKEY` and
//! `DOLLYSCOPE_UPDATE_PUBKEY` (base64 of the raw 32-byte Ed25519 public key), set as CI variables.
//! Without them the committed test keys in `keys/` are embedded and the build is marked as
//! accepting test licenses only (shown in Settings → License).

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::var("OUT_DIR").unwrap();
    for (var, file, name) in [
        ("DOLLYSCOPE_LICENSE_PUBKEY", "keys/license-test.pub", "license_pubkey"),
        ("DOLLYSCOPE_UPDATE_PUBKEY", "keys/update-test.pub", "update_pubkey"),
    ] {
        println!("cargo:rerun-if-env-changed={var}");
        let path = root.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        let (value, production) = match std::env::var(var) {
            Ok(v) if !v.trim().is_empty() => (v.trim().to_string(), true),
            _ => (std::fs::read_to_string(&path).map(|s| s.trim().to_string()).unwrap_or_default(), false),
        };
        std::fs::write(Path::new(&out).join(format!("{name}.txt")), value).unwrap();
        std::fs::write(Path::new(&out).join(format!("{name}_production.txt")), if production { "1" } else { "0" }).unwrap();
    }
}
