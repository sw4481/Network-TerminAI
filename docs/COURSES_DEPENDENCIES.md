# Courses — Dependency and Packaging Feasibility

Date: 2026-11-15
Status updated 2026-11-18: the supported Learning source implementation is integrated and locally verified, including bounded MP3/MP4 speech imports, optional pinned PDF table structure, fresh real narrated video/export/captions, all-page varied 800-page text import, and 15 actual isolated native course IPC/playback checks. A native synchronous-dispatch crash and offline-caption failure were reproduced and fixed. Final November18 proof and setup are in §19, superseding earlier incomplete implementation statuses. Real selected-provider quality/billing, arbitrary document/codec fidelity, full production App startup/OS menus, signed installed delivery, optional dependency/model/codec redistribution and other platform release acceptance remain separate operator/release gates. No paid provider calls, commits, pushes or publication.

## Authorization and isolation

User approved execution plan and subagent-driven development, selected a separate worktree and approved disposable evaluation installs/models: `docling==2.150.1`, `imageio-ffmpeg==0.8.1`, `kokoro==0.9.4`. No paid API calls. Production dependency manifests/lockfiles stayed unchanged through BASIC ingestion; the optional advanced extra introduced in Section12 preserves the default graph and all preexisting locked package/version pairs.

Branch `feat/course-builder` starts at `cdaf7b33`. Worktree `.claude/worktrees/course-builder` leaves original attention-companion changes untouched. Evaluation uses synthetic inputs with separate temporary scripts/input/model environments, not user documents or global credential/model-cache locations. Plan: `Plans/course-builder-execution-plan.md`; `Plans/` is currently gitignored, so explicitly decide tracking before any commit.

## 1. Actually executed baseline

An exploration agent ran the existing environment directly before creating the worktree:

```text
sidecar/.venv/bin/python -B -m pytest -q -p no:cacheprovider sidecar/tests/rag/test_extract.py
6 passed in 0.27s
```

Existing tests cover tiny PDF/HTML/Markdown/TXT, unsupported kind and missing file, not course generation/OCR/Office/media.

Synthetic three-page PDF: digital ALPHA/BETA pages extracted 27/26 characters; raster-only OCR sentinel returned 0 characters. Existing extractor flattened pages into one string and gave no unreadable/OCR warning. A synthetic 1280×720 PNG also rendered.

- Tiny smoke time after imports: 0.026s; peak RSS 55,787,520 bytes.
- PDF 9,266 bytes; PNG 9,644 bytes. Not textbook-scale evidence.
- Temporary baseline artifacts: `/var/folders/9g/wq8jzzxx40n7zdntcl67t8x00000gn/T/course-phase0-local-5y0_wl0u` (ephemeral).
- macOS textutil simple TXT→DOCX→TXT round trip: exact paragraphs preserved, both exit 0, DOCX 3,523 bytes. No structural fidelity/portable support established.

### Local inventory

| Component | Observed version/status | Scope |
|---|---|---|
| Sidecar Python | 3.12.0 | Existing source venv |
| PATH Python | 3.14.6 | Different interpreter, not interchangeable |
| pypdf | 6.12.2 | Basic digital PDF test passes |
| BeautifulSoup / lxml | 4.14.3 / 6.1.1 | Existing HTML extraction |
| Pillow / ReportLab | 12.2.0 / 4.5.1 | Slide rendering / synthetic fixtures |
| ONNX Runtime | 1.28.0 | Runtime alone does not establish OCR/TTS |
| whisper-rs / whisper-rs-sys / cpal | Locked 0.16.0 / 0.15.0 / 0.18.2 | Mic dictation, not timed file-transcription proof |
| Poppler pdftotext | 26.06.0 | Not OCR; GPL distribution consideration |
| FFmpeg/ffprobe/Tesseract | Not found in checked locations | PATH and common prefixes checked, not whole machine |
| macOS say | English voices listed | No separate version; OS 27.2 build 26B123; no baseline synthesis |
| macOS avconvert | Presets advertised | No composition/playback proof |

Docling/MarkItDown, Python Office libraries and Python OCR/transcription/TTS/video backends absent in baseline sidecar. Disposable eval installs do not alter application baseline.

Known source Whisper resource: `src-tauri/resources/models/ggml-base.en.bin`, 147,964,211 bytes, SHA-256 `a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002`, verified against fetch script. URL is mutable `main`, but bytes checked. No inference performed. `dictation.rs:142` accepts captured PCM, English only, concatenates text, no file decoder/timestamp API. Reuse requires implementation, not merely exposing a command.

## 2. Worker startup and packaging

Safe subprocess checks used minimal environment, neutral cwd, `-I -B -u` and `{}` stdin to existing telemetry worker. No model calls.

| Interpreter | Result |
|---|---|
| Original source venv, Python 3.12.0 | Existing worker returns expected `parser_protocol` diagnostic, exit 0 |
| Original portable dist, Python 3.12.13 | `ccie_sidecar.telemetry` missing: stale artifact |
| Installed app Python, 3.12.13 | Existing telemetry worker smoke passes |

This proves mechanism, not nonexistent course module. A fresh worktree has no ignored venv/resources automatically; establish its runtime before source implementation checks.

Source-grounded reuse:
- `src-tauri/src/commands/mod.rs:179–238`: interpreter resolver. Debug source venv, release bundled paths; course release must fail clearly instead of silently requiring a checkout.
- `src-tauri/src/telemetry/parser.rs:526–642`: isolated module bootstrap, cleared environment, neutral cwd, private stdio/bounded reads and reaping. Direct-child kill is not sufficient for media descendants.
- Existing process-group helpers are Unix-specific; implement/test Windows descendant cleanup.
- Python package glob already includes new ordinary `ccie_sidecar` modules. No extra Tauri resource mapping just for the module.
- `sidecar/scripts/build_sidecar.sh:163`: prunes dependency tests/docs; verify needed assets survive portable packaging.
- Existing portable smoke exercises shared heartbeat/ping, not course workers. Windows cross-target smoke skipped; installed artifact checks required.

Actual release targets from `.github/workflows/release.yml:350–367`: Apple Silicon macOS (deployment target 15.0, app/DMG), Windows x86-64 MSVC (NSIS), Linux x86-64 GNU (Ubuntu 22.04 builder, DEB). No Intel Mac/Linux ARM proof. All native/model assets must match real targets.

## 3. Provider reuse refinement

All six explicit-config `build_chat_model` constructors passed without invocation: Anthropic/OpenAI/Google/Ollama/NVIDIA/vLLM, all expose `ainvoke`. Observed versions: langchain-core 1.5.3, langchain-openai 1.4.1, langchain-anthropic 1.5.1, langchain-google-genai 4.3.2, langchain-ollama 1.1.0.

Use `providers/langchain_factory.py:55`, NOT troubleshoot narrator `_invoke_llm`. Earlier discovery suggested narrator reuse; detailed review rejected it: DB/environment coupling, text-only responses, swallowed errors and discarded usage. No unrelated refactor required.

Course wrapper needs:
- Explicit private stdin config from narrow Rust accessor; no worker DB reads/writes or keys in argv/files/logs.
- Preserve structured usage, finish reason and response metadata; missing usage unknown, not zero.
- Per-task time/output limits and deliberate SDK retries. Factory defaults are not course budget policy.
- Validate vLLM endpoint; factory permits absent base URL. NVIDIA branch lacks explicit overall timeout.
- Cancel/ambiguous-retry/provider billing reconciliation. `ainvoke` does not prove remote cancellation.

Actual provider responses, usage/error/truncation and cancel/billing behavior remain untested without authorized calls.

## 4. Public metadata and approved candidate direction

Direct public PyPI JSON inspected 2026-11-15 with generic client identity:

| Candidate | Version/Python metadata | License metadata | Decision |
|---|---|---|---|
| Docling | 2.150.1; >=3.10,<4 | MIT | Disposable evaluation authorized; standard graph substantial |
| docling-slim | 2.150.1 | MIT | Modular format/OCR/model extras, exact usable minimum unproved |
| MarkItDown | 0.1.9; >=3.10,<3.15 | MIT | Alternative only; Markdown conversion does not prove provenance |
| RapidOCR | 3.10.0; >=3.8,<4 | Apache-2.0 | Candidate/transitive OCR component |
| imageio-ffmpeg | 0.8.1; >=3.10 | BSD-2-Clause wrapper | Eval authorized; native binary has separate license/build terms |
| Kokoro | 0.9.4; >=3.10,<3.13 | Apache-2.0 package | Eval authorized; model/voice/phonemizer licenses separate |

Docling standard includes Torch/torchvision, document models, native PDF, Office/OCR and scientific dependencies. Do not install `[all]` or add a duplicate broad converter. Kokoro includes Torch/transformers/English phonemization. Model/native footprint may dominate.

FFmpeg LGPL/GPL depends on configuration and linked components; patents are a separate concern. Record actual binary flags/license before adoption. Wrapper license is not encoder license: https://ffmpeg.org/legal.html.

Metadata URLs: `https://pypi.org/pypi/<package>/json` for names above. Package metadata is not execution/platform support or legal assurance.

## 5. Enrichment discovery

Existing Wikipedia and RFC helpers (`agents/wikipedia_helper.py`, `agents/rfc_helper.py`) offer public discovery without account setup. Parent inspected them directly. They are not a general search service or a safe course snapshot pipeline:
- Search snippets are leads, not evidence; retain supporting passages and seek authoritative sources.
- RFCs fit standards, not every subject.
- Ordinary requests/full response/redirect handling lacks required connection-pinned public DNS, bounded content and course snapshot identity.
- General research search/backend selection and cost accounting remain open. Omit unsupported enrichment; never fabricate citations.
- New public clients use generic headers, not private user/project identity.

## 6. Docling evaluation — first pass

`docling==2.150.1` installed in disposable Python 3.12 with 103 resolved packages. Parent read actual `verification.json` and `results.json`; assertions passed for Office provenance.

| Input | Actual result | Conversion time excluding imports |
|---|---|---|
| Synthetic DOCX | Both sections recovered; heading hierarchy; `pages={}`, `prov=[]` despite explicit page break | 0.104s |
| Synthetic PPTX | Both slides recovered; `prov.page_no` 1/2, bbox/charspan | 0.140s |
| Synthetic XLSX | Routers/Switches sheet groups and cell row/column offsets | 0.085s |
| Digital PDF full pipeline | Blocked fetching layout model: SSL certificate issuer validation failed | 1.802s to failure |
| Raster PDF/OCR | Not run: required layout model unavailable | Not measured |
| Synthetic 800-page PDF | PDFium backend only, 314,732-byte/54,292-character toy fixture; NOT Docling/course pipeline or realistic textbook | 0.072s |

