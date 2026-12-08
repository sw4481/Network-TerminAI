//! Cisco SSE settings use the existing local plaintext SQLite/MCP-env contract.
//! Never log configuration values; the UI masks the API secret.
use super::{sidecar_spawn_target, unwrap_test_result, AppState, VendorTestResult};
use rusqlite::OptionalExtension;
use tauri::State;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CiscoSseConfig {
    pub api_key: String,
    pub api_secret: String,
    #[serde(default = "default_deployment")]
    pub deployment: String,
    #[serde(default)]
    pub child_org_id: String,
}

fn default_deployment() -> String {
    "global".into()
}

#[cfg(test)]
#[path = "cisco_sse_validation_tests.rs"]
mod validation_tests;

impl CiscoSseConfig {
    fn validate(&self) -> Result<(), String> {
        if self.api_key.trim().is_empty() || self.api_secret.trim().is_empty() {
            return Err("Cisco SSE API key and secret are required.".into());
        }
        if !matches!(self.deployment.as_str(), "global" | "australia") {
            return Err("Cisco SSE deployment must be global or australia.".into());
        }
        if self.api_key.contains(':')
            || [&self.api_key, &self.api_secret]
                .iter()
                .any(|value| value.bytes().any(|byte| byte.is_ascii_control()))
        {
            return Err("Invalid Cisco SSE API credentials.".into());
        }
        if !self.child_org_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Cisco SSE child organization ID must contain only ASCII digits.".into());
        }
        Ok(())
    }

    fn python_config(&self) -> serde_json::Value {
        serde_json::json!({
            "api_key": self.api_key,
            "api_secret": self.api_secret,
            "deployment": self.deployment,
            "child_org_id": self.child_org_id,
        })
    }
}

fn read_config(conn: &rusqlite::Connection) -> Result<Option<CiscoSseConfig>, String> {
    conn.query_row(
        "SELECT api_key, api_secret, deployment, child_org_id FROM cisco_sse_config WHERE id = 1",
        [],
        |row| {
            Ok(CiscoSseConfig {
                api_key: row.get(0)?,
                api_secret: row.get(1)?,
                deployment: row.get(2)?,
                child_org_id: row.get(3)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

fn save_config(
    conn: &mut rusqlite::Connection,
    config: &CiscoSseConfig,
    python: &str,
) -> Result<(), String> {
    config.validate()?;
    // -m resolves the installed package in both the editable dev venv and the
    // bundled interpreter. No dependency on cwd or checkout-only script paths.
    let command = serde_json::json!({"cmd": python, "args": ["-m", "ccie_sidecar.mcp_servers.cisco_sse_mcp"]});
    let env = serde_json::json!({
        "CISCO_SSE_API_KEY": config.api_key,
        "CISCO_SSE_API_SECRET": config.api_secret,
        "CISCO_SSE_DEPLOYMENT": config.deployment,
        "CISCO_SSE_CHILD_ORG_ID": config.child_org_id,
    });
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO cisco_sse_config (id,api_key,api_secret,deployment,child_org_id) VALUES (1,?1,?2,?3,?4)
         ON CONFLICT(id) DO UPDATE SET api_key=excluded.api_key,api_secret=excluded.api_secret,deployment=excluded.deployment,child_org_id=excluded.child_org_id",
        rusqlite::params![config.api_key, config.api_secret, config.deployment, config.child_org_id],
    ).map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO mcp_servers (id,name,transport,command_json,url,env_json,enabled)
         VALUES ('cisco-sse-mcp','Cisco SSE','stdio',?1,NULL,?2,1)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name,transport=excluded.transport,command_json=excluded.command_json,url=NULL,env_json=excluded.env_json,enabled=1",
        rusqlite::params![command.to_string(), env.to_string()],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn cisco_sse_get_config(
    state: State<'_, AppState>,
) -> Result<Option<CiscoSseConfig>, String> {
    read_config(&state.db.lock())
}

#[tauri::command]
pub async fn cisco_sse_save_config(
    state: State<'_, AppState>,
    config: CiscoSseConfig,
) -> Result<(), String> {
    let (python, _) = sidecar_spawn_target();
    // SSE's long-lived Python MCP/sandbox re-reads this DB-first configuration
    // before each call and discards cached auth when its identity changes.
    save_config(&mut state.db.lock(), &config, &python)
}

#[tauri::command]
pub async fn cisco_sse_test_connection(
    state: State<'_, AppState>,
    config: CiscoSseConfig,
) -> Result<VendorTestResult, String> {
    config.validate()?;
    let response = state
        .agent
        .call(
            "cisco_sse.test_connection",
            serde_json::json!({"config": config.python_config()}),
        )
        .await
        .map_err(|e| e.to_string())?;
    match response {
        crate::agent_bridge::AgentResponse::Error { message } => Err(message),
        other => unwrap_test_result(other),
    }
}

#[cfg(test)]
#[path = "cisco_sse_tests.rs"]
mod tests;
