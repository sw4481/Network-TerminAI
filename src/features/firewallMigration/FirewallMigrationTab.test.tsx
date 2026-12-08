import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { migrationNative, MigrationNativeError } from './native';
import type { AssessmentView, DiscoveryView, JobIdentity } from './native';
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
const api = vi.mocked(migrationNative);
const identity: JobIdentity = { projectId: 'project', jobId: 'job', attempt: 1, generation: 1 };
const receipt = { projectId: 'project', snapshotId: 'snapshot', sourceSha256: 'sha', sourceByteLength: 1080000 };
const binding = { sourceSha256: 'sha', contextKey: 'vdom:actual', assessmentDigest: 'digest' };
const discovery: DiscoveryView = { kind: 'discovery', contexts: [{ kind: 'global' }, { kind: 'vdom', vdom: 'actual' }], requiresContextBinding: false, sourceMetadata: { version: null, build: null, compactVersionToken: '7.00', completeness: 'unknown' } };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'identity', 'inspection'], discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'nat', title: 'NAT fact', reason: 'Unresolved source fact', kind: 'enum-choice', choices: ['yes', 'unknown'], requiresReimport: false, answered: false }] },
  requirementsView: { binding, requirements: [] },
};
beforeEach(() => {
  vi.resetAllMocks();
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Work vault', unlocked: true }]); api.listProjects.mockResolvedValue([]);
  api.chooseImport.mockResolvedValue({ dismissed: false, ...receipt }); api.start.mockResolvedValue(identity);
  api.status.mockResolvedValue({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true });
  api.review.mockResolvedValue({ kind: 'discovery', view: discovery });
});
afterEach(() => { cleanup(); vi.useRealTimers(); vi.unstubAllGlobals(); });
async function chooseSource() {
  const user = userEvent.setup();
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'vault');
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  const next = screen.getByRole('button', { name: 'Continue to Context' });
  if (!(next as HTMLButtonElement).disabled) await user.click(next);
  return user;
}
async function discover() {
  const user = await chooseSource();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await screen.findByRole('combobox', { name: 'Source context' }); return user;
}
it('requires an explicit vault and keeps chooser cancellation unchanged with no job', async () => {
  api.chooseImport.mockResolvedValue({ dismissed: true }); render(<FirewallMigrationTab />);
  expect(await screen.findByRole('combobox', { name: 'Vault' })).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Choose source file' })).toBeDisabled();
  await chooseSource(); expect(api.chooseImport).toHaveBeenCalledWith('vault'); expect(api.start).not.toHaveBeenCalled();
  expect(screen.queryByText(/Imported source:/)).toBeNull();
});
it('retains receipt when discovery fails and never starts discovery on import', async () => {
  api.start.mockRejectedValue(new MigrationNativeError('FW_MIGRATION_PREVIEW_UNAVAILABLE'));
  render(<FirewallMigrationTab />); const user = await chooseSource();
  expect(api.start).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  expect(await screen.findByText(/Source preview is unavailable/)).toBeTruthy();
  expect(screen.getByText(/Imported source: 1.03 MB/)).toBeTruthy();
});
it('requires explicit discovered context, shows observed token only, and sends eight canonical categories', async () => {
  render(<FirewallMigrationTab />); const user = await discover();
  expect(screen.getByRole('combobox', { name: 'Source context' })).toHaveValue('');
  expect(screen.getByText(/Observed compact configuration token: 7.00/)).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Continue to Scope' })).toBeDisabled();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Source context' }), 'vdom:actual');
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  expect(api.start).toHaveBeenLastCalledWith({ projectId: 'project', snapshotId: 'snapshot', kind: 'analyze', context: { kind: 'vdom', vdom: 'actual' }, selected: ['network_objects', 'service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'nat', 'identity', 'inspection'] });
});
it('unwrapped source needs typed actual VDOM and explicit binding consent, never filename inference', async () => {
  api.review.mockResolvedValue({ kind: 'discovery', view: { ...discovery, contexts: [], requiresContextBinding: true } });
  render(<FirewallMigrationTab />); const user = await discover();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Source context' }), 'vdom');
  await user.type(screen.getByRole('textbox', { name: 'Actual VDOM name' }), 'operator-vdom');
  expect(screen.getByRole('button', { name: 'Continue to Scope' })).toBeDisabled();
  await user.click(screen.getByRole('checkbox', { name: 'Bind this unwrapped source to my chosen context' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  expect(api.start).toHaveBeenLastCalledWith(expect.objectContaining({ context: { kind: 'vdom', vdom: 'operator-vdom' }, bindUnwrapped: true }));
});
it('blocks unsupported platforms and missing WebCrypto without a source chooser', async () => {
  api.capabilities.mockResolvedValue({ supported: false, platform: 'unsupported', sourceAssessmentOnly: true, targetWritesEnabled: false });
  const first = render(<FirewallMigrationTab />); expect(await screen.findByText(/not supported on this platform/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Choose source file' })).toBeNull(); first.unmount();
  vi.stubGlobal('crypto', undefined); render(<FirewallMigrationTab />);
  expect(await screen.findByText(/requires WebCrypto/)).toBeTruthy();
});
it('restores only an explicitly selected saved job, with no import or start', async () => {
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment }); render(<FirewallMigrationTab />);
  const user = userEvent.setup(); await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  expect(api.status).not.toHaveBeenCalled();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await screen.findByLabelText('Migration draft workspace'); expect(api.status).toHaveBeenCalledWith(identity);
  expect(api.start).not.toHaveBeenCalled(); expect(api.chooseImport).not.toHaveBeenCalled();
});
it('keeps answer drafts inert, folds null clears, and starts reassessment only from app button', async () => {
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment }); api.reassess.mockResolvedValue({ ...identity, generation: 2 });
  render(<FirewallMigrationTab />); const user = userEvent.setup();
  await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(await screen.findByRole('combobox', { name: 'NAT fact' }), 'yes');
  expect(api.reassess).not.toHaveBeenCalled();
  await user.selectOptions(screen.getByRole('combobox', { name: 'NAT fact' }), '');
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeDisabled();
  await user.selectOptions(screen.getByRole('combobox', { name: 'NAT fact' }), 'unknown');
  await user.click(screen.getByRole('button', { name: 'Reassess with draft answers' }));
  expect(api.reassess).toHaveBeenCalledWith({ identity, baselineBinding: binding, answerProposals: [{ ...binding, questionId: 'q', choice: 'unknown' }] });
});
it('scope proposals remain proposals until Run reassessment and clear draft answers', async () => {
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment }); api.reassess.mockResolvedValue({ ...identity, generation: 2 });
  render(<FirewallMigrationTab />); const user = userEvent.setup(); await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(await screen.findByRole('combobox', { name: 'NAT fact' }), 'yes');
  await user.click(screen.getByText('Adjust categories'));
  await user.click(screen.getByRole('checkbox', { name: 'Network objects and groups' }));
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Propose reassessment' })); expect(api.reassess).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Run reassessment' }));
  expect(api.reassess).toHaveBeenCalledWith({ identity, baselineBinding: binding, selected: ['network_objects', 'nat'] });
});
it('cancel request is not terminal and unmount does not cancel a native job', async () => {
  api.status.mockResolvedValue({ identity, state: 'running', owned: true, cancellationRequested: false, resultAvailable: false, vaultUnlocked: true });
  api.cancel.mockResolvedValue({ identity, cancellationRequested: true });
  const tab = render(<FirewallMigrationTab />); const user = await chooseSource();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.click(await screen.findByRole('button', { name: 'Request cancellation' }));
  expect(await screen.findByText(/Cancellation requested; awaiting native terminal status/)).toBeTruthy();
  expect(screen.getByText('Job state: running')).toBeTruthy();
  tab.unmount(); expect(api.cancel).toHaveBeenCalledTimes(1);
});
it('discards completion from a different source selection', async () => {
  let resolve!: (value: Awaited<ReturnType<typeof api.review>>) => void;
  api.review.mockImplementation(() => new Promise(done => { resolve = done; }));
  const tab = render(<FirewallMigrationTab />); const user = await chooseSource();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await waitFor(() => expect(api.review).toHaveBeenCalledWith(identity));
  // Switching vault invalidates in-flight reads without cancelling the native job.
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Vault' }), '');
  await act(async () => resolve({ kind: 'assessment', view: assessment }));
  expect(screen.queryByLabelText('Migration draft workspace')).toBeNull(); tab.unmount(); expect(api.cancel).not.toHaveBeenCalled();
});
it('does not permit a second start while the received job is still checking its first status', async () => {
  api.status.mockImplementation(() => new Promise(() => {}));
  render(<FirewallMigrationTab />); const user = await chooseSource();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  expect(await screen.findByText('Job state: checking')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Discover source contexts' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: /^1\s*File$/ }));
  expect(screen.getByRole('button', { name: 'Choose source file' })).toBeDisabled();
});
it('polls the exact identity at one-second intervals only while active and stops on terminal status', async () => {
  vi.useFakeTimers();
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.status.mockResolvedValueOnce({ identity, state: 'running', owned: true, cancellationRequested: true, resultAvailable: false, vaultUnlocked: true })
    .mockResolvedValueOnce({ identity, state: 'publishing', owned: true, cancellationRequested: true, resultAvailable: false, vaultUnlocked: true })
    .mockResolvedValue({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true });
  await act(async () => { render(<FirewallMigrationTab />); });
  await act(async () => { fireEvent.change(screen.getByRole('combobox', { name: 'Saved source project' }), { target: { value: 'project/snapshot' } }); });
  expect(api.status).toHaveBeenCalledTimes(1);
  await act(async () => { await vi.advanceTimersByTimeAsync(999); }); expect(api.status).toHaveBeenCalledTimes(1);
  await act(async () => { await vi.advanceTimersByTimeAsync(1); }); expect(api.status).toHaveBeenCalledTimes(2);
  expect(screen.getByText('Job state: publishing')).toBeTruthy();
  await act(async () => { await vi.advanceTimersByTimeAsync(1000); }); expect(api.status).toHaveBeenCalledTimes(3);
  expect(screen.getByText('Job state: finished')).toBeTruthy();
  await act(async () => { await vi.advanceTimersByTimeAsync(10000); }); expect(api.status.mock.calls).toEqual([[identity], [identity], [identity]]);
  expect(api.review).toHaveBeenCalledExactlyOnceWith(identity); expect(api.start).not.toHaveBeenCalled();
});
it('ignores stale status from an older generation after explicit project selection', async () => {
  let completeOld!: (value: Awaited<ReturnType<typeof api.status>>) => void;
  const newer = { ...identity, generation: 2 };
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }, { ...receipt, snapshotId: 'new-snapshot', envelopeId: 'vault', lastJob: newer }]);
  api.status.mockImplementationOnce(() => new Promise(done => { completeOld = done; })).mockResolvedValue({ identity: newer, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true });
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment });
  render(<FirewallMigrationTab />); const user = userEvent.setup(); await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/new-snapshot');
  expect(api.status).toHaveBeenCalledTimes(1);
  await act(async () => completeOld({ identity, state: 'running', owned: true, cancellationRequested: false, resultAvailable: false, vaultUnlocked: false }));
  await screen.findByLabelText('Migration draft workspace');
  expect(screen.getByText('Job state: finished')).toBeTruthy(); expect(screen.getByLabelText('Migration draft workspace')).toBeTruthy();
  expect(api.review).toHaveBeenCalledExactlyOnceWith(newer); expect(api.cancel).not.toHaveBeenCalled();
});
it('does not persist projections, labels, source contents, or credentials in browser storage', async () => {
  const local = vi.spyOn(Storage.prototype, 'setItem');
  const onIdentityChange = vi.fn(); render(<FirewallMigrationTab onIdentityChange={onIdentityChange} />);
  const user = await chooseSource();
  expect(onIdentityChange).toHaveBeenCalledExactlyOnceWith({ projectId: 'project', snapshotId: 'snapshot' });
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' })); await screen.findByRole('combobox', { name: 'Source context' });
  expect(onIdentityChange).toHaveBeenLastCalledWith({ projectId: 'project', snapshotId: 'snapshot', job: identity });
  expect(local).not.toHaveBeenCalled(); local.mockRestore();
  expect(screen.queryByLabelText(/passphrase/i)).toBeNull(); expect(screen.queryByRole('textbox', { name: /source contents|path|url/i })).toBeNull();
});
it('vault lock clears decrypted review and answers, then requires explicit refresh', async () => {
  api.listProjects.mockResolvedValue([{ ...receipt, envelopeId: 'vault', lastJob: identity }]);
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment }); render(<FirewallMigrationTab />);
  const user = userEvent.setup(); await screen.findByRole('option', { name: 'Saved source 1 · 1.03 MB' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'project/snapshot');
  await user.selectOptions(await screen.findByRole('combobox', { name: 'NAT fact' }), 'yes');
  api.status.mockResolvedValue({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: false });
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await waitFor(() => expect(screen.queryByLabelText('Migration draft workspace')).toBeNull());
  expect(screen.getByText(/Vault locked/)).toBeTruthy(); expect(api.reassess).not.toHaveBeenCalled();
});