Office high-water RSS 408,272,896 bytes (~389 MiB). Venv logical files 1,167,771,319 bytes (~1.09 GiB) before model assets, plus separate cache of similar logical size; not exclusive allocated disk. Synthetic backend-only process peak ~49.4 MiB is not a production bound.

Provenance implications: cite DOCX headings/paragraphs, not fabricated Word page numbers. XLSX page numbers here represent sheets, not printed pagination. PPTX origin MIME unexpectedly reported template type; do not trust converter MIME as the only format check.

Resolved key versions: docling-core 2.107.0, docling-parse 7.26.0, docling-ibm-models 4.0.4, torch 2.15.0, torchvision 0.29.2, transformers 5.23.0, rapidocr 3.10.0, opencv-python-headless 5.0.0.93. Full freeze/evidence remains under `/tmp/docling-assets-tj5MTh/`; environment `/tmp/docling-env-l5lFFD/venv`, scripts `/tmp/docling-scripts-5Jy47d/`. These temporary paths may disappear.

Tested arm64 wheels require macOS 14+ for Torch/torchvision/docling-parse, compatible with the current app deployment target15. Linux/Windows wheel availability inspected, not executed. Model source requested `docling-project/docling-layout-heron` at `main`; model license/commit/hash/size NOT yet verified because HTTPS failed. TLS was not bypassed. A narrow follow-up checks OS trust with hostname validation retained before retrying authorized downloads.

Recommendation remains provisional: do not mandate the heavyweight default stack until OCR/model/packaging evidence exists. Office-only modular extras may avoid PDF model costs but require a separate resolved graph proof.

### Docling continuation — trust resolved and full digital PDF passed

Parent read `trust-results.json`, `pdf-retry-results.json` and `digital800-results.json`. These supersede the earlier model-download blocker; historical failure artifacts were retained.

- Explicit certifi context fails issuer validation; `truststore.SSLContext(ssl.PROTOCOL_TLS_CLIENT)` with `httpx.Client(trust_env=False)` succeeds HTTP200. Both require certificate validation and hostname checks. Root chain cause not established; no private certificates exported, global trust changed or TLS bypass.
- `truststore==0.10.4` verified against public metadata and installed only in disposable env. It is already a declared project dependency; no production version/lockfile changed.
- Layout model `docling-project/docling-layout-heron` pinned commit `8f39ad3c0b4c58e9c2d2c84a38465abf757272d8`; public card Apache-2.0, ungated. Weights171,658,996 bytes downloaded6.15s; published LFS hash verified SHA256 `00333a43451945aaf89db8ca9c0a17e75d1537c17db60fdb91aa95f4c7929e0c`.
- Two-page digital PDF full conversion:13.87s, peak830,357,504 bytes (~791.9MiB); actual page1/2, BOTTOMLEFT bounding boxes, charspan and original612×792 page dimensions preserved.
- Full cached/offline digital800 conversion:55.35s, peak1,771,536,384 bytes (~1.65GiB),800 pages,55,090 Markdown characters; final sentinel assertion passes. Unlike earlier0.072s backend-only result, this is the full selected layout pipeline, but still a tiny repetitive synthetic fixture, NOT realistic textbook performance.
- These digital runs disabled OCR/table structure. Raster test failed `onnxruntime is not installed`; it is not OCR proof. Narrow follow-up evaluates app's existing ONNX runtime version in disposable env only.

Model cache `/tmp/docling-models-u6jYhK/`; reproducible own scripts `/tmp/docling-scripts-5Jy47d/{trustcheck,models,pdf_retry,digital800}.py`; output evidence under `/tmp/docling-assets-tj5MTh/` includes pinned metadata, exact freeze and digital PDF JSON. Digital layout path is viable locally; scanned OCR, model/runtime adoption and installed cross-target packaging remain gates.

### Docling OCR continuation — raster sentinel passed offline

Parent read actual `ocr-smoke-results.json` and `ocr-models-verified.json`. This supersedes the missing-runtime failure above.

- Verified and installed `onnxruntime==1.28.0` only in disposable env. Required new transitives: flatbuffers25.12.19/protobuf7.36.2; added installed files74,220,579 bytes. This resolved graph is NOT a production lockfile or a compatibility proof with the full app dependency set.
- Synthetic raster PDF conversion SUCCESS in5.19s, peak1,350,516,736 bytes (~1.26GiB). Recovered `RASTER SENTINEL 731 OSPF uses link state routing.` with page1, BOTTOMLEFT bbox and charspan0–49.
- Network blocked; used pinned layout cache and three existing RapidOCR bundled models via explicit local paths. No extra model downloads/fallback engine.
- RapidOCR3.10.0 `MODEL_LICENSES.md` explicitly lists Apache-2.0 weights with PaddleOCR attribution, ModelScope v3.9.2 provenance. Verified hashes: detection `090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f`; recognition `6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884`; classification `e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c`.
- Evidence under `/tmp/docling-assets-tj5MTh/`: OCR result/export, verified model manifest/license notice, runtime footprint and full `requirements-resolved-with-ocr.txt`. Reproduction: temp venv Python `-I /tmp/docling-scripts-5Jy47d/ocr_smoke.py /tmp/docling-assets-tj5MTh /tmp/docling-models-u6jYhK`.

Digital PDF, Office and synthetic scanned PDF capability are now demonstrated on this Mac. Representative scanned textbook accuracy, production dependency resolution/model packaging and installed other-platform execution remain untested. Do not infer document fidelity from one clear raster sentinel.

## 7. Narrated-video evaluation — local generation proven

Kokoro 0.9.4 with English stock voice `af_heart` and imageio-ffmpeg 0.8.1 generated a trusted synthetic VLAN teaching slide/video. Parent read metrics/probes/provenance and FFmpeg license output and visually inspected the extracted still.

- 10.45 seconds non-silent narration; H.264 High, 1280×720 yuv420p at24fps, AAC LC mono24kHz.
- Complete decoding passed:250 decoded frames;251 submitted, final frame trimmed by `-shortest` at audio end.
- Burned-in sentence caption transition checked at frames109/110; this does not prove selectable/accessible caption tracks. Keep planned sidecar captions/transcripts and actual playback checks open.
- Offline synthesis passed with HF/Transformers offline flags and Python socket connections blocked.
- 6.45s synthesis including imports/model loading;8.01s total render/decode. Peak process RSS1,955,971,072 bytes (~1.82GiB). Approximately1.2GB environment plus321MB inputs; tiny smoke, not a throughput guarantee.
- No paid API, app dependency change or user input used. Browser/native-app playback and subjective narration quality NOT verified.

Model: `hexgrad/Kokoro-82M` v1.0 at immutable revision `f3ff3571791e39611d31c381e3a41a3af07b4987`. Model SHA256 `496dba118d1a58f5f3db2efc88dbdc216e0483fc89fe6e47ee1f2c53f18ad1e4`; voice SHA256 `0ab5709b8ffab19bfd849cd11d98f75b60af7733253ad0d67b12382a102cb4ff`. Public model card declares Apache-2.0; standalone LICENSE URL returned404, so preserve/review upstream notices before redistribution. No click-through encountered.

**Licensing gate:** bundled FFmpeg9.0 explicitly reports GPLv2-or-later and enables `--enable-gpl`, libx264/libx265 and other components. imageio-ffmpeg's BSD wrapper does not settle native binary distribution. Do not adopt this exact bundle without an explicit licensing/distribution review. Investigate a suitable compliant build or alternate renderer; changing build requires new codec/playback proof. Test uses macOS Arial, not a portable licensed font selection.

Evidence: `/tmp/course-media-eval-20261115/results/` contains `lesson.mp4` (148,354 bytes), `narration.wav`, `still.png`, `metrics.json`, `probes.json`, `provenance.json`, `requirements.txt`, installed-file hashes and FFmpeg version/build/license logs. MP4 SHA256 `9df26ff5ea803ce7e6c16c3eb764f098418c4f9c05b10186ff9bc0a89b6aa624`.

Reproduce offline synthesis/render/decode using the evaluator's own scripts (outside model/input directories):

```bash
/tmp/course-media-eval-20261115/venv/bin/python -I /tmp/course-media-eval-20261115/scripts/smoke.py
/tmp/course-media-eval-20261115/venv/bin/python -I /tmp/course-media-eval-20261115/scripts/probe.py
```

Initial Python model HTTPS failed certificate trust; system curl succeeded with TLS verification enabled. That finding informs the separate Docling system-trust investigation; no TLS bypass used. Temporary evidence may disappear; preserve manifests/reproduction before relying on them for release.

Recommendation: local optional narration is technically feasible; no final production dependency adoption until renderer/native-model-license/platform gates are resolved. Video OFF must trigger no narration/model/render work; this evaluation was explicitly authorized ON.

### Media follow-up — real browser playback passed

Existing Chrome157 via Playwright played both MP4s from a temporary127.0.0.1-only server, now stopped. Parent read actual `browser-playback.json`.

- Original captioned MP4: explicit H.264/AAC `canPlayType=probably`, time advanced0.002→1.762→4.464s, readyState4, no media error,1280×720.
- Native MP4: time advanced0.002→1.464s, readyState4, no media error,1280×720.
- Actual `h264_videotoolbox` encoding succeeded in0.81s; complete decode exit0. Evidence: `/tmp/course-media-eval-20261115/results/{lesson-native.mp4,native-metrics.json,browser-playback.json}`; own reproduction script `scripts/native.py` beneath that evaluation root.
- Native encoder test uses one static slide/first caption only. Original caption timing proof remains sentence-boundary burned-in captions, not selectable tracks.
- Playback was muted; subjective audio quality and installed Tauri/WKWebView playback remain unverified.

VideoToolbox plus native AAC makes a future non-GPL macOS renderer build technically plausible. The tested binary remains GPL-enabled regardless of encoder choice. A separately built non-GPL binary, license/linkage audit and retest of that exact artifact are still required before adopting that alternative; Windows/Linux renderer proof remains open.

## 8. Capability matrix and gates

| Capability | Observed baseline | Pending proof |
|---|---|---|
| TXT/MD/digital PDF/HTML | Tiny existing tests pass | Course locators, hostile and size cases |
| OCR | Scanned page yields empty text | Advanced OCR result and page provenance |
| Office | Simple native DOCX roundtrip | Portable DOCX/PPTX/XLSX anchors/fidelity |
| Timed media transcription | Whisper code/weights | Decoding/timestamps/long-file/cancel |
| Narration/video | Voice listing/static PNG only | Real speech/MP4/captions/decode, app/offline playback |
| Large book | None | Synthetic scale then authorized representative textbook |
| AI lessons | Constructors only | Real grounded lesson/usage/cancel |
| Bundled worker | Dev/installed existing-worker pass; local dist stale | New module in rebuilt portable/installed targets |
| Enrichment | Wikipedia/RFC discovery | Safe evidence collection and broader backend |

