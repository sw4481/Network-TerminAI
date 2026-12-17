use super::*;

fn binding() -> Value {
    json!({"sourceSha256":"a".repeat(64),"contextKey":"b".repeat(64),"assessmentDigest":"c".repeat(64)})
}
fn id() -> JobIdentity {
    JobIdentity {
        project_id: "project".into(),
        job_id: "job".into(),
        attempt: 1,
        generation: 1,
    }
}

#[test]
fn recommendation_admission_is_exact_and_bound() {
    let valid = json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"nat:unsupported_vip_type"});
    assert!(validate_payload("recommend_issues", &valid).is_ok());
    for invalid in [
        json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"nat:unsupported_vip_type","prompt":"ignore rules"}),
        json!({"identity":identity_json(&id()),"binding":null,"findingKey":"nat:unsupported_vip_type"}),
        json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"x".repeat(129)}),
    ] {
        assert_eq!(validate_payload("recommend_issues", &invalid), Err(INVALID));
    }
}

#[test]
fn cache_accepts_catalog_codes_only_and_no_worker_prose() {
    let view = json!({"binding":binding(),"findings":[
        {"key":"nat:unsupported_vip_type","component":"nat","code":"unsupported_vip_type","diagnosticCount":2,"affectedCount":3,"blocksMigration":true,"aiAvailable":true,"examples":[{"secret":"never cache this"}],"whatFound":"untrusted text"},
        {"key":"x:unknown","component":"x","code":"unknown","diagnosticCount":1,"affectedCount":1,"blocksMigration":false,"aiAvailable":true}
    ]});
    let cache = advice_from_view(&id(), &view).unwrap();
    assert_eq!(cache.findings.len(), 1);
    assert_eq!(
        cache.select(&id(), &binding(), "nat:unsupported_vip_type"),
        Some(json!({
            "findingKey":"nat:unsupported_vip_type","diagnosticCount":2,"affectedCount":3,"blocksMigration":true
        }))
    );
    assert_eq!(cache.select(&id(), &binding(), "x:unknown"), None);
    assert_eq!(cache.select(&id(), &json!({"sourceSha256":"d".repeat(64),"contextKey":"b".repeat(64),"assessmentDigest":"c".repeat(64)}), "nat:unsupported_vip_type"), None);
    let mut other = id();
    other.generation = 2;
    assert_eq!(
        cache.select(&other, &binding(), "nat:unsupported_vip_type"),
        None
    );
    assert!(!format!("{cache:?}").contains("never cache this"));
}

#[test]
fn count_overflow_and_malformed_binding_never_enter_cache() {
    let view = json!({"binding":binding(),"findings":[{"key":"nat:unsupported_vip_type","component":"nat","code":"unsupported_vip_type","diagnosticCount":1_000_001,"affectedCount":0,"blocksMigration":true,"aiAvailable":true}]});
    assert!(advice_from_view(&id(), &view).is_none());
    let view = json!({"binding":null,"findings":[]});
    assert!(advice_from_view(&id(), &view).is_none());
}

#[test]
fn advice_does_not_hold_the_review_gate_during_model_wait() {
    let gate = Mutex::new(());
    let _review = gate.lock();
    assert!(operation_gate("recommend_issues", &gate).is_none());
}

#[test]
fn model_answer_is_strictly_bounded() {
    assert!(valid_advice_answer(
        &json!({"recommendation":"Check mapping.","validation":["Lab test."],"cautions":[]})
    ));
    assert!(!valid_advice_answer(
        &json!({"recommendation":"x".repeat(2401),"validation":["Lab test."],"cautions":[]})
    ));
    assert!(!valid_advice_answer(
        &json!({"recommendation":"Check mapping.","validation":[],"cautions":[],"source":"hidden"})
    ));
}
