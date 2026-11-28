# Courses integration contract

Contract v1 — 2026-11-17. Normative implementation target, NOT a claim these commands or outputs already exist. Read with Plans/course-builder-execution-plan.md and COURSES_DEPENDENCIES.md §§11–14. No inference, fetching, installation or source execution was performed to prepare this contract.

## Ownership and existing seams

- BACKEND: new Rust `courses/engine*.rs`, `commands/courses.rs`; new Python `courses/{contracts,provider,analyze,generate}.py`; necessary existing worker/store edits; migration and backend tests.
- MEDIA+EXPORT: new Rust `courses/media*.rs`, `courses/export.rs`, Python `courses/media*.py`, new tests. No shared module/IPC wiring or independent database.
- UI: `src/features/courses/**` only.
- INTEGRATOR: `App.tsx`, native menu, `lib.rs`, command registration, `courses/mod.rs`, `main.rs`, shared import routing and remaining contract drift.
- Backend owns next migration: directory rechecked through V0105; V0106 is next candidate, not a reservation. Recheck immediately before creation. Persist analysis grants/jobs/manual progress in that migration only where existing tables/JSON cannot safely represent them. Media/export reuse task/assets persistence.
- Preserve `CourseStore::{create,get,list,save_plan,approve,approval,begin_task,checkpoint,complete,fail,interrupt,retry,resume}`, cost ledger and `store/assets.rs`; do not bypass immutable revisions or attempt-owned completion.
- Reuse `CourseSources::{import_file,import_url,with_docling}`, `SourceCrawl::{preview,approve,get,run}`, `ArtifactStore::{publish,open,verify}` and existing isolated FD-based extraction worker. Native audio and Python documents require different configured supervisors; shared importer routing belongs to integrator.
- Existing `TaskKind` is `text|media`, TaskStatus `running|completed|failed|interrupted`. Do not silently deserialize job lifecycle strings into TaskStatus.

## Wire conventions

Tauri command names below are exact. All commands accept a single argument `request` except `course_list` and `course_capabilities` (no arguments). `invoke(name,{request:{...}})`. DTO field names and serialized enum values are snake_case, independently of camelCase legacy AI settings. Rust commands return `Result<T,String>` consistent with existing IPC; messages are fixed/sanitized, never raw provider stderr/source text/credential URLs. IDs are opaque strings. Integer micros, byte counts and counters must be nonnegative safe integers on the JS boundary; reject overflow. Revisions are positive integers; every mutation checks expected revision atomically, not only before slow work.

Use existing serialized `Intake {baseline,goals,study_minutes,mode:concise|full,generate_videos}` (UI initializes videos false), `Budget {currency,limit_micros}`, `Course {id,title,revision,intake,plan,fingerprint,active_approval_id}`, `Approval`, `SourceRecord`, `SourceSection`, `Locator`, `CostSummary`, `CostEntry`, `Usage` without alternate field spellings. Fields denoted `T?` are explicit nullable; arrays are present, including when empty. Unknown schema fields reject at worker/write trust boundaries. Provider text is untrusted data.

```ts
type CourseRef = {course_id:string};
type RevisionRef = CourseRef & {expected_revision:number};
type ProviderDisclosure = {provider:string;model:string;destination:string;config_fingerprint:string};
type Capability = {available:boolean;reason:string|null};
type Capabilities = {documents:Capability;advanced_documents:Capability;audio_wav:Capability;media_sources?:Capability;analysis:Capability;generation?:Capability;video:Capability;export:Capability;platform:string};
type JobState = 'queued'|'running'|'cancelling'|'cancelled'|'interrupted'|'failed'|'needs_review'|'completed';
type CourseState = 'draft'|'importing'|'analyzing'|'awaiting_approval'|'generating'|'validating'|'ready'|'interrupted'|'cancelled'|'failed'|'needs_review';
type Job = {id:string;course_id:string;revision:number;approval_id:string|null;kind:'import'|'crawl'|'analysis'|'generation'|'export';state:JobState;sequence:number;stage:string;completed_items:number;total_items:number|null;tasks:TaskView[];error:string|null};
type TaskView = {key:string;attempt:number;kind:'text'|'media';state:string;error:string|null};
type ManualProgress = {revision:number;last_lesson_id:string|null;position:number;completed_lesson_ids:string[]};
type CourseDetail = {course:Course;state:CourseState;sources:SourceRecord[];jobs:Job[];costs:CostSummary;progress:ManualProgress;outputs:CourseOutput|null;blockers:string[];content_approval_bound?:boolean};
```

