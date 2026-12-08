"""DB-first Cisco Secure Access settings (existing plaintext sessions.db contract)."""
from __future__ import annotations

import os
import sqlite3
from pathlib import Path
from typing import Any


def _db_path() -> Path:
    if os.name == "nt":
        directory = Path(os.environ.get("APPDATA", ""))
    elif os.uname().sysname == "Darwin":
        directory = Path.home() / "Library" / "Application Support"
    else:
        xdg = os.environ.get("XDG_CONFIG_HOME", "")
        directory = Path(xdg) if xdg and Path(xdg).is_absolute() else Path.home() / ".config"
    return directory / "ccie-terminal" / "sessions.db"


def _from_env() -> dict[str, Any] | None:
    key = os.environ.get("CISCO_SSE_API_KEY")
    secret = os.environ.get("CISCO_SSE_API_SECRET")
    if key is None and secret is None:
        return None
    return {
        "api_key": key or "",
        "api_secret": secret or "",
        "deployment": os.environ.get("CISCO_SSE_DEPLOYMENT", "global"),
        "child_org_id": os.environ.get("CISCO_SSE_CHILD_ORG_ID") or None,
    }


def get_cisco_sse_config() -> dict[str, Any] | None:
    """Read each call so saved settings supersede a running MCP's old environment.

    An existing blank DB row remains authoritative, never reviving old env keys.
    """
    path = _db_path()
    if path.exists():
        try:
            conn = sqlite3.connect(f"{path.as_uri()}?mode=ro", uri=True, timeout=1)
            try:
                row = conn.execute(
                    "SELECT api_key, api_secret, deployment, child_org_id "
                    "FROM cisco_sse_config WHERE id=1"
                ).fetchone()
            finally:
                conn.close()
        except sqlite3.OperationalError as exc:
            # An older app has no SSE table yet. Other DB failures must not
            # silently resurrect stale environment credentials.
            if "no such table" not in str(exc):
                return {}
        except sqlite3.Error:
            return {}
        else:
            if row is not None:
                return dict(zip(("api_key", "api_secret", "deployment", "child_org_id"), row))
    return _from_env()
