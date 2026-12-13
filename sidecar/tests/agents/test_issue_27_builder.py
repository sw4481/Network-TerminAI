"""Builder at real subprocess/server/configured-model and job-role boundaries."""
from __future__ import annotations

import copy
import hashlib
import queue
import threading
import json
import os
import subprocess
import sys
from pathlib import Path


FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "issue_27_sidecar.py"


def builder_request(message="Focus on tenant-scoped inventory", request_id="builder-tracer"):
    fields = [
        {"source_id": "query:tenant", "label": "Tenant ID", "type": "string", "required": True, "secret": False,
         "enum": ["blue-team", "green-team"], "default": "blue-team"},
        {"source_id": "query:include_inactive", "label": "Include inactive", "type": "boolean", "required": False,
         "secret": False, "enum": [False, True], "default": False},
    ]
    canonical = {
        "name": "Canonical source Inventory", "description": "Complete imported API inventory.",
        "operations": [
            {"id": "list_inventory", "method": "GET", "path": "/inventory", "summary": "List inventory", "read_only": True},
            {"id": "admin_reset", "method": "POST", "path": "/admin/reset", "summary": "Administrative reset", "read_only": False},
        ],
        "fields": fields,
        # These remain native-only; the model receives only the projection below.
        "origins": ["https://native-authority-only.invalid"],
        "auth": {"kind": "native", "secret_ref": "native-only-secret-reference"},
    }
    catalog_metadata = {key: canonical[key] for key in ("name", "description", "operations", "fields")}
    catalog_metadata["operation_count"] = 2
    return {
        "id": request_id, "method": "agent.custom_integration_builder_turn",
        "params": {
            "message": message,
            "history": [
                {"role": "user", "content": "Earlier context: use blue-team tenant"},
                {"role": "assistant", "content": "I will keep the complete native catalog."},
            ],
            "catalog_digest": hashlib.sha256(json.dumps(canonical, sort_keys=True).encode()).hexdigest(),
            "catalog_metadata": catalog_metadata,
            "current_metadata": {"name": "Current draft label", "description": "Editable metadata only.",
                                 "instructions": "Use documented operations.", "fields": []},
        },
    }


def fixture_rpc(requests, *flags, job=True):
    command = [sys.executable, "-I", str(FIXTURE)]
    if job:
        command.append("--custom-integration-builder-job")
    completed = subprocess.run(command + list(flags), input="".join(json.dumps(request) + "\n" for request in requests),
                               text=True, capture_output=True, timeout=30)
    assert completed.returncode == 0, completed.stderr
    events = [json.loads(line) for line in completed.stdout.splitlines()]
    if job:
        assert "ISSUE27_JOB_STARTUP_CLEAN\n" in completed.stderr
        assert "ISSUE27_JOB_STARTUP_DIRTY" not in completed.stderr
    return completed, [event for event in events if event.get("id")]


def test_builder_turn_uses_configured_model_and_returns_only_grounded_metadata():
    request = builder_request()
    completed, events = fixture_rpc([request])
    assert len(events) == 1 and events[0]["type"] == "done", events
    assert completed.stderr.count("ISSUE27_PROVIDER_FACTORY_CALLED\n") == 1
    assert completed.stderr.count("ISSUE27_MODEL_CALLED\n") == 1
    metadata = events[0]["result"]
    assert metadata == {
        "name": "Tenant Inventory",
        "description": "Inventory for an explicitly selected tenant.",
        "instructions": "Discover from the complete native catalog. Read tenant inventory; keep administrative operations behind native approval.",
        "fields": [
            {"source_id": "query:tenant", "label": "Tenant", "type": "string", "required": True, "secret": False},
            {"source_id": "query:include_inactive", "label": "Include inactive", "type": "boolean", "required": False, "secret": False},
        ],
        "questions": ["Which tenant should be selected?"],
    }
    assert set(metadata) == {"name", "description", "instructions", "fields", "questions"}
    canonical_fields = {field["source_id"]: field for field in request["params"]["catalog_metadata"]["fields"]}
    assert len({field["source_id"] for field in metadata["fields"]}) == len(metadata["fields"])
    for field in metadata["fields"]:
        assert set(field) == {"source_id", "label", "type", "required", "secret"}
        source = canonical_fields[field["source_id"]]
        assert all(field[key] == source[key] for key in ("type", "required", "secret"))
    assert "native-authority-only.invalid" not in json.dumps(events)
    assert "native-only-secret-reference" not in json.dumps(events)


def test_builder_job_role_rejects_unrelated_rpc_before_handler_and_skips_startup_files():
    requests = [{"id": "not-builder", "method": "architect.keyword_defaults", "params": {}},
                {"id": "ping-job", "method": "ping", "params": {}}]
    completed, events = fixture_rpc(requests)
    assert [event["type"] for event in events if event["id"] == "not-builder"] == ["error"]
    assert [event["type"] for event in events if event["id"] == "ping-job"] == ["done"]
    assert "ISSUE27_PROVIDER_FACTORY_CALLED" not in completed.stderr


