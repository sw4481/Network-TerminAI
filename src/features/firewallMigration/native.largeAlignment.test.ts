import { beforeEach, expect, it, vi } from 'vitest';
import { sealedInvoke } from './sealedInvoke';
import { FEATURES, migrationNative, MigrationNativeError } from './native';
vi.mock('./sealedInvoke', () => ({ sealedInvoke: vi.fn() }));
const identity = { projectId: 'p', jobId: 'j', attempt: 1, generation: 1 };
const binding = { sourceSha256: 's', contextKey: 'c', assessmentDigest: 'd' };
const row = { id: `rg_${'a'.repeat(64)}`, component: 'identity', family: 'identity', label: 'Owned label', status: 'UNVERIFIED', requirementCode: 'exact_manager_domain_device_supported_release', occurrenceCount: 8625 };
function response(requirementsView: unknown) { return { kind: 'assessment', view: {
  assessmentView: { selected: [], approvedDependencies: [], excluded: FEATURES, discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [] }, requirementsView,
} }; }
beforeEach(() => vi.resetAllMocks());
it('retains only validated compact counts and requirement codes', async () => {
  vi.mocked(sealedInvoke).mockResolvedValue(response({ binding, totalOccurrences: 8625, requirements: [{ ...row, privateModel: 'never' }] }));
  const result = await migrationNative.review(identity);
  expect(result.kind === 'assessment' && result.view.requirementsView).toEqual({ binding, totalOccurrences: 8625, requirements: [row] });
});
it.each([
  { totalOccurrences: -1 }, { totalOccurrences: 1.5 }, { totalOccurrences: 6000001 },
  { totalOccurrences: Number.MAX_SAFE_INTEGER + 1 }, { totalOccurrences: 1 },
  { requirements: [{ ...row, occurrenceCount: 0 }] },
  { requirements: [{ ...row, occurrenceCount: -1 }] },
  { requirements: [{ ...row, occurrenceCount: 1.5 }] },
  { requirements: [{ ...row, occurrenceCount: Number.MAX_SAFE_INTEGER + 1 }] },
  { requirements: [{ ...row, requirementCode: 'unknown' }] },
  { requirements: [{ ...row, requirementCode: undefined }] },
  { requirements: [{ ...row, occurrenceCount: undefined }] },
  { requirements: [{ ...row, id: 'original-record' }] },
  { requirements: [{ ...row, status: 'VERIFIED' }] },
  { requirements: [row, row], totalOccurrences: 17250 },
  { requirements: [row, { ...row, id: `rg_${'b'.repeat(64)}` }], totalOccurrences: 17250 },
  { requirements: [], totalOccurrences: 1 },
  { binding: { ...binding, contextKey: 'stale' } },
])('rejects malformed compact projection %j', async change => {
  vi.mocked(sealedInvoke).mockResolvedValue(response({ binding, totalOccurrences: 8625, requirements: [row], ...change }));
  await expect(migrationNative.review(identity)).rejects.toBeInstanceOf(MigrationNativeError);
});
it('rejects more than 4096 groups or 1024 individual questions', async () => {
  const requirements = Array.from({ length: 4097 }, (_, i) => ({ ...row, id: `rg_${i.toString(16).padStart(64, '0')}`, label: `Group ${i}`, occurrenceCount: 1 }));
  vi.mocked(sealedInvoke).mockResolvedValue(response({ binding, requirements, totalOccurrences: 4097 }));
  await expect(migrationNative.review(identity)).rejects.toBeInstanceOf(MigrationNativeError);
  const value = response({ binding, requirements: [], totalOccurrences: 0 });
  const questions = Array.from({ length: 1025 }, (_, i) => ({ id: `q${i}`, component: 'identity', title: 'Question', reason: 'Reason', kind: 'enum-choice', choices: ['unknown'], answered: false, requiresReimport: false }));
  vi.mocked(sealedInvoke).mockResolvedValue({ ...value, view: { ...value.view, questionsView: { binding, questions } } });
  await expect(migrationNative.review(identity)).rejects.toBeInstanceOf(MigrationNativeError);
});
it('rejects compact fields on legacy rows and accepts observed empty compact summary', async () => {
  vi.mocked(sealedInvoke).mockResolvedValue(response({ binding, requirements: [row] }));
  await expect(migrationNative.review(identity)).rejects.toBeInstanceOf(MigrationNativeError);
  vi.mocked(sealedInvoke).mockResolvedValue(response({ binding, totalOccurrences: 0, requirements: [] }));
  expect((await migrationNative.review(identity)).kind).toBe('assessment');
});
