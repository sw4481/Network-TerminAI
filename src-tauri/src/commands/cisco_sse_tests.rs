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
fn cisco_sse_contract_defaults_validation_and_wire_names() {
    let cfg: CiscoSseConfig =
        serde_json::from_value(serde_json::json!({"apiKey":"test-key", "apiSecret":"test-secret"}))
            .unwrap();
    assert_eq!(cfg.deployment, "global");
    assert_eq!(cfg.child_org_id, "");
    assert_eq!(serde_json::to_value(&cfg).unwrap()["apiKey"], "test-key");
    assert_eq!(cfg.python_config()["api_secret"], "test-secret");
    assert!(cfg.python_config().get("apiKey").is_none());
    assert!(cfg.validate().is_ok());
    for field in ["api_key", "api_secret", "deployment", "child_org_id"] {
        let mut bad = config();
        match field {
            "api_key" => bad.api_key = "  ".into(),
            "api_secret" => bad.api_secret = "\n".into(),
            "deployment" => bad.deployment = "https://untrusted.invalid".into(),
            _ => bad.child_org_id = "123\r\nInjected: value".into(),
        }
        assert!(bad.validate().is_err(), "accepted invalid {field}");
    }
}

#[test]
fn cisco_sse_migration_clean_and_existing_database_upsert_env_parity() {
    for version in [0, 113] {
        let mut conn = if version == 0 {
            rusqlite::Connection::open_in_memory().unwrap()
        } else {
            crate::db::open_and_migrate_to(std::path::Path::new(":memory:"), version).unwrap()
        };
        if version == 0 {
            conn.execute_batch(include_str!("../../migrations/V0004__mcp_servers.sql"))
                .unwrap();
        }
        conn.execute_batch(include_str!("../../migrations/V0114__cisco_sse_config.sql"))
            .unwrap();
        assert!(read_config(&conn).unwrap().is_none());
        let mut cfg = config();
        save_config(&mut conn, &cfg, "python-test").unwrap();
        cfg.api_key = "replacement-key".into();
        cfg.deployment = "australia".into();
        cfg.child_org_id = "12345".into();
        save_config(&mut conn, &cfg, "python-test").unwrap();
        assert_eq!(
            read_config(&conn).unwrap().unwrap().api_key,
            "replacement-key"
        );
        let (count, env, command): (i64, String, String) = conn.query_row("SELECT (SELECT count(*) FROM cisco_sse_config), env_json, command_json FROM mcp_servers WHERE id = 'cisco-sse-mcp'", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?))).unwrap();
        assert_eq!(count, 1);
        let env: serde_json::Value = serde_json::from_str(&env).unwrap();
        assert_eq!(env["CISCO_SSE_API_KEY"], cfg.api_key);
        assert_eq!(env["CISCO_SSE_API_SECRET"], cfg.api_secret);
        assert_eq!(env["CISCO_SSE_DEPLOYMENT"], cfg.deployment);
        assert_eq!(env["CISCO_SSE_CHILD_ORG_ID"], cfg.child_org_id);
        let command: serde_json::Value = serde_json::from_str(&command).unwrap();
        assert_eq!(
            command["args"],
            serde_json::json!(["-m", "ccie_sidecar.mcp_servers.cisco_sse_mcp"])
        );
        assert!(!command.to_string().contains("replacement-key"));
        cfg.deployment = "bad".into();
        assert!(save_config(&mut conn, &cfg, "python-test").is_err());
        assert_eq!(read_config(&conn).unwrap().unwrap().deployment, "australia");
    }
}

#[test]
fn cisco_sse_failed_mcp_registration_rolls_back_configuration() {
    let mut conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!("../../migrations/V0114__cisco_sse_config.sql"))
        .unwrap();
    // No MCP table: registration must fail without leaving a half-saved config.
    assert!(save_config(&mut conn, &config(), "python-test").is_err());
    assert!(read_config(&conn).unwrap().is_none());
}

#[test]
fn cisco_sse_full_current_migration_chain() {
    let conn = crate::db::open_and_migrate(std::path::Path::new(":memory:")).unwrap();
    assert!(read_config(&conn).unwrap().is_none());
    assert!(conn
        .execute(
            "INSERT INTO cisco_sse_config (id,api_key,api_secret) VALUES (2,'key','secret')",
            []
        )
        .is_err());
}