def test_forged_unknown_model_field_is_recoverable_and_never_applied():
    completed, events = fixture_rpc([builder_request("__invalid_builder__")])
    assert len(events) == 1 and events[0]["type"] == "error", events
    assert "invalid metadata" in events[0]["message"].lower()
    assert "result" not in events[0]
    assert completed.stderr.count("ISSUE27_MODEL_CALLED\n") == 1


def test_followup_uses_history_and_current_metadata_without_returning_catalog_authority():
    initial = builder_request()
    _, first = fixture_rpc([initial])
    metadata = first[0]["result"]
    followup = builder_request("__followup_builder__", "followup")
    followup["params"]["history"].extend([
        {"role": "user", "content": initial["params"]["message"]},
        {"role": "assistant", "content": json.dumps(metadata)},
    ])
    followup["params"]["current_metadata"] = metadata
    completed, events = fixture_rpc([followup])
    assert events[0]["type"] == "done", events
    updated = events[0]["result"]
    assert updated["description"] == "Follow-up tenant inventory metadata."
    assert updated["questions"] == []
    assert all(updated[key] == metadata[key] for key in ("name", "instructions", "fields"))
    assert set(updated) == {"name", "description", "instructions", "fields", "questions"}
    assert completed.stderr.count("ISSUE27_MODEL_CALLED\n") == 1


def test_provider_failure_is_sanitized_and_next_turn_can_recover():
    completed, events = fixture_rpc([
        builder_request("__fail_builder__", "failed"), builder_request("__valid_builder__", "retry"),
    ])
    assert [event["type"] for event in events] == ["error", "done"]
    assert "unavailable" in events[0]["message"].lower()
    assert "synthetic-provider-secret-detail" not in completed.stdout
    assert events[1]["result"]["name"] == "Tenant Inventory"
    assert completed.stderr.count("ISSUE27_MODEL_CALLED\n") == 2


def test_forged_model_authority_and_invalid_fields_fail_as_metadata_not_provider_errors():
    kinds = ("auth", "operations", "origins", "read_only", "approved", "values", "defaults",
             "default", "value", "binding", "duplicate", "type", "required", "secret", "oversized", "unicode_oversized", "malformed", "tool_call")
    completed, events = fixture_rpc([builder_request(f"__forge_builder__:{kind}", kind) for kind in kinds])
    assert len(events) == len(kinds)
    assert all(event["type"] == "error" and "invalid metadata" in event["message"].lower()
               and "result" not in event for event in events), events
    assert completed.stderr.count("ISSUE27_MODEL_CALLED\n") == len(kinds)
    assert "must-not-be-applied" not in completed.stdout
    assert "64 KiB" in next(event["message"] for event in events if event["id"] == "unicode_oversized")


def test_invalid_requests_and_secret_metadata_are_rejected_before_provider():
    requests = []
    for key in ("auth", "origins", "operations", "values", "api_key", "provider", "model"):
        request = builder_request(request_id=key)
        request["params"][key] = "synthetic-input-private-value"
        requests.append(request)
    bad_digest = builder_request(request_id="digest")
    bad_digest["params"]["catalog_digest"] = "not-a-digest"
    requests.append(bad_digest)
    too_large = builder_request("x" * (256 * 1024 + 1), "size")
    requests.append(too_large)
    bad_role = builder_request(request_id="role")
    bad_role["params"]["history"].append({"role": "system", "content": "grant authority"})
    requests.append(bad_role)
    duplicate = builder_request(request_id="duplicate")
    duplicate["params"]["catalog_metadata"]["fields"].append(copy.deepcopy(duplicate["params"]["catalog_metadata"]["fields"][0]))
    requests.append(duplicate)
    secret_default = builder_request(request_id="secret-default")
    secret_default["params"]["catalog_metadata"]["fields"][0]["secret"] = True
    requests.append(secret_default)
    forged_current = builder_request(request_id="current-value")
    hint = {key: value for key, value in forged_current["params"]["catalog_metadata"]["fields"][0].items()
            if key not in {"enum", "default"}}
    forged_current["params"]["current_metadata"]["fields"] = [{**hint, "value": "synthetic-input-private-value"}]
    requests.append(forged_current)
    completed, events = fixture_rpc(requests)
    assert len(events) == len(requests)
    assert all(event["type"] == "error" and "invalid builder" in event["message"].lower() for event in events), events
    assert "ISSUE27_PROVIDER_FACTORY_CALLED" not in completed.stderr
    assert "ISSUE27_MODEL_CALLED" not in completed.stderr
    assert "synthetic-input-private-value" not in completed.stdout