- [x] Extraction baseline and worker/provider mechanism investigated.
- [x] Supported release target matrix inspected.
- [x] Dirty tree isolated; disposable dependency evaluation authorized and started.
- [x] Local synthetic OCR/Office provenance and exact evaluation dependency graphs recorded.
- [ ] Validate chosen production graph against full application lock and preserve reproducible manifests/model notices.
- [x] Synthetic local narrated MP4 encoding/decoding, codec/build license and caption-timing evidence.
- [ ] Approve renderer distribution/license strategy; verify app/browser playback, selectable captions and portable fonts.
- [ ] File transcription/timestamps.
- [ ] Real source→cited lesson→video pipeline.
- [ ] Large-source metrics and derived bounds.
- [ ] Native/model/voice/font notices/integrity strategy and dependency adoption decision.
- [ ] Rebuilt portable plus installed macOS/Windows/Linux proof.

Append evidence as evaluations finish. Synthetic results/source inspection never substitute for real installed-platform verification. Phase 0 release gates remain open until verified or a scoped limitation is explicitly accepted.

## 9. Phase 1 foundation implementation and verification

Implemented primitives, not a usable course-generation feature yet:

- V0102 adds course drafts/revisions, immutable approval snapshots and approval-bound tasks. Source tables, provider spending/usage ledger and course-ready publication are not implemented in this slice.
- Rust CourseStore persists intake/plan/video preference and budget snapshots, rejects duplicate running claims, tracks checkpoint provenance, supports interrupted resume/retry, rejects stale attempts and preserves completed outputs during budget-only approval amendments.
- CourseRuntime holds a native companion-file lock for the canonical database path before recovery. AppState retains it; another instance gets an unavailable result instead of interrupting live work. Lock file is never deleted.
- Python worker supports only a real bounded health probe, not fake lesson generation. No heavy model/provider imports, network, application DB access or source execution.
- Rust worker validates strict64KiB frames/identities, owns Unix process groups, handles deadline/cancel/drop and observes leader exit with WNOWAIT before killing descendants/reaping. Windows process ownership remains explicitly unsupported, not silently degraded.
- ArtifactStore accepts only already-open regular files, verifies exact size/hash, streams to exclusive staging, atomically publishes without replacement and verifies metadata on recovery. Unix directory-handle anchoring rejects symlinks/path escapes.256MiB cap; non-Unix storage explicitly unsupported. No worker-supplied output paths accepted.

Review-driven regressions addressed: combined task-payload overflow, incompatible wire keys, unchanged-plan budget amendments, duplicate running claims, retry checkpoint provenance, leader-PID reuse, multi-instance/DB-alias recovery and indefinite pipe reads at the artifact boundary. Actual behavioral RED recorded for payload/key limits, DB symlink ownership, corrupt asset recovery and open-peer pipe publication; no fabricated full-suite TDD claim.

Verification to date:

| Check | Actual evidence |
|---|---|
| Initial focused full-crate Cargo tests |3 store +4 worker passed before later review fixes |
| Latest store/runtime behavior |7 +2 passed in bounded cached-rlib harness using actual modules and exact V0102 fixture schema; NOT whole-app migration run |
| Latest worker behavior |5 passed via actual module source and Python subprocesses; harness stubs only interpreter resolver, NOT installed-bundle proof |
| Latest artifact behavior |6 passed via direct rustc with warnings denied, actual module and temporary files/socket |
| Python protocol |4 real subprocess tests passed; independent Python review found no blockers |
| Latest application integration |`CARGO_INCREMENTAL=0 cargo check --manifest-path src-tauri/Cargo.toml --locked --offline --lib` passed48.10s |
| Formatting |New Rust course modules/tests rustfmt checks passed; tracked diff whitespace clean |
| All-target Rust lint/type checks |`CARGO_INCREMENTAL=0 cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked --offline -- -D warnings` passed59.26s |
| Full Rust suite / all five release checks |NOT run to completion; disk constrained. Latest focused Rust behavior ran in bounded harnesses, not full Cargo integration. No GUI/packaged feature verification |

Harness textual evidence: `/tmp/courses-persistence-check.iBmwhi/`, `/tmp/courses-worker-harness.rP6ikd/`; compiled harness outputs removed. Full-crate later test attempts exposed missing ignored worktree resources, a fixed format-string compile error, and disk exhaustion; these failures were not reported as success. User authorized deleting unneeded builds during/after work.

Cleanup: copied build resources/cache into isolated worktree using APFS clone, leaving original checkout untouched. Deleted this worktree's incremental cache when disk fell below700MiB. Completed disposable Docling/Kokoro environments and Docling uv-cache removed after preserving OCR models at `/tmp/docling-assets-tj5MTh/verified-ocr-models`; separate pinned layout/Kokoro models, input fixtures, sample videos, scripts and logs retained. Earlier commands naming deleted venvs require environment recreation from recorded manifests. After successful library check/all-target Clippy, removed this worktree's entire `src-tauri/target`, copied portable-Python resource paths and copied Whisper build resource. Original checkout/build cache and original/pinned model assets remain untouched. Final `df` showed7.0GiB available (up from the observed low of486MiB). Recreate build resources/cache before rerunning Cargo or the cached-rlib harnesses; retained scripts/logs are evidence, not self-contained binaries. Never delete unknown-session files.

The continuation below adds job/asset persistence coupling and spending controls. Actual source ingestion/analysis, provider generation, course IPC/workspace and native Windows support remain subsequent work. No working Learning UI or packaged-course readiness claim.

## 10. Phase 1 continuation — durable execution and cost controls

V0103 adds `course_costs` and `course_task_assets`; recheck migration sequence before allocating V0104.

- `store/budget.rs` adds course-total authorization across revisions, integer-micros reservations, exclusive submission claims, structured usage, late settlements and startup reconciliation. Identical reservation replay is not dispatch permission: only the first Held→Submitted claim authorizes an outbound call.
- Unknown price is not zero. Submitted/ambiguous requests cannot be silently released. Lost submitted requests become Unknown during owned startup and block new billable dispatch until resolved. Never-submitted holds can be released.
- Actual reported cost is retained even above a hold/budget. Explicit newer approval acknowledges overrun; approval created before a late overrun does not. Approval created after the report can acknowledge it even in an existing draft revision. Budget limits are total course ceilings, not top-ups. Local controls cannot enforce a provider-side hard cap.
- CostSummary uses nullable authorization/remaining values when no approval exists. Its overrun flag is historical; dispatch eligibility additionally checks acknowledgement. Currency changes cannot silently convert committed costs.
- `store/assets.rs` atomically binds output manifests and completion, rejects stale/conflicting replay and preserves bindings when a budget-only revision reuses output. Conditional invalidation avoids overwriting newer state after filesystem checks.
- `jobs.rs` coordinates ONLY real local health probes. It persists receipts, returns verified cached results without dispatch, handles explicit retry/resume and marks attempts Interrupted on cancellation/future drop. A runtime-owned slot serializes coordinators. Probes create no artificial paid-cost entries.
- CourseRuntime opens database-scoped managed assets and reconciles saved output, costs and orphaned tasks only under its ownership lock. Filesystem verification holds no DB mutex. No destructive asset pruning.

Focused checks: 7 new budget + 7 existing store tests passed; jobs4 + existing runtime2 + existing worker5 passed. Bounded fixtures use actual modules, V0102/V0103 and the Python worker, but limited migration/resolver wrappers—not installed-app proof. Full-application Clippy initially found five unnecessary test clones; corrected to borrowed slices. All-target Clippy then passed with warnings denied in40.00s. Parent reran all4 job tests after that lint-only change:4passed in0.92s. Overall this continuation verified25 focused Rust tests in bounded fixtures; this is not a full Cargo test-suite run.

Independent review found no confirmed money-ledger blocker. A proposed corrupt-receipt resume defect was retracted after inspecting attempt-specific receipt hashing; an added real-worker test leaves corruption untouched and proves explicit resume produces a verified new receipt without replacing the old file.

Evidence: `/tmp/courses-persistence-check.iBmwhi/` and `/tmp/courses-jobs-harness.IbXUc1/` (including `corruption-resume-results.log`). Harness binaries are removed; text reproduction/logs retained. After final lint/type verification, deleted this continuation's worktree target/cache and copied Python/Whisper build resources; disk availability returned to7.5GiB. Original checkout/cache and model/evidence assets remain untouched. No paid calls, installations, commits or production dependency changes. The worker still does not generate lessons; these controls prepare for that integration.

## 11. Phase 2 BASIC ingestion — 2026-11-16

Implemented `CourseSources` local-file/explicit-URL import, a strict typed extraction worker operation, immutable source/section tables in V0104, and current-revision source links. Capture revision before slow work; only validated results may attach, and new source metadata invalidates the prior plan/approval. Save-plan and budget revisions carry source links forward. Full immutable metadata determines source identity (including title and web fetch provenance); original bytes deduplicate separately by hash.

Formats in this slice: digital PDF, UTF-8 TXT/Markdown and static HTML. Physical PDF pages, text line spans and HTML block/headings are retained. Zero-based contiguous section IDs remain stable within immutable sources. Large physical units split into bounded sections; whitespace is preserved, while wholly whitespace/unextractable documents reject. Mixed PDF pages without text remain explicit no_text entries; entirely scanned PDFs report OCR required, not ready. This is not OCR/table-layout/Office/audio/video support or JavaScript page rendering.

Safety/limits: 256MiB input, 2000 PDF pages, 10000 sections, 32KiB text/section, 16MiB aggregate text and 32MiB NDJSON. Hash/size checks, strict schemas and independently checked report counts/locator ranges precede attachment. Every PDF page must be represented. Originals are snapshotted; user files are not modified. Worker receives supervisor-opened file-descriptor capabilities, never opens request paths, requires empty output and verifies input hash before writes. Descriptor/stdin/stdout handling is tested with parent fds0/1/2 closed. Malformed/error output cannot select another file to truncate.

Source parsing remains outside the shared sidecar. Unix CPU ceiling60s and output-file ceiling32MiB apply; Linux AS1536MiB/DATA768MiB are configured but Linux-unverified. Darwin rejects finite AS/DATA limits: there is NO hard macOS RSS sandbox guarantee. Pinned pypdf6.12.2 strict parsing uses tighter decompression/recovery limits. Cancellation/deadline checks gate publication and attachment; a dropped blocking publication can leave a verified unreferenced cache blob, never attach it through a dropped future. Atomic DB commit is not a secure-erasure/cancellable-filesystem guarantee.

