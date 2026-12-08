# Private app review worker (FWR1 v1)

Native-only, one-shot pure CPU transport. Not authority, authentication, a job,
publication, approval, or target execution. The facade must resolve actual source
snapshot, finished baseline, artifact references and ownership before passing
buffers. Existing FWA1/discovery/analysis contracts are unchanged.

## Frozen wire contract

Every frame is ASCII `FWR1`, one ASCII kind (`J` or `B`), unsigned u64 big-endian
payload length (13-byte header), then that many bytes. J is UTF-8 JSON, maximum
65536 bytes, exact keys, no duplicate keys, no nonfinite numbers. Header limits
are checked before allocation. B caps and order are operation-specific below.
Request J exact keys: `version` (integer 1), `operation`, `requestId` (32 lower
hex), `args`, `blobRefs`. Each blobRef has exactly `role`, `byteLength` (integer,
not boolean), `sha256` (64 lower hex). References occur once in fixed order.
Ready J exact keys: `version`, `operation`, `requestId`, `ready` (true).
After ready the parent sends ordered B frames and closes stdin. The child checks
all bodies, hashes and EOF before invoking any operation.
Result J exact keys: `version`, `operation`, `requestId`, `output` (exact keys
`byteLength`, `sha256`); followed by one B, EOF, numeric exit 0. Errors instead
have exact keys `version`, `operation`, `requestId`, `error`, with owned code
`invalid_request`, `operation_unavailable`, or `preview_unavailable`; EOF and
nonzero numeric exit. Before a valid operation/request-id association exists,
malformed requests fail closed with exit 2 and no response frame. No raw cause,
traceback, stderr, partial result or payload on error. Correlation/private-pipe
association is not authorization.

* `prepare_initial_inputs`: args exactly `context` (existing selected_context),
  `selected` (unique canonical-order subset of eight existing feature names),
  `bindUnwrapped` (boolean). Ordered roles: `source` <=16 MiB. Output canonical
  existing v3 analysis_inputs <=16 MiB. Explicit context required; no filename or
  header context inference. All nine binding types use existing typed factories,
  only when explicitly requested and discovery reports actual unresolved tables.
  The old six retain their frozen binding semantics; NAT/identity/inspection get
  bindings only when the real existing v3 projection owns an unresolved table
  for that component (including its actual selection/exclusion rules). No copied
  path-ownership predicates or validation relaxation. Wrapped sources get no
  gratuitous bindings; an
  empty/comment-only source cannot manufacture a context. Dependencies start empty;
  exclusions are the schema's feature-name complement (no reason field exists).
* `project_review`: args exactly `kind`. For `assessment`, ordered roles
  `assessment`, `analysis_inputs` <=16 MiB each. Output JSON from existing
  render_projection_with_requirements (two legacy views plus requirements).
  For `discovery`, ordered roles `source`, `discovery` <=16 MiB each; discovery
  must equal existing reprojection from source. Output exact keys `kind`,
  `contexts`, `requiresContextBinding`, `sourceMetadata`; each context has `kind`
  and `vdom` only for an explicit vdom. Metadata has `version`, `build`,
  `completeness` ('unknown'), optionally `compactVersionToken` (observed numeric
  source-header token only; not a full release). No other source labels exposed.
  Both outputs <=2 MiB. Oversize/250k-node/1024-question preview returns explicit
  `preview_unavailable`, never truncates or silently raises limits.
* `encode_candidate`: args exactly `{}`. Ordered roles `source`, `assessment`,
  `analysis_inputs` <=16 MiB each, `proposals` <=1 MiB JSON. Real
  question_candidate.encode_candidate performs binding/stale/full-source
  validation. Output private canonical analysis_inputs_bytes <=16 MiB.

Spawn fixed module `ccie_sidecar.firewall_migration.review_worker` with trusted
existing venv launcher, `-I -B -u -m`, cleared environment, private empty cwd,
CLOEXEC pipes, null stderr. No source/models/keys in argv/env/files.

## Frozen native integration API

`review_worker::run(trusted_python: PathBuf, operation: Operation, args: Value,
blobs: &[&[u8]], timeouts: controller::Timeouts, cancel: Arc<AtomicBool>)
-> Result<Received, Failure>` is native-only. Preserve the attested runtime/venv
launcher path, never canonicalize it to its base interpreter. `Operation` is
`PrepareInitialInputs | Discovery | Assessment | EncodeCandidate`; it fixes the
wire operation, role order/caps and output cap. Discovery/Assessment require the
matching `kind` argument; PrepareInitialInputs and EncodeCandidate use the exact
args above. No filesystem path or artifact ID is accepted in the request.

