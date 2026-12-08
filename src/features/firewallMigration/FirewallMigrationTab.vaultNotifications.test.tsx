import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { listen } from '@tauri-apps/api/event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { FEATURES, migrationNative } from './native';
import { useVault } from '../../state/vaultStore';
import type { AssessmentView, JobIdentity } from './native';
vi.mock('@tauri-apps/api/core', async original => ({ ...await original<typeof import('@tauri-apps/api/core')>(), isTauri: () => true }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }));
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
const api = vi.mocked(migrationNative), unlisten = vi.fn();
const identity: JobIdentity = { projectId: 'project', jobId: 'job', attempt: 1, generation: 1 };
const binding = { sourceSha256: 'sha', contextKey: 'global', assessmentDigest: 'digest' };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'nat', title: 'NAT source fact', reason: 'Unresolved', kind: 'enum-choice', choices: ['yes', 'unknown'], answered: false, requiresReimport: false }] }, requirementsView: { binding, requirements: [] },
};
let autoLock: ((ids: string[]) => void) | undefined;
beforeEach(() => {
  vi.resetAllMocks(); autoLock = undefined;
  useVault.setState({ unlockedIds: new Set(['vault', 'other']) });
  vi.mocked(listen).mockImplementation(async (event, callback) => {
    autoLock = ids => callback({ event, id: 1, payload: ids } as Parameters<typeof callback>[0]);
    return unlisten;
  });
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Work vault', unlocked: true }]);
  api.listProjects.mockResolvedValue([{ projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000, envelopeId: 'vault', lastJob: identity }]);
  api.status.mockResolvedValue({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true });
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment });
});
afterEach(() => { cleanup(); useVault.setState({ unlockedIds: new Set() }); });
async function restore() {
  const tab = render(<FirewallMigrationTab />), user = userEvent.setup();
  await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(await screen.findByRole('combobox', { name: 'NAT source fact' }), 'yes');
  return { tab, user };
}
it('clears decrypted state on selected vault removal from the existing store, without reads on unlock', async () => {
  const { user } = await restore();
  act(() => useVault.setState({ unlockedIds: new Set(['other']) }));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(screen.getByText(/Imported source: 1.03 MB/)).toBeTruthy();
  expect(api.review).toHaveBeenCalledTimes(1);
  act(() => useVault.setState({ unlockedIds: new Set(['vault', 'other']) }));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull(); expect(api.review).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole('button', { name: 'Refresh vaults and saved projects' }));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  expect(await screen.findByRole('combobox', { name: 'NAT source fact' })).toHaveValue('');
  expect(api.cancel).not.toHaveBeenCalled(); expect(api.start).not.toHaveBeenCalled();
});
it('clears selected vault views on the existing native auto-lock event even without a mounted VaultTab', async () => {
  await restore(); expect(listen).toHaveBeenCalledWith('vault://auto-locked', expect.any(Function));
  act(() => autoLock?.(['vault']));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(screen.getByRole('alert')).toHaveTextContent('Vault locked. Unlock it in Vault settings, then refresh.');
  expect(screen.getByRole('button', { name: 'Choose source file' })).toBeDisabled();
  expect(api.review).toHaveBeenCalledTimes(1); expect(api.status).toHaveBeenCalledTimes(1);
  expect(api.cancel).not.toHaveBeenCalled();
});
it('ignores unrelated envelope locks in both the existing store and native event', async () => {
  await restore();
  act(() => { useVault.setState({ unlockedIds: new Set(['vault']) }); autoLock?.(['other']); });
  expect(screen.getByLabelText('Migration draft workspace')).toBeTruthy();
  expect(screen.getByRole('combobox', { name: 'NAT source fact' })).toHaveValue('yes');
  expect(api.review).toHaveBeenCalledTimes(1); expect(api.status).toHaveBeenCalledTimes(1);
});
it('disposes a late async native listener registration after unmount without cancelling a job', async () => {
  let registered!: (fn: () => void) => void;
  vi.mocked(listen).mockImplementationOnce(() => new Promise(resolve => { registered = resolve; }));
  const { tab } = await restore(); await waitFor(() => expect(listen).toHaveBeenCalledTimes(1));
  tab.unmount(); await act(async () => registered(unlisten));
  expect(unlisten).toHaveBeenCalledTimes(1); expect(api.cancel).not.toHaveBeenCalled();
});