HTTP(S) fetching validates all DNS answers, pins each hop, rejects private/reserved destinations, follows at most5 manually validated redirects, disables proxies and automatic content decoding, and bounds headers/body/deadlines. Downloads stream to anonymous files. Stored display URLs omit query/fragment; opaque URL hashes distinguish provenance. No recursive crawl or authenticated-site integration. Supported MIME types work without filename extensions; PDF magic is verified. No actual public DNS/TLS smoke or successful external-HTTP-to-importer end-to-end test was performed; offline peers exercise the real fetch loop.

Logging privacy: pinned HTTP dependencies can debug-log redirect URI/query data. Extended the existing mandatory wire layer to anchored reqwest/hyper/h2 at all levels, including bridged log.target, without weakening russh privacy. Fetching fails closed unless the real guard initialized successfully. Pretty/JSON RUST_LOG=trace tests include real redirect canaries and preinit/conflicting-subscriber/init-failure cases. Application-safe logs remain visible.

Verification:
- Source repository10 + original store7 + budget7 passed in bounded fixtures using actual V0102/V0103/V0104.
- Rust worker12 passed (existing probe5 plus extraction7); final Python15 passed (existing protocol4 plus extraction11). TXT/MD now reject over16MiB before decode/split allocation and reject wholly whitespace text before line parsing; HTML/PDF retain the256MiB input ceiling and bounded output.
- Import pipeline7 passed against actual snapshot/worker/parser/SQLite modules; includes stale/cancel/drop, malformed outputs, MIME policy and whitespace/colon regressions.
- Fetch20 and privacy12 passed; they share the same10 existing logging cases. This is65 distinct focused Rust tests across these harnesses, not75. Fixtures use limited resolver/migration wrappers; not full Cargo execution/installed-bundle proof.
- Full application all-target Clippy with `CARGO_INCREMENTAL=0`, `--locked --offline`, and `-D warnings` passed in1m03s. New registry files needed final formatting; rustfmt checks and tracked diff whitespace then passed. No full five-suite/release claim.

Review corrections: metadata dedup retains requested title/fetch provenance; whitespace-only chunks do not discard valid documents; worker output authority is bound to inherited descriptors. The initial raw-worker arbitrary-write CRITICAL label was qualified by the reviewer: it bypassed the privileged supervisor and was defense-in-depth, not a demonstrated remote application escalation. Re-review found no remaining scoped blocker.

Evidence/reproduction retained: `/tmp/courses-sources-check.PE2Zva/`, `/tmp/courses-extraction-check.YWdPHr/`, `/tmp/courses-import-harness.kXgLcH/`, `/tmp/courses-fetch-guarded-verification.log`, `/tmp/courses-http-privacy-verification.log`. Harness binaries removed. After final checks, removed this worktree's compiled target/cache and copied Python/Whisper build resources; disk availability is7.8GiB. Original checkout/cache, models and evidence remain untouched. No installs/dependency changes, paid calls, commits or pushes. Recheck next free migration before V0105. Course generation/UI, the full advanced input matrix, real textbook quality/performance, native Windows support and packaged-platform acceptance remain pending.

## 12. Optional OCR and Office backend — 2026-11-16

Added `courses` optional dependencies: Docling2.150.1, ONNXRuntime1.28.0, Torch2.15.0 and torchvision0.29.2. Official explicit CPU-index sources apply only to Torch/vision on Linux/Windows; Mac keeps its original PyPI wheel records. All206 existing package/version pairs and all685 noncomment default-export lines are unchanged.51 new package names; CUDA/Triton names absent. Metadata/HEAD footprint for Linux CPU Torch+vision is211,246,005 bytes rather than roughly2.98GB Torch+CUDA; Windows128,006,517 bytes. These are not native-platform installation/bundle measurements. Extra remains OFF by default and packaging scripts unchanged.

`CourseSources::with_docling` and `WorkerSupervisor::extract_docling` add actual offline PDF OCR and DOCX/PPTX/XLSX conversion. Basic constructors and basic TXT/MD/HTML remain compatible; requested advanced conversion never silently falls back. Office needs no PDF models. PDF needs six verified layout/ONNX assets under the trusted model root; no model directory can come from source JSON. Version tag is `docling-2.150.1-v1`.

Typed locators now include actual multi-page PDF provenance, document heading/block, slide and named worksheet. Empty physical slides/sheets/pages stay visible. Typed warnings persist and force Partial quality for non-text content, unstructured PDF tables or unevaluated spreadsheet formulas. Empty warning lists default/omit in serialization, preserving legacy basic-source identity bytes. No new SQL table/migration was needed; source bodies are already versioned metadata.

Quality limit: the separate PDF table-structure model is not included in this slice. Detected PDF tables emit `unstructured_tables` and unavailable page markers; they are NOT presented as reconstructed tables or complete sources. Native Office tables export actual Markdown. Figures/diagrams are not semantically interpreted, spreadsheet formulas are not executed, and all-no-readable-text results fail explicitly. Whole-book/scanned-textbook fidelity remains a release gate.

Untrusted Office archives get entry-count/expanded-byte/member/path/encryption checks before conversion. Embedded executable objects and external media/workbook relationships reject. Two exact OOXML hyperlink relationship types are allowed only as inert visible text; real DOCX/PPTX fixtures preserve labels without emitting targets or attempting networking. Remote services, plugins and picture/chart enrichments are disabled. Python audit hooks deny network and child execution during conversion; trusted package imports may run host probes before source parsing. This is defense in depth, not an OS sandbox.

PDF assets: Heron layout commit8f39ad3c0b4c58e9c2d2c84a38465abf757272d8 plus three RapidOCR3.10.0 weights, all six SHA256 pinned in advanced.py; Apache-2.0 model provenance retained. Private staged root `/tmp/courses-dependency-gate-n9v3bpb8/models` links retained verified assets. No new models downloaded. Advanced CPU ceiling300s, basic60s; wall deadline is always caller-authorized and never extended. Linux AS8GiB/DATA4GiB provisional; Darwin has no hard RSS limit. Maximum observed advanced child RSS1,636,106,240 bytes (~1.52GiB), not a ceiling.

Verification:
- Optional dependency gate: normal uv lock/check and pip check passed; base/default/Mac-wheel comparisons preserved. Temporary CPU candidate was adopted only after equivalence proof.
- Actual standalone Python advanced seams12/12 passed in58.94s, including real scanned/digital PDF, Office, tables-as-unavailable, archives, caps/hash/model corruption, missing provenance, empty content and inert hyperlinks with zero observed network attempts.
- Basic Python15/15 passed unchanged.
- Latest real Rust-facing advanced suite5/5 passed19.76s AFTER final Python changes. Actual native Office and verified-model OCR are exercised; three typed tests are within this same suite, not additional cases.
- Basic compatibility29/29 passed: importer7, source repo10, health worker5, extraction worker7. The advanced suite initially5/5 plus one later shared-diagnostic regression gives35 distinct targeted Rust tests; typed subsets overlap and must not be added twice. Final engine-neutral empty/limit messages passed4/4 typed checks and the existing basic error case without reinstalling models. Small cached-library fixtures are not full Cargo test/migration/installed-app proof.
- Full application all-target Clippy with no incremental builds, locked/offline dependencies and warnings denied passed1m08s, then passed again46.75s after the final neutral shared-diagnostic strings/regression. Final rustfmt/diff checks passed. Independent Rust/Python/security reviews found no remaining scoped blocker; no full release-suite claim.

Evidence: `/tmp/courses-dependency-gate-n9v3bpb8/` retains exact freeze, notices/hashes, baseline/CPU lock/export/index comparisons and cleanup.json. `/tmp/courses-advanced-harness.yh0kNm/final-stable-advanced-results.log` records the final public pipeline; Python final log is the saved `bh2pb2dzf.output` task result. Reproduction must recreate the optional environment: its venv/cache were removed after both peers released them; model staging and shared models retained. No paid API calls, generative lessons, videos, commits or pushes in this slice.

Final cleanup removed the task-owned compiled target/cache and copied Python/Whisper build resources. Optional test venv/cache were already deleted after peers finished; verified models and text evidence remain. Final disk check:4.9GiB available. Original checkout/cache untouched.

The following continuation adds bounded crawling. Remaining beyond it: advanced installed-bundle/model delivery, PDF table fidelity, audio/video ingestion, real textbook acceptance, course generation/UI/export and native-platform verification. No usable Learning workspace claim.

## 13. Bounded documentation crawling — 2026-11-17

New backend API: `SourceCrawl::{preview,approve,get,run}`. `run` resumes interrupted jobs and skips completed pages. V0105 adds exactly two crawl/progress tables; source attachment and page completion share one SQLite transaction. Source helper refactoring avoids duplicate registration SQL. Allocate V0106 only after rechecking the live migration sequence.

Preview reads only the explicit query-free root HTML and its exact robots URI, through the protected public fetcher. It inventories inert links through the isolated FD-authorized worker; root indexes need not contain readable course text. Up to50 finite same-origin/path candidates can be reviewed. Approval selects only original unique indices; execution never expands the approved list or discovers recursively. Strict canonical root/robots/per-page redirects must remain at the individually authorized URL; first-version sites requiring other redirect targets may need canonical links/new preview.

Discovery bounds:8MiB input,CPU15s,2MiB output,512 href records,2048 UTF-8 bytes per href/base,16KiB line. Script/style/template/noscript and nofollow links are ignored; entities and first duplicate attributes/base semantics are handled. Relative links and base URIs are data only. Cross-origin bases are never silently replaced with the root. Fragments are removed from discovered document URLs before authorization; query/userinfo/encoded path escapes and unauthorized targets remain rejected. Truncation is visible, not a claim of complete site coverage.

Robots handling is deliberately fail-closed: known404 is missing policy; other failures block. Nonempty policies require text/plain and recognized supported records. Empty/comment-only policies allow; valid User-agent groups use group/rule specificity, Allow-on-tie, wildcard/end-anchor and UTF-8 percent matching; unknown records alongside valid groups are ignored. Without a group, only valid inert Sitemap-only metadata is accepted; it is never fetched. Nonempty JSON/error/unrecognized bodies and orphan Disallow records reject. HTML/headerless challenges do not become allow-all. Changed robots fingerprints on run/resume require a new reviewed plan. Crawl-delay is respected with a1s minimum; over30s refuses rather than ignoring the site's restriction.

