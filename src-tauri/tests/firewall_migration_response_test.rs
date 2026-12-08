#[path = "../src/firewall_migration/response.rs"]
mod response;
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use response::*;
use serde_json::{json, Value};

fn fixture() -> Value {
    serde_json::from_str(include_str!(
        "../../docs/fixtures/firewall_migration_ipc_response_v1.json"
    ))
    .unwrap()
}
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
        .collect()
}
fn binding() -> ResponseBinding {
    ResponseBinding::new("review", "000102030405060708090a0b0c0d0e0f").unwrap()
}
fn key() -> ResponseKey {
    ResponseKey::parse(&hex(fixture()["keyHex"].as_str().unwrap())).unwrap()
}
fn vector() -> Value {
    let f = fixture();
    let nonce: [u8; 12] = STANDARD
        .decode(f["nonceBase64"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    serde_json::to_value(
        seal_with_nonce(
            key(),
            binding(),
            f["plaintext"].as_str().unwrap().as_bytes(),
            nonce,
        )
        .unwrap(),
    )
    .unwrap()
}
fn decrypt(v: &Value, key: &[u8], aad: &[u8]) -> Result<Vec<u8>, aes_gcm::Error> {
    Aes256Gcm::new_from_slice(key).unwrap().decrypt(
        Nonce::from_slice(&STANDARD.decode(v["nonce"].as_str().unwrap()).unwrap()),
        Payload {
            msg: &STANDARD.decode(v["ciphertext"].as_str().unwrap()).unwrap(),
            aad,
        },
    )
}
#[test]
fn independent_node_vector_exact_envelope_aad_and_plaintext() {
    let f = fixture();
    assert_eq!(test_aad(&binding()), hex(f["aadHex"].as_str().unwrap()));
    let v = vector();
    assert_eq!(
        v,
        json!({"version":1,"requestId":f["requestId"],"nonce":f["nonceBase64"],"ciphertext":f["ciphertextBase64"]})
    );
    assert_eq!(
        decrypt(
            &v,
            &hex(f["keyHex"].as_str().unwrap()),
            &hex(f["aadHex"].as_str().unwrap())
        )
        .unwrap(),
        f["plaintext"].as_str().unwrap().as_bytes()
    );
}
#[test]
fn production_random_nonces_and_no_plaintext_serialization() {
    let seal = || {
        serde_json::to_value(seal_reply(key(), binding(), b"SYNTHETIC_PRIVATE_CANARY").unwrap())
            .unwrap()
    };
    let a = seal();
    let b = seal();
    assert_ne!(a["nonce"], b["nonce"]);
    assert_eq!(
        STANDARD.decode(a["nonce"].as_str().unwrap()).unwrap().len(),
        12
    );
    assert!(!a.to_string().contains("SYNTHETIC_PRIVATE_CANARY"));
    assert_eq!(
        decrypt(
            &a,
            &hex(fixture()["keyHex"].as_str().unwrap()),
            test_aad(&binding())
        )
        .unwrap(),
        b"SYNTHETIC_PRIVATE_CANARY"
    );
}
#[test]
fn authentication_rejects_wrong_key_operation_request_id_aad_and_tampering() {
    let v = vector();
    let f = fixture();
    let k = hex(f["keyHex"].as_str().unwrap());
    let aad = hex(f["aadHex"].as_str().unwrap());
    assert!(decrypt(&v, &[42; 32], &aad).is_err());
    for changed in [
        ResponseBinding::new("other", f["requestId"].as_str().unwrap()).unwrap(),
        ResponseBinding::new("review", "100102030405060708090a0b0c0d0e0f").unwrap(),
    ] {
        assert!(decrypt(&v, &k, test_aad(&changed)).is_err());
    }
    let mut wrong = aad.clone();
    wrong[0] ^= 1;
    assert!(decrypt(&v, &k, &wrong).is_err());
    let mut bad_tag = v.clone();
    let mut bytes = STANDARD
        .decode(bad_tag["ciphertext"].as_str().unwrap())
        .unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    bad_tag["ciphertext"] = STANDARD.encode(bytes).into();
    assert!(decrypt(&bad_tag, &k, &aad).is_err());
    for field in ["nonce", "ciphertext"] {
        let mut changed = v.clone();
        let mut bytes = STANDARD.decode(changed[field].as_str().unwrap()).unwrap();
        bytes[0] ^= 1;
        changed[field] = STANDARD.encode(bytes).into();
        assert!(decrypt(&changed, &k, &aad).is_err());
    }
}
#[test]
fn opaque_bytes_and_empty_payload_roundtrip() {
    for body in [b"".as_slice(), b"\x00\xff\x80not-json".as_slice()] {
        let reply = serde_json::to_value(seal_reply(key(), binding(), body).unwrap()).unwrap();
        assert_eq!(
            STANDARD
                .decode(reply["ciphertext"].as_str().unwrap())
                .unwrap()
                .len(),
            body.len() + 16
        );
        assert_eq!(
            decrypt(
                &reply,
                &hex(fixture()["keyHex"].as_str().unwrap()),
                test_aad(&binding())
            )
            .unwrap(),
            body
        );
    }
}

#[test]
fn input_validation_and_fixed_source_free_errors() {
    for op in ["", "Review", "a1", "a-b", "réview", &"a".repeat(49)] {
        assert!(matches!(
            ResponseBinding::new(op, "000102030405060708090a0b0c0d0e0f"),
            Err(ResponseError::InvalidBinding)
        ));
    }
    for id in [
        "",
        "000102030405060708090A0b0c0d0e0f",
        "000102030405060708090a0b0c0d0eg",
        "000102030405060708090a0b0c0d0e0ff",
        "é000102030405060708090a0b0c0d0e",
    ] {
        assert!(ResponseBinding::new("review", id).is_err());
    }
    for n in [0, 31, 33] {
        assert!(matches!(
            ResponseKey::parse(&vec![0; n]),
            Err(ResponseError::InvalidKey)
        ));
    }
    assert!(ResponseBinding::new(&"_".repeat(48), "000102030405060708090a0b0c0d0e0f").is_ok());
    assert_eq!(test_preflight(4 * 1024 * 1024), Ok(()));
    assert_eq!(
        test_preflight(4 * 1024 * 1024 + 1),
        Err(ResponseError::PayloadTooLarge)
    );
    assert_eq!(
        test_preflight(usize::MAX),
        Err(ResponseError::PayloadTooLarge)
    );
    for (e, code) in [
        (ResponseError::InvalidKey, "invalid_response_key"),
        (ResponseError::InvalidBinding, "invalid_response_binding"),
        (ResponseError::PayloadTooLarge, "response_too_large"),
        (ResponseError::SealFailed, "response_seal_failed"),
    ] {
        assert_eq!(e.to_string(), code);
        assert_eq!(format!("{e:?}"), code);
        assert!(std::error::Error::source(&e).is_none());
    }
}
