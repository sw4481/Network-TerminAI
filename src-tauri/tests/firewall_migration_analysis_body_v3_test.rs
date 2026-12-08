//! Synthetic ROOT-valid evidence only, NOT full nested schema-valid documents.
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
mod firewall_migration {
    pub use super::artifact;
}
use analysis_body::*;
use analysis_protocol::{ArtifactRef, OutputFormat::*};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
fn source() -> SourceBinding {
    SourceBinding::from_source(b"abc").unwrap()
}
fn inputs() -> Value {
    json!({"version":3,"kind":"analysis_inputs","source_sha256":format!("{:x}",Sha256::digest(b"abc")),"selected_context":{"kind":"global"},"scope":{"frozen":true},"component_decisions":{"ipv4_addresses":null,"ipv6_addresses":null,"protocol_services":null,"schedules":null,"networking":null,"policies":null,"nat":null,"identity":null,"inspection":null}})
}
fn binding(i: &Value) -> Result<AssessmentBinding, Error> {
    let b = serde_json::to_vec(i).unwrap();
    AssessmentBinding::from_inputs(&b, &reference(&b), &source())
}
fn reference(b: &[u8]) -> ArtifactRef {
    ArtifactRef {
        artifact_id: "input".into(),
        sha256: format!("{:x}", Sha256::digest(b)),
        byte_length: b.len() as u64,
    }
}
fn output() -> Value {
    let i = inputs();
    json!({"version":3,"kind":"source_assessment","source_sha256":i["source_sha256"],"source_byte_length":3,"source_line_count":1,"source_metadata":{},"selected_context":i["selected_context"],"scope":i["scope"],"assessment_only":true,"effective_resolved":false,"absolute_resolved":false,"execution_admitted":false,"inventory":{},"components":[],"resources":[],"issues":[],"blocked":true,"blocked_features":[],"source_coverage_complete":false,"questions":[],"requirements":[]})
}
fn accepts(o: &Value, a: &AssessmentBinding) -> bool {
    gate_output(
        &serde_json::to_vec(o).unwrap(),
        SourceAssessment,
        &source(),
        Some(a),
    )
    .is_ok()
}
#[test]
fn v3_root_binding_accepts_and_preserves_original_borrowed_bytes() {
    let a = binding(&inputs()).expect("explicit v3 input root must bind");
    let b = format!(" \n{}\t", output());
    let got = gate_output(b.as_bytes(), SourceAssessment, &source(), Some(&a)).unwrap();
    assert_eq!(got, b.as_bytes());
    assert_eq!(got.as_ptr(), b.as_ptr());
}
#[test]
fn v3_closed_input_roots_and_exact_nine_components() {
    let base = inputs();
    for k in base.as_object().unwrap().keys() {
        let mut i = base.clone();
        i.as_object_mut().unwrap().remove(k);
        assert!(binding(&i).is_err(), "{k}");
    }
    for k in base["component_decisions"].as_object().unwrap().keys() {
        let mut i = base.clone();
        i["component_decisions"].as_object_mut().unwrap().remove(k);
        assert!(binding(&i).is_err(), "{k}");
    }
    for component in [false, true] {
        let mut i = base.clone();
        if component {
            i["component_decisions"]["extra"] = Value::Null;
        } else {
            i["extra"] = Value::Null;
        }
        assert!(binding(&i).is_err());
    }
    for (k, v) in [
        ("source_sha256", json!("0".repeat(64))),
        ("kind", json!("source_assessment")),
        ("scope", json!([])),
        ("selected_context", json!(null)),
    ] {
        let mut i = base.clone();
        i[k] = v;
        assert!(binding(&i).is_err(), "{k}");
    }
    let b = serde_json::to_vec(&base).unwrap();
    for length in [false, true] {
        let mut r = reference(&b);
        if length {
            r.byte_length += 1;
        } else {
            r.sha256 = "0".repeat(64);
        }
        assert!(AssessmentBinding::from_inputs(&b, &r, &source()).is_err());
    }
}
#[test]
fn v3_closed_output_roots_and_strict_bound_types() {
    let a = binding(&inputs()).unwrap();
    let base = output();
    for k in base.as_object().unwrap().keys() {
        let mut o = base.clone();
        o.as_object_mut().unwrap().remove(k);
        assert!(!accepts(&o, &a), "missing {k}");
    }
    for (k, v) in [
        ("extra", json!(null)),
        ("source_sha256", json!("0".repeat(64))),
        ("source_byte_length", json!(4)),
        ("source_byte_length", json!(3.0)),
        ("selected_context", json!({})),
        ("scope", json!({})),
        ("kind", json!("source_discovery")),
        ("assessment_only", json!(false)),
        ("assessment_only", json!("true")),
        ("effective_resolved", json!(true)),
        ("absolute_resolved", json!(true)),
        ("execution_admitted", json!(true)),
        ("source_coverage_complete", json!(true)),
        ("source_coverage_complete", json!("false")),
        ("source_coverage_complete", json!(0)),
        ("questions", json!({})),
        ("questions", json!(null)),
        ("requirements", json!("array")),
        ("requirements", json!({})),
        ("blocked_features", json!({})),
    ] {
        let mut o = base.clone();
        o[k] = v;
        assert!(!accepts(&o, &a), "{k}");
    }
    let b = serde_json::to_vec(&base).unwrap();
    assert!(gate_output(&b, SourceInventory, &source(), Some(&a)).is_err());
    assert!(gate_output(&b, SourceAssessment, &source(), None).is_err());
}
#[test]
fn explicit_versions_no_cross_version_or_nine_component_v2_claim() {
    let a3 = binding(&inputs()).unwrap();
    for v in [
        json!(true),
        json!(3.0),
        json!(0),
        json!(4),
        json!("3"),
        json!(null),
    ] {
        let mut i = inputs();
        i["version"] = v.clone();
        assert!(binding(&i).is_err());
        let mut o = output();
        o["version"] = v;
        assert!(!accepts(&o, &a3));
    }
    let mut i2 = inputs();
    i2["version"] = json!(2);
    assert!(binding(&i2).is_err());
    for k in ["nat", "identity", "inspection"] {
        i2["component_decisions"].as_object_mut().unwrap().remove(k);
    }
    let a2 = binding(&i2).unwrap();
    assert!(!accepts(&output(), &a2));
    let mut o2 = output();
    o2["version"] = json!(2);
    for k in ["source_coverage_complete", "questions", "requirements"] {
        o2.as_object_mut().unwrap().remove(k);
    }
    assert!(accepts(&o2, &a2));
    assert!(!accepts(&o2, &a3));
    for k in ["source_coverage_complete", "questions", "requirements"] {
        let mut o = o2.clone();
        o[k] = output()[k].clone();
        assert!(!accepts(&o, &a2));
    }
}
