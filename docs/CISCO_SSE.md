# Cisco SSE (Secure Access)

Cisco SSE is a dedicated AI-chat agent for Cisco Secure Access. It also supplies the same authenticated API helper to Network Architect, both directly and through `cisco_sse-specialist`.

## Setup

1. Create an API key in the Cisco Secure Access console. Start with read-only permissions and check expiration and source-network restrictions.
2. Open **Settings → Cisco → Cisco SSE**.
3. Enter **API Key**, **API Secret**, and **Deployment** (Global or Australia LDR).
4. Leave **Child Organization ID** empty for a normal single-organization key. Set it only for provider credentials targeting a managed child organization.
5. Click **Test connection**. This tests the current form without saving. It obtains a token and reads one network tunnel group using `GET /deployments/v2/networktunnelgroups?limit=1`; grant `deployments.networktunnelgroups:read` for this probe. Authenticated-but-probe-forbidden is reported separately from bad credentials.
6. Save, then select **Cisco SSE** in the AI-chat agent picker. Network Architect includes SSE when usable settings exist.

Global uses `https://api.sse.cisco.com`; Australia uses `https://api.au.sse.cisco.com`. TLS verification stays enabled. Government/China deployments and Umbrella/AMP credential compatibility are not supported.

**Local storage:** this matches existing ISE/Secure Endpoint settings: credentials are stored in local SQLite and MCP environment configuration, not the encrypted credential vault. Settings masks the secret; credentials/tokens are not intentionally exposed to prompts, catalogs, command arguments or diagnostics. Encrypted-at-rest requirements need a separate storage change.

Environment fallback uses `CISCO_SSE_API_KEY`, `CISCO_SSE_API_SECRET`, `CISCO_SSE_DEPLOYMENT`, and optional `CISCO_SSE_CHILD_ORG_ID`. Saved valid settings take precedence. Never commit real values.

## Agent behavior

- Agent/product ID: `cisco-sse`; tool/catalog key: `cisco_sse`.
- Helper: `cisco_sse_api_call(method, path, body=None, query_params=None)`.
- The SSE-only agent binds no ISE, Secure Endpoint, Meraki, Proxmox or agent-computer clients. Shared non-vendor utilities remain available. This controls provided bindings; code execution is not a hostile-code security sandbox.
- Search the catalog before calling its exact method/path. The raw SSE client is not exported into sandbox globals or the importable helper module.
- The helper returns a JSON string with `status_code`, `data`, `error`, `blast_radius`. Inspect actual data and documented pagination rather than assuming common envelopes.
- Encode query inputs according to the operation documentation. Object filters explicitly documented as JSON must be JSON-encoded strings in `query_params`; the helper does not invent universal object serialization.
- OAuth uses Basic key:secret and form `grant_type=client_credentials` at `/auth/v2/token`. Tokens are cached against expiry and settings identity. Existing sandbox/MCP clients reread saved config and discard old tokens on credential/deployment/child-org changes.
- No blanket mutation retry or universal all-pages loop. Blast-radius labels are metadata, not a new approval gate. Cisco key permissions and actual existing app controls determine access; use read-only credentials unless writes are intended.

## Catalog coverage

The initial catalog contains **357 unique operations**: Administration 46, Deployments 61, Investigate 27, Policies 133, Reports 90. It was generated from 45 official resource assets; internal Auth was inspected separately. Exact URLs, SHA256 hashes, counts, omissions and discrepancies are recorded in [`sources.json`](../bundled-agents/cisco-sse/sources.json). [`generate_catalog.py`](../bundled-agents/cisco-sse/generate_catalog.py) regenerates from an explicitly supplied local manifest; it does not fetch or execute remote code.

Known boundaries:

- Internal token operations and unbounded Investigate `topmillion` are excluded; refresh also rejects `topmillion`.
- Five Networks operations declare an Umbrella authentication URL and are not silently treated as SSE-compatible.
- Two multipart uploads and nine custom-header Reporting operations exceed the generic helper input contract.
- Regional DLP YAML conflicts with aggregate `/reports/v2/dlp` documentation. Aggregate-documented operations are included with provenance/discrepancy warnings; tenant routing is not live-verified.
- Australia parity and managed-child behavior need matching tenant validation.

Transport bounds: 1 MiB streamed response, 2 MiB serialized output, fixed verified hosts, rejected redirects and validated method/path/query inputs. Finite socket timeouts and progress checks are not hard wall-clock cancellation for slow headers/blocked reads. Request narrower pages rather than fetching unlimited datasets.

## Verification evidence

Local source plan: gitignored `Plans/cisco-sse-agent-execution-plan.md`. Disjoint Python, catalog, Rust and frontend workers implemented it, followed by independent review. No dependencies added.

| Guarantee | Test files |
|---|---|
| Auth, config precedence/refresh, input/output bounds, redaction and MCP | `sidecar/tests/test_cisco_sse.py`, `test_cisco_sse_config.py`, `test_cisco_sse_mcp.py` |
| SSE-only bindings; grounded standalone/direct Architect/specialist calls | `sidecar/tests/agents/test_cisco_sse_integration.py` |
| Catalog, updater restrictions/security, encoded exclusion and normalization | `sidecar/tests/agents/test_cisco_sse_catalog.py`, `test_cisco_sse_catalog_update.py`, existing updater tests |
| Migration/upsert/atomic MCP registration/DTO and validation parity | New `src-tauri/src/commands/cisco_sse*_tests.rs`; migration V0114 |
| Form, unsaved test payload, stale-load handling and errors | `src/components/settings/CiscoSseSettingsTab.test.tsx` |

RED/GREEN: runtime tests initially had six failures for missing bindings/registration/RPC and mixed catalogs; UI tests had eight failures against an empty component; catalog tests failed before support. Follow-up regressions reproduced raw-client catalog bypass, redaction/stream-progress gaps and three Rust/Python validation mismatches, then passed after fixes. Original Rust feature tests were written first but did not capture a preimplementation failing run; later validation regressions did.

Production frontend build and theme guards pass. Current-source Vitest passes **409 files / 3,438 tests** with historical `.superpowers`/`.worktrees` copies excluded and `--maxWorkers=2`. The final related Python checks pass **206 tests (2 skipped)**; targeted Rust checks pass **8 tests**. Actual MCP module startup accepted initialize/tools-list without credentials. The isolated full Python run had 4,277 passes and one stale exact-vendor-list expectation, which was updated and passed the related rerun; that entire suite was not rerun afterward.

Actual Vite UI was driven with synthetic IPC: current-form probe, save/remount, scope error, keyboard traversal and screenshots at desktop/native-minimum/narrow widths. Dark and Slate Grey were checked; the app has no light palette. This is UI evidence, **not** native IPC or tenant evidence.

Broad gates encountered existing failures: historical `.superpowers` test-copy discovery, timing-sensitive frontend tests, an Architect prompt-size assertion, WhatsApp subprocess NDJSON startup, and Clippy diagnostics in unrelated firewall-migration code. These are not treated as green gates. See the local execution report for final command results.

**Not live-verified:** real Secure Access tenant operations, native DB save/test against a tenant, installed packaged MCP execution, or cross-platform installed builds. No tenant credentials were used and no live SSE mutations performed. Rebuild/restart the desktop app to load the migration/bundled agent, then run read-only acceptance with an appropriate key.

Official reference: https://developer.cisco.com/docs/cloud-security/secure-access-api-reference-overview/
