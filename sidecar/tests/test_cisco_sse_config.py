import sqlite3
from pathlib import Path
from types import SimpleNamespace

import pytest

from ccie_sidecar import cisco_sse_config as config


def test_db_first_even_blank_then_env_fallback(tmp_path, monkeypatch):
    path = tmp_path / "sessions.db"
    monkeypatch.setattr(config, "_db_path", lambda: path)
    monkeypatch.setenv("CISCO_SSE_API_KEY", "env-key")
    monkeypatch.setenv("CISCO_SSE_API_SECRET", "env-secret")
    monkeypatch.setenv("CISCO_SSE_DEPLOYMENT", "australia")
    monkeypatch.setenv("CISCO_SSE_CHILD_ORG_ID", "123")
    assert config.get_cisco_sse_config() == {"api_key": "env-key", "api_secret": "env-secret", "deployment": "australia", "child_org_id": "123"}
    with sqlite3.connect(path) as conn:
        conn.execute("CREATE TABLE cisco_sse_config (id INTEGER PRIMARY KEY, api_key TEXT, api_secret TEXT, deployment TEXT, child_org_id TEXT)")
        conn.execute("INSERT INTO cisco_sse_config VALUES (1, 'db-key', 'db-secret', 'global', NULL)")
    assert config.get_cisco_sse_config() == {"api_key": "db-key", "api_secret": "db-secret", "deployment": "global", "child_org_id": None}
    with sqlite3.connect(path) as conn:
        conn.execute("UPDATE cisco_sse_config SET api_key='' WHERE id=1")
    assert config.get_cisco_sse_config()["api_key"] == ""


def test_linux_xdg_saved_db_supersedes_env_and_rereads(tmp_path, monkeypatch):
    monkeypatch.setattr(config.os, "uname", lambda: SimpleNamespace(sysname="Linux"))
    monkeypatch.setattr(Path, "home", lambda: tmp_path / "home")
    xdg = tmp_path / "xdg-config"
    monkeypatch.setenv("XDG_CONFIG_HOME", str(xdg))
    monkeypatch.setenv("CISCO_SSE_API_KEY", "stale-env-key")
    monkeypatch.setenv("CISCO_SSE_API_SECRET", "stale-env-secret")
    path = xdg / "ccie-terminal" / "sessions.db"
    path.parent.mkdir(parents=True)
    with sqlite3.connect(path) as conn:
        conn.execute("CREATE TABLE cisco_sse_config (id INTEGER PRIMARY KEY, api_key TEXT, api_secret TEXT, deployment TEXT, child_org_id TEXT)")
        conn.execute("INSERT INTO cisco_sse_config VALUES (1, 'saved-key', 'saved-secret', 'global', '')")
    assert config.get_cisco_sse_config()["api_key"] == "saved-key"
    with sqlite3.connect(path) as conn:
        conn.execute("UPDATE cisco_sse_config SET api_key='updated-key', deployment='australia', child_org_id='42' WHERE id=1")
    assert config.get_cisco_sse_config() == {"api_key": "updated-key", "api_secret": "saved-secret", "deployment": "australia", "child_org_id": "42"}


@pytest.mark.parametrize("xdg", ["", "relative/config"])
def test_linux_ignores_nonabsolute_xdg(tmp_path, monkeypatch, xdg):
    monkeypatch.setattr(config.os, "uname", lambda: SimpleNamespace(sysname="Linux"))
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    monkeypatch.setenv("XDG_CONFIG_HOME", xdg)
    assert config._db_path() == tmp_path / ".config" / "ccie-terminal" / "sessions.db"


def test_macos_ignores_xdg(tmp_path, monkeypatch):
    monkeypatch.setattr(config.os, "uname", lambda: SimpleNamespace(sysname="Darwin"))
    monkeypatch.setattr(Path, "home", lambda: tmp_path)
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path / "xdg"))
    assert config._db_path() == tmp_path / "Library" / "Application Support" / "ccie-terminal" / "sessions.db"


def test_unset_and_default_deployment(tmp_path, monkeypatch):
    monkeypatch.setattr(config, "_db_path", lambda: tmp_path / "missing.db")
    for name in ("API_KEY", "API_SECRET", "DEPLOYMENT", "CHILD_ORG_ID"):
        monkeypatch.delenv("CISCO_SSE_" + name, raising=False)
    assert config.get_cisco_sse_config() is None
    monkeypatch.setenv("CISCO_SSE_API_KEY", "key")
    assert config.get_cisco_sse_config() == {"api_key": "key", "api_secret": "", "deployment": "global", "child_org_id": None}