Requests share a runtime-owned spacing clock and single job slot. Body allowances are reserved durably before attempts: page<=8MiB, robots<=512KiB, total32MiB across retries/resumes. Successful robots/page bodies settle to actual consumed body bytes; known404 refunds to zero. Failed/interrupted ambiguous allowances remain charged. Cached preview roots are verified/reused without a second network charge. This is conservative application-body accounting, NOT a wire-bandwidth cap on headers, TLS or redirect buffering.

Durable claims, expected course revisions and exact page/source URLs reject stale/mismatched results. Cancel/drop/deadline preserves completed work. Root cache/source metadata cannot be substituted during zero-charge reuse. Failure between source/page operations rolls back both; completion is not fabricated. If every page committed but the final job-status write failed, resume finalizes from DB only without another request, robots allowance or root-cache dependency. Startup orphan recovery runs only under the existing database ownership lock.

Verification:
- Discovery Python24/24 passed (new9 plus existing BASIC/protocol15). Rust discovery/probe/BASIC15/15 passed. One stale BASIC diagnostic-string expectation was updated to the intentionally engine-neutral error; production diagnostics were not reverted.
- Latest full crawl suite11/11 passed50.15s after recognized-robots hardening. Real loopback HTTP, real discovery and HTML extractor, SQLite source/page transactions, preview/approval, failure/reopen/resume, cancellation/stale/deadline, byte reservations, exact redirect/no-extra-GET, policy changes, image-only indexes, rollback and DB-only finalization were exercised.10 existing logger cases were filtered, not counted.
- Expanded fetch/logging suite22/22 passed. A new fragment-normalization test failed before the two-line canonicalization fix, then passed; lowered caps and scope redirects have direct checks rather than suppressing fixture dead-code warnings.
- Existing importer7/7 passed after the source-attachment refactor. Crawl discovery finite/base integration recheck1/1 passed after fragment canonicalization; it overlaps the11 suite and is not another distinct test.
- Thus55 distinct focused Rust cases across15+11+22+7, with bounded cached-library/migration/resolver fixtures—not full Cargo execution or an actual external-site crawl.
- Final app-wide all-target Clippy with locked/offline dependencies, no incremental output and warnings denied passed43.36s. New/changed Rust formatting and tracked whitespace checks passed. Full platform/release suite and Learning UI remain unverified.

Independent review closed robots MIME/recognition fail-open cases, wrong-page binding, successful allowance double-counting and finalization recovery. No remaining scoped security blocker was reported. The initial Clippy clone warning and fixture-only dead-code failures were corrected with borrowed slices and meaningful scope tests, not disabled lint checks.

Evidence: `/tmp/courses-discovery-check.fNUCyK/` and `/tmp/courses-crawl-harness.EqEgCp/` retain red/green logs and reproduction. Parent final run logs also include `bqhzeo1oo.output` (crawl11), `b20nmcmba.output` (fetch22), `bh2s736i6.output` (import7), and `bc4r7kixq.output` (Clippy). Fixture-only unused-method warnings in isolated builds are not production lint results. All small harness binaries are removed; final task-owned build cache/resource cleanup follows checks. No model inference, paid calls, dependencies, commits or pushes were added by crawling.

## 14. Restricted offline audio ingestion — 2026-11-17

Local English RIFF/WAVE PCM16, mono, 16000 Hz, at most ten minutes is now a tested backend input. This is NOT general audio/video ingestion: MP3, AAC/MP4, stereo, other sample rates, playlists and media URLs remain unsupported. Video source identity exists for future timestamped evidence but the importer rejects video before file I/O. No decoder dependency or FFmpeg binary was added; the earlier disposable evaluated GPL-enabled FFmpeg is not adopted packaging.

The source store adds Audio/Video kinds, Time {start_ms,end_ms} integer locators and MachineTranscript warning. Zero/repeated starts support bounded chunking; end must exceed start, starts cannot regress, and the importer also checks every endpoint against reported decoded duration. Missing/invalid timings, unknown locators and mismatched kinds fail before revision/source mutation. Existing document serialization and empty-warning identity stay unchanged. Machine-generated transcripts are Partial, not certified quotations or perfect coverage/accuracy.

Native audio.rs reuses existing whisper-rs0.16.0. It validates a bounded regular input snapshot/hash before inference; exact RIFF length, chunk bounds/padding/count, unambiguous fmt/data, byte rate/alignment/encoding, sample count and digital silence are checked. Model authority is an owned File verified to147964211 bytes/SHA256 a03779c86df3323075f5e796cb2ce5029f00ec8869eee3fdfb897afe36c6d002, then loaded from that buffer without reopening a path. Fixed English/greedy/CPU-four-thread settings and model hash are reflected in immutable extractor identity. No model download or remote transcription occurs.

Actual app main dispatches --course-audio-worker before Tauri startup. The native child accepts one bounded typed request and inherited source/output descriptor capabilities; stdin path strings grant no file authority. It writes bounded SourceSection NDJSON and the existing ExtractionReport, with units explicitly representing duration milliseconds for audio. Model path comes only from trusted Rust supervisor configuration; child opens nofollow/nonblocking and verifies contents. CPU300s/output32MiB/core0 child limits supplement the existing parent deadline/process-group ownership. This is defense in depth, not an OS sandbox or proven macOS hard RSS ceiling.

Backend caller configuration: CourseSources::new(runtime, WorkerSupervisor::native_audio(trusted_app_executable, trusted_model_path)?). Use the Python supervisor instance for documents; it intentionally rejects audio. No production course IPC/UI caller exists yet for either path. Native mode rejects document requests. Fixed audio diagnostics do not echo worker-controlled messages, paths or transcripts.

Verification:
-6 deterministic WAV/model/timestamp tests passed in parent after final lint changes; one additional opt-in real transcription case was explicitly run by the implementation agent. False RIFF envelope was a behavioral RED before the exact-length guard. Boundary tests include600000ms accepted, oversized duration rejected, malformed chunks/formats, silence/hash, corrupt same-size model and invalid output ranges/text.
- Actual retained authorized synthetic narration was test-only resampled24k→16k offline:10450ms →2 ordered segments/134 text bytes with VLAN sentinel. Reported observed standalone runs varied4.64–12.21s; these are not throughput guarantees or a long-recording quality benchmark.
-3 native integration tests explicitly enabled and passed again independently by parent in21.17s using actual audio worker, supervisor, importer, assets/store/runtime and course migrations. Original snapshots/evidence survive user-file modification. Corrupt model/deadline/cancel/future-drop attach nothing and fresh retry succeeds. Direct-child tests include missing/invalid/aliased/occupied capabilities, malformed requests, missing/corrupt model, fixed empty-stderr diagnostics, and request paths pointing at a canary while actual capabilities succeed without modifying it.
- Cancellation evidence establishes scope safety/retry, not exact inference interruption timing or a native-specific descendant PID assertion. Existing shared supervisor process-group/drop/descendant regressions5/5 passed after integration.
-3 media-store,4 audio-import and10 unchanged source-store cases passed;7 unchanged basic imports passed with COURSE_TEST_PYTHON pointing to the existing original environment. An initial parent run omitted that variable and failed6 basic cases due to the absent worktree venv; the configured rerun passed without source/test changes.
-2 audio-protocol/runtime tests passed, including required transcript warning and a new tokio::spawn check. The latter first failed E0277 because macOS siginfo_t raw pointers survived across await; a block-local waitid result now carries only integers/bool, preserving WNOWAIT/PID ownership and fixing Send. Existing BASIC extraction7/7 and discovery3/3 passed.
-24 unchanged Python worker/basic/discovery checks passed at baseline; Python production source was not changed by this slice.
- Final all-target app Clippy with locked/offline dependencies, no incremental output and warnings denied passed10.60s. Initial Clippy failures were parity syntax and one unnecessary test clone; both fixed without lint suppression or weakened assertions. Native main typechecks, but no installed Tauri binary execution/release bundle/full Cargo suite was claimed.

Independent Rust and integration code reviews found no remaining scoped defect. An initial worker-routing concern was withdrawn after checking the explicit native backend API configuration; audio-specific error routing was fixed and re-reviewed. New third-party dependencies/migrations/paid calls/commits/pushes: none.

Reproduction: /tmp/courses-audio-native-harness.k1jZtb/{run.sh,lib.rs,runner.rs,final-native-results.log}; /tmp/courses-media-check.VMAfYs/run.sh; existing discovery harness for shared worker regressions. Parent final native log bo12qptz8.output; final Clippy b0fqx8f6l.output. Optional native tests are marked ignored by default and require explicit trusted executable/model/WAV variables; they were actually enabled for the above proof. Small fixture builds stub only unrelated interpreter resolution and omit unrelated modules, hence fixture-only dead-code warnings are not app Clippy results. Generated binaries/cache/resource copies are removed after checks; recipes and evidence retained.

Remaining gates at this checkpoint: general media decoding and external-reference controls, other formats/languages/long recordings, actual model delivery and installed/platform proof, representative large-source quality/performance, PDF tables, course analysis/generation, native Learning UI, generated videos and portable export. The following integration checkpoint supersedes the implementation status, not the outstanding installed/platform gates.

## 15. Native workspace and text-course integration — 2026-11-17

**Implemented in source, not a complete-feature/release claim.** Tools → Learning… emits `menu:open-learning`; App mounts `CoursesWorkspace` independently of terminal focus. All26 frontend commands have matching registered Rust definitions. Canonical engine DTOs and V0106 are reused. V0107 adds durable workspace jobs with a single-live-job database constraint, ownership/revision checks, monotonic sequences and startup interruption recovery; next migration candidate is V0108 (recheck before use).

