"""Real extraction RPC fixture; only the configured external model is replaced."""
from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "src"))

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from pydantic import Field


class ExtractModel(BaseChatModel):
    observation_file: str | None = Field(default=None, exclude=True)

    @property
    def _llm_type(self):
        return "issue-30-configured-extraction"

    def bind_tools(self, tools, **kwargs):
        raise AssertionError("Document extraction must not bind executable tools")

    def _generate(self, messages, stop=None, run_manager=None, **kwargs):
        context = json.loads(messages[-1].text)
        message = context["message"]
        sys.stderr.write("ISSUE30_MODEL_CALLED\n")
        sys.stderr.flush()
        if self.observation_file:
            mode = re.search(r"__[a-z_]+__", message)
            with open(self.observation_file, "a", encoding="utf-8") as receipt:
                receipt.write(json.dumps({"mode": mode[0] if mode else "prose", "pid": os.getpid(),
                                          "method": "agent.custom_integration_extract_documents"}) + "\n")
        if "__slow_extract__" in message:
            sys.stderr.write("ISSUE30_SLOW_ENTERED\n")
            sys.stderr.flush()
            time.sleep(30)
        if "__late_extract__" in message:
            time.sleep(1)
        if "__fail_extract__" in message:
            raise RuntimeError("synthetic-extract-provider-detail")
        documents = context["documents"]
        first = next(doc for doc in documents if "GET /widgets lists widgets." in doc["text"])
        second = next(doc for doc in documents if "POST /admin/reset resets the service." in doc["text"])
        base_line = next(line for line in first["text"].splitlines() if line.startswith("Base URL: "))
        base = base_line.removeprefix("Base URL: ").strip()
        parameter = "Parameter tenant: in=query type=string required=true."
        request_body = "POST /admin/reset request body required=true content-type=application/json type=object, property reason type=string required=true."
        if "__enum_conflict_extract__" in message:
            request_body = request_body.replace("reason type=string required=true", "reason type=string enum=hard required=true")
        read_response = "GET /widgets returns 200 application/json type=object."
        write_response = "POST /admin/reset returns 200 application/json type=object."
        contract = {
            "openapi": "3.0.3", "info": {"title": "Inventory API", "version": "1.0.0"},
            "servers": [{"url": base}],
            "paths": {
                "/widgets": {"get": {
                    "summary": "GET /widgets lists widgets.",
                    "parameters": [{"name": "tenant", "in": "query", "required": True, "schema": {"type": "string"}}],
                    "responses": {"200": {"description": "200 application/json type=object", "content": {
                        "application/json": {"schema": {"type": "object"}},
                    }}},
                }},
                "/admin/reset": {"post": {
                    "summary": "POST /admin/reset resets the service.",
                    "requestBody": {"required": True, "content": {"application/json": {"schema": {
                        "type": "object", "properties": {"reason": {"type": "string"}}, "required": ["reason"],
                    }}}},
                    "responses": {"200": {"description": "200 application/json type=object", "content": {
                        "application/json": {"schema": {"type": "object"}},
                    }}},
                }},
            },
            "components": {"securitySchemes": {"basic": {"type": "http", "scheme": "basic"}}},
            "security": [{"basic": []}],
        }
        if "__enum_conflict_extract__" in message:
            contract["paths"]["/admin/reset"]["post"]["requestBody"]["content"]["application/json"]["schema"]["properties"]["reason"]["enum"] = ["hard"]
        evidence = []
        for pointer, document, quote in (
            ("/servers/0/url", first, base_line),
            ("/components/securitySchemes/basic", first, "Authentication: HTTP Basic."),
            ("/security", first, "Authentication: HTTP Basic."),
            ("/paths/~1widgets/get", first, "GET /widgets lists widgets."),
            ("/paths/~1widgets/get/parameters/0", first, parameter),
            ("/paths/~1widgets/get/responses/200", first, read_response),
            ("/paths/~1admin~1reset/post", second, "POST /admin/reset resets the service."),
            ("/paths/~1admin~1reset/post/requestBody", second, request_body),
            ("/paths/~1admin~1reset/post/responses/200", second, write_response),
        ):
            evidence.append({"pointer": pointer, "source_id": document["source_id"], "quote": quote})
        result = {"contract": contract, "evidence": evidence, "auth_status": "documented",
                  "completeness": {"kind": "prose_unproven", "status": "unknown"}, "gaps": [], "questions": []}
        auth_modes = {
            "__none_auth_extract__": (None, "Authentication: none."),
            "__bearer_extract__": ({"bearer": {"type": "http", "scheme": "bearer"}}, "Authentication: HTTP Bearer."),
            "__api_key_extract__": ({"apiKey": {"type": "apiKey", "name": "X-API-Key", "in": "header"}},
                                    "Authentication: API key in header X-API-Key."),
            "__oauth_extract__": ({"oauth2": {"type": "oauth2", "flows": {"clientCredentials": {
                "tokenUrl": "https://auth.private.invalid/token", "scopes": {"inventory:read": "inventory:read"},
            }}}}, "Authentication: OAuth2 clientCredentials tokenUrl=https://auth.private.invalid/token scopes=inventory:read."),
        }
        for mode, (schemes, quote) in auth_modes.items():
            if mode in message:
                result["evidence"] = [item for item in evidence if item["pointer"] not in {"/security", "/components/securitySchemes/basic"}]
                if schemes is None:
                    contract.pop("components")
                    contract["security"] = []
                    result["auth_status"] = "explicit_none"
                else:
                    contract["components"] = {"securitySchemes": schemes}
                    name = next(iter(schemes))
                    contract["security"] = [{name: ["inventory:read"] if name == "oauth2" else []}]
                    result["evidence"].append({"pointer": "/components/securitySchemes/" + name,
                                               "source_id": first["source_id"], "quote": quote})
                result["evidence"].append({"pointer": "/security", "source_id": first["source_id"], "quote": quote})
        if "__anonymous_alternative_extract__" in message:
            contract["security"] = [{"basic": []}, {}]
            result["evidence"].append({"pointer": "/security/1", "source_id": first["source_id"],
                                       "quote": "Anonymous access is permitted as an alternative to HTTP Basic."})
        if "__anonymous_operation_extract__" in message:
            contract["paths"]["/widgets"]["get"]["security"] = []
            result["evidence"].append({"pointer": "/paths/~1widgets/get/security", "source_id": first["source_id"],
                                       "quote": "GET /widgets permits anonymous access."})
        if "__anonymous_default_extract__" in message:
            contract["security"] = []
            contract["paths"]["/admin/reset"]["post"]["security"] = [{"basic": []}]
            result["evidence"] = [item for item in evidence if item["pointer"] not in {"/security", "/components/securitySchemes/basic"}]
            for pointer, document, quote in (
                ("/security", first, "Default authentication: none."),
                ("/components/securitySchemes/basic", second, "POST /admin/reset requires HTTP Basic."),
                ("/paths/~1admin~1reset/post/security", second, "POST /admin/reset requires HTTP Basic."),
            ):
                result["evidence"].append({"pointer": pointer, "source_id": document["source_id"], "quote": quote})
        if "__unknown_auth_extract__" in message:
            contract.pop("security")
            contract.pop("components")
            result["evidence"] = [item for item in evidence if item["pointer"] not in {"/security", "/components/securitySchemes/basic"}]
            result["auth_status"] = "unknown"
            result["gaps"] = [{"kind": "missing_contract", "source_ids": [first["source_id"]],
                               "message": "Authentication is not documented; anonymous access is not assumed."}]
            result["questions"] = ["Which authentication protocol is documented? Supply its specification, not credential values."]
        if "__conflict_extract__" in message:
            result["auth_status"] = "conflicting"
            result["gaps"] = [{"kind": "conflict", "source_ids": list(dict.fromkeys([first["source_id"], second["source_id"]])),
                               "message": "Authentication: HTTP Basic. conflicts with Authentication: Bearer. in the supplied sources."}]
            result["questions"] = ["Which authentication contract applies? Provide the corrected documentation, not secret values."]
        if "__unvisited_extract__" in message:
            result["gaps"] = [{"kind": "unvisited_link", "source_ids": [second["source_id"]],
                               "message": "Unvisited documentation link: https://unvisited.private.invalid/full-reference"}]
            result["questions"] = ["Please supply the linked documentation as an explicit source or a login-free export."]
        defaults = re.search(r"__defaults_extract__:(\w+):([A-Za-z0-9_-]+)", message)
        if defaults:
            kind, name = defaults.groups()
            schema = {"type": "integer", "default": 1000, "enum": [1000, 2000]}
            location = "header" if kind in {"effective_header", "authorization"} else "query"
            if kind in {"effective_query", "effective_header", "authorization"}:
                schema = {"type": "string", "default": "SYNTHETIC_AUTH_VALUE"}
            if kind in {"format_password", "format_secret", "x_secret", "x_sensitive", "writeOnly"}:
                schema = {"type": "string", "default": "SYNTHETIC_AUTH_VALUE"}
                if kind.startswith("format_"):
                    schema["format"] = kind.removeprefix("format_")
                else:
                    schema[{"x_secret": "x-secret", "x_sensitive": "x-sensitive", "writeOnly": "writeOnly"}[kind]] = True
            parts = [f"type={schema['type']}"]
            if "format" in schema:
                parts.append(f"format={schema['format']}")
            for flag in ("x-secret", "x-sensitive", "writeOnly"):
                if flag in schema:
                    parts.append(f"{flag}=true")
            parts.append(f"default={schema['default']}")
            if "enum" in schema:
                parts.append("enum=1000,2000")
            if kind == "property" or kind.startswith("format_") or kind in {"x_secret", "x_sensitive", "writeOnly"}:
                body_schema = contract["paths"]["/admin/reset"]["post"]["requestBody"]["content"]["application/json"]["schema"]
                body_schema["properties"][name] = schema
                extra = f"POST /admin/reset body property {name} " + " ".join(parts) + "."
                next(item for item in result["evidence"] if item["pointer"] == "/paths/~1admin~1reset/post/requestBody")["quote"] = request_body + "\n" + extra
            else:
                parameters = contract["paths"]["/widgets"]["get"]["parameters"]
                parameters.append({"name": name, "in": location, "required": False, "schema": schema})
                quote = f"Parameter {name}: in={location} " + " ".join(parts) + " required=false."
                result["evidence"].append({"pointer": "/paths/~1widgets/get/parameters/1", "source_id": first["source_id"], "quote": quote})
            if kind in {"effective_query", "effective_header", "query_case", "anonymous_override"}:
                carrier = "X-Opaque" if kind == "effective_header" else "opaque"
                auth_location = "header" if kind == "effective_header" else "query"
                quote = f"Authentication: API key in {auth_location} {carrier}."
                contract["components"] = {"securitySchemes": {"apiKey": {"type": "apiKey", "name": carrier, "in": auth_location}}}
                contract["security"] = [{"apiKey": []}]
                result["evidence"] = [item for item in result["evidence"] if item["pointer"] not in {"/security", "/components/securitySchemes/basic"}]
                for pointer in ("/security", "/components/securitySchemes/apiKey"):
                    result["evidence"].append({"pointer": pointer, "source_id": first["source_id"], "quote": quote})
            if kind == "unused":
                contract["components"]["securitySchemes"]["unusedKey"] = {"type": "apiKey", "name": name, "in": "query"}
                result["evidence"].append({"pointer": "/components/securitySchemes/unusedKey", "source_id": first["source_id"],
                                           "quote": f"Unused authentication scheme: API key in query {name}."})
            if kind == "anonymous_override":
                contract["paths"]["/widgets"]["get"]["security"] = []
                result["evidence"].append({"pointer": "/paths/~1widgets/get/security", "source_id": first["source_id"],
                                           "quote": "GET /widgets permits anonymous access."})
        forge = re.search(r"__forge_extract__:(\w+)", message)
        if forge:
            kind = forge[1]
            if kind in {"path_case", "path_prefix"}:
                changed = "/Widgets" if kind == "path_case" else "/widget"
                contract["paths"][changed] = contract["paths"].pop("/widgets")
                for item in result["evidence"]:
                    item["pointer"] = item["pointer"].replace("~1widgets", "~1" + changed[1:])
            elif kind == "server_prefix":
                contract["servers"][0]["url"] = base.rsplit(".", 1)[0]
            elif kind == "parameter_prefix":
                contract["paths"]["/widgets"]["get"]["parameters"][0]["name"] = "tenan"
            elif kind in {"read_only", "approved", "enabled", "executable", "code", "credentials"}:
                result[kind] = "SYNTHETIC_FORGED_VALUE"
            elif kind in {"anonymous_root", "anonymous_or", "anonymous_operation", "anonymous_operation_object"}:
                if kind == "anonymous_root":
                    contract["security"] = [{}]
                    result["evidence"].append({"pointer": "/security/0", "source_id": first["source_id"],
                                               "quote": "Authentication: HTTP Basic."})
                elif kind == "anonymous_or":
                    contract["security"] = [{"basic": []}, {}]
                    result["evidence"].append({"pointer": "/security/1", "source_id": first["source_id"],
                                               "quote": "Authentication: HTTP Basic."})
                else:
                    contract["paths"]["/widgets"]["get"]["security"] = [] if kind == "anonymous_operation" else [{}]
                    result["evidence"].append({"pointer": "/paths/~1widgets/get/security", "source_id": first["source_id"],
                                               "quote": "Authentication: HTTP Basic."})
                    if kind == "anonymous_operation_object":
                        result["evidence"].append({"pointer": "/paths/~1widgets/get/security/0", "source_id": first["source_id"],
                                                   "quote": "Authentication: HTTP Basic."})
            elif kind == "anonymous_cross_clause":
                contract["paths"]["/admin/reset"]["post"]["security"] = []
                result["evidence"].append({"pointer": "/paths/~1admin~1reset/post/security", "source_id": second["source_id"],
                    "quote": "POST /admin/reset requires HTTP Basic. GET /widgets permits anonymous access."})
            elif kind == "anonymous_global_endpoint":
                contract["security"] = [{"basic": []}, {}]
                result["evidence"].append({"pointer": "/security/1", "source_id": first["source_id"],
                    "quote": "The /widgets endpoint allows anonymous access."})
            elif kind in {"anonymous_unrelated", "anonymous_denied"}:
                contract["paths"]["/widgets"]["get"]["security"] = []
                result["evidence"].append({"pointer": "/paths/~1widgets/get/security", "source_id": first["source_id"],
                    "quote": "GET /health permits anonymous access." if kind == "anonymous_unrelated" else "GET /widgets anonymous access is forbidden."})
            elif kind == "oauth_url_case":
                contract["components"]["securitySchemes"]["oauth2"]["flows"]["clientCredentials"]["tokenUrl"] = "https://auth.private.invalid/TOKEN"
            elif kind == "oauth_scope_case":
                contract["components"]["securitySchemes"]["oauth2"]["flows"]["clientCredentials"]["scopes"] = {"inventory:READ": "inventory:READ"}
                contract["security"] = [{"oauth2": ["inventory:READ"]}]
            elif kind == "oauth_security_scope_case":
                contract["security"] = [{"oauth2": ["inventory:READ"]}]
            elif kind == "contract_flag":
                contract["read_only"] = True
            elif kind == "operation_flag":
                contract["paths"]["/widgets"]["get"]["approved"] = True
            elif kind == "callback":
                contract["paths"]["/widgets"]["get"]["callbacks"] = {"execute": "SYNTHETIC_FORGED_VALUE"}
            elif kind == "auth_values":
                contract["components"]["securitySchemes"]["basic"]["password"] = "SYNTHETIC_FORGED_VALUE"
            elif kind == "parameter_value":
                contract["paths"]["/widgets"]["get"]["parameters"][0]["value"] = "SYNTHETIC_FORGED_VALUE"
            elif kind == "bad_quote":
                evidence[0]["quote"] = "This is not in the source."
            elif kind == "wrong_source":
                evidence[0]["source_id"] = second["source_id"]
            elif kind == "unknown_source":
                evidence[0]["source_id"] = "not-supplied"
            elif kind == "bad_pointer":
                evidence[0]["pointer"] = "/servers/999/url"
            elif kind == "missing_critical":
                result["evidence"] = [item for item in evidence if "/parameters/0" not in item["pointer"]]
            elif kind == "complete":
                result["completeness"] = {"kind": "structured_complete", "status": "complete"}
            elif kind == "remote_ref":
                contract["paths"]["/widgets"]["get"]["parameters"][0]["schema"] = {"$ref": "https://unvisited.private.invalid/type.json"}
            elif kind == "forged_none":
                contract.pop("components")
                contract["security"] = []
                result["auth_status"] = "explicit_none"
                result["evidence"] = [item for item in evidence if item["pointer"] != "/components/securitySchemes/basic"]
            elif kind == "parameter_case":
                contract["paths"]["/widgets"]["get"]["parameters"][0]["name"] = "Tenant"
            elif kind == "property_case":
                schema = contract["paths"]["/admin/reset"]["post"]["requestBody"]["content"]["application/json"]["schema"]
                schema["properties"] = {"Reason": schema["properties"].pop("reason")}
                schema["required"] = ["Reason"]
            elif kind == "malformed":
                return ChatResult(generations=[ChatGeneration(message=AIMessage(content="not JSON"))])
            elif kind == "tool_call":
                return ChatResult(generations=[ChatGeneration(message=AIMessage(content="", tool_calls=[{
                    "id": "forged", "name": "execute_python_code", "args": {},
                }]))])
            elif kind == "oversized":
                result["questions"] = ["N" * 70000]
            elif kind == "unicode_wire":
                for operation in (contract["paths"]["/widgets"]["get"], contract["paths"]["/admin/reset"]["post"]):
                    operation["description"] = "é" * 8192
            else:
                raise AssertionError("unknown extraction forgery mode")
        return ChatResult(generations=[ChatGeneration(message=AIMessage(content=json.dumps(result, ensure_ascii=False)))])


