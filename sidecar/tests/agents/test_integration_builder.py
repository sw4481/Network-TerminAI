"""Behavioral tests at the approved integration builder boundary."""
import json

from ccie_sidecar.agents.integration_builder import build_definition, parse_openapi


def test_openapi_inventory_becomes_a_complete_draft_without_model_or_api_calls():
    spec = {
        "openapi": "3.0.3", "info": {"title": "Inventory", "version": "1"},
        "servers": [{"url": "https://api.example.test/v1"}],
        "paths": {
            "/things": {"get": {"operationId": "listThings"},
                        "post": {"operationId": "createThing"}},
            "/things/{id}": {"delete": {"operationId": "deleteThing", "deprecated": True}},
            "/search": {"post": {"operationId": "search", "x-read-only": True}},
        },
    }

    def forbidden(*args, **kwargs):
        raise AssertionError("OpenAPI inventory must not call a model or an API")

    result = build_definition("I only want to list things", [{"name": "spec.json", "text": json.dumps(spec)}],
                              model=forbidden, fetcher=forbidden)
    definition = result["definition"]
    assert definition["name"] == "Inventory"
    assert definition["servers"] == ["https://api.example.test/v1"]
    assert [(op["id"], op["read_only"]) for op in definition["operations"]] == [
        ("listThings", True), ("createThing", False), ("deleteThing", False), ("search", True)]
    assert definition["test_operation"] == "listThings"
    assert definition["sources"] == ["spec.json"]
    assert result["questions"] == []
    json.dumps(result, allow_nan=False)


def test_swagger_local_refs_preserve_inputs_and_operation_parameter_overrides():
    definition = parse_openapi('''
swagger: '2.0'
info: {title: Appliance, version: '1'}
host: appliance.example.test
basePath: /api
schemes: [https]
securityDefinitions:
  login: {type: basic}
security: [{login: []}]
parameters:
  Page: {name: page, in: query, type: integer, default: 1}
definitions:
  Thing: {type: object, properties: {name: {type: string}}}
paths:
  /things:
    parameters:
      - {$ref: '#/parameters/Page'}
      - {name: X-Tenant, in: header, required: true, type: string}
    get:
      operationId: listThings
      parameters: [{name: page, in: query, required: true, type: integer, default: 2}]
    post:
      consumes: [application/json]
      parameters:
        - {name: body, in: body, required: true, schema: {$ref: '#/definitions/Thing'}}
''')
    assert definition["servers"] == ["https://appliance.example.test/api"]
    assert definition["auth"] == {"type": "basic"}
    get, post = definition["operations"]
    assert get["parameters"][0] == {"name": "page", "in": "query", "required": True,
                                      "schema": {"type": "integer", "default": 2}}
    assert post["request_body"] == {"content_type": "application/json", "required": True,
        "schema": {"type": "object", "properties": {"name": {"type": "string"}}}}
    assert definition["fields"] == [{"key": "x_tenant", "label": "X-Tenant", "required": True,
        "secret": False, "default": "", "location": "header", "name": "X-Tenant"}]
    assert definition["warnings"] == []


def test_openapi3_path_and_body_refs_keep_operations_with_unresolved_inputs():
    spec = {
        "openapi": "3.1.0", "info": {"title": "Refs"},
        "servers": [{"url": "https://{region}.example.test/v1", "variables": {"region": {"default": "eu"}}}],
        "components": {"requestBodies": {"Thing": {"required": True, "content": {
            "application/json": {"schema": {"$ref": "#/components/schemas/A~1B"}}}}},
            "schemas": {"A/B": {"type": "object", "properties": {"value": {"type": "string"}}}}},
        "paths": {
            "/a": {"$ref": "#/paths/~1b"},
            "/b": {"post": {"requestBody": {"$ref": "#/components/requestBodies/Thing"}}},
            "/external": {"post": {"requestBody": {"$ref": "https://other.example.test/spec.json#/Body"}}},
            "/cycle": {"post": {"requestBody": {"$ref": "#/paths/~1cycle/post/requestBody"}}},
        },
    }
    definition = parse_openapi(json.dumps(spec))
    assert definition["servers"] == ["https://eu.example.test/v1"]
    assert [(op["method"], op["path"]) for op in definition["operations"]] == [
        ("POST", "/a"), ("POST", "/b"), ("POST", "/external"), ("POST", "/cycle")]
    assert definition["operations"][0]["request_body"] == {"content_type": "application/json", "required": True,
        "schema": {"type": "object", "properties": {"value": {"type": "string"}}}}
    assert any("external" in warning.lower() for warning in definition["warnings"])
    assert any("cycl" in warning.lower() for warning in definition["warnings"])
    assert definition["test_operation"] is None