- Imports dispatch to the existing protected BASIC/Docling/native-WAV paths; finite crawling retains robots, DNS/redirect pinning and durable reviewed scope. Requested crawl-page limits now reach the actual bounded preview. Per-input results preserve partial successes/errors/cancellation without recording resumable private source paths. Import/export recovery explicitly requires reselecting inputs/destination, rather than inventing unattended resumption.
- Separate analysis grants, explicit no-default metered/no-provider-charge pricing and cumulative liability accounting feed the real isolated engine. Saved provider/model/effective destination is re-read before every inference dispatch; private configuration goes through inherited stdin, never the shared sequential sidecar, job JSON, argv or exports. No configured provider was invoked for this integration.
- Native jobs route whole-source analysis, immutable production approval, all upfront lesson/support tasks, cancel/resume and acknowledged individual retries. Production restart claims/attempt changes commit together. Unknown submitted liability still blocks dispatch; acknowledgement does not reconcile it. Native exit cancels pending course work and gives owned child guards a bounded five-second cleanup opportunity; deadline expiry remains explicitly interrupted/reconciled at startup, not a hard sandbox guarantee.
- Readiness is reconstructed from active-revision verified artifacts, source coverage, support proofs, required media and liability. Course snapshots retry concurrent revision changes instead of mixing revisions. Expensive detail/plan/coverage/source/lesson/media getters and export filesystem work are off the native UI thread. Getters never generate content. Reader progress is manual; safe Markdown/text diagrams and exact retained citations remain inert.
- Export resolves attribution from the approved revision, including original typed locators/source warnings and validated bounded exact quotations. The native chooser selects an existing PARENT folder; an app-named `course-<uuid>-r<revision>` child is published there. The chosen user folder itself is never replaced. Explicit overwrite applies only to an existing course export; incomplete exports require explicit consent. Originals and provider configuration are omitted.
- Video capability stays false. Selected-video production is rejected before inference and requires an amended approved plan without those selections. The executable internal Python renderer/checkpoints and Rust media/export validators exist, but trusted encoder configuration/licensing and supervised per-stage parent authorization are NOT integrated. No captured unconditional `true` was substituted. No new MP4 or actual app playback was claimed. Media retrieval only accepts verified app-owned lesson-role bindings; there is no arbitrary file-read IPC.

### Local backend configuration and capability reporting

Debug worker resolution reuses the existing saved development interpreter resolver while loading THIS worktree's source module. Packaged mode uses bundled Python. Capability discovery is a separate local metadata-only worker request: pinned pypdf6.12.2 and the already-approved optional Docling/ONNX/Torch/vision versions are checked without importing model SDKs, reading provider configuration, networking or downloading. CPU local version suffixes are accepted for the already-approved exact Torch/vision versions.

`CCIE_COURSE_DOCLING_MODELS` is an operator-configured absolute verified model root, passed only through the existing trusted Docling seam. `CCIE_COURSE_WHISPER_MODEL` selects the operator-configured absolute native English model; native processing independently rechecks its existing size/SHA256 pin. Neither path comes from source JSON, and neither is an installer. Optional advanced packages/models are still not shipped by default. Office/PDF/WAV processing was routed and typechecked here, but optional advanced/native acceptance was NOT rerun with newly installed environments; earlier section12/14 observations remain the actual evidence.

### Verification actually executed

- **85 distinct focused Rust checks passed**:71 across workspace/engine/analysis/ledger/store/budget/source/import/worker/jobs/export/pricing fixtures,11 real loopback crawl cases, and3 deterministic media-envelope/selection cases. The three workspace checks were re-run after final snapshot/export/shutdown changes and overlap the71; do not count them twice. Two retained-real-MP4 cases stayed ignored in this integration. Fixtures compile actual production modules against READ-ONLY original cached libraries and exact course migrations, not the full Cargo linker or installed app. Existing isolated test registries/migration lists were updated only for new module/schema wiring; assertions were not weakened.
- The offline end-to-end fixture snapshots an actual TXT through the actual isolated extraction protocol, authorizes separate analysis, processes all retained evidence, approves/generates all lessons/support artifacts upfront, verifies readiness/citations, exports with resolved attribution into a chosen existing parent, tests overwrite consent, and reopens durable manual progress. **Provider completion is deterministic local fixture code**, not a real model call or factual-quality proof.
- **42 Python checks passed**, including a behavioral capability RED/GREEN, provider-boundary tests and mocked media-tool execution. Optional advanced extraction suite was explicitly excluded because its optional environment was intentionally removed previously; it was not silently counted as passing.
- **15 frontend tests passed** with IPC/native-dialog mocks. A real browser journey found focus escaping after the focused Create button unmounted; a new regression failed before focus containment was restored, then passed. Structural-color and theme-contrast checks passed. `bun run build:relaxed` passed (existing large-chunk warning remains).
- Actual Vite + already-installed Chrome: injected the same Learning menu event into the actual App listener, opened the workspace, created an intake with videos off, checked the workspace at1440px and390px, and verified Escape after form submission. Screenshots were inspected. The Learning modal fits390px; the underlying desktop app's pre-existing minimum-width layout is NOT mobile acceptance. Tauri IPC/dialogs were mocked; this is not native menu dispatch, real Rust IPC round-trip, installed-focus or platform proof. Unrelated App surfaces received intentionally minimal mocks. Vite ignores worktree paths, so the server was restarted to avoid stale-module evidence.
- Full application **all-target Clippy**, locked/offline dependencies, `CARGO_INCREMENTAL=0`, warnings denied: passed in41.17s on the final source. Actual command macros/async-State signatures typechecked; static parity checked all26 frontend/registered/defined commands. No cold Cargo preflight, full Cargo linking/suite, native app launch, installed bundle or release was performed. Rust formatting and tracked whitespace checks passed.

Evidence and small reproduction recipes: `/tmp/courses-integration-recovery/` (`run.sh`, `ipc-check.sh`, `contracts.py`, `browser.cjs`, `focused-rust-final.log`, `workspace-final.log`, `crawl.log`, `python-final.log`, `frontend-tests-final.log`, `frontend-build-final.log`, `clippy-final.log`, `browser-final.log`, inspected screenshots and RED/GREEN focus/capability logs). Build-cache/resource clones and frontend build output are disposable and removed after verification; original checkout/cache, retained models and proof assets are not modified.

**Still blocked/unverified:** supervised licensed selected-video production; general audio/video files/URLs; complete PDF table fidelity; approximately800-page quality/performance; real configured-provider authorization/billing/quality acceptance (requires separate human authorization); provider reconciliation/manual audited resolution of unknown liability; real native menu/IPC/focus/playback and installed delivery on supported platforms; full independent final review and full release suites. These gaps prevent calling the approved feature complete. No paid/configured inference, real external enrichment, dependency install/adoption, commit, push, publication or release occurred in this integration.

Cleanup completed: stopped this task's Vite server and removed its copy-on-write build cache, frontend `dist/`, copied Python bundle and copied Whisper resources, preserving `.gitkeep`. The original cache/checkout and previously retained model/proof assets remain untouched. Final observed free space:8.1GiB. The integration proof directory is316KiB; no generated harness binaries are retained.

## 16. Accounted analysis recovery follow-up — 2026-11-17

**Scoped backend correction, not complete-feature acceptance.** Confirmed the review's analysis checkpoint defect with a behavioral RED: malformed known-usage JSON was permanently replayed on explicit resume. The shared analysis caller now validates completion reason, typed JSON and stage-specific evidence/order/bounds before saving a reusable checkpoint. Explicit resume allocates the next persisted grant/task attempt and a distinct request identity, retaining all prior charges and applying the same cumulative course budget. Unknown liability still blocks; no automatic retry loop or production approval is added. Already-persisted invalid receipts are discarded only after the engine's stage validator rejects them; their artifact bytes and immutable ledger records remain retained. Valid checkpoints still replay without dispatch. Source/provider/grant checks and per-dispatch saved-configuration rechecks are unchanged.

### Reproduction and support matrix

| Behavior | Result / actual boundary |
|---|---|
| Malformed JSON, truncated finish, missing ordered coverage, invalid lesson fields, invented synthesis IDs, and legacy invalid checkpoint | Six deterministic scenarios passed in one new Rust regression through real isolated child pipes, assets, SQLite and metered ledger. Each explicit recovery retains the failed response's known cost; total liability includes all successful calls. Provider completion is fixture code, not remote inference. |
| Existing whole-source/late-section analysis, checkpoint replay, dropped-request unknown liability, production approval/generation, workspace jobs, reader/export/reopen, pricing and budgets | 37 existing focused Rust checks passed; 38 total including the new regression. Existing assertions were not changed. |
| Python course seams | 42 passed; optional `test_advanced.py` explicitly excluded because its optional environment is absent. Tool execution remains mocked where the existing tests mock it. |
| Existing frontend course flows | 15 passed with mocked IPC/native dialogs. No native or real-provider acceptance implied. |
| Reported media safety test contradiction | Refuted on actual source and execution: the fixture's `-->` includes `>`, rejected by the existing narration plain-text guard; that test passes. Newlines alone are allowed and normalized. No renderer/test change was necessary. |
| Full-app all-target Clippy / Cargo linking / native launch | Not rerun here: full builds remain integration-stage-owned; only retained cached-library focused harnesses were used. Prior section15 results are not new evidence for this follow-up. |

Run `bash /tmp/courses-integration-recovery/run.sh courses_analysis_recovery_test courses_analysis_worker_test courses_analysis_ledger_test courses_workspace_flow_test courses_workspace_jobs_test courses_engine_test courses_learning_flow_test courses_budget_test courses_pricing_test courses_store_test courses_export_complete_test`. Proof: `/tmp/courses-analysis-recovery-red.log`, `/tmp/courses-analysis-recovery-final.log`, `/tmp/courses-analysis-recovery-python.log`, `/tmp/courses-analysis-recovery-frontend.log`. The initial combined verification command named nonexistent `courses_workspace_test`; its first eight checks passed before that invocation error. The final corrected command above passes all38.

Actual feature entrypoint remains native **Tools → Learning…**. This correction does not implement selected-video authorization/tooling, general media decoding, packaged delivery or true model-quality/billing acceptance. Other UI review findings (unsaved syllabus navigation, competing modal ownership, non-resumable import/export controls) and the missing Hooks lint dependency/configuration require their owning integration/UI follow-up; no unapproved dependency was added. Human/environment acceptance remains required for trusted licensed encoder configuration, per-stage media authorization, real native menu/IPC/focus/playback, installed/platform delivery, representative approximately800-page quality/performance and explicitly authorized configured-provider billing/quality. The approved complete course feature remains incomplete.

No paid/configured inference, external enrichment, installs, cold Cargo builds, commits, pushes, publishing or releases. The retained harness removes its generated library/test binaries on exit; original cached libraries were read-only. Free disk observed after verification:6.8GiB. Only small proof logs and the existing reproduction recipe remain; unknown directories and other workers' files were not cleaned.

## 17. Supervised local selected-video setup — 2026-11-17

This supersedes the hard-disabled video implementation status in §§15–16, **not** their unverified native/platform/installed/media-quality acceptance. Runtime video capability is now conditional on isolated course Python plus an explicitly configured, hash-verified macOS toolchain. Capability inspection only reads local configuration/files; it never executes an encoder/TTS or downloads anything. Codec/font/voice usability is proved by a fixed short silent encode at the beginning of approved generation, before narration. A verified hash is not codec or licensing certification.

### Operator configuration (no installer or bundled codec)

