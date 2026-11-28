# Learning / Courses

Learning builds a reviewed syllabus and upfront-generated lessons from retained sources. It offers explanations, worked examples, citations and manual reading progress—not learner quizzes, tests or homework.

## Getting started

Use the `feat/course-builder` worktree. Run the repository’s normal `./setup.sh` there before a source launch; another checkout’s environment is not used automatically. Python/model/bundle resources and installed delivery have separate setup/acceptance gates in [COURSES_DEPENDENCIES.md](COURSES_DEPENDENCIES.md). After building/running this worktree, choose **Tools → Learning…**. An already-installed application does not acquire these changes automatically. No active terminal is required.

1. Select **New course**. Enter starting knowledge, study goals, study time and concise/full depth. **Generate videos starts off.**
2. In **Sources**, select local files, import a public page, or preview a documentation crawl. Review warnings and the finite crawl URL selection before approving it.
3. In **Outline**, review the saved AI provider/model/destination and separately authorize whole-source analysis. Configure the provider in the app’s existing AI settings first.
4. Inspect/edit the syllabus, all-section coverage, exclusions, conflicts and selected-video rationales. Save edits as a new revision.
5. Select **Approve syllabus & generate**, or **Generate course** if that exact scope is already approved. Output is generated upfront, not when opened. Missing required lessons/media prevent readiness.
6. Use the course’s work-status/recovery controls for cancellation and recovery, and **Course** for lessons, source locations, media and explicit manual completion.

Concise mode targets essentials; full mode requests deeper explanations, prerequisites and misconceptions. Study time is a planning preference, not a measured completion-time guarantee. Unavailable capabilities show their reason; the feature does not silently install or substitute tools.

## Native generation setup and review status

Text generation now uses the separately installed, pinned optional native compiler;
normal sidecar setup does not install it. Follow [course-compiler setup](../course-compiler/README.md)
and configure `CCIE_COURSE_COMPILER_PYTHON` before starting the app. No temporary
prototype path is a default, and there is no silent legacy-writer fallback.
Analysis and historical lesson reading do not require this compiler. The initial
native provider path requires a saved OpenAI-compatible `vllm`, `openai`, or
`nvidia` configuration; an unsupported provider is not changed automatically.

New production approvals bind every retained section record, not only source IDs.
An older approval remains readable. Its explicit **Reapprove as a new source-bound
revision** action creates a new immutable approval/revision; it does not rewrite
the original. Unchanged completed artifacts and reading progress are preserved as
historical outputs, not re-certified by the native compiler.

Each generated native lesson is an **unverified draft / Needs review**. All of its
assigned source text is delivered to each writing block; oversized assignments
fail rather than being silently truncated or reduced to top-k excerpts. The
reader opens drafts at an associated source-review warning. Manual reading
completion does not approve factual content. Independent lessons can continue
while completed drafts await review, but technical, source-integrity, provider,
and accounting failures still stop work. In the reader, open the retained source
citations and compare the claims, worked demonstration and cautions. Then explicitly
acknowledge source comparison and choose **Accept as reviewed** or **Needs correction**
(with a required correction note). Review is available after the active course
operation finishes. It records a local-operator decision, not automated factual
certification. Reading completion remains separate.

Decisions are append-only and bind this exact lesson, validation, full source
content, approval and revision. A new revision requires fresh review; old approvals
and historical Passed bindings are unchanged. The latest decision controls current
readiness: a later correction revokes Ready and future complete export until reviewed
again, but does not alter already exported files. When every required lesson is
reviewed and all other artifacts and accounting are satisfied, the course can become
Ready. Selected media remains pending unless its required files exist. Complete
exports label operator-reviewed lessons and include their review provenance.

## Source grounding and rebuilding an outline

Analysis accounts for every retained section, but contents pages, indexes, running headers/footers and other non-teaching metadata are not standalone lessons. They remain visible as reasoned exclusions in coverage. Substantive and mixed sections supply teaching evidence; a short identifiable teaching fragment can remain included with its limitations. Genuinely unclassifiable readable content stops analysis instead of becoming guessed support. Complete coverage is not a guarantee that every generated claim is true.

