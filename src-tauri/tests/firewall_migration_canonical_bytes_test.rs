// Byte-handoff only: source values are deliberately never deserialized/reserialized.
#[test]
fn hashes_supplied_canonical_utf8() {
    use sha2::{Digest, Sha256};

    let vectors: serde_json::Value = serde_json::from_str(include_str!(
        "../../sidecar/tests/firewall_migration/fixtures/canonical_vectors.json"
    ))
    .unwrap();
    let vectors = vectors.as_array().unwrap();
    assert!(!vectors.is_empty());
    for vector in vectors {
        let bytes = vector["canonical_utf8"].as_str().unwrap().as_bytes();
        assert_eq!(
            format!("{:x}", Sha256::digest(bytes)),
            vector["sha256"].as_str().unwrap(),
            "vector {}",
            vector["id"]
        );
    }
}
