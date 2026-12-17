use super::super::source_evidence::{excerpt, EvidenceContext};
use super::*;

fn id() -> JobIdentity {
    JobIdentity {
        project_id: "p".into(),
        job_id: "j".into(),
        attempt: 1,
        generation: 1,
    }
}
fn binding() -> Value {
    json!({"sourceSha256":"a".repeat(64),"contextKey":"b".repeat(64),"assessmentDigest":"c".repeat(64)})
}
fn request(index: u64, offset: u64) -> Value {
    json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"service:unsupported", "exampleIndex":index,"offsetLine":offset})
}
#[test]
fn admission_is_exact_and_bounded() {
    assert!(validate_payload("source_excerpt", &request(0, 0)).is_ok());
    for bad in [
        json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"service:unsupported","exampleIndex":3,"offsetLine":0}),
        json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"service:unsupported","exampleIndex":0,"offsetLine":-1}),
        json!({"identity":identity_json(&id()),"binding":binding(),"findingKey":"service:unsupported","exampleIndex":0,"offsetLine":0,"path":"/arbitrary"}),
    ] {
        assert_eq!(validate_payload("source_excerpt", &bad), Err(INVALID));
    }
}
#[test]
fn cache_requires_exact_identity_binding_finding_and_example() {
    let issues = json!({"binding":binding(),"findings":[{"key":"service:unsupported","examples":[{"startLine":2,"endLine":3,"label":"Source location"}]}]});
    let ctx = EvidenceContext::from_view(&id(), &issues).unwrap();
    assert_eq!(
        ctx.select(&id(), &binding(), "service:unsupported", 0),
        Some((2, 3))
    );
    assert_eq!(
        ctx.select(&id(), &binding(), "service:unsupported", 1),
        None
    );
    assert_eq!(ctx.select(&id(), &binding(), "service:other", 0), None);
    let mut other = id();
    other.attempt = 2;
    assert_eq!(
        ctx.select(&other, &binding(), "service:unsupported", 0),
        None
    );
    let malformed = json!({"binding":binding(),"findings":[{"key":"service:unsupported","examples":[{"startLine":0,"endLine":3}]}]});
    assert!(EvidenceContext::from_view(&id(), &malformed).is_none());
}
#[test]
fn exact_source_lines_are_paged_without_truncation() {
    let text = "config firewall service custom\r\n    edit \"web <literal>\"\r\n        set tcp-portrange 443\r\n    next\r\nend\r\n";
    let page = excerpt(text, 2, 4, 0, &binding(), "service:unsupported", 0).unwrap();
    assert_eq!(
        page["text"],
        "    edit \"web <literal>\"\r\n        set tcp-portrange 443\r\n    next\r\n"
    );
    assert_eq!(page["startLine"], 2);
    assert_eq!(page["endLine"], 4);
    assert_eq!(page["nextOffsetLine"], Value::Null);
    assert_eq!(page["redacted"], false);
    assert_eq!(
        excerpt(text, 2, 4, 3, &binding(), "service:unsupported", 0),
        Err(PREVIEW)
    );
    let long = format!("{}\n", "é".repeat(32769));
    assert_eq!(
        excerpt(&long, 1, 1, 0, &binding(), "service:unsupported", 0),
        Err(PREVIEW)
    );
    let many = "x\n".repeat(81);
    let page = excerpt(&many, 1, 81, 0, &binding(), "service:unsupported", 0).unwrap();
    assert_eq!(page["endLine"], 80);
    assert_eq!(page["nextOffsetLine"], 80);
}
#[test]
fn redact_full_source_before_slicing_sensitive_multiline_and_pem() {
    let text = "set password ENC abc\r\nset psksecret \"part\\\"one\r\nsecond\"\r\n-----BEGIN RSA PRIVATE KEY-----\r\nMIIsecret\r\n-----END RSA PRIVATE KEY-----\r\nset tcp-portrange 443\r\n";
    let page = excerpt(text, 2, 7, 0, &binding(), "service:unsupported", 0).unwrap();
    let output = page["text"].as_str().unwrap();
    assert!(
        !output.contains("part") && !output.contains("second") && !output.contains("MIIsecret")
    );
    assert!(output.contains("set tcp-portrange 443\r\n"));
    assert_eq!(page["redacted"], true);
    let inside = excerpt(text, 3, 3, 0, &binding(), "service:unsupported", 0).unwrap();
    assert!(!inside["text"].as_str().unwrap().contains("second"));
}
#[test]
fn mask_common_credentials_not_public_config() {
    for field in [
        "password",
        "passphrase",
        "ssl-passphrase",
        "passwd",
        "secret",
        "psksecret",
        "private-key",
        "pkcs12",
        "token",
        "api-key",
        "community",
        "auth-pwd",
        "priv-pwd",
        "key",
        "client_secret",
        "shared-key",
    ] {
        let source = format!("set {field} ENC sensitive\n");
        let page = excerpt(&source, 1, 1, 0, &binding(), "service:unsupported", 0).unwrap();
        assert!(
            !page["text"].as_str().unwrap().contains("sensitive"),
            "field {field}"
        );
        assert_eq!(page["redacted"], true);
    }
    let source = "set keylife 3600\nset tcp-portrange 443\n";
    let page = excerpt(source, 1, 2, 0, &binding(), "service:unsupported", 0).unwrap();
    assert_eq!(page["text"], source);
    let malformed = "set password \"open\nsecret continuation\n";
    let page = excerpt(malformed, 2, 2, 0, &binding(), "service:unsupported", 0).unwrap();
    assert!(!page["text"]
        .as_str()
        .unwrap()
        .contains("secret continuation"));
    for field in ["password", "passphrase"] {
        let encoded = format!("set {field} ENC \"first\\\"value\ncontinued\"\n");
        let page = excerpt(&encoded, 2, 2, 0, &binding(), "service:unsupported", 0).unwrap();
        assert!(!page["text"].as_str().unwrap().contains("continued"));
    }
    let escaped_across_lines = concat!(
        "set passphrase \"first",
        "\\",
        "\n",
        "\"still-secret\n",
        "last\"\n"
    );
    let page = excerpt(
        escaped_across_lines,
        2,
        2,
        0,
        &binding(),
        "service:unsupported",
        0,
    )
    .unwrap();
    assert!(!page["text"].as_str().unwrap().contains("still-secret"));
}
#[test]
fn urls_mask_userinfo_and_credential_query_only() {
    let source = "set endpoint https://name:pass@host/path?api%2Dkey=abc&%74oken=def&mode=fast\n";
    let page = excerpt(source, 1, 1, 0, &binding(), "service:unsupported", 0).unwrap();
    let text = page["text"].as_str().unwrap();
    assert!(!text.contains("pass") && !text.contains("abc") && !text.contains("def"));
    assert!(text.contains("host/path") && text.contains("mode=fast"));
    assert!(text.contains("api%2Dkey=[REDACTED]") && text.contains("%74oken=[REDACTED]"));
}

