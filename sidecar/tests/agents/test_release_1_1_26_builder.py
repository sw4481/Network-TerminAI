"""Unresolved legacy inventory inputs must not discard valid operations or siblings."""
import json

from ccie_sidecar.agents.integration_builder import parse_openapi


def test_unresolved_parameter_is_retained_with_warning_instead_of_aborting_inventory():
    reference = {"$ref": "https://external.example.test/spec.json#/Parameter"}
    definition = parse_openapi(json.dumps({
        "openapi": "3.1.0", "info": {"title": "Synthetic parameters"},
        "paths": {"/things": {"get": {"parameters": [reference]}}},
    }))
    assert [(op["method"], op["path"]) for op in definition["operations"]] == [("GET", "/things")]
    assert definition["operations"][0]["parameters"] == [reference]
    assert definition["warnings"]


def test_unresolved_sibling_does_not_discard_valid_body_or_aliased_path_operations():
    schema = {"type": "object", "properties": {"name": {"type": "string"}}}
    body = {"required": True, "content": {"application/json": {"schema": schema}}}
    definition = parse_openapi(json.dumps({
        "openapi": "3.1.0", "info": {"title": "Synthetic siblings"},
        "components": {"requestBodies": {"Payload": body}},
        "paths": {
            "/alias": {"$ref": "#/paths/~1things"},
            "/things": {
                "post": {"requestBody": {"$ref": "#/components/requestBodies/Payload"}},
                "put": {"requestBody": {"$ref": "https://external.example.test/spec.json#/Body"}},
            },
        },
    }))
    assert [(op["method"], op["path"]) for op in definition["operations"]] == [
        ("POST", "/alias"), ("PUT", "/alias"), ("POST", "/things"), ("PUT", "/things"),
    ]
    for operation in definition["operations"]:
        if operation["method"] == "POST":
            assert operation["request_body"] == {"content_type": "application/json", "required": True, "schema": schema}
    assert definition["warnings"]