Current backend capability responses include `generation`; older capability responses may omit it and must remain unavailable, not fall back to analysis availability. It is a metadata-only probe of the separately configured `CCIE_COURSE_COMPILER_PYTHON`; no key, provider probe, package install, or model download is involved. Generate additionally requires a supported saved OpenAI-compatible provider. `CourseDetail.content_approval_bound` identifies whether the active immutable approval binds exact retained content.

New `Approval` records have optional `source_content_sha256`, atomically derived from every sorted `(source_id, ordinal, exact section body)` record in the revision. The field defaults to None and is omitted when absent so historical approval JSON is not rewritten. An ID-only approval cannot authorize new native writes. The explicit UI reapproval action creates a new immutable content-bound revision while preserving unchanged completed artifacts and progress as historical outputs; same-budget already-bound approval remains idempotent. Draft artifacts retain NeedsReview and do not confer course Ready status. Explicit local-operator source review is separate from generation and reading progress; it is not automated factual certification.

`ReviewTarget` is `{course_id,revision,approval_id,lesson_id,lesson_sha256,validation_sha256,source_content_sha256}`. `LessonReview` adds `{id,target,decision,note,reviewer:'local_operator',created_at}` with server UTC RFC3339 time. V0109 stores append-only audit rows; original lesson/validation/provider receipts are unchanged. Reviews are revision-specific and are not copied as approvals of new revisions; historical validation bindings are unchanged. The latest exact-binding decision controls live readiness. Needs correction revokes future complete exports and readiness, not files already exported. Complete exports include the current review provenance and an explicit local-operator—not automated truth—label. Review writes and exports share the existing operation slot; missing media and unresolved costs still prevent Ready.

`position` is a reader scroll fraction 0..1, not mastery. Only explicit user actions mark/unmark completion. Opening, playback and generation never do so. Job sequence is monotonically persisted; UI polls authoritative getters (1s while active suffices). Events are optional and cannot replace getters. A valid existing `Task` can be projected into TaskView; do not expose arbitrary checkpoint JSON as executable UI instructions.

## Exact commands

