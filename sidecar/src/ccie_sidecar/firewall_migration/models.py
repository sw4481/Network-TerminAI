"""Bounded inert JSON contracts, not authorization or target admission."""
import hashlib
import json
import math
from pathlib import Path
from datetime import datetime

from jsonschema import Draft202012Validator, validators
from jsonschema.exceptions import ValidationError

MAX_BYTES = 65536
MAX_ARTIFACT_BYTES = 134217728
_ARTIFACT_KINDS = {"conversion_revision", "execution_manifest"}
MAX_DEPTH = 32
_ERROR = "Invalid contract document."
_SCHEMA = json.loads(Path(__file__).with_name("contracts.schema.json").read_text("utf-8"))
# JSON Schema considers 1.0 integral; this wire boundary deliberately does not.
_Validator = validators.extend(Draft202012Validator, type_checker=(
    Draft202012Validator.TYPE_CHECKER.redefine("integer", lambda checker, value: type(value) is int)
))
_KINDS = {"scope", "conversion_review", "execution_approval", "worker_message", "source_snapshot",
          "source_item", "review_question", "finding", "dependency_decision", "reuse_decision",
          "conversion_revision", "execution_manifest", "supervisor_command"}
_RESOURCE_FEATURES = {
    "network_object": {"network_objects"}, "service_object": {"service_objects"},
    "interface": {"interfaces_zones"}, "zone": {"interfaces_zones"}, "static_route": {"static_routes"},
    "access_policy": {"access_policies"}, "access_rule": {"access_policies"}, "nat_rule": {"nat"},
    "identity_binding": {"identity"}, "inspection_policy": {"inspection"},
    "assignment": {"access_policies", "inspection"}, "deployment": set(_SCHEMA["$defs"]["feature"]["enum"]),
}
_EFFECTS = {"stage": "manager_staging", "prepare_target": "target_preparation", "assign": "assignment",
            "deploy": "deployment", "cleanup": "owned_cleanup"}


class ContractError(ValueError):
    """Owned rejection text; never expose input, validator paths or causes."""


def _reject(*args):
    raise ContractError(_ERROR)


def _unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            _reject()
        result[key] = value
    return result


def _json_tree(value, depth=0):
    if depth > MAX_DEPTH:
        _reject()
    if type(value) is dict:
        for key, child in value.items():
            if type(key) is not str:
                _reject()
            key.encode("utf-8")
            _json_tree(child, depth + 1)
    elif type(value) is list:
        for child in value:
            _json_tree(child, depth + 1)
    elif type(value) is str:
        value.encode("utf-8")
    elif type(value) is float:
        if not math.isfinite(value):
            _reject()
    elif value is not None and type(value) not in (bool, int):
        _reject()


def _limit(kind):
    return MAX_ARTIFACT_BYTES if type(kind) is str and kind in _ARTIFACT_KINDS else MAX_BYTES


def _canonical_bytes(document, limit=MAX_BYTES):
    _json_tree(document)
    encoded = json.dumps(document, sort_keys=True, ensure_ascii=False,
                         allow_nan=False, separators=(",", ":")).encode("utf-8")
    if len(encoded) > limit:
        _reject()
    return encoded


def canonical_digest(document) -> str:
    """SHA256 of bounded deterministic UTF-8 JSON; arrays retain order."""
    try:
        kind = document.get("kind") if type(document) is dict else None
        return hashlib.sha256(_canonical_bytes(document, _limit(kind))).hexdigest()
    except (ValueError, TypeError, UnicodeError, RecursionError):
        raise ContractError(_ERROR) from None


def _indexed(records, key):
    result = {record[key]: record for record in records}
    if len(result) != len(records):
        _reject()
    return result


def _source_refs(record, revision, items):
    if any(ref["snapshot_id"] != revision["source_snapshot_id"] or ref["item_id"] not in items
           for ref in record["source_refs"]):
        _reject()


