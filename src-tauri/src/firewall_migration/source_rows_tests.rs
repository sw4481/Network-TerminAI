use super::*;

#[test]
fn source_rows_never_waits_on_existing_review_gate() {
    let gate = Mutex::new(());
    let _held_review = gate.lock();
    assert!(operation_gate("source_rows", &gate).is_none());
    assert!(gate.try_lock().is_none());
}

#[test]
fn native_source_row_admission_rejects_bad_binding_and_bounds() {
    let id = json!({"projectId":"p","jobId":"j","attempt":1,"generation":1});
    let valid = json!({"identity":id,"binding":null,"category":"policies","offset":0,"limit":25,"query":""});
    assert!(validate_payload("source_rows", &valid).is_ok());
    for broken in [
        json!({"identity":id,"binding":{"sourceSha256":"0"},"category":"policies","offset":0,"limit":25,"query":""}),
        json!({"identity":id,"binding":null,"category":"policies","offset":0,"limit":26,"query":""}),
        json!({"identity":id,"binding":null,"category":"policies","offset":0,"limit":25,"query":"x".repeat(161)}),
        json!({"identity":id,"binding":null,"category":"unknown","offset":0,"limit":25,"query":""}),
    ] {
        assert_eq!(validate_payload("source_rows", &broken), Err(INVALID));
    }
}

#[test]
fn native_projection_rejects_other_binding_and_unapproved_cells() {
    let binding = json!({"sourceSha256":"a".repeat(64),"contextKey":"b".repeat(64),"assessmentDigest":"c".repeat(64)});
    let request = json!({"category":"objects","offset":0,"limit":25});
    let valid = json!({"binding":binding,"category":"objects","offset":0,"limit":25,"total":1,"matched":1,"scope":"selected","rows":[{"id":format!("r_{}","0".repeat(64)),"type":"address","order":1,"cells":{"name":"lab","value":"192.0.2.0/24","members":"Not specified"},"limitedFields":[]}]});
    assert!(valid_source_rows(&valid, &binding, &request));
    let mut stale = valid.clone();
    stale["binding"]["assessmentDigest"] = json!("d".repeat(64));
    assert!(!valid_source_rows(&stale, &binding, &request));
    let mut leaked = valid.clone();
    leaked["rows"][0]["cells"]["password"] = json!("forbidden");
    assert!(!valid_source_rows(&leaked, &binding, &request));
}