| Command | Request | Return / semantics |
|---|---|---|
| `course_capabilities` | none | `Capabilities`; inspect local availability only, no downloads/probes contacting providers |
| `course_list` | none | `Course[]` |
| `course_create` | `{title,intake:Intake}` | `Course`; no inference |
| `course_get` | `CourseRef` | `CourseDetail` |
| `course_costs_get` | `RevisionRef` | `CostEntry[]`; includes historical liabilities, rejects unsafe integers |
| `course_cost_reconcile` | `RevisionRef & {expected:CostEntry,actual_micros:number,usage:Usage,acknowledge_verified_charge:boolean,provenance:string}` | `CostEntry`; exact unknown snapshot, verified provider request identity, no active jobs, explicit verified-charge acknowledgement and nonblank single-line provenance; settlement and immutable audit insertion are atomic |
| `course_intake_save` | `RevisionRef & {title,intake:Intake}` | `Course`; new revision, invalidate affected approval, preserve history |
| `course_reanalysis_prepare` | `RevisionRef & {fingerprint:string}` | `Course`; explicitly stage an unapproved revision with the same title/intake/sources; require current approved scope, idle workspace and reconciled requests; preserve historical records; no inference consent |
| `course_add_sources` | `RevisionRef & {sources:SourceInput[]}` | `Job`; snapshot/import in runtime-owned job; per-item success/error visible, no silent omissions |
| `course_source_get` | `CourseRef & {source_id,offset:number,limit:number}` | `{source:SourceRecord,sections:SourceSection[],total:number}`; validate current/historical course ownership; offset>=0, limit 1..100 |
| `course_crawl_preview` | `RevisionRef & {root_url:string,max_pages:number}` | `Job`; job result is reviewed through getter below; protected fetch only |
| `course_crawl_get` | `CourseRef & {crawl_id:string}` | `{plan:CrawlPlan,pages:CrawlPage[]}`; retain existing exact DTOs; check course ownership |
| `course_crawl_approve` | `RevisionRef & {crawl_id:string,selected_indices:number[]}` | `CrawlPlan`; selected original unique indices only, no inference grant |
| `course_crawl_start` | `RevisionRef & {crawl_id:string}` | `Job`; reviewed finite scope; resume skips committed pages |
| `course_analysis_disclosure` | `RevisionRef` | `AnalysisDisclosure`; reads saved config privately, NO model request |
| `course_analyze_start` | `RevisionRef & {authorization:AnalysisAuthorization}` | `Job`; explicit disclosed analysis grant only |
| `course_plan_get` | `CourseRef` | `{course:Course,syllabus:Syllabus|null,analysis_complete:boolean,blockers:string[]}` |
| `course_plan_save` | `RevisionRef & {intake:Intake,syllabus:Syllabus}` | `Course`; validate full coverage/schema; new revision invalidates approval |
| `course_plan_approve` | `RevisionRef & {fingerprint:string,budget:Budget,provider_fingerprint:string,accept_unknown_pricing:boolean,pricing:PricingPolicy}` | `Approval`; exact immutable production snapshot, no generation yet |
| `course_generate_start` | `RevisionRef & {approval_id:string}` | `Job`; native text blocks and lesson drafts are generated upfront; review and selected media remain explicitly pending, not implicitly Ready; no per-open generation |
| `course_job_get` | `CourseRef & {job_id:string}` | `Job` |
| `course_job_cancel` | `CourseRef & {job_id:string}` | `Job`; signal owned process group; pending dispatch stops; submitted remote requests may charge |
| `course_job_resume` | `RevisionRef & {job_id:string}` | `Job`; current authorization required, no automatic ambiguous request resubmission |
| `course_task_retry` | `RevisionRef & {job_id:string,task_key:string,acknowledge_possible_duplicate_charge:boolean}` | `Job`; new attempt, preserve siblings; acknowledgement does NOT settle unknown ledger liability |
| `course_lesson_get` | `CourseRef & {revision:number,lesson_id:string}` | `LessonView {lesson,media,validation,review_target?,review?}`; completed artifacts verified on every read; operator-accepted native lessons project Passed with explicit review provenance, never synthetic model support; no inference |
| `course_lesson_review_save` | `{target:ReviewTarget,expected_review_id:string|null,decision:'accepted'|'needs_correction',note:string,acknowledge_source_review:boolean}` | current `LessonView`; explicit source acknowledgement, current immutable approval/content/artifact binding, no active course operation; correction requires a note; stale decisions reject, identical latest decisions are idempotent; no inference |
| `course_progress_save` | `RevisionRef & {progress:ManualProgress}` | `ManualProgress`; known lesson IDs/current revision only |
| `course_media_get` | `CourseRef & {revision:number,lesson_id:string,kind:'video'|'captions'|'transcript'}` | `{mime:string,bytes:number,data_base64:string}`; verified app-owned artifact only, bounded by existing 256MiB artifact cap; no path input |
| `course_export` | `RevisionRef & {destination:string,overwrite:boolean,allow_incomplete:boolean}` | `Job`; native-chosen directory, explicit overwrite; result getter reports destination display label and missing outputs |

`SourceInput` is tagged `{kind:'file',path:string,title:string|null,extractor:'basic'|'docling'|'audio'}` or `{kind:'url',url:string,title:string|null}`. Paths authorize input snapshot only, never worker outputs/executables/models. URL imports do not grant recursive crawling. UI uses native file/directory chooser, not arbitrary worker controls. Existing document caps/quality warnings remain authoritative. Unsupported format yields visible error, not fallback/empty success. Export/media return sizes remain bounded; no general filesystem read command.

Job result references needed by caller are `{crawl_id?:string,source_ids?:string[],export_directory_label?:string,missing_outputs?:string[]}` on Job as optional `result` (absent until published). No secrets, raw paths or unvalidated generated markup in job results.

## Source grounding and presentation