def deny_network(event, args):
    if event == "socket.connect":
        raise AssertionError("Creation attempted product/provider HTTP outside the deterministic model")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--builder-observation-file")
    args, _ = parser.parse_known_args()
    with TemporaryDirectory(prefix="issue-30-sidecar-") as home:
        for name in ("HOME", "APPDATA", "XDG_CONFIG_HOME"):
            os.environ[name] = home
        prefixes = ("ACI_", "CML_", "ISE_", "FMC_", "CATALYST_CENTER_", "SPLUNK_", "STEALTHWATCH_",
                    "THOUSANDEYES_", "MERAKI_", "MIST_", "GRAFANA_", "PROMETHEUS_", "NETBOX_",
                    "SECURE_ENDPOINT_", "CISCO_XDR_", "CISCO_SSE_", "ZABBIX_", "SKETCHFAB_")
        for name in list(os.environ):
            if name.startswith(prefixes):
                del os.environ[name]
        os.environ["LANGCHAIN_TRACING_V2"] = "false"
        os.environ["LANGSMITH_TRACING"] = "false"
        sys.addaudithook(deny_network)
        from ccie_sidecar import agent
        from ccie_sidecar.providers import langchain_factory

        configured = {"provider": "ollama", "model": "issue30-configured-fixture"}
        agent.get_saved_config = lambda: dict(configured)

        def configured_model(config):
            assert config == configured
            sys.stderr.write("ISSUE30_PROVIDER_FACTORY_CALLED\n")
            sys.stderr.flush()
            return ExtractModel(observation_file=args.builder_observation_file)

        langchain_factory.build_chat_model = configured_model
        from ccie_sidecar.server import run_loop
        run_loop()
        if "--custom-integration-builder-job" in sys.argv[1:]:
            assert not any(Path(home).rglob("vendor_keyword_defaults.json"))


if __name__ == "__main__":
    main()
