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
const identity: JobIdentity = { projectId: 'p', jobId: 'j', attempt: 1, generation: 1 };
const finished: JobStatus = { identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true };
const binding = { sourceSha256: 'sha', contextKey: 'global', assessmentDigest: 'digest' };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [] }, requirementsView: { binding, requirements: [] },
};
const discovery: Review = { kind: 'discovery', view: { kind: 'discovery', contexts: [{ kind: 'global' }], requiresContextBinding: false, sourceMetadata: { version: null, build: null, completeness: 'unknown' } } };
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}
beforeEach(() => {
  vi.resetAllMocks();
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'v', name: 'Work', unlocked: true }]);
  api.listProjects.mockResolvedValue([]);
  api.chooseImport.mockResolvedValue({ dismissed: false, projectId: 'p', snapshotId: 's', sourceSha256: 'sha', sourceByteLength: 100 });
  api.start.mockResolvedValue(identity);
  api.status.mockResolvedValue(finished);
  api.review.mockResolvedValueOnce(discovery);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
async function analyze(review: Promise<Review>, finishedResultAvailable = true) {
  const user = userEvent.setup();
  render(<FirewallMigrationTab />);
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'v');
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Source context' }), 'global');
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  const analyzed = { ...identity, generation: 2 };
  api.start.mockResolvedValueOnce(analyzed);
  api.status.mockImplementation(async () => ({ ...finished, identity: analyzed, resultAvailable: finishedResultAvailable }));
  api.review.mockReturnValueOnce(review);
  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  await waitFor(() => expect(api.status).toHaveBeenCalledTimes(2));
  return user;
}
it('keeps finished analysis visibly loading until deferred review resolves, without duplicate Refresh calls', async () => {
  const pending = deferred<Review>();
  const user = await analyze(pending.promise);
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  expect(screen.getByText('Step 4 of 4: Review')).toBeVisible();
  expect(screen.getByText('Job state: finished')).toBeVisible();
  expect(screen.queryByText('No assessment is available. Choose a source context and scope to begin.')).toBeNull();
  expect(screen.getByRole('status')).toHaveTextContent('Loading the finished job review');
  const refresh = screen.getByRole('button', { name: 'Refresh job status' });
  expect(refresh).toBeDisabled();
  await user.click(refresh);
  await user.click(refresh);
  expect(api.review).toHaveBeenCalledTimes(2);
  await act(async () => pending.resolve({ kind: 'assessment', view: assessment }));
  await screen.findByLabelText('Migration draft workspace');
  expect(screen.queryByText(/Loading the finished job review/)).toBeNull();
  expect(refresh).toBeEnabled();
});
it('reports a review-read error and retries only the review handoff explicitly', async () => {
  const pending = deferred<Review>();
  const user = await analyze(pending.promise);
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  await act(async () => pending.reject(new Error('read failed')));
  expect(screen.queryByText('No assessment is available. Choose a source context and scope to begin.')).toBeNull();
  expect(screen.getByText(/Unable to load the finished job review/)).toBeVisible();
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment });
  await user.click(screen.getByRole('button', { name: 'Retry loading review' }));
  await screen.findByLabelText('Migration draft workspace');
  expect(api.start).toHaveBeenCalledTimes(2);
  expect(api.reassess).not.toHaveBeenCalled();
  expect(api.chooseImport).toHaveBeenCalledTimes(1);
});
it('clears pending review state on vault lock and ignores its late rejection', async () => {
  const pending = deferred<Review>();
  const user = await analyze(pending.promise);
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  api.vaults.mockResolvedValue([{ id: 'v', name: 'Work', unlocked: false }]);
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  await user.click(screen.getByRole('button', { name: 'Refresh vaults and saved projects' }));
  await screen.findByRole('option', { name: 'Work (locked)' });
  await act(async () => pending.reject(new Error('late review error')));
  expect(screen.queryByText(/Loading the finished job review|Unable to load the finished job review/)).toBeNull();
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(screen.getByRole('button', { name: 'Refresh job status' })).toBeEnabled();
  expect(api.review).toHaveBeenCalledTimes(2);
});
it('clears pending review on source reset and ignores the old successful completion', async () => {
  const pending = deferred<Review>();
  const user = await analyze(pending.promise);
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Vault' }), '');
  await act(async () => pending.resolve({ kind: 'assessment', view: assessment }));
  expect(screen.queryByText(/Loading the finished job review|Unable to load the finished job review/)).toBeNull();
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull();
  expect(screen.queryByText('Job state: finished')).toBeNull();
  expect(api.start).toHaveBeenCalledTimes(2);
});
it('distinguishes finished without an available result from the no-job empty state', async () => {
  await analyze(Promise.resolve({ kind: 'assessment', view: assessment }), false);
  expect(screen.queryByText('No assessment is available. Choose a source context and scope to begin.')).toBeNull();
  expect(screen.getByText(/finished job has no review result available/i)).toBeVisible();
  expect(api.review).toHaveBeenCalledTimes(1);
});