Fresh analysis summaries use the `source_roles_v1` contract and explicit semantic roles: `navigation_only`, `substantive`, `mixed`, or `uncertain`. Only substantive/mixed sections enter lesson planning. Navigation-only sections remain in whole-source coverage as intentionally excluded with a reason; an entirely navigational batch does not have to invent lessons. Identifiable teaching fragments are not excluded just because they are short, and mixed summaries describe only teaching actually present. A genuinely uncertain readable section stops analysis for review rather than becoming invented support. All analysis checkpoint names are versioned; legacy checkpoints require newly authorized analysis, not in-place reinterpretation. Historical summary JSON without roles remains readable.

Source summaries are associated by exact evidence ID, not array position. A complete, unique source-ID set can be reordered into the requested canonical order for derived analysis; missing, duplicate or foreign IDs still reject. Raw provider receipts and checkpoint references are never rewritten by that normalization.

Lesson evidence and coverage must agree before approval. The compiler still receives the complete exact approved evidence set; it cannot silently add a later chapter body to an approval based on a contents page. Reanalysis creates a new unapproved revision; approving corrected evidence is separate from generating new lessons.

Reader and derived exports number exact lesson-owned citation IDs and show readable source titles/locations. These are source-navigation links, not extracted claim-level proof. Unknown references remain unresolved. Retained quotes, code and diagram text, stored lessons, receipts, hashes and review targets are not rewritten by presentation. Only exact known generic review boilerplate is consolidated; substantive limitations/conflicts and source-quality issues remain visible.

## Canonical content JSON (schema_version = 1)

These are exact field sets, implemented as strict typed Rust/Python/TypeScript DTOs, not free-form model dictionaries. Existing Course.plan stores Syllabus only if <=256KiB; large section maps belong in verified artifacts referenced by hash. Never raise shared storage caps to accommodate whole books.

```ts
type ArtifactRef = {sha256:string;bytes:number}; // existing Artifact; content-addressed, no caller path
type Citation = {evidence_id:string;quote:string|null};
type CoverageEntry = {evidence_id:string;category:'included'|'intentionally_excluded'|'unreadable'|'unresolved';lesson_ids:string[];reason:string|null};
type PriceEstimate = {currency:string|null;estimated_micros:number|null;maximum_micros:number|null;basis:string;known:boolean};
type VideoSelection = {selected:boolean;rationale:string|null;estimated_seconds:number|null;estimate:PriceEstimate};
type LessonPlan = {id:string;title:string;objectives:string[];prerequisites:string[];study_minutes:number;evidence_ids:string[];video:VideoSelection};
type Syllabus = {schema_version:1;title:string;source_fingerprint:string;analysis_manifest:ArtifactRef;coverage:ArtifactRef;lessons:LessonPlan[];exclusions:string[];conflicts:string[];provider:ProviderDisclosure;production_estimate:PriceEstimate;prompt_version:string};
type AnalysisBatch = {schema_version:1;batch_id:string;input_evidence_ids:string[];summaries:{evidence_id:string;summary:string;issues:string[]}[];provider:ProviderDisclosure};
type AnalysisManifest = {schema_version:1;source_fingerprint:string;batches:ArtifactRef[];processed_evidence_ids:string[];coverage:ArtifactRef;complete:boolean;prompt_version:string};
type WorkedExample = {title:string;hypothetical:boolean;steps:string[];result:string;citations:Citation[]};
type StaticDiagram = {title:string;kind:'text';body:string;citations:Citation[]};
type Lesson = {schema_version:1;id:string;title:string;objectives:string[];explanation_markdown:string;worked_examples:WorkedExample[];misconceptions:string[];diagrams:StaticDiagram[];citations:Citation[];conflicts:string[];limitations:string[];provider:ProviderDisclosure;prompt_version:string};
type Validation = {state:'passed'|'needs_review'|'failed';checks:string[];issues:string[]};
type OutputAsset = {role:'lesson'|'video'|'captions'|'transcript'|'coverage'|'analysis';lesson_id:string|null;artifact:ArtifactRef;mime:string};
type MediaOutput = {schema_version:1;lesson_id:string;video:ArtifactRef;captions:ArtifactRef;transcript:ArtifactRef;duration_ms:number;width:number;height:number;voice:string;renderer_version:string;citations:Citation[]};
type CourseOutput = {schema_version:1;course_id:string;revision:number;approval_id:string;fingerprint:string;assets:OutputAsset[];validation:Validation;missing_outputs:string[]};
```

