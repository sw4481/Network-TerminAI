//! Codex (OpenAI) agent activity reporting.
//!
//! Unlike Claude Code, Codex 0.130.0 does NOT honor lifecycle hooks
//! (`features.hooks` did not fire in testing) and its auth/config can't be
//! cleanly isolated via `CODEX_HOME` (a relocated home loses auth.json, the
//! model, MCP servers, and project trust). The only mechanism verified to work
//! is the stable `notify` program, which Codex invokes on `agent-turn-complete`
//! with a JSON payload — and which inherits `CCIE_PANE_ID` from the launching
//! shell (exported per-PTY in `pty.rs`).
//!
//! So instead of an app-managed config dir, we:
//!   1. Write a small notify script into the app config dir.
//!   2. Additively merge a single `notify = [<script>]` key into the user's
//!      real `~/.codex/config.toml`, preserving every existing key. If the user
//!      already has a `notify`, we leave it untouched and report that.
//!
//! Codex only exposes a turn-complete signal (no "started working" event), so
//! the script reports `waiting` — combined with the agent calm-baseline in
//! PaneContextManager, the pane stays calm on launch and settles to
//! "needs attention" when Codex finishes a turn.

use anyhow::{Context, Result};
use std::path::PathBuf;

/// App config dir (shared with other ccie-terminal integration assets).
fn app_dir() -> Result<PathBuf> {
    let dir = dirs::config_dir()
        .context("config_dir")?
        .join("ccie-terminal");
    Ok(dir)
}

/// Path to the notify script we install.
pub fn notify_script_path() -> Result<PathBuf> {
    Ok(app_dir()?.join("codex-notify.sh"))
}

/// The user's real Codex config (honors `CODEX_HOME`, defaults to ~/.codex).
fn codex_config_path() -> Result<PathBuf> {
    let home = std::env::var("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|_| {
            dirs::home_dir()
                .map(|h| h.join(".codex"))
                .context("home_dir")
        })?;
    Ok(home.join("config.toml"))
}

/// The notify script body. Reads the agent-turn-complete JSON arg only to
/// confirm the event type, then POSTs `state=waiting` for `$CCIE_PANE_ID` to
/// the control server, whose port+token it reads from the discovery file (same
/// file the browser MCP shim uses). Fails silently so it never disrupts Codex.
const NOTIFY_SCRIPT: &str = r#"#!/bin/bash
# ccie-terminal codex notify hook. Arg $1 is the agent-turn-complete JSON.
set -e
[ -n "$CCIE_PANE_ID" ] || exit 0
disc="$HOME/Library/Application Support/ccie-terminal/browser-control.json"
[ -f "$disc" ] || exit 0
port=$(sed -n 's/.*"port"[[:space:]]*:[[:space:]]*\([0-9]*\).*/\1/p' "$disc" | head -1)
token=$(sed -n 's/.*"token"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$disc" | head -1)
[ -n "$port" ] || exit 0
curl -s --max-time 2 -X POST "http://127.0.0.1:$port/agent_status" \
  -H "Authorization: Bearer $token" -H 'Content-Type: application/json' \
  -d "{\"paneId\":\"$CCIE_PANE_ID\",\"agentType\":\"codex\",\"state\":\"waiting\"}" \
  >/dev/null 2>&1 || true
"#;

/// Outcome of `install`, so the caller can log what happened.
#[derive(Debug, PartialEq)]
pub enum InstallOutcome {
    /// We added our `notify` key.
    Installed,
    /// A `notify` key already existed (possibly ours from a prior run); we
    /// left the user's config untouched.
    AlreadyConfigured,
}

/// Given the current `config.toml` contents (or None if absent), return the
/// updated contents that additively set `notify = [script]`, preserving all
/// other keys. Returns None if a `notify` key already exists (don't clobber).
///
/// Pure + total so it can be unit-tested without touching the filesystem.
pub fn merged_config(existing: Option<&str>, script_path: &str) -> Result<Option<String>> {
    let mut doc: toml::Table = match existing {
        Some(s) if !s.trim().is_empty() => {
            toml::from_str(s).context("parse existing codex config.toml")?
        }
        _ => toml::Table::new(),
    };
    if doc.contains_key("notify") {
        return Ok(None);
    }
    doc.insert(
        "notify".to_string(),
        toml::Value::Array(vec![toml::Value::String(script_path.to_string())]),
    );
    Ok(Some(
        toml::to_string_pretty(&doc).context("serialize codex config.toml")?,
    ))
}

/// Install the notify script and additively wire it into the user's real
/// Codex config. Idempotent: rewrites the script each boot (cheap) but never
/// overwrites an existing `notify` key.
pub fn install() -> Result<InstallOutcome> {
    let dir = app_dir()?;
    std::fs::create_dir_all(&dir).context("create app dir")?;
    let script = notify_script_path()?;
    std::fs::write(&script, NOTIFY_SCRIPT).context("write codex-notify.sh")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
    }

    let cfg_path = codex_config_path()?;
    let existing = std::fs::read_to_string(&cfg_path).ok();
    match merged_config(existing.as_deref(), &script.to_string_lossy())? {
        Some(updated) => {
            if let Some(parent) = cfg_path.parent() {
                std::fs::create_dir_all(parent).context("create ~/.codex")?;
            }
            std::fs::write(&cfg_path, updated).context("write codex config.toml")?;
            tracing::info!(path = %cfg_path.display(), "wired codex notify hook");
            Ok(InstallOutcome::Installed)
        }
        None => {
            tracing::info!(
                path = %cfg_path.display(),
                "codex config already has a notify key; left untouched"
            );
            Ok(InstallOutcome::AlreadyConfigured)
        }
    }
}

