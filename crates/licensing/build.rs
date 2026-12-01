//! Embeds the license-verification and update-signing public keys.
//!
//! Production keys come from `DOLLYSCOPE_LICENSE_PUBKEY` / `DOLLYSCOPE_UPDATE_PUBKEY` (base64 of
//! the raw 32-byte Ed25519 public key) or, failing that, the committed `keys/license.pub` /
//! `keys/update.pub`. Without either, the test keys in `keys/*-test.pub` are embedded and the build
//! accepts test licenses only (shown in Settings → License). See RELEASE.md → Keys.

use std::path::Path;

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::env::var("OUT_DIR").unwrap();
    for (var, production_file, test_file, name) in [
        ("DOLLYSCOPE_LICENSE_PUBKEY", "keys/license.pub", "keys/license-test.pub", "license_pubkey"),
        ("DOLLYSCOPE_UPDATE_PUBKEY", "keys/update.pub", "keys/update-test.pub", "update_pubkey"),
    ] {
        println!("cargo:rerun-if-env-changed={var}");
        let read = |file: &str| {
            let path = root.join(file);
            println!("cargo:rerun-if-changed={}", path.display());
            std::fs::read_to_string(&path).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
        };
        let (value, production) = match std::env::var(var) {
            Ok(v) if !v.trim().is_empty() => (v.trim().to_string(), true),
            _ => match read(production_file) {
                Some(v) => (v, true),
                None => (read(test_file).unwrap_or_default(), false),
            },
        };
        std::fs::write(Path::new(&out).join(format!("{name}.txt")), value).unwrap();
        std::fs::write(Path::new(&out).join(format!("{name}_production.txt")), if production { "1" } else { "0" }).unwrap();
    }
}
