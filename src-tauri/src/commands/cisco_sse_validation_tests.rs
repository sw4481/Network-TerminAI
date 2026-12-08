use super::*;

fn config() -> CiscoSseConfig {
    CiscoSseConfig {
        api_key: "test-key".into(),
        api_secret: "test-secret".into(),
        deployment: "global".into(),
        child_org_id: String::new(),
    }
}

#[test]
fn cisco_sse_rejects_colon_in_basic_auth_key() {
    let mut cfg = config();
    cfg.api_key = "key:extra".into();
    assert!(cfg.validate().is_err());
}

#[test]
fn cisco_sse_child_org_requires_ascii_digits_or_empty() {
    for org in ["abc", "12a", " 123", "123 ", "-1", "١٢٣", "１２３"] {
        let mut cfg = config();
        cfg.child_org_id = org.into();
        assert!(cfg.validate().is_err(), "accepted invalid child org {org}");
    }
    for org in ["", "0", "12345"] {
        let mut cfg = config();
        cfg.child_org_id = org.into();
        assert!(cfg.validate().is_ok());
    }
}

#[test]
fn cisco_sse_credentials_match_python_ascii_control_rule() {
    for c in ['\0', '\n', '\r', '\u{1f}', '\u{7f}'] {
        for key_field in [true, false] {
            let mut cfg = config();
            if key_field {
                cfg.api_key.push(c);
            } else {
                cfg.api_secret.push(c);
            }
            assert!(cfg.validate().is_err());
        }
    }
    let mut cfg = config();
    cfg.api_secret = "secret:with:colon".into();
    assert!(cfg.validate().is_ok());
    // Python rejects ASCII controls, not every Unicode control code point.
    cfg.api_secret.push('\u{85}');
    assert!(cfg.validate().is_ok());
    for value in [serde_json::Value::Null, serde_json::json!(42)] {
        assert!(serde_json::from_value::<CiscoSseConfig>(serde_json::json!({
            "apiKey": value, "apiSecret": "secret"
        }))
        .is_err());
    }
}
