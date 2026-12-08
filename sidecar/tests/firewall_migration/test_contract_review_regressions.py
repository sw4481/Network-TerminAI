"""Verified T01.2 review regressions through the frozen public API only."""
import copy
import json
from pathlib import Path

import pytest

from ccie_sidecar.firewall_migration.models import (
    ContractError, canonical_digest, load_document, validate_document,
)

_CASES = json.loads((Path(__file__).parent / "fixtures" / "models_protocol.json").read_text("utf-8"))
_FEATURES = ["network_objects", "service_objects", "interfaces_zones", "static_routes",
             "access_policies", "nat", "identity", "inspection"]


def case(name):
    return copy.deepcopy(next(case["document"] for case in _CASES if case["id"] == name))


def manifest():
    return case("manifest-binds-objects-only-conversion-and-target")


def reuse():
    return case("target-bound-existing-resource-metadata")


def requirement(feature):
    return {"requirement_id": "requirement-1", "feature": feature,
            "source_refs": reuse()["source_refs"], "requirement_type": "existing_equivalent",
            "evidence_ref": manifest()["conversion"]["model_ref"] | {"format": "source_semantics"}}


def dependency(identifier, dependent, needed, resolution="include"):
    return {"version": 1, "kind": "dependency_decision", "decision_id": identifier,
            "source_refs": reuse()["source_refs"], "dependent_feature": dependent,
            "dependency_feature": needed, "resolution": resolution,
            "rationale_ref": requirement(needed)["evidence_ref"]}


def bind(document):
    document["conversion_digest"] = canonical_digest(document["conversion"])
    return document


@pytest.mark.parametrize("kind", ["reuse_decision", "execution_manifest"])
@pytest.mark.parametrize("resource_type,feature", [("deployment", "network_objects"), ("assignment", "inspection")])
def test_orchestration_tags_cannot_stand_in_for_concrete_reused_resources(resource_type, feature, kind):
    reused = reuse() | {"feature": feature}
    reused["resource"]["resource_type"] = resource_type
    if kind == "reuse_decision":
        with pytest.raises(ContractError, match="^Invalid contract document\\.$"):
            validate_document(kind, reused)
        return
    document = manifest()
    revision = document["conversion"]
    revision["scope"] = revision["scope"] | {"selected": ["access_policies"],
        "excluded": [f for f in _FEATURES if f != "access_policies"]}
    revision["dependency_decisions"] = [dependency("dependency-1", "access_policies", feature, "reuse_required")]
    revision["logical_requirements"] = [requirement(feature)]
    document["reuse_decisions"] = [reused]
    document["operations"][0].update(action="deploy", verb="deploy", effect="deployment",
        resource_type="deployment", feature="access_policies", resource={"kind": "target"})
    with pytest.raises(ContractError):
        load_document("execution_manifest", json.dumps(bind(document)))


def dependency_manifest(rooted):
    document = manifest()
    revision = document["conversion"]
    revision["scope"] = revision["scope"] | {
        "excluded": [f for f in _FEATURES if f not in {"network_objects", "identity", "inspection"}],
        "approved_dependencies": ["identity", "inspection"]}
    revision["dependency_decisions"] = [dependency("dependency-1", "identity", "inspection"),
                                          dependency("dependency-2", "inspection", "identity")]
    if rooted:
        revision["dependency_decisions"].append(dependency("dependency-3", "network_objects", "identity"))
    document["operations"][0].update(action="prepare_target", effect="target_preparation",
                                      resource_type="identity_binding", feature="identity")
    return bind(document)


@pytest.mark.parametrize("kind", ["conversion_revision", "execution_manifest"])
def test_disconnected_dependency_cycle_cannot_authorize_unselected_features(kind):
    document = dependency_manifest(rooted=False)
    value = document["conversion"] if kind == "conversion_revision" else document
    with pytest.raises(ContractError):
        validate_document(kind, value)


def test_dependency_cycle_reachable_from_selected_roots_remains_valid():
    document = dependency_manifest(rooted=True)
    validate_document("conversion_revision", document["conversion"])
    assert load_document("execution_manifest", json.dumps(document)) == document


def aliases(first_ownership, second_ownership, second_hash=None):
    document = manifest()
    document["conversion"]["logical_requirements"] = [requirement("network_objects")]
    first = reuse()
    first["resource"]["ownership"] = first_ownership
    second = copy.deepcopy(first)
    second["reuse_id"] = "reuse-2"
    second["resource"]["reference_id"] = "reference-2"
    second["resource"]["ownership"] = second_ownership
    if second_hash is not None:
        second["resource"]["observed_sha256"] = second_hash
    document["reuse_decisions"] = [first, second]
    operation = document["operations"][0]
    operation["resource"] = {"kind": "existing", "reference_id": "reference-2"}
    if second_ownership == "owned":
        operation.update(action="cleanup", verb="delete", effect="owned_cleanup", desired_ref=None)
    else:
        operation["verb"] = "update"
    return bind(document)


@pytest.mark.parametrize("ownership,observed_hash", [("owned", None), ("reused", "b" * 64), ("owned", "b" * 64)])
def test_resource_aliases_cannot_conflict_on_ownership_or_observed_content(ownership, observed_hash):
    document = aliases("reused", ownership, observed_hash)
    with pytest.raises(ContractError):
        validate_document("execution_manifest", document)


@pytest.mark.parametrize("ownership", ["owned", "reused"])
def test_consistent_existing_resource_aliases_remain_representable(ownership):
    document = aliases(ownership, ownership)
    validate_document("execution_manifest", document)
    assert load_document("execution_manifest", json.dumps(document)) == document


@pytest.mark.parametrize("action,feature,resource_type,effect", [
    ("assign", "access_policies", "assignment", "assignment"),
    ("deploy", "network_objects", "deployment", "deployment"),
])
def test_target_only_orchestration_still_has_its_distinct_valid_representation(action, feature, resource_type, effect):
    document = manifest()
    revision = document["conversion"]
    revision["scope"] = revision["scope"] | {"selected": [feature], "excluded": [f for f in _FEATURES if f != feature]}
    document["operations"][0].update(action=action, verb=action, effect=effect, resource_type=resource_type,
                                     feature=feature, resource={"kind": "target"})
    validate_document("execution_manifest", bind(document))