1. Independently obtain, inspect and license a trusted local FFmpeg build supporting `drawtext`, `h264_videotoolbox`, AAC and concat/file input. No encoder is currently provisioned by this feature. Do not adopt the earlier disposable evaluated GPL binary implicitly. Supply an already-local licensed font and the already-installed stock macOS English `Samantha` voice. No voice/model/font/binary download, dependency change or redistribution is implemented.
2. Use canonical absolute regular-file paths and independently approved SHA256 values. Rust opens each component with no-follow directory handles: tools and ancestors must be owned by root/current UID, not group/world writable or symlinked, and Darwin extended allow-ACL grants are conservatively rejected. Hardlinked tools reject. `say` and `afconvert` must be exactly `/usr/bin/say` and `/usr/bin/afconvert`. Configured paths also reject filter grammar characters (`' : , ; [ ] \\`), CR or LF. Files must be nonempty and at most256MiB; executable tools need an execute bit. The worker copies/hashes the same opened source bytes into private, atomically published `.tools` snapshots (0500 executables/0400 font) and launches only snapshots. Supply a standalone encoder that tolerates relocation; relative-library/signing failures fail the capability probe closed, never fall back to the original path. Current-UID/root malware is outside this local-user replacement boundary.
3. Only after accepting the particular tool, font and stock-voice terms, set **operator process environment** `CCIE_COURSE_MEDIA_CONFIG` to this exact JSON shape, substituting verified absolute paths and lowercase SHA256 values. Start the app/development launcher from that same environment; Finder launches do not inherit shell exports. There is no course/source/model/IPC setting for executable paths. Do not put credentials in this configuration.

```json
{
  "tools": {
    "say": {"path": "/usr/bin/say", "sha256": "<verified-64-lowercase-hex>"},
    "afconvert": {"path": "/usr/bin/afconvert", "sha256": "<verified-64-lowercase-hex>"},
    "ffmpeg": {"path": "/absolute/resolved/trusted/ffmpeg", "sha256": "<verified-64-lowercase-hex>"},
    "font": {"path": "/absolute/resolved/licensed/font.ttf", "sha256": "<verified-64-lowercase-hex>"}
  },
  "voice": "Samantha",
  "license_acknowledged": true
}
```

Use `shasum -a 256 /absolute/path/to/file` to compare a local file with its independently approved hash; computing a hash alone does not establish trust. Unset `CCIE_COURSE_MEDIA_CONFIG` to disable future video generation. Other platforms and unconfigured/changed/missing tools report unavailable. Nothing invokes a paid service.

### Authorization, recovery and limits

Rust schedules every selected media task alongside all text/support tasks before first dispatch. The owned isolated worker inherits a supervisor-opened private directory FD and bounded parent-only configuration in its scrubbed environment; stdin contains only typed identity/scenes, never executable/model/workspace paths. Each initial/stage/final authorization is a bounded, exact identity-and-sequence-bound exchange. Rust rereads active immutable revision/approval/fingerprint, opt-in and selected lesson, running attempt, saved provider disclosure, operator configuration fingerprint and all tool hashes before acknowledging the next stage. Cancellation, supersession or changed tools deny pending launches. No production callback returns a captured constant true.

TTS, PCM conversion, each fixed slide, final mux and decode have independently hash-checked, fsynced checkpoints. Work lives in a private database-companion `.courses-media/<content-key>` directory; the durable task checkpoint records the key/config fingerprint, not executable instructions. Explicit retry/resume can reuse verified stages; a changed approved input/toolchain has a different key. Completed video/VTT/transcript/manifests publish through ArtifactStore and attempt-owned `complete_with_assets`; all three roles gate readiness and export. Direct engine calls retain the existing needs-review/missing-output API when tools are unavailable; native start/resume preflights reject selected unavailable media before inference. Off/unselected production performs zero media/configuration/tool requests and creates no media workspace.

The renderer uses inert lesson text and worked examples/diagrams, not generated programs/filters. It splits bounded text into at most24 fixed1280×720 slides; longer lessons must be split explicitly rather than truncated. Stock narration is <=180s/scene and <=600s total, scene-aligned captions (not word alignment), fixed H264/AAC output. Process-group ownership covers descendants, cancel/drop and a900s absolute deadline. Worker limits are CPU900s, per-file256MiB, core0 and64 open FDs. Working-set preflight is512MiB (one output can transiently add256MiB); this is not a macOS hard-RSS sandbox or a general media decoder. Checkpoints remain for explicit recovery; no automatic pruning/deletion policy was added.

### Focused integration proof and remaining acceptance

The selected-video regression uses the existing retained licensed synthetic native MP4, with **mocked provider/tool execution**, through the actual Python handshake, Rust coordinator, immutable approvals, ledger, SQLite, artifact validators and role bindings. It checks completed read/replay without new tool calls and readiness loss when required captions disappear. Separate boundary checks cover revocation before every tool, cancellation/owned-worker cleanup, strict frame identity/order, superseding off/unselected approval, stale attempts, tool mutation and independent mux/decode retry. This is not new MP4-generation, voice quality or native playback proof.

Reproduction recipes/logs are retained in `/tmp/courses-video-supervised/`. They compile actual production modules against read-only cached libraries, not a cold Cargo build or full installed app. The selected fixture test requires `COURSE_TEST_PYTHON` (trusted Python>=3.11) and `COURSE_RETAINED_MP4=/tmp/course-media-eval-20261115/results/lesson-native.mp4`; explicitly run its ignored case. Existing analysis-recovery, text production, ledger/approval and export checks remain unchanged. No UI files, migration, dependency, original checkout/cache, paid provider, downloaded binary, commit or push is part of this slice.

Still operator/environment-pending: provision and explicitly license an actual usable encoder/font/voice configuration, produce and inspect a newly narrated course video, and verify native/installed playback/export and platform delivery. Earlier general decoding, long-book/quality and authorized configured-provider acceptance gaps remain. Conditional runtime support is implemented; complete-feature/release acceptance is not claimed.

## 18. Final source integration and post-review verification — 2026-11-17

Source entrypoint is Tools → Learning, independent of terminal focus, on feat/course-builder. All28 typed frontend course commands have registered Rust definitions. Source implementations now cover library/intake, document/optional OCR+Office/crawl/WAV import, whole-section bounded/hierarchical analysis, separate priced analysis authorization, editable coverage/syllabus and immutable production approval, upfront lesson/support generation, supervised selected-video tasks, reader/manual progress, attributed portable export and durable recovery. The user guide is [COURSES.md](COURSES.md). This supersedes backend-only and hard-disabled-video implementation wording in earlier historical sections, not their unverified acceptance claims.

Post-review closures:
- Invalid/truncated analysis receipts are validated before reusable checkpoint publication. Legacy bad checkpoints can recover with fresh accounted attempts, retaining charges and valid siblings.
- Paid lesson prerequisites replay their validated receipt when the explicitly selected failed support task retries; they do not redispatch the already-incurred lesson call. Unknown liability still blocks.
- Final synthesis uses compact aliases/serialized-byte-bounded title previews, with complete plans/coverage retained locally; consolidation also bounds serialized bytes. Valid long/escaped inventories no longer deterministically exceed the40KB request boundary.
- V0108 adds immutable cost-reconciliation audit records. course_costs_get/course_cost_reconcile and the Spending UI require current revision/exact unknown ledger snapshot, verified immutable provider request identity, actual charge/usage, explicit verified-charge acknowledgement and provenance; settlement/audit insertion share a transaction. Zero is never inferred from retry acknowledgement. Overruns remain recorded.
- Unsaved syllabus edits survive tabs and incoming revisions, with explicit save/discard before close/course switch. Transient syllabus reads have Retry rather than false empty state. Imports/exports guide re-selection; failed generation guides explicit task retry, and unknown liabilities disable dispatch controls.
- Learning uses native dialog.showModal. Actual production-bundle Chrome checks prove another Help menu dialog cannot take focus, desktop/390px layout fits, and Escape restores the remaining modal's focus. Tauri menu/IPC are mocked in this browser proof: this is not a native installed-window test. Screenshots were inspected. A two-animation-frame wait after viewport resize avoids transient headless compositor paint artifacts.
- Independent security review found and then verified closure of the configured-executable path-swap attack. Secure ancestor/ACL checks and private verified byte snapshots are described in §17. A real private copy of /usr/bin/true executed after its original configured pathname was replaced. There is no original-path or unsupported /dev/fd execution fallback. This proves byte binding, not production encoder portability, real TTS or new MP4 quality.

Final parent verification on frozen source:

| Check | Observed result |
|---|---|
| Full frontend Vitest, excluding nested worktrees |354 files /2924 tests passed,33.55s |
| Focused course frontend |23 passed; IPC/dialog boundary mocks |
| Frontend production build | Passed; existing large-chunk warning |
| Production-bundle Chrome journey | Learning/Help frontend menu handlers, modal containment/focus return,390px layout passed; mocked Tauri IPC |
| TypeScript build typecheck, structural color/contrast | Passed |
| App all-target locked/offline Clippy, warnings denied | Passed on final source,4.44s after final test-only formatting using prepared cache |
| Focused authoritative accounting/recovery/text journey |20 passed across8 selected real-module fixture targets |
| Focused media authorization/security/publication/export/process journey |23 passed across5 selected real-module fixture targets, retained MP4 cases explicitly enabled |
| Courses Python, optional advanced suite excluded |52 passed plus12 subtests |
| Rust formatting / tracked whitespace | Checked after final wiring; see final command logs |

The media owner additionally ran59 focused Rust cases, overlapping the selected parent suites; these are NOT added to the parent count. Rust fixtures use actual modules with limited interpreter/migration harness seams against read-only original cached libraries; they are not full Cargo linking/suite or a native app IPC round trip. Provider completions/tool execution are deterministic boundary fixtures except explicitly stated real source extraction/transcription, retained-media validation and private system-tool-copy execution. No paid/configured model, external enrichment, new production MP4 or real large-book model-quality acceptance was exercised. The optional advanced extraction suite was deliberately excluded from the final Python run, not silently counted as passing.

Failures/fixes retained in evidence: real draft-loss and focus-escape reds; malformed receipt/support deadlock/serialized bounds reds; tool ancestor/ACL/path-swap reds. Initial parent media replay omitted COURSE_TEST_PYTHON and failed its trusted Python>=3.11 prerequisite; the explicit existing3.12 interpreter rerun passed without a production change. A concurrent pre-closure compile saw the in-progress open_trusted edit; final source compiles. All-target checks also exposed direct-included media unit-test namespace wiring: registration now belongs to courses/mod.rs and the export fixture uses the actual library media module. Assertions were preserved; read_asset is a verified-artifact Rust-only public helper, not IPC. The missing baseline Hooks lint plugin was not treated as an actual hook defect or used to justify an unapproved dependency.

