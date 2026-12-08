"""Behavioral tests at the approved reusable JSON contract boundary."""
import copy
import json
from pathlib import Path

import pytest

from ccie_sidecar.firewall_migration.models import (
    ContractError, canonical_digest, load_document, validate_document,
)

FEATURES = ["network_objects", "service_objects", "interfaces_zones", "static_routes",
            "access_policies", "nat", "identity", "inspection"]


def scope():
    return {"version": 1, "kind": "scope", "selected": [FEATURES[0]],
            "excluded": FEATURES[1:], "approved_dependencies": []}


def test_scope_roundtrip_is_inert_and_preserves_selection():
    document = scope()
    assert load_document("scope", json.dumps(document)) == document
    assert validate_document("scope", document) is None


@pytest.mark.parametrize("change", [
    {"selected": ["unknown"]}, {"selected": ["network_objects", "network_objects"]},
    {"approved_dependencies": ["network_objects"]}, {"excluded": []},
    {"version": True}, {"version": 1.0}, {"version": 2}, {"kind": "other"},
    {"credentials": "synthetic-sensitive-marker"},
])
def test_scope_rejects_unknown_overlap_duplicate_missing_and_wrong_types(change):
    document = scope() | change
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        validate_document("scope", document)


@pytest.mark.parametrize("raw", [
    b'\xff', '{"version":1,"version":1}', '{"x":NaN}', '{"x":Infinity}',
    '{"x":-Infinity}', '{"x":1e999}', '[', '"\\ud800"', ' ' * 65537,
])
def test_loader_rejects_ambiguous_invalid_or_oversized_json_without_echo(raw):
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        load_document("scope", raw)


def test_digest_is_order_stable_and_preserves_arrays():
    assert canonical_digest({"b": 2, "a": 1}) == (
        "43258cff783fe7036d8a43033f830adfc60ec037382473548ac742b888292777")
    assert canonical_digest({"a": 1, "b": 2}) == canonical_digest({"b": 2, "a": 1})
    assert canonical_digest([1, 2]) != canonical_digest([2, 1])


@pytest.mark.parametrize("value", [float("nan"), float("inf"), {1: "not-a-json-key"},
                                       (1, 2), {"nested": {1}}, "\ud800"])
def test_digest_rejects_non_json_values(value):
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        canonical_digest(value)


DIGEST = "a" * 64


def target():
    return {"mode": "cdfmc", "manager_id": "manager-1", "tenant_id": "tenant-1",
            "domain_id": "domain-1", "device_ids": ["device-1"]}


def approval(kind):
    common = {"version": 1, "kind": kind, "approval_id": "approval-1",
              "project_id": "project-1", "revision_id": "revision-1",
              "decision": "approved", "decided_at": "2026-12-01T20:00:00Z"}
    if kind == "conversion_review":
        return common | {"action": "review_conversion", "conversion_digest": DIGEST}
    return common | {"action": "stage", "manifest_digest": DIGEST, "target": target()}


@pytest.mark.parametrize("kind", ["conversion_review", "execution_approval"])
def test_distinct_approval_documents_roundtrip(kind):
    document = approval(kind)
    assert load_document(kind, json.dumps(document)) == document
    assert validate_document(kind, document) is None


@pytest.mark.parametrize("kind,change", [
    ("conversion_review", {"action": "stage"}),
    ("conversion_review", {"target": target()}),
    ("conversion_review", {"manifest_digest": DIGEST}),
    ("execution_approval", {"action": "review_conversion"}),
    ("execution_approval", {"conversion_digest": DIGEST}),
    ("execution_approval", {"manifest_digest": "A" * 64}),
    ("execution_approval", {"manifest_digest": "a" * 63}),
    ("execution_approval", {"target": target() | {"token": "synthetic-sensitive-marker"}}),
    ("execution_approval", {"target": target() | {"device_ids": []}}),
    ("execution_approval", {"target": target() | {"device_ids": ["device-1", "device-1"]}}),
    ("execution_approval", {"target": target() | {"manager_id": "https://invalid.example"}}),
    ("execution_approval", {"decision": True}),
    ("execution_approval", {"decided_at": "2026-02-30T20:00:00Z"}),
    ("execution_approval", {"decided_at": "2026-12-01T20:00:00+01:00"}),
])
def test_invalid_approval_bindings_actions_and_times_fail_closed(kind, change):
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        validate_document(kind, approval(kind) | change)


def test_conversion_review_cannot_validate_as_execution_approval():
    with pytest.raises(ContractError):
        validate_document("execution_approval", approval("conversion_review"))
    document = approval("execution_approval")
    del document["target"]
    with pytest.raises(ContractError):
        validate_document("execution_approval", document)


PAYLOADS = {
    "ready": {}, "progress": {"completed": 1, "total": 2},
    "question": {"question_id": "question-1"},
    "artifact_ready": {"artifact_id": "artifact-1", "sha256": DIGEST, "byte_length": 8},
    "operation_intent": {"operation_id": "operation-1", "action": "stage",
                         "manifest_digest": DIGEST, "approval_id": "approval-1", "target": target()},
    "operation_result": {"operation_id": "operation-1", "outcome": "unknown", "receipt_digest": DIGEST},
    "manager_task": {"operation_id": "operation-1", "task_id": "task-1"},
    "completed": {"result_digest": DIGEST}, "error": {"code": "reconciliation_required"},
    "cancel_ack": {},
}


def message(kind="ready"):
    return {"version": 1, "kind": kind, "project_id": "project-1", "revision_id": "revision-1",
            "run_id": "run-1", "attempt": 1, "generation": 1, "sequence": 0,
            "payload": copy.deepcopy(PAYLOADS[kind])}


