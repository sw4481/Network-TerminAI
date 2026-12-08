"""SSE refresh uses real publisher auth semantics without widening transport scope."""
import copy
import json

import pytest

from ccie_sidecar.agents.api_catalog_update import ApiCatalogUpdater


def test_sse_product_and_real_oauth_definition():
    updater = ApiCatalogUpdater()
    assert updater._catalog_id("cisco-sse") == "cisco_sse"
    config = updater.sources["cisco_sse"]
    document = {"components": {"securitySchemes": {"oauthFlow": {
        "type": "oauth2", "description": "client credential flow", "flows": {
            "clientCredentials": {"tokenUrl": "https://api.sse.cisco.com/auth/v2/token",
                "scopes": {"deployments.networktunnelgroups:read": "Read network tunnel groups deployments"}}}}}}}
    assert updater._security_supported([{"oauthFlow": ["deployments.networktunnelgroups:read"]}], document, config)
    bad = copy.deepcopy(document)
    bad["components"]["securitySchemes"]["oauthFlow"]["flows"]["clientCredentials"]["tokenUrl"] = "https://api.umbrella.com/auth/v2/token"
    assert not updater._security_supported([{"oauthFlow": []}], bad, config)


def test_refresh_never_reintroduces_auth_or_topmillion():
    updater = ApiCatalogUpdater()
    config = updater.sources["cisco_sse"]
    for path in ("/auth/v2/token", "/investigate/v2/topmillion", "/investigate/v2/topmillion/", "/investigate/v2/topmillion/{limit}", "/investigate/v2/%74opmillion"):
        with pytest.raises(ValueError):
            updater._path(path, config)
    assert updater._path("/deployments/v2/networktunnelgroups", config)


def test_sse_refresh_normalizes_actual_server_and_oauth_shapes():
    updater = ApiCatalogUpdater()
    config = copy.deepcopy(updater.sources["cisco_sse"])
    config["roots"] = [next(url for url in config["roots"] if "network_tunnel_groups" in url)]
    document = {"openapi": "3.0.2", "info": {"version": "1.0.0"},
        "servers": [{"url": "https://api.sse.cisco.com/{basePath}",
                     "variables": {"basePath": {"default": "deployments/v2"}}}],
        "components": {"securitySchemes": {"oauthFlow": {"type": "oauth2", "flows": {
            "clientCredentials": {"tokenUrl": "https://api.sse.cisco.com/auth/v2/token",
                "scopes": {"deployments.networktunnelgroups:read": "Read network tunnel groups deployments"}}}}},
            "parameters": {"limit": {"name": "limit", "in": "query", "description": "Maximum number of items.", "style": "form", "explode": True, "schema": {"type": "integer", "maximum": 100}}}},
        "paths": {"/networktunnelgroups": {"get": {"operationId": "listNetworkTunnelGroups",
            "security": [{"oauthFlow": ["deployments.networktunnelgroups:read"]}],
            "parameters": [{"$ref": "#/components/parameters/limit"}]}}}}
    # UEBA repeats the top-level server identically on every operation.
    document["paths"]["/networktunnelgroups"]["get"]["servers"] = copy.deepcopy(document["servers"])
    updater = ApiCatalogUpdater(sources={"cisco_sse": config}, fetcher=lambda _: json.dumps(document).encode())
    result = updater.collect_candidates("cisco-sse")
    assert len(result["candidates"]) == 1
    record = result["candidates"][0]
    assert record["endpoint"] == {"method": "GET", "path": "/deployments/v2/networktunnelgroups"}
    assert record["args"]["limit"]["maximum"] == 100
    assert record["args"]["limit"]["description"] == "Maximum number of items."
    assert record["api_details"]["parameters"][0]["description"] == "Maximum number of items."
    assert record["api_details"]["parameters"][0]["style"] == "form"
    assert record["api_details"]["parameters"][0]["explode"] is True
    assert record["api_details"]["security"] == [{"oauthFlow": ["deployments.networktunnelgroups:read"]}]
    document["paths"]["/networktunnelgroups"]["get"]["servers"] = [{"url": "https://untrusted.example/api"}]
    assert updater.collect_candidates("cisco-sse")["candidates"] == []


def test_sse_sources_reject_other_products_and_unverified_assets():
    updater = ApiCatalogUpdater()
    config = updater.sources["cisco_sse"]
    for url in ("https://api.sse.cisco.com/deployments/v2/networktunnelgroups",
                "https://pubhub.devnetcloud.com/media/cloud-security-apis-in-eft/docs/umbrella.json",
                "https://pubhub.devnetcloud.com/media/cloud-security-apis-in-eft/docs/secure-access/reference/admin/guessed.yaml"):
        with pytest.raises(ValueError):
            updater._approved_url(url, config)
