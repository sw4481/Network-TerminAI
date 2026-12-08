"""Cisco SSE stdio MCP: one REST tool using the shared bounded client."""
from __future__ import annotations

import json
import sys
from typing import Any

from ccie_sidecar.cisco_sse import CiscoSseClient, _blast_radius, _validate_call
from ccie_sidecar.cisco_sse_config import get_cisco_sse_config

_client: CiscoSseClient | None = None


def _get_client() -> CiscoSseClient:
    global _client
    if _client is None:
        _client = CiscoSseClient(config_loader=get_cisco_sse_config)
    return _client


def get_blast_radius(method: str, path: str) -> str:
    return _blast_radius(method, path)


def call_api(method: str, path: str, body: Any = None, query_params: dict | None = None) -> dict:
    return _get_client().call(method, path, body, query_params)


def get_tool_description() -> str:
    return (
        "Call Cisco SSE (Cisco Secure Access), not AMP, ISE or Umbrella. "
        "Host, TLS and authentication come from saved settings. Discover documented "
        "operations and inspect parameters/scopes before calling relative resource paths "
        "under /admin/v2, /deployments/v2, /investigate/v2, /policies/v2 or /reports/v2. "
        "Use documented small page sizes/filters; responses are bounded, not automatically paginated. "
        "GET=low, DELETE=destructive, other writes=medium (metadata only, not an approval gate)."
    )


def handle_request(request: Any) -> dict | None:
    if not isinstance(request, dict):
        return {"jsonrpc": "2.0", "id": None, "error": {"code": -32600, "message": "Invalid request"}}
    req_id, method = request.get("id"), request.get("method")
    if "id" not in request and method in ("notifications/initialized", "notifications/cancelled"):
        return None

    def error(message: str, code: int = -32602) -> dict:
        return {"jsonrpc": "2.0", "id": req_id, "error": {"code": code, "message": message}}

    if method == "initialize":
        result = {"protocolVersion": "2024-11-05", "serverInfo": {"name": "cisco-sse-mcp", "version": "1.0.0"}, "capabilities": {"tools": {}}}
    elif method == "tools/list":
        result = {"tools": [{"name": "cisco_sse_api_call", "description": get_tool_description(), "inputSchema": {
            "type": "object", "properties": {
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]},
                "path": {"type": "string"},
                "body": {"type": ["object", "array", "null"]},
                "query_params": {"type": ["object", "null"]},
            }, "required": ["method", "path"], "additionalProperties": False,
        }}]}
    elif method == "tools/call":
        params = request.get("params")
        if not isinstance(params, dict) or params.get("name") != "cisco_sse_api_call":
            return error("Unknown tool or invalid params")
        args = params.get("arguments")
        if not isinstance(args, dict) or set(args) - {"method", "path", "body", "query_params"}:
            return error("Invalid tool arguments")
        method, path = args.get("method"), args.get("path")
        body, query = args.get("body"), args.get("query_params")
        try:
            _validate_call(method, path, body, query)
        except ValueError as exc:
            return error(str(exc))
        response = call_api(method, path, body, query)
        text = (f"Error: {response['error']}\nStatus: {response['status_code']}" if response["error"]
                else json.dumps(response["data"]))
        result = {"content": [{"type": "text", "text": text}], "blast_radius": response["blast_radius"], "isError": bool(response["error"])}
    elif method == "ping":
        result = {}
    else:
        return error("Method not found", -32601)
    return {"jsonrpc": "2.0", "id": req_id, "result": result}


def main() -> None:
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            response = handle_request(json.loads(line))
        except (ValueError, RecursionError):
            response = {"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "Parse error"}}
        except Exception:
            # Never echo input or exception strings: they can contain credentials.
            response = {"jsonrpc": "2.0", "id": None, "error": {"code": -32603, "message": "Internal error"}}
        if response is not None:
            print(json.dumps(response), flush=True)


if __name__ == "__main__":
    main()
