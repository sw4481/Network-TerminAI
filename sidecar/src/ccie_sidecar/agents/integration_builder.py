"""Build inactive, declarative REST integrations; never execute product API calls."""
from __future__ import annotations

import json
import re

import yaml

from ccie_sidecar.agents.api_catalog_update import ApiCatalogUpdater

_METHODS = {"get", "head", "options", "post", "put", "patch", "delete", "trace"}


def parse_openapi(text, source="uploaded") -> dict:
    """Return a deterministic complete inventory, independent of a user's task."""
    document = ApiCatalogUpdater._bounded_tree(yaml.safe_load(text))
    if not isinstance(document, dict) or not (document.get("openapi") or document.get("swagger")):
        raise ValueError("Expected an OpenAPI 2/3 document.")
    operations, fields = [], {}
    resolver = ApiCatalogUpdater(sources={})
    for path, item in document.get("paths", {}).items():
        for method, operation in item.items():
            if method not in _METHODS:
                continue
            parameters = {}
            body = None
            for raw in item.get("parameters", []) + operation.get("parameters", []):
                parameter = resolver._resolve(raw, document)
                location = parameter.get("in")
                schema = parameter.get("schema") or {key: parameter[key] for key in
                    ("type", "format", "items", "enum", "default", "minimum", "maximum") if key in parameter}
                if location == "body":
                    body = {"content_type": (operation.get("consumes") or document.get("consumes") or
                                             ["application/json"])[0],
                            "required": bool(parameter.get("required")), "schema": schema}
                    continue
                normalized = {"name": parameter["name"], "in": location,
                              "required": bool(parameter.get("required")), "schema": schema}
                parameters[(parameter["name"], location)] = normalized
                if location == "header":
                    name = parameter["name"]
                    key = re.sub(r"\W+", "_", name).strip("_").lower()
                    fields[key] = {"key": key, "label": name, "required": bool(parameter.get("required")),
                        "secret": False, "default": str(schema.get("default", "")), "location": location, "name": name}
            operations.append({"id": operation.get("operationId") or f"{method}_{path}",
                "method": method.upper(), "path": path,
                "summary": operation.get("summary") or operation.get("description") or f"{method.upper()} {path}",
                "read_only": method in {"get", "head", "options"} or operation.get("x-read-only") is True,
                "parameters": list(parameters.values()), "request_body": body or operation.get("requestBody")})
    info = document.get("info", {})
    servers = [server["url"] for server in document.get("servers", [])]
    if document.get("swagger") and document.get("host"):
        servers = [f"{scheme}://{document['host']}{document.get('basePath', '')}" for scheme in
                   document.get("schemes", ["https"])]
    auth = {"type": "none"}
    for requirement in document.get("security", []):
        for name in requirement:
            if document.get("securityDefinitions", {}).get(name, {}).get("type") == "basic":
                auth = {"type": "basic"}
    return {"name": info.get("title", "Custom integration"), "description": info.get("description", ""),
        "instructions": "Use the documented catalog. Mutations require exact-request approval.",
        "servers": servers, "auth": auth,
        "fields": list(fields.values()), "operations": operations,
        "test_operation": next((op["id"] for op in operations if op["read_only"]), None),
        "sources": [source], "warnings": []}


def build_definition(message, documents, history=None, current=None, *, model=None, fetcher=None) -> dict:
    """Return JSON-serializable conversation output for Rust forwarding."""
    definition = parse_openapi(documents[0]["text"], documents[0].get("name", "uploaded"))
    return {"reply": f"Prepared {len(definition['operations'])} documented operations for review; inactive.",
            "definition": definition, "questions": []}
