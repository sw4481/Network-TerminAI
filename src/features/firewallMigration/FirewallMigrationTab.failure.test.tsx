import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { FEATURES, migrationNative } from './native';
import type { JobIdentity, JobStatus } from './native';

vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
const api = vi.mocked(migrationNative);
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it.each([
  { state: 'failed', reason: 'This run did not record a failure reason.' },
  { state: 'interrupted', reason: 'This run did not record a failure reason.' },
  { state: 'failed', resultAvailable: true, reason: 'This run did not record a failure reason.' },
  { state: 'failed', diagnosticCode: 'FW_DIAG_WORKER_INVALID_ANALYSIS_INPUTS', diagnosticStage: 'worker', reason: 'The assessment worker could not validate its inputs or generated assessment.' },
] as const)('explains $state analysis ($reason) and gives navigation-only recovery', async scenario => {
  const discoveryJob: JobIdentity = { projectId: 'synthetic-project', jobId: 'discovery-job', attempt: 1, generation: 1 };
  const analysisJob: JobIdentity = { ...discoveryJob, jobId: 'analysis-job', generation: 2 };
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'synthetic-vault', name: 'Synthetic vault', unlocked: true }]);
  api.listProjects.mockResolvedValue([]);
  api.chooseImport.mockResolvedValue({ dismissed: false, projectId: discoveryJob.projectId, snapshotId: 'synthetic-snapshot', sourceSha256: 'synthetic-sha', sourceByteLength: 100 });
  api.start.mockResolvedValueOnce(discoveryJob).mockResolvedValueOnce(analysisJob);
  // Legacy persisted statuses deliberately have no diagnostic fields or invented reason.
  const diagnostics = 'diagnosticCode' in scenario ? { diagnosticCode: scenario.diagnosticCode, diagnosticStage: scenario.diagnosticStage } : {};
  api.status.mockImplementation(async identity => ({
    identity, state: identity.jobId === discoveryJob.jobId ? 'finished' : scenario.state,
    owned: true, cancellationRequested: false,
    resultAvailable: identity.jobId === discoveryJob.jobId || ('resultAvailable' in scenario && scenario.resultAvailable), vaultUnlocked: true,
    ...(identity.jobId === analysisJob.jobId ? diagnostics : {}),
  } satisfies JobStatus));
  api.review.mockResolvedValue({ kind: 'discovery', view: {
    kind: 'discovery', contexts: [], requiresContextBinding: true,
    sourceMetadata: { version: null, build: null, completeness: 'unknown' },
  } });

  render(<FirewallMigrationTab />);
  const user = userEvent.setup();
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'synthetic-vault');
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  expect(api.start).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Source context' }), 'vdom');
  await user.type(screen.getByRole('textbox', { name: 'Actual VDOM name' }), 'synthetic-context');
  await user.click(screen.getByRole('checkbox', { name: 'Bind this unwrapped source to my chosen context' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  await user.click(screen.getByRole('checkbox', { name: 'Network objects and groups' }));
  await user.click(screen.getByRole('button', { name: 'Back' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  expect(api.start).toHaveBeenCalledExactlyOnceWith({
    projectId: discoveryJob.projectId, snapshotId: 'synthetic-snapshot', kind: 'discover',
  });
  expect(api.status).toHaveBeenCalledExactlyOnceWith(discoveryJob);
  expect(api.review).toHaveBeenCalledExactlyOnceWith(discoveryJob);

  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  expect(await screen.findByText(`Job state: ${scenario.state}`)).toBeVisible();
  expect(screen.getByText('Step 4 of 4: Review')).toBeVisible();
  expect(api.start).toHaveBeenCalledTimes(2);
  expect(api.start).toHaveBeenLastCalledWith({
    projectId: discoveryJob.projectId, snapshotId: 'synthetic-snapshot', kind: 'analyze',
    context: { kind: 'vdom', vdom: 'synthetic-context' }, bindUnwrapped: true,
    selected: FEATURES.filter(feature => feature !== 'network_objects'),
  });
  expect(api.status).toHaveBeenLastCalledWith(analysisJob);
  expect(api.review).toHaveBeenCalledTimes(1);
  expect(api.reassess).not.toHaveBeenCalled();

  const review = screen.getByRole('region', { name: 'Migration step content' });
  const failure = within(review).getByRole('alert');
  expect(failure).toBeVisible();
  expect(failure).toHaveTextContent(scenario.state === 'failed' ? 'Assessment failed' : 'Assessment interrupted');
  expect(failure).toHaveTextContent(scenario.reason);
  expect(failure).toHaveTextContent(/review.*context.*Scope/i);
  expect(within(review).queryByText(/No assessment is available.*Choose a source context and scope to begin/i)).toBeNull();
  if ('diagnosticCode' in scenario) {
    await user.click(within(failure).getByText('Technical details'));
    expect(within(failure).getByText(`Code: ${scenario.diagnosticCode} · Stage: ${scenario.diagnosticStage}`)).toBeVisible();
  } else expect(within(failure).queryByText('Technical details')).toBeNull();
  await user.click(within(failure).getByRole('button', { name: 'Review source context' }));
  expect(screen.getByRole('combobox', { name: 'Source context' })).toHaveValue('vdom');
  expect(screen.getByRole('textbox', { name: 'Actual VDOM name' })).toHaveValue('synthetic-context');
  await user.click(screen.getByRole('button', { name: 'Back to Scope' }));
  expect(screen.getByRole('checkbox', { name: 'Network objects and groups' })).not.toBeChecked();
  expect(api.start).toHaveBeenCalledTimes(2);
  expect(api.status).toHaveBeenCalledTimes(2);
  expect(api.review).toHaveBeenCalledTimes(1);
  expect(api.reassess).not.toHaveBeenCalled();
});
