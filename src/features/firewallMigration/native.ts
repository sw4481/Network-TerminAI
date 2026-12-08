import { sealedInvoke } from './sealedInvoke';
import { decodeSourceExcerpt, type SourceExcerptRequest } from './sourceEvidence';
import { decodeIssueAdvice, decodeIssuesReport, type IssuesReportView } from './issuesReport';
import { decodeSourceRows, SOURCE_TABLES, type SourceRowsQuery } from './sourceRows';
import { REQUIREMENT_CODES } from './RequirementsReviewPanel';
import type { MigrationOperation } from './sealedInvoke';
import type { MigrationFeature } from './AssessmentReviewPanel';
import type { MigrationReviewWorkspaceProps } from './MigrationReviewWorkspace';
import type { SourceQuestionBinding, SourceQuestionProposal } from './SourceQuestionsPanel';

export type JobIdentity = Readonly<{ projectId: string; jobId: string; attempt: number; generation: number }>;
export type SourceContext = Readonly<{ kind: 'global' | 'vdom'; vdom: string | null }>;
export type ImportReceipt = Readonly<{ projectId: string; snapshotId: string; sourceSha256: string; sourceByteLength: number }>;
export type SavedAnalysis = Readonly<{ identity: JobIdentity; completedAt: number }>;
export type SavedProject = ImportReceipt & Readonly<{ envelopeId: string; lastJob?: JobIdentity; analyses?: readonly SavedAnalysis[]; analysesTruncated?: boolean }>;
export type Vault = Readonly<{ id: string; name: string; unlocked: boolean }>;
export type Capabilities = Readonly<{ supported: boolean; platform: string; sourceAssessmentOnly: true; targetWritesEnabled: false; sourceRows?: boolean }>;
export const DIAGNOSTIC_MESSAGES = {
  FW_DIAG_WORKER_INVALID_PROTOCOL: 'The assessment worker could not read the job protocol.',
  FW_DIAG_WORKER_SOURCE_HASH_MISMATCH: 'The source integrity check did not match the imported snapshot.',
  FW_DIAG_WORKER_INPUTS_HASH_MISMATCH: 'The assessment input integrity check did not match.',
  FW_DIAG_WORKER_INVALID_SOURCE: 'The assessment worker could not validate the imported source.',
  FW_DIAG_WORKER_INVALID_ANALYSIS_INPUTS: 'The assessment worker could not validate its inputs or generated assessment.',
  FW_DIAG_WORKER_ANALYSIS_FAILED: 'The assessment worker could not complete the analysis.',
  FW_DIAG_WORKER_OUTPUT_LIMIT: 'The assessment worker exceeded its output limit.',
  FW_DIAG_METADATA: 'The job metadata could not be validated or saved.',
  FW_DIAG_BINDING: 'The assessment could not be bound to the selected source and inputs.',
  FW_DIAG_BODY_VALIDATION: 'The generated assessment did not pass validation.',
  FW_DIAG_PUBLICATION: 'The assessment result could not be published.',
  FW_DIAG_TIMEOUT: 'The assessment job exceeded its time limit.',
  FW_DIAG_TRANSPORT: 'Communication with the assessment worker failed.',
  FW_DIAG_STARTUP: 'The assessment worker could not start correctly.',
  FW_DIAG_PROTOCOL: 'The assessment worker returned an invalid protocol response.',
  FW_DIAG_EXIT: 'The assessment worker exited before completing the job.',
  FW_DIAG_SPAWN: 'The assessment worker process could not be started.',
  FW_DIAG_REPAIR: 'The assessment job requires native reconciliation before more work can start.',
  FW_DIAG_LOCKED: 'The assessment vault was locked.',
  FW_DIAG_UNSUPPORTED: 'This assessment operation is not supported.',
  FW_DIAG_CANCELLED: 'The assessment job was cancelled.',
  FW_DIAG_CLEANUP: 'The assessment job cleanup could not be confirmed.',
} as const;
export type DiagnosticCode = keyof typeof DIAGNOSTIC_MESSAGES;
export const DIAGNOSTIC_STAGES = ['source', 'inputs', 'worker', 'output_validation', 'publication', 'metadata', 'runtime'] as const;
export type DiagnosticStage = typeof DIAGNOSTIC_STAGES[number];
export type JobStatus = Readonly<{ identity: JobIdentity; state: 'running' | 'publishing' | 'finished' | 'failed' | 'interrupted' | 'cancelled'; owned: boolean; cancellationRequested: boolean; resultAvailable: boolean; vaultUnlocked: boolean; diagnosticCode?: DiagnosticCode | null; diagnosticStage?: DiagnosticStage | null }>;
export function migrationFailureReason(status: JobStatus): string {
  return status.diagnosticCode && Object.prototype.hasOwnProperty.call(DIAGNOSTIC_MESSAGES,status.diagnosticCode)
    ? DIAGNOSTIC_MESSAGES[status.diagnosticCode] : 'This run did not record a failure reason.';
}
export type DiscoveryView = Readonly<{ kind: 'discovery'; contexts: readonly ({ kind: 'global' } | { kind: 'vdom'; vdom: string })[]; requiresContextBinding: boolean; sourceMetadata: { version: string | null; build: string | null; completeness: 'unknown'; compactVersionToken?: string | null } }>;
export type AssessmentView = Pick<MigrationReviewWorkspaceProps, 'assessmentView' | 'questionsView'> & Required<Pick<MigrationReviewWorkspaceProps, 'requirementsView'>> & Readonly<{ issuesView?: IssuesReportView }>;
export type Review = { kind: 'discovery'; view: DiscoveryView } | { kind: 'assessment'; view: AssessmentView };
export const FEATURES: readonly MigrationFeature[] = ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'nat', 'identity', 'inspection'];