@pytest.mark.parametrize("kind", PAYLOADS)
def test_each_worker_kind_has_one_unambiguous_payload(kind):
    document = message(kind)
    assert load_document("worker_message", json.dumps(document).encode()) == document
    document["payload"]["http_body"] = "synthetic-sensitive-marker"
    with pytest.raises(ContractError):
        validate_document("worker_message", document)


@pytest.mark.parametrize("field,value", [
    ("version", True), ("version", 1.0), ("version", 2), ("kind", "request"),
    ("attempt", True), ("attempt", 1.0), ("attempt", 0), ("attempt", 2147483648),
    ("sequence", False), ("sequence", 1.0), ("sequence", -1), ("sequence", 2147483648),
    ("generation", 1.0), ("generation", 0), ("run_id", "../run"), ("project_id", ""),
    ("revision_id", "x" * 129), ("payload", {"operation_id": "unexpected"}),
])
def test_worker_identity_version_kind_and_counters_fail_closed(field, value):
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        validate_document("worker_message", message() | {field: value})


def test_worker_requires_every_identity_field_and_operation_specific_field():
    for field in message():
        document = message()
        del document[field]
        with pytest.raises(ContractError):
            validate_document("worker_message", document)
    for kind, payload in PAYLOADS.items():
        for field in payload:
            document = message(kind)
            del document["payload"][field]
            with pytest.raises(ContractError):
                validate_document("worker_message", document)


@pytest.mark.parametrize("kind,payload", [
    ("progress", {"completed": 3, "total": 2}),
    ("progress", {"completed": True, "total": 2}),
    ("artifact_ready", {"artifact_id": "../secret", "sha256": DIGEST, "byte_length": 8}),
    ("artifact_ready", {"artifact_id": "artifact-1", "sha256": "G" * 64, "byte_length": 8}),
    ("operation_intent", PAYLOADS["operation_intent"] | {"action": "raw_http"}),
    ("operation_intent", PAYLOADS["operation_intent"] | {"endpoint": "/api"}),
    ("operation_result", PAYLOADS["operation_result"] | {"outcome": "success"}),
    ("error", {"code": "raw-manager-error", "message": "synthetic-sensitive-marker"}),
])
def test_worker_rejects_invalid_operation_payloads(kind, payload):
    with pytest.raises(ContractError):
        validate_document("worker_message", message(kind) | {"payload": payload})


@pytest.mark.parametrize("field,value", [("run_id", "run-1\n"), ("project_id", "project-1\n")])
def test_worker_identifiers_do_not_accept_a_trailing_newline(field, value):
    with pytest.raises(ContractError):
        validate_document("worker_message", message() | {field: value})


def test_digest_format_does_not_accept_a_trailing_newline():
    with pytest.raises(ContractError):
        validate_document("execution_approval", approval("execution_approval") | {"manifest_digest": DIGEST + "\n"})


def test_duplicate_keys_rejected_even_when_the_remaining_document_is_valid():
    raw = json.dumps(scope()).replace('"version": 1', '"version": 1, "version": 1')
    with pytest.raises(ContractError):
        load_document("scope", raw)


@pytest.mark.parametrize("kind", ["unknown", "target", "operation_intent", 1, None])
def test_internal_definitions_and_unknown_kinds_are_not_public_documents(kind):
    with pytest.raises(ContractError):
        validate_document(kind, scope())


@pytest.mark.parametrize("action", ["stage", "assign", "deploy"])
def test_execution_approval_is_for_one_explicit_action(action):
    validate_document("execution_approval", approval("execution_approval") | {"action": action})
    with pytest.raises(ContractError):
        validate_document("execution_approval", approval("execution_approval") | {"action": [action]})


def test_empty_and_explicit_dependency_scopes_are_representable_not_executable():
    validate_document("scope", scope() | {"selected": [], "excluded": FEATURES})
    validate_document("scope", scope() | {"selected": [], "approved_dependencies": [FEATURES[0]]})


def test_byte_depth_and_direct_validation_limits():
    with pytest.raises(ContractError):
        load_document("scope", json.dumps(scope()) + " " * 65536)
    with pytest.raises(ContractError):
        validate_document("scope", scope() | {"extra": "x" * 65536})
    nested = None
    for _ in range(34):
        nested = [nested]
    with pytest.raises(ContractError):
        canonical_digest(nested)
    cyclic = []
    cyclic.append(cyclic)
    with pytest.raises(ContractError):
        canonical_digest(cyclic)


def test_error_representations_do_not_echo_rejected_values():
    with pytest.raises(ContractError) as failure:
        load_document("scope", json.dumps(scope() | {"synthetic-sensitive-marker": "synthetic-sensitive-marker"}))
    assert "synthetic-sensitive-marker" not in str(failure.value)
    assert "synthetic-sensitive-marker" not in repr(failure.value)
    assert failure.value.__cause__ is None


_CASES = json.loads((Path(__file__).parent / "fixtures" / "contracts.json").read_text("utf-8"))


@pytest.mark.parametrize("case", _CASES, ids=lambda case: case["id"])
def test_shared_synthetic_contract_vectors(case):
    raw = json.dumps(case["document"], ensure_ascii=False).encode("utf-8")
    if case["valid"]:
        assert load_document(case["kind"], raw) == case["document"]
        assert validate_document(case["kind"], case["document"]) is None
    else:
        with pytest.raises(ContractError):
            load_document(case["kind"], raw)
        with pytest.raises(ContractError):
            validate_document(case["kind"], case["document"])
