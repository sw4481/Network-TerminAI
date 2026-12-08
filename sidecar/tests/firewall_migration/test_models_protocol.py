"""T01.2 public semantic preimage and supervisor protocol specifications."""
import copy
import json
from pathlib import Path

import pytest

from ccie_sidecar.firewall_migration.models import (
    ContractError, canonical_digest, load_document, validate_document,
)

H = "a" * 64
FEATURES = ["network_objects", "service_objects", "interfaces_zones", "static_routes",
            "access_policies", "nat", "identity", "inspection"]


def artifact(format):
    return {"version": 1, "format": format, "artifact_id": "artifact-1", "sha256": H, "byte_length": 8}


def target():
    return {"mode": "cdfmc", "manager_id": "manager-1", "tenant_id": "tenant-1",
            "domain_id": "domain-1", "device_ids": ["device-1"]}


def source_refs():
    return [{"snapshot_id": "snapshot-1", "item_id": "item-1"}]


def snapshot():
    return {"version": 1, "kind": "source_snapshot", "snapshot_id": "snapshot-1",
            "source": artifact("source_text"), "fortios_version": "7.4.4", "build": 2662,
            "export_kind": "full_text", "completeness": "unknown", "vdom_ids": ["vdom-1"],
            "global_present": True, "inventory": artifact("source_inventory")}


def item():
    return {"version": 1, "kind": "source_item", "item_id": "item-1", "snapshot_id": "snapshot-1",
            "context": "vdom", "vdom_id": "vdom-1", "table_id": "table-1", "key_digest": H,
            "line_span": {"start": 1, "end": 4}, "feature": "network_objects",
            "disposition": "converted", "secret_present": False,
            "fields": [{"field_id": "field-1", "disposition": "converted",
                        "default_provenance": "explicit", "evidence_ref": None, "secret": False}],
            "references": [], "semantics_ref": artifact("source_semantics")}


def question():
    return {"version": 1, "kind": "review_question", "question_id": "question-1",
            "source_refs": source_refs(), "features": ["network_objects"], "state": "unresolved",
            "answer_type": "single_choice", "options_ref": artifact("question_options"), "answer_ref": None}


def finding():
    return {"version": 1, "kind": "finding", "finding_id": "finding-1", "source_refs": source_refs(),
            "features": ["network_objects"], "code": "unknown_default", "severity": "blocking",
            "state": "open", "resolution_ref": None}


def dependency():
    return {"version": 1, "kind": "dependency_decision", "decision_id": "dependency-1",
            "source_refs": source_refs(), "dependent_feature": "access_policies",
            "dependency_feature": "network_objects", "resolution": "include",
            "rationale_ref": artifact("source_semantics")}


def reuse():
    return {"version": 1, "kind": "reuse_decision", "reuse_id": "reuse-1", "requirement_id": "requirement-1",
            "feature": "network_objects", "source_refs": source_refs(), "target": target(),
            "resource": {"reference_id": "reference-1", "resource_type": "network_object",
                         "resource_id": "existing-1", "manager_id": "manager-1", "domain_id": "domain-1",
                         "observed_sha256": H, "ownership": "reused", "evidence_ref": artifact("binding_evidence")}}


def conversion():
    return {"version": 1, "kind": "conversion_revision", "project_id": "project-1", "revision_id": "revision-1",
            "parent_digest": None, "compiler_version": "compiler-1", "source_snapshot_id": "snapshot-1",
            "source_snapshot_digest": H, "source_sha256": H, "vdom_id": "vdom-1", "source_item_ids": ["item-1"],
            "scope": {"version": 1, "kind": "scope", "selected": ["network_objects"],
                      "excluded": FEATURES[1:], "approved_dependencies": []},
            "state": "reviewable", "questions": [], "findings": [], "dependency_decisions": [],
            "logical_requirements": [], "answers_ref": artifact("semantic_answers"),
            "model_ref": artifact("resource_model")}


def operation():
    return {"operation_id": "operation-1", "action": "stage", "verb": "create",
            "resource_type": "network_object", "effect": "manager_staging", "feature": "network_objects",
            "source_refs": source_refs(), "dependencies": [], "resource": {"kind": "logical", "logical_id": "logical-1"},
            "desired_ref": artifact("resource_body"), "preconditions_ref": artifact("precondition_evidence"),
            "readback_ref": artifact("readback_spec")}