Evidence IDs are exactly existing `SourceRecord::evidence_id(ordinal)` => `<source_id>:<zero-based ordinal>`. Reuse existing tagged Locator, including actual page/slide/sheet/time fields. Resolve against approved revision source links, not any globally existing source. Quote must be exact substring of retained section text, UTF-8 bounded (<=2048 bytes); null means locator-only citation, not a fabricated quotation. Lesson evidence must be assigned by its approved LessonPlan; metadata existence alone is not support checking. Source excerpts and citation drawer display warnings (including machine transcript). No invented evidence, tables or outside facts. Enrichment is omitted until a real separately disclosed evidence-retaining acquisition implementation exists. Conflicts/unreadable sections remain visible.

Coverage is a JSON array of CoverageEntry covering every imported section exactly once (including no_text as unreadable), with valid lesson references. Included entries require >=1 lesson ID; exclusions/unreadable/unresolved require a nonempty reason. Entire all-section inventory is processed through bounded batches and hierarchical consolidation; top-k retrieval is NOT analysis. Ready cannot hide unresolved required content. Concise mode may explicitly exclude with reason, never silently drop late-book sections.

No assessment/homework/test/quiz fields or prompts are allowed. At least one fully worked example per lesson. Static text diagrams are the smallest safe initial path; no raw generated SVG/HTML/scripts. Deeper full mode additionally supplies prerequisites, misconceptions and detailed demonstrations.

## Authorization, provider transport and cost

`AnalysisDisclosure = {course_id,revision,source_fingerprint,provider:ProviderDisclosure,section_count:number,text_bytes:number,estimate:PriceEstimate,pricing:PricingPolicy|null,warnings:string[]}`.
`AnalysisAuthorization = {source_fingerprint:string,provider_fingerprint:string,budget:Budget,accept_unknown_pricing:boolean,allow_external_processing:boolean,pricing:PricingPolicy}`. Backend persists exact grant/revision/provider/source binding BEFORE any inference; an analysis grant is NOT production approval. Analysis requires a separate grant record rather than calling existing production `approve()` on an empty plan. Both stages charge the SAME course-total ledger; ceilings are not top-ups. A later production budget must account for already spent/held/unknown analysis costs.

`config_fingerprint` hashes a canonical public projection (provider/model/effective destination/task settings), NEVER a credential or credential hash. Disclosure destination is sanitized origin/path, no userinfo/query. Read existing saved config in `commands/mod.rs::read_ai_config` through a narrow parent-module helper; courses worker must not query ai_config/SQLite. Current legacy DTO serializes camelCase and has private fields: integrator/backend must explicitly project to `{provider,model,api_key,base_url}` in memory. Do not copy serialized legacy DTO expecting snake_case.

Analysis and the retained historical generator reuse `providers.langchain_factory.build_chat_model(config, model_override=None)` in the isolated course process. Active native text production uses the separate pinned compiler worker described in [course-compiler/README.md](../course-compiler/README.md), not a silent call through the historical generator. Existing factory can fall back to environment keys; course adapter must require explicit resolved saved configuration for credentialed providers and reject missing keys BEFORE invoking factory. Keyless configured local Ollama/vLLM remain valid with explicit disclosed endpoints. Do not silently switch providers/models, resolve arbitrary source-specified endpoints, inherit tracing payload logging or call model-list endpoints. Effective factory destination/normalization must match disclosure. Pass private config through inherited stdin/pipe only, never argv, disk request/checkpoint/approval/manifest/export, diagnostic repr or environment. Scrub inherited provider credential/endpoint override variables in child; source bytes cannot modify config. Clamp task output/timeout/retries on returned model; no implicit retry that escapes request reservations.