def _conversion(revision):
    _check(revision["scope"])
    items = set(revision["source_item_ids"])
    active = set(revision["scope"]["selected"] + revision["scope"]["approved_dependencies"])
    for collection, key in (("questions", "question_id"), ("findings", "finding_id"),
                            ("dependency_decisions", "decision_id"), ("logical_requirements", "requirement_id")):
        _indexed(revision[collection], key)
        for record in revision[collection]:
            _source_refs(record, revision, items)
            _check(record)
    decisions = revision["dependency_decisions"]
    pairs = {(d["dependent_feature"], d["dependency_feature"]) for d in decisions}
    included = set(revision["scope"]["selected"])
    for _ in range(8):
        included |= {d["dependency_feature"] for d in decisions
                     if d["resolution"] == "include" and d["dependent_feature"] in included}
    reused = {d["dependency_feature"] for d in decisions if d["resolution"] == "reuse_required" and d["dependent_feature"] in active}
    existing = {r["feature"] for r in revision["logical_requirements"] if r["requirement_type"] == "existing_equivalent"}
    if (len(pairs) != len(decisions) or not set(revision["scope"]["approved_dependencies"]) <= included
            or not reused <= existing or any(r["feature"] not in active | reused for r in revision["logical_requirements"])):
        _reject()
    for decision in decisions:
        dependent = decision["dependent_feature"] in active
        included = decision["dependency_feature"] in active
        if ((decision["resolution"] == "include" and not (dependent and included))
                or (decision["resolution"] == "exclude_dependent" and dependent)):
            _reject()
    if revision["state"] == "reviewable":
        if not active or any(q["state"] != "answered" and active.intersection(q["features"])
                             for q in revision["questions"]):
            _reject()
        if any(f["state"] == "open" and f["severity"] == "blocking" and active.intersection(f["features"])
               for f in revision["findings"]):
            _reject()
        if any(d["resolution"] == "unresolved" and d["dependent_feature"] in active
               for d in revision["dependency_decisions"]):
            _reject()


def _manifest(manifest):
    revision = manifest["conversion"]
    _conversion(revision)
    items = set(revision["source_item_ids"])
    if revision["state"] != "reviewable" or canonical_digest(revision) != manifest["conversion_digest"]:
        _reject()
    active = set(revision["scope"]["selected"] + revision["scope"]["approved_dependencies"])
    requirements = _indexed(revision["logical_requirements"], "requirement_id")
    _indexed(manifest["reuse_decisions"], "reuse_id")
    references = _indexed([reuse["resource"] for reuse in manifest["reuse_decisions"]], "reference_id")
    identities = {}
    for resource in references.values():
        identity = tuple(resource[key] for key in ("manager_id", "domain_id", "resource_type", "resource_id"))
        observation = (resource["ownership"], resource["observed_sha256"])
        if identities.setdefault(identity, observation) != observation:
            _reject()
    resolved = set()
    for reuse in manifest["reuse_decisions"]:
        _check(reuse)
        _source_refs(reuse, revision, items)
        requirement = requirements.get(reuse["requirement_id"])
        if (reuse["target"] != manifest["target"] or requirement is None
                or requirement["feature"] != reuse["feature"]
                or reuse["feature"] not in _RESOURCE_FEATURES[reuse["resource"]["resource_type"]]):
            _reject()
        resolved.add(reuse["requirement_id"])
    if any(req["requirement_type"] == "existing_equivalent" and key not in resolved
           for key, req in requirements.items()):
        _reject()
    _indexed(manifest["operations"], "operation_id")
    seen, logical = set(), {}
    for operation in manifest["operations"]:
        _source_refs(operation, revision, items)
        action, verb, resource_type = operation["action"], operation["verb"], operation["resource_type"]
        if (operation["feature"] not in active or operation["feature"] not in _RESOURCE_FEATURES[resource_type]
                or operation["effect"] != _EFFECTS[action] or not set(operation["dependencies"]) <= seen):
            _reject()
        preparation = resource_type in {"interface", "static_route", "identity_binding"}
        if ((action == "stage" and (preparation or resource_type in {"assignment", "deployment"} or verb not in {"create", "update"}))
                or (action == "prepare_target" and (not preparation or verb not in {"create", "update"}))
                or (action == "assign" and (resource_type != "assignment" or verb != "assign"))
                or (action == "deploy" and (resource_type != "deployment" or verb != "deploy"))
                or (action == "cleanup" and (resource_type in {"assignment", "deployment"} or verb != "delete"))
                or ((verb != "delete") != (operation["desired_ref"] is not None))):
            _reject()
        resource = operation["resource"]
        if action in {"assign", "deploy"} and resource["kind"] != "target":
            _reject()
        if resource["kind"] == "logical":
            key = resource["logical_id"]
            if verb == "create":
                if key in logical:
                    _reject()
                logical[key] = operation
            elif (key not in logical or logical[key]["resource_type"] != resource_type
                  or logical[key]["operation_id"] not in operation["dependencies"]):
                _reject()
        elif resource["kind"] == "target":
            if action not in {"assign", "deploy"}:
                _reject()
        else:
            existing = references.get(resource["reference_id"])
            if (existing is None or verb == "create" or existing["resource_type"] != resource_type
                    or (action == "cleanup" and existing["ownership"] != "owned")):
                _reject()
        seen.add(operation["operation_id"])


