import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { FEATURES, migrationNative } from './native';
import type { AssessmentView, JobIdentity, JobStatus, Review } from './native';
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
const api = vi.mocked(migrationNative);
const identity: JobIdentity = { projectId: 'project', jobId: 'job', attempt: 1, generation: 1 };
const receipt = { projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000 };
const binding = { sourceSha256: 'sha', contextKey: 'global', assessmentDigest: 'digest' };
const finished: JobStatus = { identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [] }, requirementsView: { binding, requirements: [] },
};
const discovery: Review = { kind: 'discovery', view: { kind: 'discovery', contexts: [{ kind: 'global' }], requiresContextBinding: false, sourceMetadata: { version: null, build: null, completeness: 'unknown' } } };
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
beforeEach(() => {
  vi.resetAllMocks();
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Work vault', unlocked: true }]);
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.status.mockResolvedValue(finished); api.review.mockResolvedValue({ kind: 'assessment', view: assessment });
  api.start.mockResolvedValue(identity); api.chooseImport.mockResolvedValue({ dismissed: false, ...receipt });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
async function restore() {
  const user = userEvent.setup(); render(<FirewallMigrationTab />);
  await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  return user;
}
it('invalidates an in-flight decrypted review on vault-list lock and requires a fresh explicit post-unlock read', async () => {
  const oldReview = deferred<Review>(); api.review.mockReturnValueOnce(oldReview.promise);
  const user = await restore(); await waitFor(() => expect(api.review).toHaveBeenCalledTimes(1));
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Work vault', unlocked: false }]);
  await user.click(screen.getByRole('button', { name: 'Refresh vaults and saved projects' }));
  await screen.findByRole('option', { name: 'Work vault (locked)' });
  await act(async () => oldReview.resolve({ kind: 'assessment', view: assessment }));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Work vault', unlocked: true }]);
  await user.click(screen.getByRole('button', { name: 'Refresh vaults and saved projects' }));
  await screen.findByRole('option', { name: 'Work vault' });
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(api.review).toHaveBeenCalledTimes(1);
  const fresh = { ...assessment, questionsView: { ...assessment.questionsView, binding: { ...binding, assessmentDigest: 'fresh-digest' } }, requirementsView: { binding: { ...binding, assessmentDigest: 'fresh-digest' }, requirements: [] } };
  api.review.mockResolvedValue({ kind: 'assessment', view: fresh });
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await screen.findByLabelText('Migration draft workspace');
  expect(api.review).toHaveBeenCalledTimes(2); expect(api.status.mock.calls.every(([i]) => JSON.stringify(i) === JSON.stringify(identity))).toBe(true);
  expect(api.cancel).not.toHaveBeenCalled(); expect(api.start).not.toHaveBeenCalled();
});
it('coalesces manual job refreshes while a status read is unresolved instead of overlapping native calls', async () => {
  const firstStatus = deferred<JobStatus>();
  let unresolved = 0, maxUnresolved = 0;
  api.status.mockImplementationOnce(() => {
    unresolved += 1; maxUnresolved = Math.max(maxUnresolved, unresolved);
    return firstStatus.promise.finally(() => { unresolved -= 1; });
  }).mockImplementation(() => {
    unresolved += 1; maxUnresolved = Math.max(maxUnresolved, unresolved);
    return Promise.resolve(finished).finally(() => { unresolved -= 1; });
  });
  const user = await restore(); await waitFor(() => expect(api.status).toHaveBeenCalledTimes(1));
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  expect(api.status).toHaveBeenCalledTimes(1);
  await act(async () => firstStatus.resolve(finished));
  await screen.findByLabelText('Migration draft workspace');
  expect(maxUnresolved).toBeLessThanOrEqual(1);
  expect(api.status.mock.calls.every(([i]) => JSON.stringify(i) === JSON.stringify(identity))).toBe(true);
  expect(api.review).toHaveBeenCalledTimes(1); expect(api.cancel).not.toHaveBeenCalled();
});
it('serializes a new generation behind an unresolved old status and ignores the stale locked result', async () => {
  const oldStatus = deferred<JobStatus>(), newer = { ...identity, generation: 2 };
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }, { ...receipt, snapshotId: 'new-snapshot', envelopeId: 'vault', lastJob: newer }]);
  api.status.mockReturnValueOnce(oldStatus.promise).mockResolvedValue({ ...finished, identity: newer });
  const user = await restore(); await waitFor(() => expect(api.status).toHaveBeenCalledTimes(1));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/new-snapshot');
  expect(api.status).toHaveBeenCalledTimes(1);
  await act(async () => oldStatus.resolve({ ...finished, state: 'running', resultAvailable: false, vaultUnlocked: false }));
  await screen.findByLabelText('Migration draft workspace');
  expect(api.status.mock.calls).toEqual([[identity], [newer]]);
  expect(api.review).toHaveBeenCalledExactlyOnceWith(newer);
  expect(screen.queryByText(/Vault locked/)).toBeNull(); expect(api.cancel).not.toHaveBeenCalled();
});
it('starts each explicitly replaced source with all eight categories, without resetting choices on ordinary job refresh', async () => {
  api.listProjects.mockResolvedValue([]); api.review.mockResolvedValue(discovery);
  const user = userEvent.setup(); render(<FirewallMigrationTab />);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'vault');
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Source context' }), 'global');
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  await user.click(screen.getByRole('checkbox', { name: 'NAT' }));
  expect(screen.getByRole('checkbox', { name: 'NAT' })).not.toBeChecked();
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  expect(screen.getByRole('checkbox', { name: 'NAT' })).not.toBeChecked();
  api.chooseImport.mockResolvedValueOnce({ dismissed: true });
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: /^3\s*Scope$/ }));
  expect(screen.getByRole('checkbox', { name: 'NAT' })).not.toBeChecked();
  expect(screen.getByText(/Imported source: 1.03 MB/)).toBeTruthy();
  const secondIdentity = { projectId: 'second-project', jobId: 'second-job', attempt: 1, generation: 1 };
  api.chooseImport.mockResolvedValue({ dismissed: false, projectId: 'second-project', snapshotId: 'second-snapshot', sourceSha256: 'second-sha', sourceByteLength: 100 });
  api.start.mockResolvedValue(secondIdentity); api.status.mockResolvedValue({ ...finished, identity: secondIdentity });
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Source context' }), 'global');
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  for (const name of ['Network objects and groups', 'Services and groups', 'Interfaces and zones', 'Static routes', 'Access policies', 'NAT', 'Identity', 'Inspection']) expect(screen.getByRole('checkbox', { name })).toBeChecked();
  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  expect(api.start).toHaveBeenLastCalledWith({ projectId: 'second-project', snapshotId: 'second-snapshot', kind: 'analyze', context: { kind: 'global', vdom: null }, selected: FEATURES });
  expect(api.cancel).not.toHaveBeenCalled();
});