#[test]
fn snmp_community_name_is_secret_only_inside_its_config_block() {
    let source = "config firewall service custom\r\n    edit \"web\"\r\n        set name \"Public Service\"\r\n    next\r\nend\r\nconfig system snmp community\r\n    edit 1\r\n        set name \"secret-community\"\r\n        config hosts\r\n            edit 1\r\n                set name \"secret-host\"\r\n            next\r\n        end\r\n    next\r\nend\r\nset name \"Public Outside\"\r\n";
    let ordinary = excerpt(source, 3, 3, 0, &binding(), "service:unsupported", 0).unwrap();
    assert_eq!(ordinary["text"], "        set name \"Public Service\"\r\n");
    let community = excerpt(source, 8, 8, 0, &binding(), "service:unsupported", 0).unwrap();
    assert!(!community["text"]
        .as_str()
        .unwrap()
        .contains("secret-community"));
    assert_eq!(community["redacted"], true);
    let nested = excerpt(source, 11, 11, 0, &binding(), "service:unsupported", 0).unwrap();
    assert!(!nested["text"].as_str().unwrap().contains("secret-host"));
    let outside = excerpt(source, 16, 16, 0, &binding(), "service:unsupported", 0).unwrap();
    assert_eq!(outside["text"], "set name \"Public Outside\"\r\n");
}

#[test]
fn many_prior_lines_do_not_enter_the_page_and_quote_state_is_kept() {
    let mut source = "set tcp-portrange 443\n".repeat(100_000);
    source.push_str("set passphrase \"first\nsecret continuation\"\nset tcp-portrange 8443\n");
    let page = excerpt(
        &source,
        100_002,
        100_003,
        0,
        &binding(),
        "service:unsupported",
        0,
    )
    .unwrap();
    assert!(!page["text"]
        .as_str()
        .unwrap()
        .contains("secret continuation"));
    assert!(page["text"]
        .as_str()
        .unwrap()
        .contains("set tcp-portrange 8443"));
    assert_eq!(page["startLine"], 100_002);
    assert_eq!(page["endLine"], 100_003);
}
