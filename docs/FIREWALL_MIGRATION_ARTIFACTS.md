# Firewall Migration Artifact Codec

T02.1 provides only a private, in-memory protective configuration-artifact codec. It is not wired into the application and is not an arbitrary-file encryption tool, scanner, storage service or vault integration.

## API and trust boundary

`Context::new(project, owner_kind, owner_id, artifact_id, format, format_version)` builds immutable expected context. IDs are 1–128 ASCII bytes from letters, digits, `_`, `-`, matching the frozen wire contract. The crate-private `validate_id` is shared with native metadata; the initial unreleased codec's broader dot alphabet was tightened before any real data/integration. Owner kinds are exactly `snapshot`, `revision`, `run`; format version is exactly1. Syntax/role validity is not existence, ownership or authorization. Native metadata lookup must supply the expected original immutable owner, not trust context supplied by ciphertext or IPC.

`seal(&Zeroizing<[u8; 32]>, &Context, &[u8])` returns encrypted envelope bytes. `open` accepts the same borrowed native key/context and returns `Zeroizing<Vec<u8>>`. Both delegate cryptography to the actual `crate::vault::aead::{seal,open}` AES-256-GCM implementation, including its fresh OS-random 12-byte nonce. No key lookup, key persistence or new cipher implementation is included.

`checked_envelope_len(&Context, u64)` validates the role cap and checked total length without allocating payload buffers. `authenticated_data(&Context, u64)` exposes the exact bounded encoding for vectors. Open checks minimum size, magic, declared role limit and exact envelope length before AAD allocation/decryption. Seal checks the plaintext limit before encryption/output allocation. Whole-buffer crypto still allocates and copies; caps are not peak-memory or performance certification.

## Frozen envelope and AAD

Envelope: `TFWMIG01` (8 bytes), plaintext length (`u64` little endian), existing AEAD output (12-byte nonce, plaintext-length ciphertext, 16-byte tag). Total overhead is 44 bytes. Unknown magic, truncation, trailing bytes, impossible lengths and over-cap lengths fail closed.

AAD, in order:

1. Literal ASCII `terminai/firewall-migration/artifact/v1` without terminator.
2. Encoding version 1 as `u16` little endian.
3. Project ID, owner kind, owner ID, artifact ID, format, each encoded as `u16` little-endian byte length followed by exact ASCII bytes.
4. Format version as `u32` little endian.
5. Exact 16-byte envelope header.

The unchanged test's `aad_vector_and_owned_errors` freezes a golden byte vector. Ciphertext cannot be transplanted across expected context or header without authentication failure.

## Closed format limits

| Limit | Formats (version 1 only) |
|---|---|
| 256 MiB | `source_text` |
| 128 MiB | `conversion_revision`, `execution_manifest`, `source_inventory`, `source_semantics`, `semantic_answers`, `resource_model`, `resource_body`, `capability_evidence`, `precondition_evidence`, `binding_evidence`, `readback_spec` |
| 64 KiB | `question_options`, `scope`, `conversion_review`, `execution_approval`, `worker_message`, `supervisor_command`, `source_snapshot`, `source_item`, `review_question`, `finding`, `dependency_decision`, `reuse_decision` |

These are codec ceilings; future role/parser constraints can be stricter. No truncation is permitted. Error Display and Debug emit only `FW_ARTIFACT_CONTEXT`, `FW_ARTIFACT_SIZE`, `FW_ARTIFACT_LENGTH`, `FW_ARTIFACT_MAGIC`, `FW_ARTIFACT_AUTHENTICATION`, or `FW_ARTIFACT_ENCRYPTION`, without raw source/crypto errors. Context Debug does not expose IDs.

## Verification and remaining work

The original read-only `src-tauri/tests/firewall_migration_artifact_test.rs` ran as an isolated Cargo library target with the actual AEAD file and feature module. RED was compilation failure because the feature module did not yet exist, not a demonstrated behavioral defect. GREEN: all four original tests passed offline on Rust 1.97.0, covering empty/nonempty round trips, nonce freshness, 44-byte overhead, wrong keys/context, header/body mutation, truncation/trailing bytes, all format caps without large allocations, the exact AAD vector and owned errors. Direct dependencies: cached/root-locked aes-gcm 0.10.3, rand_core 0.6.4 (`std`), zeroize 1.8.2 and thiserror 1.0.69. Final GREEN also used the root Cargo.lock's transitive versions in the temporary harness. No production Cargo or library wiring changed.

Not implemented or certified: native metadata authority, key-version/reference lifecycle, vault unlock/cancellation checks, filesystem roots/no-follow/permissions/atomic publication/recovery, OS storage guarantees, IPC/worker paths, deletion/retention, export, large-payload RSS or runtime performance. These remain separate T02 integration/acceptance work under the frozen threat model. No manager/device/network action was performed.