def manifest():
    revision = conversion()
    return {"version": 1, "kind": "execution_manifest", "conversion": revision,
            "conversion_digest": canonical_digest(revision), "target": target(),
            "capabilities_ref": artifact("capability_evidence"), "preconditions_ref": artifact("precondition_evidence"),
            "binding_ref": artifact("binding_evidence"), "reuse_decisions": [], "operations": [operation()]}


def command(kind="intent_ack"):
    payloads = {
        "analyze": {"source_snapshot": snapshot()},
        "execute": {"manifest_digest": H, "manifest_ref": artifact("execution_manifest"),
                    "approval_id": "approval-1", "action": "stage", "target": target()},
        "cancel": {},
        "intent_ack": {"operation_id": "operation-1", "manifest_digest": H, "intent_sequence": 2,
                       "intent_digest": H, "durable_record_id": "record-1", "decision": "allow"},
        "receipt_ack": {"operation_id": "operation-1", "manifest_digest": H, "result_sequence": 3,
                        "receipt_digest": H, "durable_record_id": "record-2", "decision": "allow"},
    }
    return {"version": 1, "kind": kind, "project_id": "project-1", "revision_id": "revision-1",
            "run_id": "run-1", "attempt": 1, "generation": 1, "sequence": 4, "payload": payloads[kind]}


DOCUMENTS = {"source_snapshot": snapshot, "source_item": item, "review_question": question,
             "finding": finding, "dependency_decision": dependency, "reuse_decision": reuse,
             "conversion_revision": conversion, "execution_manifest": manifest, "supervisor_command": command}


@pytest.mark.parametrize("kind", DOCUMENTS)
def test_new_document_roundtrips_at_public_boundary(kind):
    document = DOCUMENTS[kind]()
    assert validate_document(kind, document) is None
    assert load_document(kind, json.dumps(document)) == document


@pytest.mark.parametrize("kind", DOCUMENTS)
@pytest.mark.parametrize("change", [{"version": True}, {"version": 1.0}, {"version": 2},
                                    {"endpoint": "/synthetic"}, {"credentials": "synthetic-marker"}])
def test_new_documents_fail_closed_for_versions_and_unknown_fields(kind, change):
    with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
        validate_document(kind, DOCUMENTS[kind]() | change)


@pytest.mark.parametrize("change", [
    {"source": artifact("resource_body")}, {"build": True}, {"build": 1.0},
    {"fortios_version": "unknown-config-text"}, {"export_kind": "guessed"},
    {"vdom_ids": ["vdom-1", "vdom-1"]}, {"source": artifact("source_text") | {"path": "../input"}},
])
def test_source_snapshot_has_typed_bounded_provenance(change):
    with pytest.raises(ContractError):
        validate_document("source_snapshot", snapshot() | change)


@pytest.mark.parametrize("change", [
    {"line_span": {"start": 4, "end": 1}}, {"line_span": {"start": 0, "end": 1}},
    {"line_span": {"start": 1.0, "end": 1}}, {"context": "global", "vdom_id": "vdom-1"},
    {"context": "vdom", "vdom_id": None}, {"disposition": "ignored"},
    {"fields": [item()["fields"][0] | {"default_provenance": "unknown"}]},
    {"fields": [item()["fields"][0] | {"default_provenance": "version_documented"}]},
    {"fields": [item()["fields"][0] | {"disposition": "irrelevant"}]},
    {"references": [{"snapshot_id": "snapshot-1", "item_id": "../item"}]},
])
def test_source_items_reject_bad_spans_defaults_context_and_silent_dispositions(change):
    with pytest.raises(ContractError):
        validate_document("source_item", item() | change)