For an already approved course, open **Outline → Provider and analysis settings → Rebuild outline**. This explicitly stages an unapproved revision with the same title, preferences and retained sources, preserving historical paid outputs. It does not run inference. Review and authorize analysis again, inspect the corrected coverage/outline, then approve production separately. Old approval/checkpoint records are never rewritten to pretend they authorized new evidence.

The reader keeps one concise draft-review status visible. Known generic technical warnings are expandable, while genuine limitations, source conflicts and source-quality issues remain visible. Inline **Source 1** links open owned retained evidence with readable titles and locations; they do not certify individual claims. Unknown references stay visibly unresolved. Presentation does not rewrite source quotations, code, diagrams or stored lesson artifacts.

## Supported input boundaries

| Input | Current implementation |
|---|---|
| Digital PDF | Physical-page evidence; bounded parsing |
| Scanned PDF | Optional Docling OCR and verified model setup required |
| TXT / Markdown | UTF-8 without NUL bytes; retained line locations |
| DOCX / PPTX / XLSX | Optional Docling; supported OOXML only, no macros/code/formula execution |
| Public HTTP(S) page | Retained snapshot and heading/block locations; no authenticated sites |
| Documentation crawl | Reviewed one-level set, up to 50 pages; same-origin/path and robots restrictions |
| Local WAV | English PCM16, mono, 16 kHz, at most ten minutes; verified Whisper base.en model |
| MP3 / self-contained MP4 | Trusted FFmpeg plus Whisper; bounded English audio-track transcripts, not visual interpretation |
| Direct public media URL | Same protected public fetch and supported container/decoder limits; no website player scraping |

Ceilings include 256 MiB original files, 2,000 PDF pages, 10,000 sections and 16 MiB extracted text; format-specific limits may be lower. Crawls allow at most 8 MiB per page and 32 MiB conservatively accounted response bodies across attempts—not network-wire bandwidth.

Legacy DOC/PPT/XLS, website video extraction, authenticated/DRM/paywall access and universal codecs are unsupported. MP4 imports read the supported audio track only; encrypted/external-reference containers and media beyond the decoded timeline limit reject rather than truncate. PDF tables use optional verified TableFormer assets; legacy model bundles still warn instead of fabricating structure. Machine-inferred cells, spans, OCR and transcripts can be wrong—inspect source evidence. A varied 800-page derived public-domain text fixture passed every page hash; this is not original-edition/OCR/model-quality acceptance. Native Windows ownership, installed delivery and release-platform gates remain separate. See [dependency evidence](COURSES_DEPENDENCIES.md) for exact setup and tested limits.

### Optional local source backends

For OCR/Office/table support in a source environment, install the already-pinned optional code with `uv sync --project sidecar --frozen --extra dev --extra courses` after normal setup. The default environment stays lighter; this command does not install model weights, voices or FFmpeg. Optional portable-release bundling and platform validation remain separate from source setup.

Set operator environment before launching the app; nothing reads executable/model paths from an imported document:

- `CCIE_COURSE_WHISPER_MODEL`: absolute path to the verified `ggml-base.en.bin` for English transcription.
- `CCIE_COURSE_DOCLING_MODELS`: verified Docling model root for the native workspace. The isolated worker receives its separate internal `CCIE_COURSE_DOCLING_MODEL_DIR` capability. Add the complete pinned TableFormer pack to enable PDF table structure; incomplete/corrupt packs fail closed.
- `CCIE_COURSE_SOURCE_DECODER_CONFIG`: exact JSON `{"ffmpeg":{"path":"/absolute/trusted/ffmpeg","sha256":"<verified-lowercase-sha256>"}}` for media sources. A valid configured video toolchain can also supply the encoder. No automatic decoder download or source-controlled executable selection occurs; use only tools you are licensed to run.

WAV-only transcription does not require FFmpeg. Source-media decoding/transcription is independent of the **Generate videos** toggle; it never grants or dispatches teaching-video narration/rendering.

## Spending and unknown charges

