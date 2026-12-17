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
    operations, fields, warnings = [], {}, []
    resolver = ApiCatalogUpdater(sources={})
    for path, raw_item in document.get("paths", {}).items():
        item, seen = raw_item, set()
        try:
            # Follow the path alias only; resolve each operation's inputs independently.
            while isinstance(item, dict) and "$ref" in item:
                reference = item["$ref"]
                if not isinstance(reference, str) or not reference.startswith("#/") or reference in seen or len(seen) >= 32:
                    raise ValueError("External or cyclic path reference skipped.")
                seen.add(reference)
                item = document
                for part in reference[2:].split("/"):
                    item = item[part.replace("~1", "/").replace("~0", "~")]
        except (ValueError, KeyError, TypeError):
            warnings.append(f"Unresolved path item: {path}")
            continue
        if not isinstance(item, dict):
            warnings.append(f"Invalid path item: {path}")
            continue
        for method, operation in item.items():
            if method not in _METHODS:
                continue
            parameters, unresolved_parameters = {}, []
            body = None
            for raw in item.get("parameters", []) + operation.get("parameters", []):
                try:
                    parameter = resolver._resolve(raw, document)
                except ValueError as error:
                    warnings.append(f"Unresolved parameter for {method.upper()} {path}: {error}")
                    unresolved_parameters.append(raw)
                    continue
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
            request_body = operation.get("requestBody")
            try:
                request_body = resolver._resolve(request_body, document)
            except ValueError as error:
                warnings.append(f"Unresolved body for {method.upper()} {path}: {error}")
            if body is None and isinstance(request_body, dict) and request_body.get("content"):
                content_type, content = next(iter(request_body["content"].items()))
                body = {"content_type": content_type, "required": bool(request_body.get("required")),
                        "schema": content.get("schema", {})}
            operations.append({"id": operation.get("operationId") or f"{method}_{path}",
                "method": method.upper(), "path": path,
                "summary": operation.get("summary") or operation.get("description") or f"{method.upper()} {path}",
                "read_only": method in {"get", "head", "options"} or operation.get("x-read-only") is True,
                "parameters": list(parameters.values()) + unresolved_parameters, "request_body": body or request_body})
    info = document.get("info", {})
    servers = []
    for server in document.get("servers", []):
        url = server["url"]
        for variable, definition in server.get("variables", {}).items():
            if "default" in definition:
                url = url.replace("{" + variable + "}", str(definition["default"]))
        servers.append(url)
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
        "sources": [source], "warnings": warnings}


def build_definition(message, documents, history=None, current=None, *, model=None, fetcher=None) -> dict:
    """Return JSON-serializable conversation output for Rust forwarding."""
    definition = parse_openapi(documents[0]["text"], documents[0].get("name", "uploaded"))
    return {"reply": f"Prepared {len(definition['operations'])} documented operations for review; inactive.",
            "definition": definition, "questions": []}