@pytest.mark.parametrize("factory,change", [
    (question, {"state": "approved"}), (question, {"state": "answered"}),
    (question, {"answer_type": "approval"}), (question, {"options_ref": None}),
    (question, {"answer_type": "boolean"}), (question, {"answer_ref": artifact("semantic_answers")}),
    (finding, {"state": "resolved"}), (finding, {"code": "manager-raw-error"}),
    (dependency, {"resolution": "approve"}), (dependency, {"dependency_feature": "vpn"}),
    (dependency, {"dependency_feature": "access_policies"}),
    (reuse, {"resource": reuse()["resource"] | {"resource_id": "https://invalid.example"}}),
    (reuse, {"resource": reuse()["resource"] | {"domain_id": "other-domain"}}),
])
def test_typed_review_and_reuse_decisions_are_not_authorization(factory, change):
    document = factory() | change
    with pytest.raises(ContractError):
        validate_document(document["kind"], document)


def test_answered_questions_and_evidenced_defaults_are_representable():
    validate_document("review_question", question() | {"state": "answered", "answer_ref": artifact("semantic_answers")})
    validate_document("finding", finding() | {"state": "resolved", "resolution_ref": artifact("source_semantics")})
    field = item()["fields"][0] | {"default_provenance": "version_documented", "evidence_ref": artifact("source_semantics")}
    validate_document("source_item", item() | {"fields": [field]})


def test_conversion_digest_binds_source_scope_answers_and_compiler_not_target():
    revision = conversion()
    baseline = canonical_digest(revision)
    for changed in [revision | {"source_sha256": "b" * 64}, revision | {"compiler_version": "compiler-2"},
                    revision | {"answers_ref": artifact("semantic_answers") | {"sha256": "b" * 64}},
                    revision | {"scope": revision["scope"] | {"selected": FEATURES[:2], "excluded": FEATURES[2:]}}]:
        validate_document("conversion_revision", changed)
        assert canonical_digest(changed) != baseline
    with pytest.raises(ContractError):
        validate_document("conversion_revision", revision | {"target": target()})
    bound = manifest()
    changed_target = copy.deepcopy(bound)
    changed_target["target"]["device_ids"] = ["device-2"]
    validate_document("execution_manifest", changed_target)
    assert canonical_digest(changed_target["conversion"]) == baseline
    assert canonical_digest(changed_target) != canonical_digest(bound)


@pytest.mark.parametrize("change", [
    {"scope": conversion()["scope"] | {"approved_dependencies": ["network_objects"]}},
    {"questions": [question()]}, {"findings": [finding()]},
    {"dependency_decisions": [dependency()]},
    {"questions": [question() | {"source_refs": [{"snapshot_id": "other", "item_id": "item-1"}]}]},
    {"source_item_ids": ["item-1", "item-1"]},
])
def test_conversion_rejects_incoherent_scope_refs_and_unresolved_reviewable_state(change):
    with pytest.raises(ContractError):
        validate_document("conversion_revision", conversion() | change)


def test_blocked_conversion_is_not_an_executable_manifest():
    blocked = conversion() | {"state": "blocked", "questions": [question()]}
    validate_document("conversion_revision", blocked)
    with pytest.raises(ContractError):
        validate_document("execution_manifest", manifest() | {"conversion": blocked, "conversion_digest": canonical_digest(blocked)})


@pytest.mark.parametrize("field,value", [
    ("conversion_digest", "b" * 64), ("capabilities_ref", artifact("source_text")),
    ("preconditions_ref", artifact("resource_body")),
])
def test_manifest_binds_conversion_capability_and_precondition_artifact_roles(field, value):
    with pytest.raises(ContractError):
        validate_document("execution_manifest", manifest() | {field: value})


@pytest.mark.parametrize("change", [
    {"action": "deploy"}, {"effect": "deployment"}, {"verb": "raw_http"}, {"resource_type": "arbitrary"},
    {"feature": "identity"}, {"source_refs": []}, {"source_refs": [{"snapshot_id": "snapshot-1", "item_id": "missing"}]},
    {"dependencies": ["missing"]}, {"dependencies": ["operation-1"]},
    {"resource": {"kind": "existing", "reference_id": "missing"}},
    {"desired_ref": artifact("source_text")}, {"endpoint": "/api"}, {"body": {}},
])
def test_manifest_operations_reject_escape_hatches_unapproved_scope_and_incoherent_effects(change):
    with pytest.raises(ContractError):
        validate_document("execution_manifest", manifest() | {"operations": [operation() | change]})