def _check(document):
    kind = document.get("kind")
    if kind == "scope":
        combined = [feature for key in ("selected", "excluded", "approved_dependencies") for feature in document[key]]
        if len(combined) != 8 or len(set(combined)) != 8:
            _reject()
    elif kind in {"conversion_review", "execution_approval"}:
        datetime.fromisoformat(document["decided_at"])
    elif kind == "source_item":
        if ((document["context"] == "global") != (document["vdom_id"] is None)
                or document["line_span"]["start"] > document["line_span"]["end"]):
            _reject()
        _indexed(document["fields"], "field_id")
        for field in document["fields"]:
            if ((field["default_provenance"] == "unknown" and field["disposition"] == "converted")
                    or ((field["default_provenance"] == "version_documented" or field["disposition"] in {"irrelevant", "excluded"}) and field["evidence_ref"] is None)
                    or (field["secret"] and not document["secret_present"])):
                _reject()
        if document["disposition"] == "converted" and (document["feature"] is None or any(
                field["disposition"] in {"unresolved", "unsupported"} for field in document["fields"])):
            _reject()
    elif kind == "review_question":
        if (((document["state"] == "answered") != (document["answer_ref"] is not None))
                or ((document["answer_type"] in {"single_choice", "multiple_choice"}) != (document["options_ref"] is not None))):
            _reject()
    elif kind == "finding":
        if (document["state"] == "resolved") != (document["resolution_ref"] is not None):
            _reject()
    elif kind == "dependency_decision":
        if document["dependent_feature"] == document["dependency_feature"]:
            _reject()
    elif kind == "reuse_decision":
        if any(document["resource"][key] != document["target"][key] for key in ("manager_id", "domain_id")):
            _reject()
    elif kind == "conversion_revision":
        _conversion(document)
    elif kind == "execution_manifest":
        _manifest(document)
    elif kind == "progress":
        if document["payload"]["completed"] > document["payload"]["total"]:
            _reject()
    elif kind == "execute":
        if document["payload"]["manifest_digest"] != document["payload"]["manifest_ref"]["sha256"]:
            _reject()


def validate_document(kind, document) -> None:
    """Validate representation only. No approval issuance or manager access."""
    try:
        if type(kind) is not str or kind not in _KINDS:
            _reject()
        _canonical_bytes(document, _limit(kind))
        _Validator({"$ref": f"#/$defs/{kind}", "$defs": _SCHEMA["$defs"]}).validate(document)
        _check(document)
    except (ValidationError, ValueError, TypeError, UnicodeError, RecursionError):
        raise ContractError(_ERROR) from None


def load_document(kind, raw_json) -> dict:
    """Decode exactly one strict bounded JSON document, then validate it."""
    try:
        if type(raw_json) not in (str, bytes):
            _reject()
        encoded = raw_json.encode("utf-8") if type(raw_json) is str else raw_json
        if len(encoded) > _limit(kind):
            _reject()
        document = json.loads(encoded.decode("utf-8"), object_pairs_hook=_unique,
                              parse_constant=_reject)
        validate_document(kind, document)
        return document
    except (ValueError, TypeError, UnicodeError, RecursionError):
        raise ContractError(_ERROR) from None