Analysis and production are **separate authorizations**. Import/review does not authorize inference. Changes to source/plan/provider scope require renewed review.

Choose an explicit pricing policy—there is no silent free default:

- **Metered:** supply rates and provenance. Rates are integer currency micros per million tokens: `1,000,000` micros equals one currency unit. A rate of `2,000,000` means two currency units per million tokens; this is an example, not a provider tariff.
- **No provider charge:** use only after verifying that exact configuration. A local hostname or missing price is not proof.

Ceilings are cumulative course-total amounts, including analysis and historical charges—not top-ups. Unknown price/usage is not zero. Estimates cannot guarantee a provider-side hard cap; submitted work may charge after cancellation. Actual overruns remain recorded and require renewed approval.

Under **Spending and budget → Review individual charges**, an operator can reconcile an unknown request after stopping active jobs and verifying actual amount, provider request identity, usage and nonsecret provenance against the provider record. Zero still requires verification; blank tokens mean unknown usage. The exact ledger snapshot is checked and settlement/audit insertion are atomic. This is separate from duplicate-charge retry acknowledgement. If the charge cannot be verified, it remains blocking—do not guess an amount or invent an ID.

## Recovery and drafts

- Verified completed outputs survive interruption; cancellation stops pending dispatch, not incurred charges.
- Resume supported analysis/crawl/generation jobs. Failed production tasks may require an explicitly acknowledged individual retry.
- Reselect source inputs for interrupted imports and the destination for interrupted exports. Completed imports are retained.
- Unsaved syllabus edits survive tabs and incoming saved revisions. Save or explicitly discard before closing/switching courses. Failed syllabus reads have a Retry action.
- Opening lessons/playback does not generate lessons or mark them complete.

## Optional videos

Every selected video needs a rationale; videos on with no selections is valid. Off initiates no narration/render dispatch. Selected video, captions and transcript must all validate before readiness. The native draft-generation phase does not render new media; selected media stays visibly pending until source review and its production integration are complete. Existing saved media remains readable. The renderer setup below describes the existing local renderer, not a claim that native drafts automatically dispatch it.

The current renderer targets macOS stock English Samantha and fixed plain-text slides with scene-aligned captions. It requires explicitly trusted operator tool paths/hashes and license acknowledgement via `CCIE_COURSE_MEDIA_CONFIG`; follow the media setup section in [COURSES_DEPENDENCIES.md](COURSES_DEPENDENCIES.md). The application does not automatically install or bundle FFmpeg, fonts or voices. Only fixed, root-owned `/usr/bin/say` and `/usr/bin/afconvert` execute at their protected system paths; user-supplied encoder/font bytes remain privately snapshot-bound. Do not relax integrity checks or configure untrusted tools.

Rust authorizes tool-stage dispatch against current approval/selection; superseding scope stops pending work. Independent checkpoints avoid repeating verified stages. A fresh narrated H264/AAC video, real stock speech tools, encoder, captions, transcript, export and read-only replay passed local evaluation; the actual offline export played with captions in Chrome, and offline Whisper recognized the narration. This does not certify human listening quality, real-model course quality, arbitrary encoder builds or installed WKWebView delivery.

## Export and factual limits

In **Read**, select an export parent folder. A course/revision subfolder contains escaped static HTML, Markdown, citations and local approved media/captions/transcripts. Overwrite and incomplete export require explicit consent; missing outputs are identified. Replaced course folders are preserved as backups rather than recursively deleting unrelated files. Original copyrighted sources are not exported by default.

Open exported `index.html` offline—no app, CDN or hosted runtime is needed. Verified captions are embedded as bounded VTT data URLs for file-origin playback; standalone `.vtt` files remain available to external players. Imported/generated commands, macros, HTML and render code are not executed as course content.

Citations and complete source delivery identify evidence, not certified truth. Generated drafts can still contain unsupported or overbroad claims; these must be corrected during explicit source review rather than accepted as verified. Review conflicts, limitations and important claims yourself. Deterministic-provider acceptance is distinct from real-provider quality/billing, native application, large-source and release-platform acceptance.