def test_operation_ids_logical_ids_dependencies_and_existing_reuse_are_bound():
    first = operation()
    second = operation() | {"operation_id": "operation-2", "dependencies": ["operation-1"],
                            "resource": {"kind": "logical", "logical_id": "logical-2"}}
    validate_document("execution_manifest", manifest() | {"operations": [first, second]})
    for operations in [[second, first], [first, first], [first, second | {"resource": first["resource"]}]]:
        with pytest.raises(ContractError):
            validate_document("execution_manifest", manifest() | {"operations": operations})
    revision = conversion()
    revision["logical_requirements"] = [{"requirement_id": "requirement-1", "feature": "network_objects",
        "source_refs": source_refs(), "requirement_type": "existing_equivalent", "evidence_ref": artifact("source_semantics")}]
    bound = manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision), "reuse_decisions": [reuse()],
                          "operations": [operation() | {"verb": "update", "resource": {"kind": "existing", "reference_id": "reference-1"}}]}
    validate_document("execution_manifest", bound)
    changed = copy.deepcopy(bound)
    changed["reuse_decisions"][0]["target"]["device_ids"] = ["other-device"]
    with pytest.raises(ContractError):
        validate_document("execution_manifest", changed)
    assert canonical_digest(bound) != canonical_digest(manifest())


@pytest.mark.parametrize("action,effect,verb,resource_type,feature", [
    ("prepare_target", "target_preparation", "update", "interface", "interfaces_zones"),
    ("assign", "assignment", "assign", "assignment", "access_policies"),
    ("deploy", "deployment", "deploy", "deployment", "network_objects"),
    ("cleanup", "owned_cleanup", "delete", "network_object", "network_objects"),
])
def test_target_preparation_assignment_deployment_and_cleanup_are_separate_approval_actions(action, effect, verb, resource_type, feature):
    revision = conversion()
    revision["scope"] = revision["scope"] | {"selected": [feature], "excluded": [f for f in FEATURES if f != feature]}
    op = operation() | {"action": action, "effect": effect, "verb": verb, "resource_type": resource_type,
                        "feature": feature, "desired_ref": None if verb == "delete" else artifact("resource_body")}
    if verb != "create":
        reused = reuse() | {"feature": feature}
        reused["resource"]["resource_type"] = resource_type
        if action == "cleanup":
            reused["resource"]["ownership"] = "owned"
        revision["logical_requirements"] = [{"requirement_id": "requirement-1", "feature": feature,
            "source_refs": source_refs(), "requirement_type": "existing_equivalent", "evidence_ref": artifact("source_semantics")}]
        op["resource"] = {"kind": "existing", "reference_id": "reference-1"}
    if action in {"assign", "deploy"}:
        op["resource"] = {"kind": "target"}
        revision["logical_requirements"] = []
    bound = manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision),
                          "reuse_decisions": [] if action in {"assign", "deploy"} else [reused], "operations": [op]}
    validate_document("execution_manifest", bound)
    approval = {"version": 1, "kind": "execution_approval", "approval_id": "approval-1",
        "project_id": "project-1", "revision_id": "revision-1", "decision": "approved",
        "decided_at": "2026-12-01T20:00:00Z", "action": action, "manifest_digest": canonical_digest(bound), "target": target()}
    validate_document("execution_approval", approval)


@pytest.mark.parametrize("kind", ["analyze", "execute", "cancel", "intent_ack", "receipt_ack"])
def test_supervisor_commands_roundtrip_and_have_closed_payloads(kind):
    document = command(kind)
    assert load_document("supervisor_command", json.dumps(document)) == document
    with pytest.raises(ContractError):
        validate_document("supervisor_command", document | {"payload": document["payload"] | {"http_body": {}}})


@pytest.mark.parametrize("field,value", [("attempt", True), ("attempt", 1.0), ("generation", 0),
    ("sequence", False), ("sequence", 2147483648), ("run_id", "run-1\n"), ("kind", "approve")])
def test_supervisor_identity_and_counters_are_strict(field, value):
    with pytest.raises(ContractError):
        validate_document("supervisor_command", command() | {field: value})


