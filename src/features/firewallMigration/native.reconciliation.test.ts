import { afterEach, expect, it, vi } from 'vitest';
import { sealedInvoke, MigrationTransportError } from './sealedInvoke';
import { migrationNative, MigrationNativeError, migrationErrorMessage } from './native';
vi.mock('./sealedInvoke', async original => ({ ...await original<typeof import('./sealedInvoke')>(), sealedInvoke: vi.fn() }));
afterEach(() => vi.resetAllMocks());
it('preserves canonical reconciliation denial with a fixed unknown-liveness message and no recovery action', async () => {
  vi.mocked(sealedInvoke).mockRejectedValue(new MigrationTransportError('FW_MIGRATION_RECONCILIATION_REQUIRED'));
  const error = await migrationNative.start({ projectId: 'project', snapshotId: 'snapshot', kind: 'discover' }).catch(e => e);
  expect(error).toBeInstanceOf(MigrationNativeError);
  expect(error.code).toBe('FW_MIGRATION_RECONCILIATION_REQUIRED');
  expect(migrationErrorMessage(error)).toBe('Previous work has unknown liveness and requires reconciliation before starting another job; cleanup is unconfirmed.');
  expect(sealedInvoke).toHaveBeenCalledExactlyOnceWith('start', { projectId: 'project', snapshotId: 'snapshot', kind: 'discover' });
  expect(Object.keys(migrationNative).some(key => /recover|repair|replay|adopt|stop/i.test(key))).toBe(false);
});