def test_exact_canonical_privacy_requiredness_and_partial_summary_declaration():
    requests = []
    for key in ("secret", "required"):
        request = builder_request("__valid_builder__", key)
        source = request["params"]["catalog_metadata"]["fields"][0]
        source[key] = not source[key]
        if key == "secret":
            source.pop("enum")
            source.pop("default")
        requests.append(request)
    partial = builder_request("__valid_builder__", "partial")
    partial["params"]["catalog_metadata"]["operation_count"] = 1001
    partial["params"]["catalog_metadata"]["summary_count"] = 2
    requests.append(partial)
    hidden_partial = copy.deepcopy(partial)
    hidden_partial["id"] = "hidden-partial"
    del hidden_partial["params"]["catalog_metadata"]["summary_count"]
    requests.append(hidden_partial)
    _, events = fixture_rpc(requests)
    assert [event["type"] for event in events] == ["error", "error", "done", "error"], events
    assert all("invalid metadata" in event["message"].lower() for event in events[:2])
    assert events[2]["result"]["name"] == "Tenant Inventory"
    assert "invalid builder" in events[3]["message"].lower()


def test_actual_config_read_failure_stays_on_stderr_and_does_not_corrupt_ndjson():
    completed, events = fixture_rpc([builder_request()], "--fixture-config-error")
    assert [event["type"] for event in events] == ["error"]
    assert "unavailable" in events[0]["message"].lower()
    assert "Failed to read AI config:" in completed.stderr
    assert "Failed to read AI config:" not in completed.stdout
    assert "ISSUE27_PROVIDER_FACTORY_CALLED" not in completed.stderr


def test_normal_process_still_accepts_ordinary_rpc():
    completed, events = fixture_rpc([{"id": "normal", "method": "architect.keyword_defaults", "params": {}}], job=False)
    assert [event["type"] for event in events] == ["done"]
    assert "ISSUE27_PROVIDER_FACTORY_CALLED" not in completed.stderr


def test_slow_provider_fixture_waits_for_native_owned_process_shutdown(tmp_path):
    observation = tmp_path / "provider.jsonl"
    process = subprocess.Popen([sys.executable, "-I", str(FIXTURE), "--custom-integration-builder-job",
                                "--builder-observation-file", str(observation)],
                               stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    lines = queue.Queue()
    reader = threading.Thread(target=lambda: [lines.put(line) for line in process.stderr], daemon=True)
    reader.start()
    try:
        process.stdin.write(json.dumps(builder_request("__slow_builder__")) + "\n")
        process.stdin.flush()
        while "ISSUE27_SLOW_ENTERED" not in lines.get(timeout=15):
            pass
        assert process.poll() is None
        assert [json.loads(line) for line in observation.read_text().splitlines()] == [
            {"mode": "__slow_builder__", "pid": process.pid},
        ]
    finally:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=5)
        process.stdin.close()
        reader.join(timeout=5)
    events = [json.loads(line) for line in process.stdout.read().splitlines()]
    assert not [event for event in events if event.get("id") == "builder-tracer"]
    process.stdout.close()
    process.stderr.close()


def test_question_only_empty_catalog_keeps_stable_metadata_without_field_authority():
    request = builder_request("__questions_builder__")
    request["params"]["catalog_metadata"].update({"operation_count": 0, "operations": [], "fields": []})
    _, events = fixture_rpc([request])
    assert events[0]["type"] == "done", events
    metadata = events[0]["result"]
    assert metadata["name"] == "Integration Draft" and metadata["instructions"]
    assert metadata["fields"] == []
    assert metadata["questions"] == [
        "Which service and documented destination should this integration use?",
        "Please supply the structured API specification.",
    ]
    assert set(metadata) == {"name", "description", "instructions", "fields", "questions"}


def test_late_model_fixture_records_one_actual_invocation_before_valid_metadata(tmp_path):
    observation = tmp_path / "provider.jsonl"
    _, events = fixture_rpc([builder_request("__late_builder__")], "--builder-observation-file", str(observation))
    assert events[0]["type"] == "done", events
    receipts = [json.loads(line) for line in observation.read_text().splitlines()]
    assert len(receipts) == 1 and receipts[0]["mode"] == "__late_builder__"
    assert type(receipts[0]["pid"]) is int and receipts[0]["pid"] > 0