@pytest.mark.parametrize("kind", ["intent_ack", "receipt_ack"])
def test_durable_ack_requires_every_binding_and_explicit_decision(kind):
    for field in command(kind)["payload"]:
        document = command(kind)
        del document["payload"][field]
        with pytest.raises(ContractError):
            validate_document("supervisor_command", document)
    for decision in [True, "approved", None]:
        document = command(kind)
        document["payload"]["decision"] = decision
        with pytest.raises(ContractError):
            validate_document("supervisor_command", document)
    for decision in ["allow", "deny", "reconcile"]:
        document = command(kind)
        document["payload"]["decision"] = decision
        validate_document("supervisor_command", document)


def test_execute_command_artifact_hash_is_its_manifest_binding():
    document = command("execute")
    document["payload"]["manifest_ref"]["sha256"] = "b" * 64
    with pytest.raises(ContractError):
        validate_document("supervisor_command", document)


def test_large_model_artifacts_are_not_limited_to_small_wire_frames():
    revision = conversion() | {"source_item_ids": [f"item-{n}" for n in range(10000)]}
    raw = json.dumps(revision)
    assert len(raw.encode()) > 65536
    assert load_document("conversion_revision", raw) == revision
    bound = manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision)}
    assert load_document("execution_manifest", json.dumps(bound)) == bound
    assert len(canonical_digest(bound)) == 64
    for kind, frame in [("supervisor_command", command()),
                        ("worker_message", {"version": 1, "kind": "ready", "project_id": "project-1",
                            "revision_id": "revision-1", "run_id": "run-1", "attempt": 1,
                            "generation": 1, "sequence": 0, "payload": {}})]:
        with pytest.raises(ContractError):
            load_document(kind, json.dumps(frame) + " " * 65536)


def test_claimed_artifact_kind_cannot_upgrade_control_limit_or_bypass_scalar_rules():
    raw = json.dumps(conversion()) + " " * 65536
    for kind in ["worker_message", "supervisor_command", "scope"]:
        with pytest.raises(ContractError):
            load_document(kind, raw)
    for raw in ["9" * 5000, '{"version":1,"version":1}', '[' * 34 + '0' + ']' * 34]:
        with pytest.raises(ContractError):
            load_document("conversion_revision", raw)


def test_explicit_dependency_scope_needs_matching_decisions_and_reuse_requirements():
    revision = conversion()
    revision["scope"] = revision["scope"] | {"selected": ["access_policies"], "excluded": FEATURES[1:4] + FEATURES[5:],
                                            "approved_dependencies": ["network_objects"]}
    with pytest.raises(ContractError):
        validate_document("conversion_revision", revision)
    revision["dependency_decisions"] = [dependency()]
    validate_document("conversion_revision", revision)
    with pytest.raises(ContractError):
        validate_document("conversion_revision", revision | {"dependency_decisions": [dependency(), dependency() | {"decision_id": "dependency-2"}]})
    revision["scope"] = {"version": 1, "kind": "scope", "selected": ["access_policies"],
                         "excluded": [f for f in FEATURES if f != "access_policies"], "approved_dependencies": []}
    revision["dependency_decisions"] = [dependency() | {"resolution": "reuse_required"}]
    with pytest.raises(ContractError):
        validate_document("conversion_revision", revision)
    revision["logical_requirements"] = [{"requirement_id": "requirement-1", "feature": "network_objects",
        "source_refs": source_refs(), "requirement_type": "existing_equivalent", "evidence_ref": artifact("source_semantics")}]
    validate_document("conversion_revision", revision)


def test_capability_precondition_and_model_hashes_affect_their_respective_preimages():
    bound = manifest()
    baseline = canonical_digest(bound)
    for key in ["capabilities_ref", "preconditions_ref", "binding_ref"]:
        changed = copy.deepcopy(bound)
        changed[key]["sha256"] = "b" * 64
        validate_document("execution_manifest", changed)
        assert canonical_digest(changed) != baseline
        assert canonical_digest(changed["conversion"]) == bound["conversion_digest"]
    changed = conversion()
    changed["model_ref"]["sha256"] = "b" * 64
    assert canonical_digest(changed) != canonical_digest(conversion())