export class MigrationNativeError extends Error {
  constructor(readonly code = 'FW_MIGRATION_INVALID_RESPONSE') { super('Source assessment is unavailable.'); this.name = 'MigrationNativeError'; }
}
export function isMigrationLocked(error: unknown): boolean {
  return error instanceof MigrationNativeError && (error.code === 'FW_MIGRATION_LOCKED' || error.code === 'FW_MIGRATION_VAULT_LOCKED');
}
export function migrationErrorMessage(error: unknown): string {
  const code = error instanceof MigrationNativeError ? error.code : '';
  if (isMigrationLocked(error)) return 'Vault locked. Unlock it in Vault settings, then refresh.';
  if (code === 'FW_MIGRATION_BUSY') return 'A source assessment is already active. Refresh its status.';
  if (code === 'FW_MIGRATION_RECONCILIATION_REQUIRED') return 'Previous work has unknown liveness and requires reconciliation before starting another job; cleanup is unconfirmed.';
  if (code === 'FW_MIGRATION_PREVIEW_UNAVAILABLE') return 'Source preview is unavailable. The imported receipt is retained.';
  if (code === 'FW_MIGRATION_CRYPTO_UNAVAILABLE') return 'Secure source assessment requires WebCrypto.';
  return 'Source assessment is unavailable. Refresh or try again.';
}
export const sameIdentity = (a: JobIdentity, b: JobIdentity) => a.projectId === b.projectId && a.jobId === b.jobId && a.attempt === b.attempt && a.generation === b.generation;
export const sameBinding = (a: SourceQuestionBinding, b: SourceQuestionBinding) => a.sourceSha256 === b.sourceSha256 && a.contextKey === b.contextKey && a.assessmentDigest === b.assessmentDigest;
const bad = (): never => { throw new MigrationNativeError(); };
const object = (v: unknown): Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, unknown> : bad();
function pick<T extends object, K extends keyof T>(value: T, keys: readonly K[]): Pick<T, K> {
  return Object.fromEntries(keys.map(key => [key, value[key]])) as Pick<T, K>;
}
const text = (v: unknown): string => typeof v === 'string' && v.length > 0 ? v : bad();
const nullableText = (v: unknown) => v === null || typeof v === 'string';
const bool = (v: unknown): boolean => typeof v === 'boolean' ? v : bad();
const integer = (v: unknown): number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 ? v : bad();
const array = (v: unknown): unknown[] => Array.isArray(v) ? v : bad();
const strings = (v: unknown) => array(v).forEach(text);
const features = (v: unknown): readonly MigrationFeature[] => {
  const values = array(v); if (new Set(values).size !== values.length || values.some(f => !FEATURES.includes(f as MigrationFeature))) bad();
  return values as MigrationFeature[];
};
function identity(v: unknown): JobIdentity {
  const r = object(v); return { projectId: text(r.projectId), jobId: text(r.jobId), attempt: integer(r.attempt), generation: integer(r.generation) };
}
function binding(v: unknown): SourceQuestionBinding {
  const r = object(v); return { sourceSha256: text(r.sourceSha256), contextKey: text(r.contextKey), assessmentDigest: text(r.assessmentDigest) };
}
function receipt(v: unknown): ImportReceipt {
  const r = object(v); return { projectId: text(r.projectId), snapshotId: text(r.snapshotId), sourceSha256: text(r.sourceSha256), sourceByteLength: integer(r.sourceByteLength) };
}
function context(v: SourceContext): SourceContext {
  if (v.kind === 'global' && v.vdom === null) return { kind: 'global', vdom: null };
  if (v.kind === 'vdom') return { kind: 'vdom', vdom: text(v.vdom) };
  return bad();
}
async function call<T>(op: MigrationOperation, payload: unknown, validate: (value: unknown) => T): Promise<T> {
  try { return validate(await sealedInvoke<unknown>(op, payload)); }
  catch (error) {
    if (error instanceof MigrationNativeError) throw error;
    // Only owned codes cross into React, never a raw native message, data or cause.
    const code = error instanceof Error && 'code' in error && typeof error.code === 'string' && /^FW_MIGRATION_[A-Z_]{1,48}$/.test(error.code) ? error.code : undefined;
    throw new MigrationNativeError(code);
  }
}
function checkedIdentity(v: unknown, expected: JobIdentity) {
  const actual = identity(v); if (!sameIdentity(actual, expected)) bad(); return actual;
}
function review(v: unknown): Review {
  const r = object(v), view = object(r.view);
  if (r.kind === 'discovery') {
    if (view.kind !== 'discovery') bad();
    array(view.contexts).forEach(value => { const c = object(value); if (c.kind !== 'global' && !(c.kind === 'vdom' && typeof c.vdom === 'string' && c.vdom.length)) bad(); });
    bool(view.requiresContextBinding);
    const m = object(view.sourceMetadata);
    if (!nullableText(m.version) || !nullableText(m.build) || m.completeness !== 'unknown' || (m.compactVersionToken !== undefined && !nullableText(m.compactVersionToken))) bad();
  } else if (r.kind === 'assessment') {
    const a = object(view.assessmentView), q = object(view.questionsView), req = object(view.requirementsView);
    features(a.selected); features(a.approvedDependencies); features(a.excluded); strings(a.blockers); strings(a.questions);
    Object.entries(object(a.discovered)).forEach(([key, count]) => { if (![...FEATURES, 'schedules'].includes(key) || (count !== null && integer(count) !== count)) bad(); });
    array(a.dependencies).forEach(value => { const d = object(value); features([d.dependent]); features([d.required]); text(d.reason); });
    const b = binding(q.binding); if (!sameBinding(b, binding(req.binding))) bad();
    const ids = new Set<string>();
    array(q.questions).forEach(value => {
      const item = object(value), id = text(item.id); if (ids.has(id)) bad(); ids.add(id);
      if (!['nat', 'identity', 'inspection'].includes(text(item.component)) || !['enum-choice', 'relationship', 'ambiguous'].includes(text(item.kind))) bad();
      text(item.title); text(item.reason); strings(item.choices); bool(item.requiresReimport); bool(item.answered);
      if (item.displayAnswer !== undefined && typeof item.displayAnswer !== 'string') bad();
    });
    const compact = Object.prototype.hasOwnProperty.call(req, 'totalOccurrences');
    const total = compact ? integer(req.totalOccurrences) : undefined;
    const requirements = array(req.requirements), groupIds = new Set<string>(), groupKeys = new Set<string>();
    if (requirements.length > 4096 || (total !== undefined && total > 6000000) || array(q.questions).length > 1024) bad();
    let occurrences = 0;
    requirements.forEach(value => {
      const item = object(value), id = text(item.id); text(item.label);
      if (!['identity', 'inspection'].includes(text(item.component)) || !['identity', 'inspection', 'file_malware', 'intrusion', 'application', 'url_dns', 'tls', 'profile_group'].includes(text(item.family)) || item.status !== 'UNVERIFIED') bad();
      if (compact) {
        const count = integer(item.occurrenceCount);
        if (count === 0 || !REQUIREMENT_CODES.includes(item.requirementCode as typeof REQUIREMENT_CODES[number]) || !/^rg_[0-9a-f]{64}$/.test(id)) bad();
        const key = JSON.stringify([item.component, item.family, item.requirementCode, item.label]);
        if (groupIds.has(id) || groupKeys.has(key)) bad();
        groupIds.add(id); groupKeys.add(key); occurrences += count;
        if (!Number.isSafeInteger(occurrences) || occurrences > 6000000) bad();
      } else if (Object.prototype.hasOwnProperty.call(item, 'occurrenceCount') || Object.prototype.hasOwnProperty.call(item, 'requirementCode')) bad();
    });
    if (compact && occurrences !== total) bad();
  } else bad();
  // Project only known presentation fields, including nested rows. A backend
  // accidentally adding raw inputs must not silently put them in React props.
  if (r.kind === 'discovery') {
    const d = view as DiscoveryView;
    return { kind: 'discovery', view: {
      kind: 'discovery', requiresContextBinding: d.requiresContextBinding,
      contexts: d.contexts.map(c => c.kind === 'global' ? { kind: 'global' } : pick(c, ['kind', 'vdom'])),
      sourceMetadata: pick(d.sourceMetadata, ['version', 'build', 'completeness', 'compactVersionToken']),
    } };
  }
  const validated = view as AssessmentView;
  const a = validated.assessmentView, q = validated.questionsView, req = validated.requirementsView;
  return { kind: 'assessment', view: {
    assessmentView: { ...pick(a, ['selected', 'approvedDependencies', 'excluded', 'blockers', 'questions']),
      discovered: { ...a.discovered }, dependencies: a.dependencies.map(d => pick(d, ['dependent', 'required', 'reason'])) },
    questionsView: { binding: binding(q.binding), questions: q.questions.map(item => pick(item, ['id', 'component', 'title', 'reason', 'kind', 'choices', 'requiresReimport', 'answered', 'displayAnswer'])) },
    ...(view.issuesView !== undefined ? { issuesView: decodeIssuesReport(view.issuesView, binding(q.binding)) } : {}),
    requirementsView: { binding: binding(req.binding),
      ...(req.totalOccurrences !== undefined ? { totalOccurrences: req.totalOccurrences } : {}),
      requirements: req.requirements.map(item => ({ ...pick(item, ['id', 'component', 'family', 'label', 'status']),
        ...(req.totalOccurrences !== undefined ? pick(item, ['requirementCode', 'occurrenceCount']) : {}) })) },
  } };
}

