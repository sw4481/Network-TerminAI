# Explicit semantic v3 native binding gate

`analysis_body.rs` now explicitly accepts semantic versions 1, 2, and 3, not an open-ended version range. Existing native gate signatures and visibility are unchanged. This is root/binding evidence only, not full nested schema validation.

## Frozen serialized contract

- Analysis inputs retain exactly six root keys: `version`, `kind`, `source_sha256`, `selected_context`, `scope`, `component_decisions`.
- V3 component decisions have exactly nine names: `ipv4_addresses`, `ipv6_addresses`, `protocol_services`, `schedules`, `networking`, `policies`, `nat`, `identity`, `inspection`. JSON object ordering is not significant. Nested bucket values remain trusted Python's responsibility.
- V3 source assessment has exactly the v2 root keys plus `source_coverage_complete`, `questions`, and `requirements`. Coverage must be the boolean `false`; questions and requirements must be arrays. Their entries and provenance are not independently validated here.
- Output semantic version must equal the version bound from actual native-owned input bytes. V3 output with v2 input, v2 output with v3 input, and nine-component inputs claiming v2 reject.
- V1/v2 exact keysets and behavior stay unchanged. Discovery remains semantic v1 only. FWA1 controls remain version 1; generic encrypted-container version 1 is unchanged.

## Unchanged trust boundary

Source binding computes SHA-256 and length from actual original source bytes. Input binding checks actual input SHA-256 and length against the protected native reference, then binds exact source hash, context and scope. Output checks exact source hash/length, context/scope and strict read-only booleans, returning the identical borrowed original bytes.

The shared strict parser remains the sole parser: fixed byte caps, duplicate decoded-name rejection, depth 32, UTF-8 and trailing-data rejection are unchanged. No parser copy, new API, dependency, migration or runtime wiring is added.

The fixed trusted installed Python worker remains TCB for full nested schemas, canonical projection and re-projection from actual original source bytes. Coverage false does not create approval, certification, source authenticity, or publication authority. Protected context/scope binding is not human approval. Future flow integration must compose this gate **before publication** with protected Service/Store ownership, owned worker transcript and observed successful finish. This change does not claim a verified actual v3 SourceFlow integration.

## Small offline proof

`firewall_migration_analysis_body_v3_test.rs` uses explicitly synthetic root-valid fixtures, not full nested schema-valid documents. Four tests cover v3 acceptance and original borrowed bytes, exact roots/nine components, source/input hash and length, context/scope, role/read-only flags, coverage false/missing/wrong type, question/requirement array types, closed roots and explicit/cross-version rejection.

TDD: before the gate edit, the positive v3 fixture compiled and failed with `FW_ANALYSIS_BODY` at the existing version rejection path (three tests failed; one rejection test passed). After the minimal edit: 4 new tests, all 10 unchanged old body tests, and all 16 unchanged protocol controls passed in a separate offline `--locked` Cargo harness using the cached lockfile. No root Cargo invocation, app build, network, real app DB, keychain, manager or device access occurred. Formatting checks were restricted to the owned Rust files.

Native binding gate is frozen for independent main verification. Actual Python worker E2E waits for explicit Python v3 freeze; Python work was active during this proof. No aggregate Python/native suite or actual v3 SourceFlow regression is claimed.
