# Optional native course compiler

This separately installed worker uses DeepTutor's incremental text compiler. It
is **not** part of the shared AI sidecar environment. The app never installs it,
searches temporary directories for it, or silently falls back to the old writer.

## Explicit operator setup

After reviewing this optional dependency set and available disk space, provision
an isolated environment from this project's lockfile and install this package:

```sh
uv sync --project course-compiler --frozen
export CCIE_COURSE_COMPILER_PYTHON="/absolute/path/to/course-compiler/.venv/bin/python"
```

Set the variable in the process that launches the application. It is a trusted
operator executable path, **not** a source, model, or IPC parameter. Restart the
app after changing it. Missing/wrong package versions produce an unavailable
capability and a disabled Generate control; they never trigger downloads.
Do not install these dependencies into `sidecar/.venv`. Do not use a temporary
prototype environment as a production default. Review platform wheel availability
before installation; no source-build or model-download script runs from the app.
The worker is currently Unix-only; native installed-release/platform acceptance
is separate from the offline development checks below.

Expected application state:

- Unconfigured path, missing worker package, or wrong pinned versions:
  `generation.available=false`; Generate is disabled with the setup reason.
  Analysis and historical lesson reading still use their existing paths.
- Configured worker with matching versions: installation capability is available,
  but Generate still requires an approved OpenAI-compatible provider, current
  content-bound approval, and no active/recovery-blocked job. Installation never
  changes the saved provider or grants production consent.
- An ID-only approval shows **Reapprove as a new source-bound revision** and an
  explanatory notice; new writes remain disabled until that explicit action.
- Generated drafts open at their in-reader unverified warning, including when
  resuming reading. The warning is also the focused region's accessible
  description. The application reader separately records explicit local-operator
  source review; the compiler never approves its own output.

Pinned compiler: DeepTutor 1.7.4 (Apache-2.0), upstream source revision
`341af371bf8143b2da3569084edf8e6cb46d7404`. Preserve upstream and transitive license
notices when distributing a provisioned environment. This package does not vendor
or modify upstream source. Its transport supports the pinned OpenAI SDK's default
HTTPX2 client and the legacy HTTPX client. The initial native route supports saved
OpenAI-compatible `vllm`, `openai`, and `nvidia` configurations, not other provider
families or external tools.

## Contract

- One `compile_block` invocation permits at most **one** actual SDK request,
  including retries/fallback. Rust reserves and exclusively marks that request
  Submitted before spawning the process, then settles actual returned usage.
- Credentials arrive only over protected stdin. No environment fallback,
  credential file, command-line key, tracing, tool execution, external search,
  assessment generator, media generation, or native full-book background job.
- The native provider factory uses its existing `configure_env=False` path.
  HTTP destinations/model/output allowance are checked at the actual send.
  Detectable reasoning is rejected before native persistence; rejected prose is
  not returned. Display-only code examples have fence labels normalized to plain
  text without executing or changing their contents. Explicit assessment/answer
  prompts, active markup, and malformed/unclosed fences are rejected with distinct
  source-free receipt categories. No automatic retry is made. These are detectable
  pattern checks, not a semantic guarantee that every sentence is teaching-only or true.
  Bounded usage received before an error/timeout/cancellation is retained as
  observed metadata. Partial counters do not establish final billing: uncertain
  metered transport remains Unknown. Missing usage is never invented as zero.
- Exact full assigned source text is delivered through a deterministic native
  `ExplorationReport/SourceChunk` bundle. There is no 4,000-character excerpt or
  top-k retrieval substitution. Oversized assignments fail; they are not cut.
- Only a single preplanned text block is compiled. Rust owns the durable block
  receipts, immutable approval/plan/source binding, cancellation and resume.
  Native files are private temporary state deleted after the one invocation.
- New approvals record `source_content_sha256` over every sorted retained section
  record in the revision. It is rechecked before dispatch, block replay and draft
  publication. Legacy ID-only approvals remain readable but cannot authorize new
  native writes. The visible reapproval action creates a new immutable revision,
  preserving unchanged completed artifacts/progress and the old approval bytes.
- Native `ready` means a compiled **draft**, not factual verification. App output
  is `needs_review`, with an unverified banner, review requirements, and a
  source-cautions block visible in the existing reader. Independent lessons continue. Reading completion does not
  approve facts. Existing Passed lessons retain their original support bindings.
- The reader's explicit **Accept as reviewed** / **Needs correction** actions
  append a decision bound to the exact lesson/validation/source hashes and immutable
  approval revision. There is no automatic factual certification. Reading completion
  does not record review. A new revision requires fresh review; old validation
  provenance is unchanged. The latest decision controls readiness and future complete
  exports, without rewriting generated artifacts or already exported files.
  Missing media and uncertain accounting still block Ready. Explicitly incomplete
  exports remain labelled; complete exports include operator-review provenance.

The Python audit/network restrictions are defense in depth, not an OS sandbox.
The Rust supervisor remains responsible for process-group cancellation, bounded
NDJSON, deadlines, owned artifacts and conservative cost liability.

## Offline checks

With the separately provisioned compiler interpreter (no model calls):

```sh
/path/to/compiler/python -I course-compiler/tests/test_worker.py
/path/to/compiler/python -I course-compiler/tests/test_teaching_output.py
```

These tests exercise the source worker with the installed native compiler and
SDK using mock HTTP transports, complete late-source evidence, one-call refusal,
error/timeout and reasoning privacy. They do not certify teaching content as true.
After editing this worker, reinstall its local package into the configured
interpreter (no dependency changes), then test the installed module too:

```sh
uv pip install --offline --no-deps --python course-compiler/.venv/bin/python --reinstall ./course-compiler
course-compiler/.venv/bin/python -I -B -c 'import runpy; import terminai_course_compiler.worker; runpy.run_path("course-compiler/tests/test_teaching_output.py", run_name="__main__")'
```

Preloading the installed worker prevents the tests' source-path helper from
substituting a different copy. Rust launches that installed module, not the test
source helper. The Rust public-interface regressions are
`src-tauri/tests/courses_native_compiler_test.rs` and
`src-tauri/tests/courses_compiler_rejection_diagnostics_test.rs`; reader tests are
`src/features/courses/CourseReader.drafts.test.tsx`.

`CourseEngine::generate_compiled` is the active start/resume path. The historical
`generate_all` implementation remains temporarily for legacy regression coverage,
not as a user-selectable backend or runtime fallback.