/// Direct argv transport, so Codex does not need Bash or shell quoting.
/// This adapter is completion-only; it never reports input/approval coverage.
pub fn companion_notify_argv(
    port: u16,
    token: &str,
    epoch: &str,
    python: &std::path::Path,
    helper: &std::path::Path,
) -> Result<Vec<String>> {
    anyhow::ensure!(
        python.is_absolute() && helper.is_absolute(),
        "hook adapter paths must be absolute"
    );
    anyhow::ensure!(
        !epoch.is_empty() && epoch.len() <= 128 && !epoch.chars().any(char::is_control),
        "invalid hook epoch"
    );
    Ok(vec![
        python.to_string_lossy().into_owned(),
        "-I".into(),
        helper.to_string_lossy().into_owned(),
        port.to_string(),
        token.into(),
        epoch.into(),
        "codex".into(),
        "notify".into(),
    ])
}

/// Preserve every pre-existing notify, including custom user programs. An
/// AlreadyConfigured result means companion coverage is not installed here.
pub fn merged_companion_config(existing: Option<&str>, argv: &[String]) -> Result<Option<String>> {
    let mut doc: toml::Table = match existing {
        Some(s) if !s.trim().is_empty() => toml::from_str(s).context("parse codex config")?,
        _ => toml::Table::new(),
    };
    if doc.contains_key("notify") {
        return Ok(None);
    }
    doc.insert(
        "notify".into(),
        toml::Value::Array(argv.iter().cloned().map(toml::Value::String).collect()),
    );
    Ok(Some(toml::to_string_pretty(&doc)?))
}

fn managed_notify_argv(existing: &str, expected: &[String]) -> Result<bool> {
    let doc: toml::Table = toml::from_str(existing).context("parse codex config")?;
    Ok(doc
        .get("notify")
        .and_then(toml::Value::as_array)
        .is_some_and(|args| {
            args.len() == expected.len()
                && args
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| a.as_str() == Some(b.as_str()))
        }))
}

fn companion_script(argv: &[String]) -> Result<String> {
    if cfg!(windows) {
        Ok(format!(
            "import sys\nsys.argv = {} + sys.argv[1:]\n{}",
            serde_json::to_string(&argv[2..])?,
            crate::claude_hooks::COMPANION_HELPER
        ))
    } else {
        let command = argv
            .iter()
            .map(|s| crate::claude_hooks::shell_quote(s))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(format!("#!/bin/sh\nexec {command} \"$@\"\n"))
    }
}

// Callback failures must never suppress the original notification. exec preserves
// its argv, stdio and (on Unix) exit/signal semantics without a timeout or shell.
const CHAIN_SCRIPT: &str = include_str!("codex_notify_chain.py");

fn chain_script(argv: &[String]) -> Result<String> {
    Ok(format!(
        "CALLBACK = {}\nCALLBACK_ARGV = {}\n{}",
        serde_json::to_string(crate::claude_hooks::COMPANION_HELPER)?,
        serde_json::to_string(&argv[2..])?,
        CHAIN_SCRIPT
    ))
}

fn chain_notify(doc: &toml::Table, prefix: &[String]) -> Result<Option<Vec<String>>> {
    let Some(value) = doc.get("notify") else {
        return Ok(None);
    };
    let Some(args) = value.as_array() else {
        return Ok(None);
    };
    // Runtime location can change between development and a bundled build.
    // Ownership comes from the exact managed asset path and fixed argv shape,
    // not the previous interpreter's location.
    if args.len() < prefix.len()
        || !args
            .first()
            .and_then(toml::Value::as_str)
            .is_some_and(|s| std::path::Path::new(s).is_absolute() && !s.contains('\0'))
        || !args
            .iter()
            .skip(1)
            .zip(prefix.iter().skip(1))
            .all(|(a, b)| a.as_str() == Some(b.as_str()))
    {
        return Ok(None);
    }
    let original = args[prefix.len()..]
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .context("invalid managed notify argument")
        })
        .collect::<Result<Vec<_>>>()?;
    validate_original(&original)?;
    Ok(Some(original))
}

