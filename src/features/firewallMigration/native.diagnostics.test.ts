import { afterEach, expect, it, vi } from 'vitest';
import { sealedInvoke } from './sealedInvoke';
import { DIAGNOSTIC_MESSAGES, DIAGNOSTIC_STAGES, MigrationNativeError, migrationFailureReason, migrationNative } from './native';
import type { JobIdentity } from './native';
vi.mock('./sealedInvoke', () => ({ sealedInvoke: vi.fn() }));
const invoke = vi.mocked(sealedInvoke);
const identity: JobIdentity = { projectId: 'synthetic-project', jobId: 'synthetic-job', attempt: 1, generation: 1 };
const status = { identity, state: 'failed' as const, owned: true, cancellationRequested: false, resultAvailable: false, vaultUnlocked: true };
afterEach(() => vi.resetAllMocks());

it.each([{}, { diagnosticCode: null, diagnosticStage: null }])('accepts unrecorded diagnostics honestly: %j', async diagnostics => {
  invoke.mockResolvedValue({ ...status, ...diagnostics });
  const result = await migrationNative.status(identity);
  expect(result).toEqual({ ...status, ...diagnostics });
  expect(migrationFailureReason(result)).toBe('This run did not record a failure reason.');
});

it.each(Object.entries(DIAGNOSTIC_MESSAGES))('projects only allowlisted %s and its fixed message', async (diagnosticCode, message) => {
  for (const diagnosticStage of DIAGNOSTIC_STAGES) {
    invoke.mockResolvedValue({ ...status, diagnosticCode, diagnosticStage, error: 'SYNTHETIC_PRIVATE_ERROR', stderr: 'SYNTHETIC_PRIVATE_STDERR', path: 'SYNTHETIC_PRIVATE_PATH' });
    const result = await migrationNative.status(identity);
    expect(result).toEqual({ ...status, diagnosticCode, diagnosticStage });
    expect(migrationFailureReason(result)).toBe(message);
    expect(JSON.stringify(result)).not.toContain('SYNTHETIC_PRIVATE');
  }
});

it.each([
  { diagnosticCode: 'FW_DIAG_UNKNOWN', diagnosticStage: 'worker' },
  { diagnosticCode: 'SYNTHETIC_PRIVATE_ERROR', diagnosticStage: 'worker' },
  { diagnosticCode: 'toString', diagnosticStage: 'worker' },
  { diagnosticCode: '__proto__', diagnosticStage: 'worker' },
  { diagnosticCode: 'FW_DIAG_TIMEOUT', diagnosticStage: 'SYNTHETIC_PRIVATE_PATH' },
  { diagnosticCode: 'FW_DIAG_TIMEOUT', diagnosticStage: '' },
  { diagnosticCode: 'FW_DIAG_TIMEOUT' },
  { diagnosticStage: 'worker' },
  { diagnosticCode: null },
  { diagnosticStage: null },
  { diagnosticCode: null, diagnosticStage: 'worker' },
  { diagnosticCode: 'FW_DIAG_TIMEOUT', diagnosticStage: null },
  { diagnosticCode: 1, diagnosticStage: 'worker' },
  { diagnosticCode: ['FW_DIAG_TIMEOUT'], diagnosticStage: 'worker' },
  { diagnosticCode: 'FW_DIAG_TIMEOUT', diagnosticStage: { stage: 'worker' } },
])('rejects malformed or unknown diagnostic pairs without echoing values: %j', async diagnostics => {
  invoke.mockResolvedValue({ ...status, ...diagnostics });
  const error = await migrationNative.status(identity).catch(value => value);
  expect(error).toBeInstanceOf(MigrationNativeError);
  expect(error.message).toBe('Source assessment is unavailable.');
  expect(JSON.stringify(error)).not.toContain('SYNTHETIC_PRIVATE');
});

it('does not blame context selection for invalid inputs or generated assessment validation', async () => {
  invoke.mockResolvedValue({ ...status, diagnosticCode: 'FW_DIAG_WORKER_INVALID_ANALYSIS_INPUTS', diagnosticStage: 'worker' });
  expect(migrationFailureReason(await migrationNative.status(identity))).toBe('The assessment worker could not validate its inputs or generated assessment.');
});

it.each(['running', 'publishing', 'finished'])('rejects a recorded failure diagnostic on %s status', async state => {
  invoke.mockResolvedValue({ ...status, state, diagnosticCode: 'FW_DIAG_TIMEOUT', diagnosticStage: 'runtime' });
  await expect(migrationNative.status(identity)).rejects.toBeInstanceOf(MigrationNativeError);
});

it('keeps a requested cancellation distinct from the native terminal state', async () => {
  invoke.mockResolvedValue({ ...status, state: 'running', cancellationRequested: true, diagnosticCode: null, diagnosticStage: null });
  expect(await migrationNative.status(identity)).toMatchObject({ state: 'running', cancellationRequested: true });
});
