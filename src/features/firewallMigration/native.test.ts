import { beforeEach, expect, it, vi } from 'vitest';
import { sealedInvoke } from './sealedInvoke';
import { FEATURES, migrationNative as native, MigrationNativeError, migrationErrorMessage } from './native';
import type { JobIdentity } from './native';
vi.mock('./sealedInvoke', () => ({ sealedInvoke: vi.fn() }));
const invoke = vi.mocked(sealedInvoke);
const identity: JobIdentity = { projectId: 'project', jobId: 'job', attempt: 1, generation: 2 };
const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' };
const status = { identity, state: 'running', owned: true, cancellationRequested: false, resultAvailable: false, vaultUnlocked: true };
const discovery = { kind: 'discovery', view: { kind: 'discovery', contexts: [{ kind: 'global' }, { kind: 'vdom', vdom: 'actual' }], requiresContextBinding: false, sourceMetadata: { version: null, build: '123', completeness: 'unknown', compactVersionToken: '7.00' } } };
const assessment = () => ({ kind: 'assessment', view: {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: { nat: 2 }, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'nat', title: 'NAT question', reason: 'Fact needed', kind: 'enum-choice', choices: ['unknown'], requiresReimport: false, answered: false }] },
  requirementsView: { binding, requirements: [{ id: 'r', component: 'inspection', family: 'tls', label: 'TLS prerequisites', status: 'UNVERIFIED' }] },
} });
beforeEach(() => { vi.resetAllMocks(); });
it('refuses to request analysis without an explicit context and at least one category', async () => {
  invoke.mockResolvedValue({ identity });
  expect(() => native.start({ projectId: 'project', snapshotId: 'snapshot', kind: 'analyze' })).toThrow(MigrationNativeError);
  expect(() => native.start({ projectId: 'project', snapshotId: 'snapshot', kind: 'analyze', context: { kind: 'global', vdom: null }, selected: [] })).toThrow(MigrationNativeError);
  expect(invoke).not.toHaveBeenCalled();
});
it.each([null, undefined, {}, { supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: true }, { supported: 'true', platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false }])('rejects missing/null authenticated data or unsafe capability types: %j', async data => {
  invoke.mockResolvedValue(data); await expect(native.capabilities()).rejects.toBeInstanceOf(MigrationNativeError);
});
it('passes only fixed empty payloads for capabilities, vaults and project listing', async () => {
  invoke.mockResolvedValueOnce({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false }).mockResolvedValueOnce({ vaults: [{ id: 'vault', name: 'Work', unlocked: true }] }).mockResolvedValueOnce({ projects: [] });
  await native.capabilities(); await native.vaults(); await native.listProjects();
  expect(invoke.mock.calls).toEqual([['capabilities', {}], ['vaults', {}], ['list_projects', {}]]);
});
it('retains only an import receipt and rejects wrong receipt field types', async () => {
  invoke.mockResolvedValueOnce({ dismissed: true }).mockResolvedValueOnce({ dismissed: false, projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000, privateSource: 'not projected' }).mockResolvedValueOnce({ dismissed: false, projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: '1080000' });
  expect(await native.chooseImport('vault')).toEqual({ dismissed: true });
  expect(await native.chooseImport('vault')).toEqual({ dismissed: false, projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000 });
  await expect(native.chooseImport('vault')).rejects.toBeInstanceOf(MigrationNativeError);
  expect(invoke.mock.calls.every(([operation, payload]) => operation === 'choose_import' && JSON.stringify(payload) === '{"envelopeId":"vault"}')).toBe(true);
});
it.each(['projectId', 'jobId', 'attempt', 'generation'] as const)('rejects stale %s in status and cancel replies', async key => {
  const changed = { ...identity, [key]: typeof identity[key] === 'number' ? 99 : 'stale' };
  invoke.mockResolvedValue({ ...status, identity: changed });
  await expect(native.status(identity)).rejects.toBeInstanceOf(MigrationNativeError);
  await expect(native.cancel(identity)).rejects.toBeInstanceOf(MigrationNativeError);
});
it.each([{ state: 'cancel-requested' }, { owned: 1 }, { cancellationRequested: 'false' }, { resultAvailable: null }, { vaultUnlocked: undefined }, { identity: { ...identity, attempt: 1.2 } }])('rejects malformed status %j', async change => {
  invoke.mockResolvedValue({ ...status, ...change }); await expect(native.status(identity)).rejects.toBeInstanceOf(MigrationNativeError);
});
it('keeps cancellation requested distinct from cancelled and strips request extras', async () => {
  invoke.mockResolvedValue({ identity, cancellationRequested: true });
  expect(await native.cancel({ ...identity, sourceBody: 'not allowed', path: '/not-allowed' } as JobIdentity)).toEqual({ identity, cancellationRequested: true });
  expect(invoke).toHaveBeenCalledWith('cancel', { identity });
});
it('checks the minimum discovery and assessment projections before React', async () => {
  invoke.mockResolvedValueOnce(discovery).mockResolvedValueOnce(assessment());
  expect(await native.review(identity)).toEqual(discovery); expect(await native.review(identity)).toEqual(assessment());
  const malformed = [
    { ...discovery, view: { ...discovery.view, contexts: [{ kind: 'vdom' }] } },
    { ...discovery, view: { ...discovery.view, sourceMetadata: { ...discovery.view.sourceMetadata, completeness: 'complete' } } },
    { ...assessment(), view: { ...assessment().view, requirementsView: { binding: { ...binding, assessmentDigest: 'stale' }, requirements: [] } } },
    { ...assessment(), view: { ...assessment().view, assessmentView: { ...assessment().view.assessmentView, dependencies: [{ dependent: 'unknown', required: 'nat', reason: 'bad' }] } } },
    { ...assessment(), view: { ...assessment().view, questionsView: { binding, questions: [{ ...assessment().view.questionsView.questions[0], choices: [123] }] } } },
  ];
  for (const value of malformed) { invoke.mockResolvedValue(value); await expect(native.review(identity)).rejects.toBeInstanceOf(MigrationNativeError); }
});
it('never projects unexpected source bodies, canonical inputs or model data into React', async () => {
  const value = assessment();
  const injected = { ...value, sourceBody: 'PRIVATE', view: { ...value.view, inputs: 'PRIVATE', assessmentView: { ...value.view.assessmentView, model: 'PRIVATE' }, questionsView: { ...value.view.questionsView, questions: value.view.questionsView.questions.map(q => ({ ...q, sourceBody: 'PRIVATE' })) } } };
  invoke.mockResolvedValue(injected);
  expect(JSON.stringify(await native.review(identity))).not.toContain('PRIVATE');
  invoke.mockResolvedValue({ ...discovery, view: { ...discovery.view, sourceBody: 'PRIVATE', contexts: [{ kind: 'global', model: 'PRIVATE' }] } });
  expect(JSON.stringify(await native.review(identity))).not.toContain('PRIVATE');
  invoke.mockResolvedValue({ ...status, sourceBody: 'PRIVATE' });
  expect(JSON.stringify(await native.status(identity))).not.toContain('PRIVATE');
});
it('rejects a saved job belonging to another project', async () => {
  invoke.mockResolvedValue({ projects: [{ projectId: 'other', snapshotId: 's', sourceSha256: 'sha', sourceByteLength: 1, envelopeId: 'vault', lastJob: identity }] });
  await expect(native.listProjects()).rejects.toBeInstanceOf(MigrationNativeError);
});
it('sends only canonical source requests, never arbitrary paths, bodies or URLs', async () => {
  invoke.mockResolvedValue({ identity });
  await native.start({ projectId: 'project', snapshotId: 'snapshot', kind: 'analyze', context: { kind: 'vdom', vdom: 'actual' }, selected: ['nat'], bindUnwrapped: true, sourceBody: 'private', path: '/private', url: 'https://invalid' } as Parameters<typeof native.start>[0]);
  expect(invoke).toHaveBeenCalledWith('start', { projectId: 'project', snapshotId: 'snapshot', kind: 'analyze', context: { kind: 'vdom', vdom: 'actual' }, selected: ['nat'], bindUnwrapped: true });
  expect(Object.keys(native)).not.toContain('deploy'); expect(Object.keys(native)).not.toContain('unlock');
});
it('requires a unique non-null proposal batch with exact baseline binding', async () => {
  const proposal = { ...binding, questionId: 'q', choice: 'unknown' };
  const request = { identity, baselineBinding: binding, answerProposals: [proposal] };
  invoke.mockResolvedValue({ identity: { ...identity, generation: 3 } }); await native.reassess(request);
  expect(invoke).toHaveBeenCalledWith('reassess', request);
  expect(() => native.reassess({ ...request, answerProposals: [proposal, proposal] })).toThrow(MigrationNativeError);
  expect(() => native.reassess({ ...request, answerProposals: [{ ...proposal, choice: null }] })).toThrow(MigrationNativeError);
  expect(() => native.reassess({ ...request, answerProposals: [{ ...proposal, contextKey: 'other' }] })).toThrow(MigrationNativeError);
});
it('surfaces only owned friendly errors, with no raw native error/cause/data', async () => {
  invoke.mockRejectedValue(Object.assign(new Error('PRIVATE SOURCE AND PATH'), { code: 'FW_MIGRATION_VAULT_LOCKED', data: 'private' }));
  const error = await native.vaults().catch(e => e);
  expect(error).toBeInstanceOf(MigrationNativeError); expect(error.message).not.toContain('PRIVATE'); expect(error.cause).toBeUndefined(); expect(error.data).toBeUndefined();
  expect(migrationErrorMessage(error)).toMatch(/Vault locked/);
  expect(migrationErrorMessage(new Error('PRIVATE'))).not.toContain('PRIVATE');
});