export const migrationNative = {
  capabilities: () => call('capabilities', {}, v => {
    const r = object(v); if (r.sourceAssessmentOnly !== true || r.targetWritesEnabled !== false) bad();
    return { supported: bool(r.supported), platform: text(r.platform), sourceAssessmentOnly: true, targetWritesEnabled: false, ...(r.sourceRows !== undefined ? { sourceRows: bool(r.sourceRows) } : {}) } as Capabilities;
  }),
  vaults: () => call('vaults', {}, v => array(object(v).vaults).map(value => { const r = object(value); return { id: text(r.id), name: text(r.name), unlocked: bool(r.unlocked) }; })),
  chooseImport: (envelopeId: string) => call('choose_import', { envelopeId: text(envelopeId) }, v => {
    const r = object(v); return bool(r.dismissed) ? { dismissed: true as const } : { dismissed: false as const, ...receipt(r) };
  }),
  listProjects: () => call('list_projects', {}, v => {
    const document = object(v);
    const projects: SavedProject[] = array(document.projects).map(value => {
      const r = object(value), p = { ...receipt(r), envelopeId: text(r.envelopeId) };
      const lastJob = r.lastJob === undefined ? undefined : identity(r.lastJob);
      if (lastJob && lastJob.projectId !== p.projectId) bad();
      return { ...p, ...(lastJob ? { lastJob } : {}) };
    });
    if (document.analyses === undefined) { if (document.analysesTruncated !== undefined) bad(); return projects; }
    const truncated = bool(document.analysesTruncated), records = array(document.analyses);
    if (records.length > 1000) bad();
    const seen = new Set<string>();
    const history = records.map(value => {
      const r = object(value), id = identity(r.identity), snapshotId = text(r.snapshotId), completedAt = integer(r.completedAt);
      const key = JSON.stringify([id.projectId, id.jobId, id.attempt, id.generation]);
      if (id.attempt < 1 || id.attempt > 2_147_483_647 || id.generation !== id.attempt || completedAt > 8_640_000_000_000 || seen.has(key) || !projects.some(p => p.projectId === id.projectId && p.snapshotId === snapshotId)) bad();
      seen.add(key); return { identity: id, snapshotId, completedAt };
    });
    return projects.map(p => ({ ...p, analysesTruncated: truncated, analyses: history.filter(a => a.identity.projectId === p.projectId && a.snapshotId === p.snapshotId).map(a => ({ identity: a.identity, completedAt: a.completedAt })) }));
  }),
  start: (request: { projectId: string; snapshotId: string; kind: 'discover' | 'analyze'; context?: SourceContext; bindUnwrapped?: boolean; selected?: readonly MigrationFeature[] }) => {
    if (!['discover', 'analyze'].includes(request.kind) || (request.kind === 'analyze' && (!request.context || !request.selected?.length))) bad();
    const payload = { projectId: text(request.projectId), snapshotId: text(request.snapshotId), kind: request.kind,
      ...(request.context ? { context: context(request.context) } : {}), ...(request.bindUnwrapped !== undefined ? { bindUnwrapped: bool(request.bindUnwrapped) } : {}), ...(request.selected !== undefined ? { selected: features(request.selected) } : {}) };
    return call('start', payload, v => { const i = identity(object(v).identity); if (i.projectId !== request.projectId) bad(); return i; });
  },
  status: (expected: JobIdentity) => call('status', { identity: identity(expected) }, v => {
    const r = object(v); checkedIdentity(r.identity, expected);
    if (!['running', 'publishing', 'finished', 'failed', 'interrupted', 'cancelled'].includes(text(r.state))) bad();
    const code = r.diagnosticCode, stage = r.diagnosticStage;
    const legacy = code === undefined && stage === undefined;
    if (!legacy && !(code === null && stage === null) && !(
      typeof code === 'string' && Object.prototype.hasOwnProperty.call(DIAGNOSTIC_MESSAGES,code) &&
      typeof stage === 'string' && DIAGNOSTIC_STAGES.includes(stage as DiagnosticStage)
    )) bad();
    if (code != null && !['failed', 'interrupted', 'cancelled'].includes(r.state as string)) bad();
    return { identity: identity(r.identity), state: r.state as JobStatus['state'], owned: bool(r.owned), cancellationRequested: bool(r.cancellationRequested), resultAvailable: bool(r.resultAvailable), vaultUnlocked: bool(r.vaultUnlocked),
      ...(!legacy ? { diagnosticCode: code as DiagnosticCode | null, diagnosticStage: stage as DiagnosticStage | null } : {}) };
  }),
  cancel: (expected: JobIdentity) => call('cancel', { identity: identity(expected) }, v => {
    const r = object(v); return { identity: checkedIdentity(r.identity, expected), cancellationRequested: bool(r.cancellationRequested) };
  }),
  review: (expected: JobIdentity) => call('review', { identity: identity(expected) }, review),
  sourceExcerpt: (request: SourceExcerptRequest) => {
    const findingKey = text(request.findingKey);
    if (!/^[a-z][a-z0-9_]{0,31}:[a-z][a-z0-9_]{0,127}$/.test(findingKey) || !Number.isSafeInteger(request.exampleIndex) || request.exampleIndex < 0 || request.exampleIndex > 2 || !Number.isSafeInteger(request.offsetLine) || request.offsetLine < 0 || request.offsetLine > 268_435_412) bad();
    const payload = { identity: identity(request.identity), binding: binding(request.binding), findingKey, exampleIndex: request.exampleIndex, offsetLine: request.offsetLine };
    return call('source_excerpt', payload, value => decodeSourceExcerpt(value, request));
  },
  recommendIssues: (request: { identity: JobIdentity; binding: SourceQuestionBinding; findingKey: string }) => {
    const findingKey = text(request.findingKey);
    if (!/^[a-z][a-z0-9_]{0,31}:[a-z][a-z0-9_]{0,127}$/.test(findingKey)) bad();
    return call('recommend_issues', { identity: identity(request.identity), binding: binding(request.binding), findingKey }, value => decodeIssueAdvice(value, findingKey));
  },
  sourceRows: (request: SourceRowsQuery) => {
    if (!Object.prototype.hasOwnProperty.call(SOURCE_TABLES, request.category) || !Number.isSafeInteger(request.offset) || request.offset < 0 || request.offset > 1_000_000 || !Number.isSafeInteger(request.limit) || request.limit < 1 || request.limit > 25 || typeof request.query !== 'string' || [...request.query].length > 160) bad();
    const payload = { identity: identity(request.identity), binding: request.binding === null ? null : binding(request.binding), category: request.category, offset: request.offset, limit: request.limit, query: request.query };
    return call('source_rows', payload, value => decodeSourceRows(value, request));
  },
  reassess: (request: { identity: JobIdentity; baselineBinding: SourceQuestionBinding; selected?: readonly MigrationFeature[]; answerProposals?: readonly SourceQuestionProposal[] }) => {
    const baselineBinding = binding(request.baselineBinding);
    const answerProposals = request.answerProposals?.map(p => {
      if (!sameBinding(binding(p), baselineBinding) || p.choice === null) bad();
      return { ...baselineBinding, questionId: text(p.questionId), choice: text(p.choice) };
    });
    if (answerProposals && new Set(answerProposals.map(p => p.questionId)).size !== answerProposals.length) bad();
    return call('reassess', { identity: identity(request.identity), baselineBinding,
      ...(request.selected !== undefined ? { selected: features(request.selected) } : {}), ...(answerProposals ? { answerProposals } : {}) }, v => {
      const i = identity(object(v).identity); if (i.projectId !== request.identity.projectId) bad(); return i;
    });
  },
};