Evidence/recipes: /tmp/courses-audit-fixes-run.sh and /tmp/courses-video-supervised/run.sh; browser /tmp/courses-modal-focus.cjs and inspected PNGs. Final parent task logs: bcfd4gjys.output (full frontend), b2jo4l2kh.output (Clippy), b3xhnmp66.output (accounting/recovery), btbs57b1p.output (media), bgoqffagq.output (Python), bk88jlkm3.output (production build). Environment for focused media replay includes COURSE_TEST_PYTHON pointing to the existing original environment and COURSE_RETAINED_MP4 pointing to the authorized retained lesson-native.mp4. These fixtures must not be presented as installed-model/provider acceptance.

Build caches/resource copies/frontend output were removed after verification; compact recipes/proofs and original checkout are retained. Final observed available disk was9.0GiB; logical clone sizes are not claimed as physically reclaimed bytes. All task-owned Vite/preview servers were stopped. No new production dependency/migration beyond the owned course tables, paid call, commit, push or publication was added by this closeout. Remaining acceptance: licensed/provisioned standalone encoder and actual new narrated video, actual native menu/IPC/focus/playback and installed delivery, representative800-page/provider-quality/billing checks, general media formats/URLs, PDF tables and platform/release gates. The implementation is integrated in source within documented capabilities, not a fully accepted release.

## 19. Completed supported source implementation and real acceptance — 2026-11-18

This supersedes earlier “MP3/MP4 unsupported”, “PDF table model unavailable”, and “no new encode/native IPC proof” statuses. It does not turn test providers into model-quality/billing acceptance or a component harness into a signed release/full production startup test.

### Functional completion

- Native import routing and source chooser now support English MP3 and self-contained MP4/AAC audio tracks, alongside legacy PCM16 mono16k WAV. Configured direct public media URLs reuse protected DNS/redirect/privacy fetching. `media_sources` is an additive capability. Video inputs are explicitly transcript-only/Partial; no video-frame interpretation or website-player extraction is implied.
- Configure only trusted operator `CCIE_COURSE_SOURCE_DECODER_CONFIG={"ffmpeg":{"path":"<absolute licensed standalone encoder>","sha256":"<verified lowercase hash>"}}`, or a verified video toolchain. The decoder forces supported format/codec/first audio stream, rejects external drefs and MPEG4 ES URL descriptors before execution, limits decoded samples/timeline rather than silently truncating, and binds original bytes, decoded WAV hash, decoder settings and Whisper identity. WAV-only use needs no FFmpeg. Source import never authorizes teaching-video generation.
- Native URL import selects optional Docling when its verified model root and package capability are configured; otherwise BASIC documents remain available. Native operator root is `CCIE_COURSE_DOCLING_MODELS`; the private worker receives `CCIE_COURSE_DOCLING_MODEL_DIR`. Whisper uses `CCIE_COURSE_WHISPER_MODEL`. Model/path configuration is not taken from source/model content.
- Optional PDF tables use `docling-project/docling-models` v2.3.0, immutable revision `fc0f2d45e2218ea24bce5045f58a389aed16dc23`, CDLA-Permissive-2.0. Under `docling-project--docling-models/model_artifacts/tableformer/accurate`, pinned `tm_config.json` is7060bytes/SHA256 `984e122ceb8ccf84d84c9d2882f6f2302a44b4f1e577babd6289892c36f3cffd`; `tableformer_accurate.safetensors` is212758388bytes/SHA256 `2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9`. Preserve accompanying license text for redistribution. Complete assets enable accurate mode; absent legacy pack still warns, partial/corrupt/shadow packs reject. Page provenance and actual inferred spans are retained, missing/overlapping cells are not invented. A known structurally complete semantic misread is retained as a limitation; this is not universal table truth certification.
- Enabled-table PDF identity is `docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9`; legacy PDF/Office keep their prior identity. A real-worker identity assertion failed before this correction, then passed. Re-extraction cannot accidentally reuse old paragraph-only source identity.

### Real video and offline export

The prior private snapshot of Apple `say` exited137; canonical stock execution succeeded. The explicit platform policy now launches ONLY fixed `/usr/bin/say` and `/usr/bin/afconvert` at anchored, root-only, nofollow, non-writable/non-allow-ACL, hash-verified system paths. It is not an error fallback. User-supplied FFmpeg/font remain privately copied from the same verified descriptor bytes. No signing/entitlement changes or unsupported FD execution were used.

The already-authorized private `imageio-ffmpeg==0.8.1` evaluator supplied the identical FFmpeg9.0 SHA256 `591260c945d0eef150e3bf82b0ef988bd36a9cecc18ff05d6679617159f0a95e`; actual binary license is GPLv2-or-later, not the wrapper’s BSD license. It was not adopted as an app dependency or redistributed bundle. Real TXT import/hash, Rust engine/SQLite/approval, stage-authorized Python and real stock speech/conversion/encoder produced a fresh1280×720 H264/AAC narrated clip, VTT/transcript, complete export and replay without any further worker dispatch. Only analysis/syllabus/provider responses were deterministic no-charge fixtures.

A browser test then reproduced local-file VTT CORS rejection. The exporter now embeds the already verified <=128KiB caption bytes as a percent-encoded data URL and retains standalone `.vtt`; scripts/default/connect remain blocked while media allows self/data. Actual `file://` Chrome playback advanced past2s with50 decoded frames, no media error, loaded caption track/one cue and no console errors; screenshot inspected. Clip duration was9.5555s. Real offline Whisper recognized the narration (VLAN sentinel),9556ms/4segments/148textbytes in6.37s. These are not human listening or arbitrary-encoder/model-quality guarantees.

### Varied 800-page acceptance

Project Gutenberg’s endpoint returned503, so a public GITenberg mirror was used. Complete ASCII War and Peace matched Git blob `250c4d9b680f9d14b26900aea0e5fa999b15806a` and SHA256 `31b5d23be25fe9ad27eca1e78f9f449ae2e17adf07ce62238a79425c53a96646`. A separately scripted, whitespace-normalized800-page derived PDF retained566320words. Expected page hashes came from original words, not extractor output. Actual isolated import validated every physical page, overall text hash, original artifact hash, storage and reopen:1.932s,1809975PDFbytes,3213053normalizedtextbytes; observed child peak RSS51052544bytes, parent16957440bytes. This is varied-text parser/storage performance, not original-edition typography, OCR, tables or whole-book AI comprehension. Generator/test recipes and provenance are retained; downloaded data was never executed.

### Actual native IPC and the critical dispatcher fix

HOME/app identifier alone was not treated as safe production-startup isolation: normal startup can touch shared hooks, Keychain and persistent WebKit stores. Instead a standalone, unique-identifier, incognito Tauri/Wry fixture used fresh owned data, minimal state/trusted HTML, actual production course handlers and a dummy loopback provider. It did NOT run normal App startup or inspect user configuration/keys/database.

Create/list/get initially worked, but synchronous `course_add_sources` aborted with “there is no reactor running” at service.rs tokio::spawn. The shared dispatcher now uses `tauri::async_runtime::spawn`, retaining cancellation/shutdown/Running-drop guards. A new plain synchronous public-job test with a real Tokio timer failed before and passed after using genuine cached Tauri—not a runtime alias or fixture-enter workaround.

The safe native rerun passed15 checks: actual native invoke, create/list/get/TXT import, rejected missing analysis consent, separate analysis authorization, rejected unapproved generation, immutable approval/upfront generation, lesson reading, saved manual progress, complete export and advancing MP4 playback (1280×720,9.54s, clock0.486s). All4 exported file sizes/SHA256 hashes matched. Five completion requests went only to the controlled loopback fixture. Scope excludes production React/menu interaction/full App bootstrap, real-model quality, native video generation and signed installed delivery.

### Final verification and support boundary

- Full frontend:355files/2927tests passed; course UI26passed; build/typecheck/semantic color+contrast passed.
- Baseline Python:61tests+12subtests passed. Separately provisioned optional environment:6real table tests+12unchanged advanced tests passed, including legacy/Office identity and zero audited network attempts. These are separate interpreter matrices, not a single combined install claim.
- Focused final Rust matrix:46passed,1opt-in decoder case ignored in that default run. Real decoder/native-ASR checks were separately enabled by the source owner; real rendering, public800-page import and narration ASR were separately executed. Nine unit cases retained all unmocked tool-policy/authorization checks. One stale fake-stock Rust bridge fixture was migrated at only its OS trust boundary, preserving all assertions.
- Native component fixture:15actual Wry/course IPC/playback checks and the synchronous-dispatch red/green passed. Provider/plan fixtures remain labeled; no paid provider, production profile or OS automation permission was used.
- All-target locked/offline app Clippy, warnings denied: passed49.25s after a test-only unnecessary-clone correction. Rust formatting/whitespace and Bash syntax passed. Source setup now creates an empty non-executable Tauri resource placeholder without replacing an existing portable runtime; two copied-project/fake-tool CLI tests prove it, with no real install/profile/network writes.
- Independent targeted security review found no verified high/medium defect in the root-stock policy, decoder, table identity and caption embedding. Subsequent native verification found the dispatcher bug; its shared one-line fix has actual native red/green plus broad regression proof.

Compact actual artifacts/harness results are preserved under `/tmp/courses-final-proof-20261118/`: open `video/export/index.html` for the generated course, inspect native results and verification JSON, and see large-document independent hashes/generator. Full reproduction recipes remain `/tmp/courses-video-real-run.sh`, `/tmp/courses-source-decode-20261118/run.py`, `/tmp/courses-large-book-run-20261118.sh`, and `/tmp/courses-final-run-20261118.sh`; they require explicitly provisioned trusted tools/models and a current Python, not hidden installs. Verified model assets/notices remain retained outside the source tree; completed evaluator environments/binaries are cleaned.

Remaining operator/release work is explicit: real selected-provider quality/billing consent, arbitrary-document/media fidelity, full production startup/OS-menu/installed-app checks, licensed optional dependency/model/codec redistribution and unsupported-platform release validation. The supported source implementation and local acceptance are complete; no release, commit, push, paid request, source-embedded code execution or unapproved runtime download is part of this finish pass. Final cleanup removed task-owned target/runtime/model copies, frontend output, evaluator workspace and course bytecode caches after preserving the1.6MiB proof folder and verified model assets/notices. Final observed available disk was4.5GiB; original checkout/cache and unknown directories were untouched. No background app/test server remains running.
