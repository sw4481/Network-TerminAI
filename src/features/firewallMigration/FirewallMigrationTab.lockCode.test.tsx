import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { FEATURES, migrationNative, MigrationNativeError, migrationErrorMessage } from './native';
import { sealedInvoke, MigrationTransportError } from './sealedInvoke';
import type { AssessmentView, JobIdentity } from './native';
vi.mock('./sealedInvoke', async original => ({ ...await original<typeof import('./sealedInvoke')>(), sealedInvoke: vi.fn() }));
const invoke = vi.mocked(sealedInvoke);
const identity: JobIdentity = { projectId: 'project', jobId: 'job', attempt: 1, generation: 1 };
const binding = { sourceSha256: 'sha', contextKey: 'global', assessmentDigest: 'digest' };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'nat', title: 'NAT source fact', reason: 'Source fact unresolved', kind: 'enum-choice', choices: ['yes', 'unknown'], answered: false, requiresReimport: false }] },
  requirementsView: { binding, requirements: [] },
};
let lockedOperation: 'reassess' | 'review' | undefined;
let lockCode: string;
beforeEach(() => {
  vi.resetAllMocks(); lockedOperation = undefined; lockCode = 'FW_MIGRATION_LOCKED';
  invoke.mockImplementation(async operation => {
    if (operation === lockedOperation) throw new MigrationTransportError(lockCode);
    switch (operation) {
      case 'capabilities': return { supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false };
      case 'vaults': return { vaults: [{ id: 'vault', name: 'Work vault', unlocked: true }] };
      case 'list_projects': return { projects: [{ projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000, envelopeId: 'vault', lastJob: identity }] };
      case 'status': return { identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true };
      case 'review': return { kind: 'assessment', view: assessment };
      default: throw new Error('Unexpected mocked operation');
    }
  });
});
afterEach(() => cleanup());
it.each(['FW_MIGRATION_LOCKED', 'FW_MIGRATION_VAULT_LOCKED'])('maps owned lock code %s from sealed transport to a fixed friendly message without raw data', async code => {
  invoke.mockRejectedValue(Object.assign(new MigrationTransportError(code), { privateData: 'PRIVATE SOURCE', cause: new Error('PRIVATE PATH') }));
  const error = await migrationNative.status(identity).catch(e => e);
  expect(error).toBeInstanceOf(MigrationNativeError); expect(error.code).toBe(code);
  expect(error.privateData).toBeUndefined(); expect(error.cause).toBeUndefined();
  expect(migrationErrorMessage(error)).toBe('Vault locked. Unlock it in Vault settings, then refresh.');
});
it.each(['reassess', 'review'] as const)('clears open assessment and answer drafts on canonical native lock from %s, then requires explicit fresh review', async operation => {
  render(<FirewallMigrationTab />); const user = userEvent.setup();
  await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(await screen.findByRole('combobox', { name: 'NAT source fact' }), 'yes');
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeEnabled();
  lockedOperation = operation;
  await user.click(screen.getByRole('button', { name: operation === 'reassess' ? 'Reassess with draft answers' : 'Refresh job status' }));
  await waitFor(() => expect(screen.queryByLabelText('Migration draft workspace')).toBeNull());
  expect(screen.getByRole('alert')).toHaveTextContent('Vault locked. Unlock it in Vault settings, then refresh.');
  expect(screen.queryByRole('button', { name: 'Reassess with draft answers' })).toBeNull();
  lockedOperation = undefined;
  const reviewCalls = invoke.mock.calls.filter(([op]) => op === 'review').length;
  await user.click(screen.getByRole('button', { name: 'Refresh vaults and saved projects' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Choose source file' })).toBeEnabled());
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(invoke.mock.calls.filter(([op]) => op === 'review')).toHaveLength(reviewCalls);
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  expect(await screen.findByRole('combobox', { name: 'NAT source fact' })).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeDisabled();
  expect(invoke.mock.calls.filter(([op]) => op === 'cancel' || op === 'start')).toHaveLength(0);
  expect(invoke.mock.calls.filter(([op]) => op === 'status' || op === 'review').every(([, payload]) => JSON.stringify(payload) === JSON.stringify({ identity }))).toBe(true);
});