def test_cleanup_cannot_delete_a_resource_marked_reused():
    revision = conversion()
    revision["logical_requirements"] = [{"requirement_id": "requirement-1", "feature": "network_objects",
        "source_refs": source_refs(), "requirement_type": "existing_equivalent", "evidence_ref": artifact("source_semantics")}]
    op = operation() | {"action": "cleanup", "effect": "owned_cleanup", "verb": "delete",
                         "resource": {"kind": "existing", "reference_id": "reference-1"}, "desired_ref": None}
    bound = manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision),
                          "reuse_decisions": [reuse()], "operations": [op]}
    with pytest.raises(ContractError):
        validate_document("execution_manifest", bound)


_PROTOCOL_CASES = json.loads((Path(__file__).parent / "fixtures" / "models_protocol.json").read_text("utf-8"))


@pytest.mark.parametrize("case", _PROTOCOL_CASES, ids=lambda case: case["id"])
def test_shared_model_protocol_vectors(case):
    raw = json.dumps(case["document"], ensure_ascii=False).encode("utf-8")
    if case["valid"]:
        assert load_document(case["kind"], raw) == case["document"]
    else:
        with pytest.raises(ContractError):
            load_document(case["kind"], raw)


@pytest.mark.parametrize("action,resource_type,feature", [
    ("assign", "assignment", "access_policies"), ("deploy", "deployment", "network_objects")])
def test_target_scoped_actions_bind_desired_intent_without_inventing_existing_tasks(action, resource_type, feature):
    revision = conversion()
    revision["scope"] = revision["scope"] | {"selected": [feature], "excluded": [f for f in FEATURES if f != feature]}
    op = operation() | {"action": action, "effect": "assignment" if action == "assign" else "deployment",
                        "verb": action, "resource_type": resource_type, "feature": feature, "resource": {"kind": "target"}}
    bound = manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision), "operations": [op]}
    validate_document("execution_manifest", bound)
    op["desired_ref"] = None
    with pytest.raises(ContractError):
        validate_document("execution_manifest", bound)


@pytest.mark.parametrize("action,verb,resource_type,feature,effect", [
    ("stage", "create", "network_object", "network_objects", "manager_staging"),
    ("stage", "update", "network_object", "network_objects", "manager_staging"),
    ("prepare_target", "update", "interface", "interfaces_zones", "target_preparation"),
    ("cleanup", "delete", "network_object", "network_objects", "owned_cleanup"),
])
def test_target_marker_cannot_replace_specific_resource_identity(action, verb, resource_type, feature, effect):
    revision = conversion()
    revision["scope"] = revision["scope"] | {"selected": [feature], "excluded": [f for f in FEATURES if f != feature]}
    op = operation() | {"action": action, "verb": verb, "effect": effect, "resource_type": resource_type,
                        "feature": feature, "resource": {"kind": "target"},
                        "desired_ref": None if verb == "delete" else artifact("resource_body")}
    with pytest.raises(ContractError):
        validate_document("execution_manifest", manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision), "operations": [op]})


def test_target_marker_cannot_bypass_scope_source_effect_or_bind_a_different_target():
    base = operation() | {"action": "deploy", "verb": "deploy", "effect": "deployment", "resource_type": "deployment", "resource": {"kind": "target"}}
    for change in [{"feature": "identity"}, {"source_refs": []}, {"effect": "manager_staging"},
                   {"resource": {"kind": "target", "target": target() | {"manager_id": "other"}}}]:
        with pytest.raises(ContractError):
            validate_document("execution_manifest", manifest() | {"operations": [base | change]})


def test_deployment_does_not_invent_a_preexisting_manager_deployment_resource():
    revision = conversion()
    revision["logical_requirements"] = [{"requirement_id": "requirement-1", "feature": "network_objects",
        "source_refs": source_refs(), "requirement_type": "existing_equivalent", "evidence_ref": artifact("source_semantics")}]
    reused = reuse()
    reused["resource"]["resource_type"] = "deployment"
    op = operation() | {"action": "deploy", "verb": "deploy", "effect": "deployment", "resource_type": "deployment",
                        "resource": {"kind": "existing", "reference_id": "reference-1"}}
    with pytest.raises(ContractError):
        validate_document("execution_manifest", manifest() | {"conversion": revision, "conversion_digest": canonical_digest(revision),
                                                               "reuse_decisions": [reused], "operations": [op]})
