//! Synthetic root-only fixtures deliberately are NOT complete valid schema documents.
#[path = "../src/vault/aead.rs"]
pub mod existing_aead;
pub mod vault {
    pub use crate::existing_aead as aead;
}
#[path = "../src/firewall_migration/analysis_body.rs"]
mod analysis_body;
#[path = "../src/firewall_migration/analysis_protocol.rs"]
pub mod analysis_protocol;
#[path = "../src/firewall_migration/artifact.rs"]
pub mod artifact;
pub mod firewall_migration {
    pub use crate::{analysis_protocol, artifact};
}
use analysis_body::*;
use analysis_protocol::{ArtifactRef, OutputFormat::*};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
fn source() -> SourceBinding {
    SourceBinding::from_source(b"abc").unwrap()
}
fn discovery() -> Value {
    json!({"version":1,"kind":"source_discovery","source_sha256":SHA,"source_byte_length":3,"declared_version":null,"declared_build":null,"completeness":"unknown","contexts":[],"tables":[],"feature_counts":[],"safe_issues":[],"assessment_only":true,"execution_admitted":false,"effective_resolved":false,"absolute_resolved":false})
}
fn inputs(v: u64) -> Value {
    let mut d = json!({"ipv4_addresses":null,"ipv6_addresses":null,"protocol_services":null,"schedules":null});
    if v == 2 {
        d["networking"] = Value::Null;
        d["policies"] = Value::Null;
    }
    json!({"version":v,"kind":"analysis_inputs","source_sha256":SHA,"selected_context":{"kind":"global","vdom":null},"scope":{"frozen":"native-test-binding"},"component_decisions":d})
}
fn binding(i: &Value) -> std::result::Result<AssessmentBinding, Error> {
    let b = serde_json::to_vec(i).unwrap();
    AssessmentBinding::from_inputs(
        &b,
        &ArtifactRef {
            artifact_id: "input".into(),
            sha256: format!("{:x}", Sha256::digest(&b)),
            byte_length: b.len() as u64,
        },
        &source(),
    )
}
fn assessment(v: u64) -> Value {
    let i = inputs(v);
    let mut o = json!({"version":v,"kind":"source_assessment","source_sha256":SHA,"source_byte_length":3,"source_line_count":1,"source_metadata":{},"selected_context":i["selected_context"],"scope":i["scope"],"assessment_only":true,"effective_resolved":false,"absolute_resolved":false,"execution_admitted":false,"inventory":{},"components":[],"resources":[],"issues":[],"blocked":true});
    if v == 2 {
        o["blocked_features"] = json!([]);
    }
    o
}
fn accepts(v: &Value, f: analysis_protocol::OutputFormat, a: Option<&AssessmentBinding>) -> bool {
    gate_output(&serde_json::to_vec(v).unwrap(), f, &source(), a).is_ok()
}
#[test]
fn discovery_returns_exact_received_bytes_not_reserialized() {
    let b = format!(" \n{}\t", discovery());
    let out = gate_output(b.as_bytes(), SourceInventory, &source(), None).unwrap();
    assert_eq!(out.as_ptr(), b.as_ptr());
    assert_eq!(out, b.as_bytes());
}
#[test]
fn assessment_versions_bound_to_actual_inputs() {
    for v in [1, 2] {
        let a = binding(&inputs(v)).unwrap();
        assert!(accepts(&assessment(v), SourceAssessment, Some(&a)));
        assert!(!accepts(&assessment(3 - v), SourceAssessment, Some(&a)));
        assert!(!accepts(&assessment(v), SourceAssessment, None));
        assert!(!accepts(&assessment(v), SourceInventory, None));
        assert!(!accepts(&discovery(), SourceAssessment, Some(&a)));
    }
}
#[test]
fn rejects_wrong_bindings_and_readonly_flags() {
    let a = binding(&inputs(1)).unwrap();
    for (k, x) in [
        ("source_sha256", json!("0".repeat(64))),
        ("source_byte_length", json!(4)),
        ("source_byte_length", json!(3.0)),
        ("selected_context", json!({})),
        ("scope", json!({})),
        ("assessment_only", json!(false)),
        ("execution_admitted", json!(true)),
        ("effective_resolved", json!(true)),
        ("absolute_resolved", json!(true)),
        ("blocked", json!(0)),
    ] {
        let mut o = assessment(1);
        o[k] = x;
        assert!(!accepts(&o, SourceAssessment, Some(&a)), "{k}");
    }
}
#[test]
fn rejects_noninteger_and_unknown_versions() {
    for x in [json!(true), json!(1.0), json!(0), json!(3), json!("1")] {
        let mut d = discovery();
        d["version"] = x.clone();
        assert!(!accepts(&d, SourceInventory, None));
        let mut i = inputs(1);
        i["version"] = x;
        assert!(binding(&i).is_err());
    }
}
#[test]
fn root_keys_are_closed_and_required() {
    for base in [discovery(), assessment(1), assessment(2)] {
        let a = binding(&inputs(base["version"].as_u64().unwrap())).unwrap();
        let f = if base["kind"] == "source_discovery" {
            SourceInventory
        } else {
            SourceAssessment
        };
        for key in base.as_object().unwrap().keys() {
            let mut o = base.clone();
            o.as_object_mut().unwrap().remove(key);
            assert!(!accepts(&o, f, Some(&a)), "{key}");
        }
        let mut o = base;
        o["extra"] = json!(null);
        assert!(!accepts(&o, f, Some(&a)));
    }
}
#[test]
fn inputs_hash_length_and_component_keysets() {
    let i = inputs(1);
    let b = serde_json::to_vec(&i).unwrap();
    for (sha, n) in [
        ("0".repeat(64), b.len() as u64),
        (format!("{:x}", Sha256::digest(&b)), b.len() as u64 + 1),
    ] {
        assert!(AssessmentBinding::from_inputs(
            &b,
            &ArtifactRef {
                artifact_id: "i".into(),
                sha256: sha,
                byte_length: n
            },
            &source()
        )
        .is_err());
    }
    for v in [1, 2] {
        let mut i = inputs(v);
        i["component_decisions"]["extra"] = Value::Null;
        assert!(binding(&i).is_err());
        let mut i = inputs(v);
        i["component_decisions"]
            .as_object_mut()
            .unwrap()
            .remove("schedules");
        assert!(binding(&i).is_err());
    }
}
#[test]
fn strict_json_duplicates_escaped_nested_trailing_and_malformed() {
    let d = discovery().to_string();
    for b in [
        format!("{{\"version\":1,{}", &d[1..]),
        format!("{{\"vers\\u0069on\":1,{}", &d[1..]),
        d.replace("\"contexts\":[]", "\"contexts\":[{\"x\":1,\"x\":2}]"),
        format!("{d} {{}}"),
        "[]".into(),
        "{broken".into(),
    ] {
        assert!(gate_output(b.as_bytes(), SourceInventory, &source(), None).is_err());
    }
}
#[test]
fn depth_is_bounded_but_brackets_inside_strings_are_not_depth() {
    let mut d = discovery();
    d["contexts"] = json!(["[\\\"{".repeat(40)]);
    assert!(accepts(&d, SourceInventory, None));
    let raw = discovery().to_string().replace(
        "\"contexts\":[]",
        &format!("\"contexts\":{}0{}", "[".repeat(33), "]".repeat(33)),
    );
    assert!(gate_output(raw.as_bytes(), SourceInventory, &source(), None).is_err());
}
#[test]
fn depth_scalar_empty_container_and_escape_parity_boundaries() {
    for (n, leaf, ok) in [
        (32, "[]", true),
        (33, "[]", false),
        (32, "0", true),
        (33, "0", false),
    ] {
        let raw = format!("{{\"x\":{}{leaf}{}}}", "[".repeat(n - 1), "]".repeat(n - 1));
        assert_eq!(
            analysis_protocol::strict_body_json(raw.as_bytes()).is_ok(),
            ok
        );
    }
    for text in ["é雪", "\\\"[{}]", "\\\\", "\\\\\"[", "["] {
        let b = serde_json::to_vec(&json!({"text":text})).unwrap();
        assert!(analysis_protocol::strict_body_json(&b).is_ok());
    }
    assert!(analysis_protocol::strict_body_json(b"{\"x\":\"\xff\"}").is_err());
}
#[test]
fn role_cap_checked_before_json_parse() {
    let b = vec![b' '; 134217729];
    assert!(gate_output(&b, SourceInventory, &source(), None).is_err());
}
