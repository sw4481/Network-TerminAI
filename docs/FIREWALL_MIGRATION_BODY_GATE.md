# Native private analysis body gate

`analysis_body.rs` is a bounded, pure native **root/binding gate**, not an independent full JSONSchema, semantic, provenance or coverage validator. It is not wired into runtime or publication in this change.

## Native-only API

- `SourceBinding::from_source(bytes)` computes SHA-256 and byte length from the actual original source bytes under the frozen source cap (268,435,412).
- `AssessmentBinding::from_inputs(bytes, expected_ref, source)` first enforces the fixed 128 MiB cap and checks actual input SHA-256 and byte length against the trusted native reference. It checks the exact six input root keys, source hash, strict semantic version 1/2 and exact four/six component decision keys; then retains only selected context/scope/version. The expected ref must come from protected Service/Store ownership, never imported metadata or worker output. This is not full input decision validation.
- `gate_output(bytes, expected_format, source, assessment)` returns a borrow of the **identical received bytes**, not a serialization or hash substitute. Inventory requires discovery v1; assessment requires the version captured from actual hash-verified inputs. Assessment selected context and frozen scope must equal those protected input bindings. The output cannot select the expected version or scope.

Binding fields are private; no commands, publication handles or approval tokens are exposed. Errors contain only `FW_ANALYSIS_BODY`, no parser excerpts or body Debug. The temporary output AST is dropped before returning; only the assessment's necessary protected scope/context projections survive. Dropping serde's AST does not promise memory zeroization of its allocations.

## Bounds and strictness

The shared protocol's body-only parser checks 134,217,728 bytes before JSON AST allocation. Allocation-free string/escape-aware container preflight bounds parser recursion; the existing duplicate-key visitor rejects duplicate decoded names at every depth, including escaped-equivalent names. Deserializer end rejects trailing JSON/garbage. A bounded recursive value walk enforces the Python profile's root-depth-zero ceiling 32 for **all values**, including scalar leaves. Empty containers at depth32 are admissible; scalar children at33 are not. Malformed JSON/UTF-8 and non-object roots reject.

The gate checks closed actual discovery/assessment root keysets; strict integer version/source length/line count; actual source hash/length; exact boolean read-only flags (`assessment_only=true`, all resolved/execution flags false); assessment blocked boolean; and small root array/object/string/null shapes. This intentionally does not check all array entries, cardinalities, nested fields, scope semantics, normalization, canonical projection, or source-derived facts. Control v1 and its 64 KiB cap/API/visitor/behavior remain unchanged.

The protocol `BodyLimit` and controller remain responsible for rejecting a frame's wrong role/oversized announced length **before receiving/allocating that body**. This gate receives already-bounded bytes and rejects its fixed cap before allocating its AST; it cannot undo a caller's earlier allocation.

## Trusted computing base and composition prerequisite

The fixed trusted installed Python worker remains TCB for full nested schema validation, canonical projection and assessment of the actual original source. Native process supervision must bind the actual owned child/private pipe, exact received bytes, trusted expected role/reference and successful observed finish. Gate success alone cannot publish, finish, approve or claim semantic/feature coverage. A malicious or replaced worker can fabricate nested results which this root-only gate intentionally cannot disprove. No independent full-body authority is claimed.

Protected native expected context/scope is a binding, not human approval. Imported body and metadata are never human approval. Later `bootstrap_flow` must compose Service/Store ownership, controller transcript/output evidence, this gate and observed-finish constraints; none is replaced here.

## Offline checks

New `firewall_migration_analysis_body_test.rs` uses explicitly incomplete synthetic **root evidence fixtures**, not purported valid complete schema documents. Tests cover exact received-byte preservation, input/output semantic v1/v2 binding, wrong source SHA/length/context/scope/read-only flags, strict types, closed roots/components, duplicate/escaped/nested keys, trailing/malformed JSON, depth/string escaping and fixed role cap. Existing 16 control tests must remain green in the isolated offline locked harness. No source/result plaintext tempfiles, app builds, real DB, devices or network are used.
