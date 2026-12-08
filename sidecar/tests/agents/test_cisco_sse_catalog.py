"""Published SSE operations, not a generic helper-only catalog."""
import json
from pathlib import Path

import pytest
import yaml
from unittest.mock import Mock

from ccie_sidecar.agents.catalog_grounding import CatalogGroundingError, install_catalog_grounding

ROOT = Path(__file__).resolve().parents[3] / "bundled-agents" / "cisco-sse"


def test_sse_manifest_and_coverage():
    manifest = yaml.safe_load((ROOT / "AGENT.md").read_text().split("---", 2)[1])
    assert manifest["name"] == "cisco-sse"
    assert manifest["engine"] == "deepagents"
    assert manifest["execution-mode"] == "react-code"
    assert manifest["attached-tools"] == [{"id": "cisco_sse", "catalog": "tools.json", "default-blast-radius-allowed": "destructive"}]
    records = json.loads((ROOT / "tools.json").read_text())
    endpoints = {(r["endpoint"]["method"], r["endpoint"]["path"]) for r in records}
    assert ("GET", "/deployments/v2/networktunnelgroups") in endpoints
    assert len(endpoints) == len(records)
    assert {p.split("/")[1] for _, p in endpoints} == {"admin", "deployments", "investigate", "policies", "reports"}
    assert all("topmillion" not in path and not path.startswith("/auth/") for _, path in endpoints)
    for family in ("admin", "deployments", "policies", "reports"):
        assert any(r["endpoint"]["path"].startswith(f"/{family}/") and "{" in r["endpoint"]["path"] for r in records)
    for family in ("admin", "deployments", "investigate", "policies", "reports"):
        assert any(r["endpoint"]["path"].startswith(f"/{family}/") and r["api_details"]["request_body"] for r in records)
    assert all(r["api_update"]["source_sha256"] and "security" in r["api_details"] for r in records)


def test_sse_discovery_authorizes_real_helper_only_after_lookup():
    entries = json.loads((ROOT / "tools.json").read_text())
    helper = Mock(return_value=json.dumps({"status_code": 200, "data": [], "error": None}))
    sandbox = {"cisco_sse_api_call": helper}
    index = install_catalog_grounding(sandbox, [{"id": "cisco_sse", "entries": entries}])
    assert index.catalog_ids == ["cisco_sse"]
    call = sandbox["cisco_sse_api_call"]
    with pytest.raises(CatalogGroundingError):
        call("GET", "/deployments/v2/networktunnelgroups")
    result = index.search("listNetworkTunnelGroups", "cisco_sse", limit=1)
    assert result["matches"][0]["path"] == "/deployments/v2/networktunnelgroups"
    detail = index.describe("/deployments/v2/networktunnelgroups", "cisco_sse", method="GET")
    assert detail["matches"]
    call("GET", "/deployments/v2/networktunnelgroups", query_params={"limit": 1})
    helper.assert_called_once_with("GET", "/deployments/v2/networktunnelgroups", query_params={"limit": 1})
    for path in ("/auth/v2/token", "/investigate/v2/topmillion", "/ers/config/networkdevice", "/v1/computers"):
        with pytest.raises(CatalogGroundingError):
            call("GET", path)