Ledger invariant: Held -> first exclusive Submitted claim -> provider call -> Known or Unknown. Replayed reservations are not permission. Null usage token counts mean unavailable, not zero. Retain actual provider usage and request ID, nullable cost. A price may be derived only from an explicitly supplied, disclosed, provenance-bearing tariff, never guessed from model name. `known=false` requires null estimate/maximum and visible unknown pricing. `accept_unknown_pricing` records disclosure only: it NEVER converts unknown cost into zero or permits unlimited/ledger-bypassing dispatch. If a nonzero-cost request cannot be conservatively reserved under the existing ledger, block dispatch with actionable pricing/budget reason. Verified local/no-provider-charge processing may record known zero monetary cost, still retain usage; do not infer free from localhost alone. After submitted usage/cost cannot be established, mark Unknown and block further billable dispatch. Duplicate-charge acknowledgement alone cannot clear Unknown; missing provider reconciliation/manual audited liability resolution remains a blocker, not an implementation shortcut. Preserve late actual costs even above hold/ceiling; new explicit approval acknowledges overruns per existing rules.

## Orchestration/media/export seams

Backend exposes Rust internal `CourseEngine` with command-equivalent methods; command wrappers own Tauri State, engine owns runtime/cancellation registry. One runtime-owned course job slot; no course production on sequential shared sidecar NDJSON loop. Persist jobs/checkpoints before spawn, never hold DB lock during process/network/filesystem verification. Worker output validates protocol/job/task/attempt and strict bounded schemas; generation results enter existing ArtifactStore and complete_with_assets path atomically. Extend existing protocol deliberately; do not pretend current extraction-only Completed/Error enum already supports usage messages. Analysis/grant persistence must exist before worker rollout.

MEDIA+EXPORT implements these Rust internal free-function seams (or exact-signature methods delegated by wrappers), using existing types and `anyhow::Result`:

- `media::validate_selection(intake: &Intake, syllabus: &Syllabus) -> Result<()>` — off prohibits selected entries; on-selected requires rationale; zero selected valid.
- `media::required_roles(selected: bool) -> Vec<&'static str>` — selected => video/captions/transcript; otherwise empty, no process launch.
- `media::validate_output(assets: &ArtifactStore, output: &MediaOutput) -> Result<()>` — verify hashes/files and actual media envelope/duration, not extensions only.
- `export::export_course(assets: &ArtifactStore, output: &CourseOutput, lessons: &[Lesson], media: &[MediaOutput], destination: &std::path::Path, overwrite: bool, allow_incomplete: bool) -> Result<ExportResult>` with `ExportResult {directory_label:String,missing_outputs:Vec<String>}`. Integrator runs blocking filesystem export outside async executor and verifies all referenced owned course artifacts before calling. Function revalidates output completeness/hash and never trusts arbitrary paths in content.

Media generation adapter is capability-gated: only trusted, locally available licensed renderer/TTS may implement it; no new dependency or production adoption of evaluated FFmpeg/Kokoro is authorized here. The macOS adapter now accepts operator-only `CCIE_COURSE_MEDIA_CONFIG` (exact setup/limits in COURSES_DEPENDENCIES.md §17), never source/model/IPC executable paths. Metadata-only capability is true only with isolated Python and hash-verified explicitly acknowledged local tools/font; missing/invalid configuration stays false. An approved fixed silent encode proves actual codec/font usability before TTS, and full decode plus Rust artifact/envelope checks precede publication; unavailable tools or failed stages never produce placeholder success. Keep video toggle visible with honest availability reason. Every capability/TTS/conversion/render/mux/decode dispatch obtains a fresh identity/sequence-bound Rust authorization checking active immutable approval, opt-in/selection, attempt, provider and tool/config fingerprint. Stop pending media on superseding off approval or cancel; retain completed history, checkpoints and outstanding charges. All required selected roles gate ready. New-encode/voice/native-playback acceptance still requires actual operator-configured tools and is not inferred from boundary mocks or retained fixtures.

Exports stage beside destination, escape all prose/attributes, use trusted HTML template and escaped Markdown (raw HTML never evaluated), strict local relative links/media, no runtime network/CDN/Tauri/scripts. Reject traversal/symlink destinations and existing target without overwrite; never recursively delete arbitrary non-course directories. Include index/navigation, Markdown lessons, exact citation attribution/excerpts/locators, local video/VTT/transcripts, output manifest and missing-output notice when explicitly allowed. Do not export originals by default. Offline open must work without app/server. No generated commands/macros executed. For offline file-origin playback, the verified <=128KiB VTT is also embedded as a percent-encoded data URL; the standalone captions file remains exported. CSP permits data only for media, with scripts/connect/default resources still denied.

## November 18 source/media integration addendum