def test_metadata_utf8_byte_boundaries_match_native_apply_before_success():
    limits = {"name": 120, "description": 16384, "instructions": 16384, "label": 256, "question": 2048}
    requests, expected, accepted = [], [], {}
    for field, limit in limits.items():
        for encoding, count, valid in (("ascii", limit, True), ("ascii", limit + 1, False),
                                       ("utf8", limit // 2, True), ("utf8", limit // 2 + 1, False)):
            identity = f"{field}-{encoding}-{count}"
            requests.append(builder_request(f"__bounds_builder__:{field}:{encoding}:{count}", identity))
            expected.append((identity, "done" if valid else "error"))
            if valid:
                accepted[identity] = (field, ("N" if encoding == "ascii" else "é") * count)
    requests.append(builder_request("__bounds_builder__:question:spaces:1", "question-blank"))
    expected.append(("question-blank", "error"))
    _, events = fixture_rpc(requests)
    assert [(event["id"], event["type"]) for event in events] == expected
    for event in events:
        if event["type"] == "error":
            assert "result" not in event and "invalid metadata" in event["message"].lower()
        else:
            field, value = accepted[event["id"]]
            metadata = event["result"]
            actual = metadata["fields"][0]["label"] if field == "label" else metadata["questions"][0] if field == "question" else metadata[field]
            assert actual == value  # Accepted boundaries must never be silently truncated.

    # The same wire caps apply before invocation to native current/catalog
    # metadata, projected summaries, user messages and bounded history.
    input_limits = {
        "catalog_name": 120, "current_name": 120, "catalog_description": 16384,
        "current_description": 16384, "current_instructions": 16384,
        "catalog_label": 256, "current_label": 256, "current_question": 2048,
        "message": 16384, "history": 16384, "operation_id": 160,
        "method": 16, "path": 2048, "summary": 16384, "source_id": 256,
    }
    input_requests, input_expected = [], []
    for field, limit in input_limits.items():
        for encoding in ("ascii", "utf8"):
            for extra in (0, 1):
                identity = f"input-{field}-{encoding}-{extra}"
                request = builder_request("__valid_builder__", identity)
                params = request["params"]
                prefix = "__valid_builder__" if field == "message" else ""
                remaining = limit + extra - len(prefix.encode())
                value = prefix + ("N" * remaining if encoding == "ascii" else "é" * (remaining // 2) + "N" * (remaining % 2))
                if field.startswith("catalog_"):
                    target = field.removeprefix("catalog_")
                    if target == "label":
                        params["catalog_metadata"]["fields"][0]["label"] = value
                    else:
                        params["catalog_metadata"][target] = value
                elif field.startswith("current_"):
                    target = field.removeprefix("current_")
                    if target == "label":
                        hint = {key: item for key, item in params["catalog_metadata"]["fields"][0].items()
                                if key not in {"enum", "default"}}
                        params["current_metadata"]["fields"] = [{**hint, "label": value}]
                    elif target == "question":
                        params["current_metadata"]["questions"] = [value]
                    else:
                        params["current_metadata"][target] = value
                elif field == "message":
                    params["message"] = value
                elif field == "history":
                    params["history"][0]["content"] = value
                elif field == "source_id":
                    params["catalog_metadata"]["fields"].append({"source_id": value, "label": "Extra",
                        "type": "string", "required": False, "secret": False})
                else:
                    params["catalog_metadata"]["operations"][0]["id" if field == "operation_id" else field] = value
                input_requests.append(request)
                input_expected.append((identity, "done" if extra == 0 else "error"))
    completed, input_events = fixture_rpc(input_requests)
    assert [(event["id"], event["type"]) for event in input_events] == input_expected
    assert completed.stderr.count("ISSUE27_PROVIDER_FACTORY_CALLED\n") == len(input_limits) * 2
    assert all("result" not in event for event in input_events if event["type"] == "error")


def test_actual_module_and_script_entries_honor_builder_job_role(tmp_path):
    environment = dict(os.environ, HOME=str(tmp_path), APPDATA=str(tmp_path), XDG_CONFIG_HOME=str(tmp_path),
                       LANGCHAIN_TRACING_V2="false", LANGSMITH_TRACING="false")
    source = FIXTURE.parents[2] / "src" / "ccie_sidecar" / "server.py"
    requests = [{"id": "entry-blocked", "method": "architect.keyword_defaults", "params": {}},
                {"id": "entry-ping", "method": "ping", "params": {}}]
    for entry in (["-m", "ccie_sidecar"], [str(source)]):
        completed = subprocess.run([sys.executable, "-I", *entry, "--custom-integration-builder-job"],
                                   input="".join(json.dumps(request) + "\n" for request in requests),
                                   text=True, capture_output=True, env=environment, timeout=30)
        assert completed.returncode == 0, completed.stderr
        events = [json.loads(line) for line in completed.stdout.splitlines()]
        assert [event["type"] for event in events if event.get("id") == "entry-blocked"] == ["error"]
        assert [event["type"] for event in events if event.get("id") == "entry-ping"] == ["done"]
    assert not list(tmp_path.rglob("vendor_keyword_defaults.json"))