fn validate_original(argv: &[String]) -> Result<()> {
    anyhow::ensure!(
        !argv.is_empty() && !argv[0].is_empty() && argv.iter().all(|s| !s.contains('\0')),
        "invalid original notify argv"
    );
    Ok(())
}

/// Explicit user opt-in only: retain an existing notify argv and append the
/// completion callback. Normal refresh thereafter keeps that argv unchanged.
/// Call under the same attention transition gate as normal hook refresh.
/// Does not restart Codex; a running Codex may need relaunch to load its config.
pub fn install_with_companion_chaining(
    port: u16,
    token: &str,
    epoch: &str,
) -> Result<InstallOutcome> {
    install_companion(port, token, epoch, true, false)
}

pub fn install_with_companion(port: u16, token: &str, epoch: &str) -> Result<InstallOutcome> {
    install_with_companion_preview(port, token, epoch, false)
}

pub fn install_with_companion_preview(
    port: u16,
    token: &str,
    epoch: &str,
    previews_enabled: bool,
) -> Result<InstallOutcome> {
    install_companion(port, token, epoch, false, previews_enabled)
}

fn install_companion(
    port: u16,
    token: &str,
    epoch: &str,
    opt_in: bool,
    previews_enabled: bool,
) -> Result<InstallOutcome> {
    let python = crate::claude_hooks::companion_runtime()?;
    let dir = app_dir()?;
    let path = codex_config_path()?;
    install_companion_preview_at(
        port,
        token,
        epoch,
        opt_in,
        &python,
        &dir,
        &path,
        previews_enabled,
    )
}

#[cfg(all(test, unix))]
fn install_companion_at(
    port: u16,
    token: &str,
    epoch: &str,
    opt_in: bool,
    python: &std::path::Path,
    dir: &std::path::Path,
    path: &std::path::Path,
) -> Result<InstallOutcome> {
    install_companion_preview_at(port, token, epoch, opt_in, python, dir, path, false)
}

fn install_companion_preview_at(
    port: u16,
    token: &str,
    epoch: &str,
    opt_in: bool,
    python: &std::path::Path,
    dir: &std::path::Path,
    path: &std::path::Path,
    previews_enabled: bool,
) -> Result<InstallOutcome> {
    let helper = dir.join("agent-hook-helper.py");
    let mut argv = companion_notify_argv(port, token, epoch, python, &helper)?;
    if previews_enabled {
        argv.push("--response-previews".into());
    }
    // Preserve parse/read failures rather than overwriting an unreadable config.
    let existing = match std::fs::read_to_string(path) {
        Ok(s) => Some(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).context("read codex config"),
    };
    let chain_path = dir.join("codex-notify-chain.py");
    let chain_prefix = vec![
        python.to_string_lossy().into_owned(),
        "-I".into(),
        chain_path.to_string_lossy().into_owned(),
        "--".into(),
    ];
    let mut doc: toml::Table = match existing.as_deref() {
        Some(s) if !s.trim().is_empty() => toml::from_str(s).context("parse codex config")?,
        _ => toml::Table::new(),
    };
    let chained = chain_notify(&doc, &chain_prefix)?;
    if chained.is_some() || (opt_in && doc.contains_key("notify")) {
        anyhow::ensure!(
            !cfg!(windows),
            "notify chaining currently supports Unix exec semantics only"
        );
        let original = match chained.as_ref() {
            Some(original) => original.clone(),
            None => doc["notify"]
                .as_array()
                .context("notify must be an argv array")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_owned)
                        .context("notify arguments must be strings")
                })
                .collect::<Result<Vec<_>>>()?,
        };
        validate_original(&original)?;
        // Refuse to wrap our legacy callback or a malformed chain recursively.
        anyhow::ensure!(
            !original.iter().any(|s| s == &chain_prefix[2]
                || s == &dir.join("codex-notify.sh").to_string_lossy()
                || s == &dir.join("codex-notify.py").to_string_lossy()),
            "notify already references a managed adapter"
        );
        std::fs::create_dir_all(dir)?;
        // Atomic rotation: active Codex processes must never read a partial script.
        let mut asset = tempfile::NamedTempFile::new_in(dir)?;
        use std::io::Write;
        asset.write_all(chain_script(&argv)?.as_bytes())?;
        asset
            .persist(&chain_path)
            .map_err(|e| e.error)
            .context("rotate notify chain")?;
        let runtime_changed = doc["notify"]
            .as_array()
            .and_then(|args| args.first())
            .and_then(toml::Value::as_str)
            != Some(chain_prefix[0].as_str());
        if chained.is_none() || runtime_changed {
            let notify = chain_prefix
                .into_iter()
                .chain(original)
                .map(toml::Value::String)
                .collect();
            doc.insert("notify".into(), toml::Value::Array(notify));
            // Config exists in this branch; atomic replacement preserves the old
            // command if writing fails. Restrictive tempfile permissions protect argv.
            let mut config =
                tempfile::NamedTempFile::new_in(path.parent().context("config parent")?)?;
            config.write_all(toml::to_string_pretty(&doc)?.as_bytes())?;
            config
                .persist(path)
                .map_err(|e| e.error)
                .context("install notify chain")?;
        }
        return Ok(InstallOutcome::Installed);
    }
    if cfg!(windows)
        && existing
            .as_deref()
            .map(|s| {
                managed_notify_argv(
                    s,
                    &[dir.join("codex-notify.sh").to_string_lossy().into_owned()],
                )
            })
            .transpose()?
            .unwrap_or(false)
    {
        anyhow::bail!("unsupported hook adapter: existing Codex Bash notify on Windows; notify key left unchanged");
    }
    let managed_script = if cfg!(windows) {
        dir.join("codex-notify.py")
    } else {
        dir.join("codex-notify.sh")
    };
    let notify = if cfg!(windows) {
        vec![
            python.to_string_lossy().into_owned(),
            "-I".into(),
            managed_script.to_string_lossy().into_owned(),
        ]
    } else {
        vec![managed_script.to_string_lossy().into_owned()]
    };
    let managed = existing
        .as_deref()
        .map(|s| managed_notify_argv(s, &notify))
        .transpose()?
        .unwrap_or(false);
    let updated = if managed {
        None
    } else {
        let Some(updated) = merged_companion_config(existing.as_deref(), &notify)? else {
            return Ok(InstallOutcome::AlreadyConfigured);
        };
        Some(updated)
    };
    std::fs::create_dir_all(dir)?;
    std::fs::write(&helper, crate::claude_hooks::COMPANION_HELPER)?;
    // Existing managed notify key stays byte-for-byte untouched; rotate our asset.
    std::fs::write(&managed_script, companion_script(&argv)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&managed_script, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Some(updated) = updated {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, updated)?;
    }
    Ok(InstallOutcome::Installed)
}