`media_sources` reports configured MP3/self-contained MP4/AAC audio-track support; it is optional in frontend types for older capability responses. File `extractor:'audio'` accepts WAV/MP3/MP4, never arbitrary codecs/playlists; MP4 evidence is explicitly transcript-only/Partial. Direct public media URLs reuse the same protected fetch and optional native ASR/decoder. Decoder configuration is operator-only `CCIE_COURSE_SOURCE_DECODER_CONFIG={"ffmpeg":{"path":"<absolute trusted path>","sha256":"<verified lowercase digest>"}}`, or the configured licensed video encoder. Original source and decoded WAV hashes are separate and bound into extraction provenance. External drefs/ES URLs, unsupported formats and over-duration decoded timelines reject before publication. Source decoding is not teaching-video generation and never grants narration/render dispatch.

Verified optional TableFormer PDF structure uses exact `docling-2.150.1-tables-v2:2a7d6c924b3cd12fb99a09280ca9c33a89c5d60b93253617d2e088c1a40374d9` identity; legacy PDF/Office retain their prior identity. Both table assets are pinned; incomplete/corrupt/shadow bundles fail rather than synthesize missing cells. Complete inferred structure is not semantic truth certification.

Only fixed `/usr/bin/say` and `/usr/bin/afconvert` execute at their system paths after anchored root-only ownership/permissions/ACL/hash verification. FFmpeg/font remain private verified copies. This is an explicit platform policy, not a failure fallback or a general exception for original user paths. Runtime job dispatch uses Tauri's owned async runtime, including synchronous IPC callers; no ambient Tokio reactor is assumed.

## Pricing and coverage implementation addendum

`PricingPolicy` is strict tagged `{kind:'metered',currency:string,input_micros_per_million:number,output_micros_per_million:number,provenance:string}` or `{kind:'no_provider_charge',currency:string,provenance:string,acknowledged:boolean}`. Rates are explicit user-supplied nonnegative safe integers, not model-name guesses. The latter requires explicit acknowledgement, never inferred from endpoint location. AnalysisDisclosure adds `pricing:PricingPolicy|null`; AnalysisAuthorization and course_plan_approve requests add required `pricing:PricingPolicy`. Public provider fingerprint remains distinct from pricing authorization. Every request reserves conservatively before exclusive submission; missing actual usage for metered requests remains Unknown. User-supplied tariffs are estimates, not provider hard caps.

`course_coverage_get` accepts `{course_id,revision,offset,limit}` and returns `{entries:CoverageEntry[],total:number}`; limits 1..100, nonnegative offset, exact course/revision artifact ownership checked before reading.

## Readiness and honest acceptance

Ready is computed for active approved revision only: exact source/plan/provider fingerprints, complete all-section analysis/coverage, every approved lesson valid and verified, required selected media valid, no unresolved required validation, no missing artifacts or ambiguous required task. Older outputs remain inspectable but cannot make new revision ready. Opening a lesson does no work. Budget-only compatible revisions may reuse verified outputs through existing bindings; do not rewrite approval history.

UI uses existing `react-markdown` with `skipHtml`, explicit safe link handlers, no raw-HTML plugins, no remote images/iframes. Native menu `Learning…` emits `menu:open-learning`; App mounts CoursesWorkspace independent of terminal focus. Integrator verifies exact menu event end-to-end; browser-only mocks are not native wiring proof. No new keyboard shortcut required.

Current proven source capabilities include BASIC documents, optional OCR/Office/table structure, bounded WAV/MP3/self-contained MP4 audio transcripts, and protected direct media URLs. A complete varied public-domain text passed all800 derived page hashes; newly rendered stock-Samantha H264/AAC video/captions/export played offline, and a safe standalone incognito Wry harness passed15 native course IPC/playback checks. Providers/analysis plans in those acceptance tests are controlled fixtures, not real-model quality or billing proof. The native harness uses fixture HTML/minimal state, not the full production App bootstrap/OS menus. Universal codecs/site-player extraction, perfect OCR/table semantics, paid-provider acceptance, full production/installed startup, optional model/tool distribution and unsupported platform/release validation remain separate gates. Unsupported capabilities stay disabled with reasons. Do not make paid/enrichment calls merely to satisfy acceptance without authorization.