`Received.bytes` is `Zeroizing<Vec<u8>>`, exposed only after full length/hash,
EOF and numeric zero exit validation. Its `group_signal` is the existing explicit
signal-attempt outcome, **not** proof that every descendant is gone. Debug output
is fixed and redacted; no heap-erasure guarantee is made. `Failure` is
`Transport(controller::Error)` or `Worker(InvalidRequest | OperationUnavailable |
PreviewUnavailable)`. The last variant must be displayed as unavailable, never
an empty/count-zero success. Worker errors require EOF/nonzero exit first.

Registration remains owned by the main coordinator: add the module there, then
resolve ownership/source snapshot/finished baseline/artifact references before
invocation. This helper never resolves those identities, accesses the database,
publishes artifacts, approves changes, invokes an LLM, or grants target access.
Discovery context labels are private UI data, not authorization or prompt data.
Original source is only used by prepare/discovery/candidate, not v3 assessment
preview. Candidate encoding neither chooses scope nor invents candidate IDs.

## Verification boundary

Both Python and native initial-operation tests were observed RED against actual
wrong-value stubs (`{}`), before production implementation; native RED was a
runtime value assertion, not an import/build failure. Compact build metadata and
discovery boolean-vs-integer validation also had observed behavioral RED/GREEN.
New coverage uses synthetic configurations and the real installed isolated helper,
including a four-answer candidate/reassessment flow, all nine unwrapped bindings,
context rejection, unknown/compact metadata, framed limits/hash/length/EOF,
fixed errors, cancellation, deadlines and owned cleanup. No universal tree-cleanup
claim or whole-application/UI-registration verification is made.

Final Python command includes both the feature directory and the eight mock FMC
checks outside it: `sidecar/.venv/bin/python -I -B -m pytest -q
sidecar/tests/firewall_migration sidecar/src/ccie_sidecar/test_fmc.py`:
**1987 passed = 1940 existing + 26 worker + 21 analysis-roundtrip checks**.
The earlier feature-directory-only count of 1958 omitted mock FMC, not lost tests.
Expanded root-version-locked native leaf **202 passed** (9 new worker checks,
193 checks across included existing targets); final installed-helper native
rerun **9 passed** before the Python-only narrow thaw below. After that thaw,
two real isolated installed-worker unwrapped-global/VDOM exact-scope roundtrips
also passed. Native API/controller unchanged. No pre-existing old tests edited.
Existing-target leaf warnings are unused ReviewTransport import/dead code while
unwired, plus existing strict_body_json dead code in standalone targets; the
worker-only target has no warnings. Scoped rustfmt check passed.

### Prepare-to-analysis regression (approved narrow thaw)

The facade found a real integration gap: prepare succeeded for an unwrapped
address source but frozen `analysis_worker._analysis` rejected the inputs.
A NEW integration test first reproduced four genuine RED cases (global/VDOM
by network_objects/empty scope); an expanded missing/explicit-type and
wrapped/unwrapped matrix showed eight failing unwrapped and nine passing cases.
Root cause was gratuitous NAT/identity/inspection binding buckets: frozen
`assessment_v3._relations`, lines 603–608, correctly rejects those bindings
without an actual unresolved table owned by that component.

The glue now reuses existing `v3._assemble`'s real component table projection
and omits only inapplicable last-three bindings before canonicalization. It
neither wraps/rewrites the original source nor relaxes an assessor/schema rule,
reimplements source-answer hashes, or copies ownership predicates. Positive
NAT+identity+inspection source tables still receive all nine applicable bindings;
excluded-feature cases use actual projected ownership facts. The coordinator
explicitly approved correcting only the new worker test's contradictory
unconditional-nine assertion. Other frozen tests/helpers were untouched.


Native runs were offline/locked in owned `/tmp/tfwm-review-leaf-20261203`, with
all dependency versions checked against the unchanged root lock. Every run was
monitored at 450 MiB target / minimum 8 GiB free; maximum observed target was
269020010 bytes (~256.6 MiB), no budget violation. The owned target was removed
and absence checked after runs. No root/shared target, dist or cache was deleted.
The full application and UI were deliberately not built/launched/registered.
