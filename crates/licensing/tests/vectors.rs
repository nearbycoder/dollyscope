//! Keys minted by the checkout service's own signing code (service/scripts/make-vectors.mjs)
//! verify here, and tampered ones don't.

use licensing::{LicenseError, verify_with};

#[test]
fn service_vectors_verify() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vectors.json")).expect("vectors.json");
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    use base64::Engine;
    let pk: [u8; 32] = base64::engine::general_purpose::STANDARD.decode(v["public_key"].as_str().unwrap()).unwrap().try_into().unwrap();
    for case in v["valid"].as_array().unwrap() {
        let lic = verify_with(case["key"].as_str().unwrap(), &pk).unwrap_or_else(|e| panic!("{e}: {case}"));
        assert_eq!(lic.id, case["id"].as_str().unwrap());
        assert_eq!(lic.email, case["email"].as_str().unwrap());
        assert_eq!(lic.name, case["name"].as_str().unwrap());
        assert_eq!(lic.major as u64, case["major"].as_u64().unwrap());
        assert_eq!(lic.issued_at, case["issued_at"].as_i64().unwrap());
        assert_eq!(lic.kind, case["kind"].as_str().unwrap());
    }
    for case in v["invalid"].as_array().unwrap() {
        let r = verify_with(case["key"].as_str().unwrap(), &pk);
        assert!(matches!(r, Err(LicenseError::BadSignature | LicenseError::Malformed | LicenseError::WrongProduct)), "{}: {r:?}", case["why"]);
    }
}