#[cfg(test)]
#[path = "codex_hooks_chain_tests.rs"]
mod chain_tests;

#[cfg(test)]
#[path = "codex_hooks_companion_tests.rs"]
mod companion_tests;

#[cfg(test)]
#[path = "codex_hook_preview_tests.rs"]
mod preview_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_notify_to_empty_config() {
        let out = merged_config(None, "/x/codex-notify.sh").unwrap().unwrap();
        let doc: toml::Table = toml::from_str(&out).unwrap();
        let arr = doc["notify"].as_array().unwrap();
        assert_eq!(arr[0].as_str().unwrap(), "/x/codex-notify.sh");
    }

    #[test]
    fn preserves_existing_keys_when_adding_notify() {
        let existing = r#"
model = "gpt-5.5"
[projects."/tmp"]
trust_level = "trusted"
[mcp_servers.context7]
url = "https://mcp.context7.com/mcp"
"#;
        let out = merged_config(Some(existing), "/x/codex-notify.sh")
            .unwrap()
            .unwrap();
        let doc: toml::Table = toml::from_str(&out).unwrap();
        // Our key added...
        assert!(doc.contains_key("notify"));
        // ...and everything preserved.
        assert_eq!(doc["model"].as_str().unwrap(), "gpt-5.5");
        assert!(doc["projects"].as_table().unwrap().contains_key("/tmp"));
        assert!(doc["mcp_servers"]
            .as_table()
            .unwrap()
            .contains_key("context7"));
    }

    #[test]
    fn does_not_clobber_existing_notify() {
        let existing = r#"notify = ["/someone/elses/script.sh"]
model = "gpt-5.5"
"#;
        let out = merged_config(Some(existing), "/x/codex-notify.sh").unwrap();
        assert!(out.is_none(), "must not overwrite a user's existing notify");
    }

    #[test]
    fn script_targets_control_route_with_pane_and_waiting() {
        assert!(NOTIFY_SCRIPT.contains("/agent_status"));
        assert!(NOTIFY_SCRIPT.contains("$CCIE_PANE_ID"));
        assert!(NOTIFY_SCRIPT.contains("\\\"state\\\":\\\"waiting\\\""));
        assert!(NOTIFY_SCRIPT.contains("\\\"agentType\\\":\\\"codex\\\""));
        assert!(NOTIFY_SCRIPT.contains("browser-control.json"));
    }
}
