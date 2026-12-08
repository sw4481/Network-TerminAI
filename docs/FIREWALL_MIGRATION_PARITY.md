# T01.3a canonical UTF-8 byte handoff

Nine fixed synthetic vectors in `sidecar/tests/firewall_migration/fixtures/canonical_vectors.json` retain source JSON values, explicit hand-readable `canonical_utf8` strings and lowercase SHA-256. Expected hashes were derived with Python stdlib `hashlib.sha256` from explicit strings, independently of `canonical_digest`; the documented `{"a":1,"b":2}` hash is separately pinned.

Coverage: reordered keys, nested/ordered arrays, raw Unicode plus decomposed text (no normalization), quote/backslash/control escaping, integer versus float one, signed float zero, and U+E000 versus U+10000 key ordering. Python code-point ordering at this boundary differs from UTF-16 ordering. JSON fixture escaping is only the container encoding: consumers hash the decoded `canonical_utf8` field encoded as UTF-8, without a BOM or trailing newline, never the fixture's raw bytes.

Python remains the sole canonical-byte producer. Its test checks the specified stdlib serialization bytes and existing `canonical_digest(source)` against each fixed expected hash. TypeScript Node WebCrypto and Rust sha2 hash only supplied UTF-8 strings; neither parses/reserializes the source into canonical bytes. This is **byte-hash agreement**, not independent canonicalization, RFC 8785/JCS, schema validation, artifact binding, backend integration or native/Ansible execution parity.

## Local evidence

All three new harnesses first failed because the golden fixture was absent (Python collection error, Vitest import error, Rust include_str compile error). Adding only the fixture produced GREEN; no production behavior was altered to manufacture RED.

- `sidecar/.venv/bin/python -m pytest -q sidecar/tests/firewall_migration/test_canonical_vectors.py`: 10 passed.
- `node_modules/.bin/vitest run src/features/firewallMigration/CanonicalBytes.test.ts --exclude '**/.worktrees/**'`: 9 passed.
- `CARGO_TARGET_DIR=/tmp/t013a-canonical.kC1NYq/target cargo test --offline --manifest-path /tmp/t013a-canonical.kC1NYq/Cargo.toml`: 1 passed, 0 doc-tests. Temporary package used edition 2021, lib.path pointing directly at the integration-test source, exact `sha2 = "=0.10.9"` and `serde_json = "=1.0.149"` matching existing app lockfile versions. Source-relative include_str also works as a normal integration test. Rust 1.97.0; no full Tauri compile or production Cargo change.

Only existing cached dependencies/environments were used. These results cover local macOS Python, Node/WebCrypto and Rust, not browser WebCrypto, deployed IPC byte transport, other OS/runtime combinations, or the full application. Future consumers must bind exact bytes to validated/versioned artifacts and must not substitute another canonicalizer. Main integration/review and wider runtime/platform evidence remain outstanding.

Disk before compile: 17 GiB available. Owned temporary harness plus target: 44 MiB (target 44 MiB); removed after verification. No pre-existing target, dist or cache was deleted. Post-cleanup: 17 GiB available; temporary path confirmed absent. Command output retained in the session; this file records the small durable evidence.
