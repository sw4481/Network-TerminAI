import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { FEATURES, migrationNative } from './native';
import type { AssessmentView, JobIdentity } from './native';
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
const api = vi.mocked(migrationNative);
const identity: JobIdentity = { projectId: 'p', jobId: 'j', attempt: 1, generation: 1 };
const binding = { sourceSha256: 'sha', contextKey: 'global', assessmentDigest: 'digest' };
const assessment: AssessmentView = {
  assessmentView: { selected: ['nat'], approvedDependencies: [], excluded: FEATURES.filter(f => f !== 'nat'), discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'nat', title: 'NAT source fact', reason: 'Unresolved', kind: 'enum-choice', choices: ['yes', 'unknown'], answered: false, requiresReimport: false }] },
  requirementsView: { binding, requirements: [] },
};
afterEach(() => { cleanup(); vi.resetAllMocks(); });
async function resume() {
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false });
  api.vaults.mockResolvedValue([{ id: 'v', name: 'Work', unlocked: true }]);
  api.listProjects.mockResolvedValue([{ projectId: 'p', snapshotId: 's', envelopeId: 'v', sourceSha256: 'sha', sourceByteLength: 100, lastJob: identity }]);
  api.status.mockResolvedValue({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true });
  api.review.mockResolvedValue({ kind: 'assessment', view: assessment });
  api.reassess.mockResolvedValue({ ...identity, generation: 2 });
  render(<FirewallMigrationTab />); const user = userEvent.setup();
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Saved source project' }), 'p/s');
  await screen.findByRole('combobox', { name: 'NAT source fact' });
  return user;
}
it('preserves the visible answer and its exact reassessment proposal on an unchanged baseline refresh', async () => {
  const user = await resume();
  await user.selectOptions(screen.getByRole('combobox', { name: 'NAT source fact' }), 'yes');
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  expect(screen.getByRole('combobox', { name: 'NAT source fact' })).toHaveValue('yes');
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeEnabled();
  expect(api.reassess).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Reassess with draft answers' }));
  expect(api.reassess).toHaveBeenCalledExactlyOnceWith({ identity, baselineBinding: binding, answerProposals: [{ ...binding, questionId: 'q', choice: 'yes' }] });
});
it('preserves both the visible scope draft and its native proposal on an unchanged baseline refresh', async () => {
  const user = await resume();
  await user.click(screen.getByText('Adjust categories'));
  await user.click(screen.getByRole('checkbox', { name: 'Network objects and groups' }));
  await user.click(screen.getByRole('button', { name: 'Propose reassessment' }));
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await waitFor(() => expect(api.review).toHaveBeenCalledTimes(2));
  expect(screen.getByRole('checkbox', { name: 'Network objects and groups' })).toBeChecked();
  expect(screen.getByRole('button', { name: 'Run reassessment' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Run reassessment' }));
  expect(api.reassess).toHaveBeenCalledExactlyOnceWith({ identity, baselineBinding: binding, selected: ['network_objects', 'nat'] });
});
it('resets parent and child drafts when a refresh returns a different binding', async () => {
  const user = await resume();
  await user.selectOptions(screen.getByRole('combobox', { name: 'NAT source fact' }), 'yes');
  const nextBinding = { ...binding, assessmentDigest: 'new-digest' };
  api.review.mockResolvedValue({ kind: 'assessment', view: { ...assessment, questionsView: { ...assessment.questionsView, binding: nextBinding }, requirementsView: { binding: nextBinding, requirements: [] } } });
  await user.click(screen.getByRole('button', { name: 'Refresh job status' }));
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'NAT source fact' })).toHaveValue(''));
  expect(screen.getByRole('button', { name: 'Reassess with draft answers' })).toBeDisabled();
  expect(api.reassess).not.toHaveBeenCalled();
});
it('focuses the shared region, announces the current step, and resets its scroll on each navigation without native work', async () => {
  const user = await resume();
  const region = screen.getByRole('region', { name: 'Migration step content' });
  region.scrollTop = 280;
  await user.click(screen.getByRole('button', { name: 'Back' }));
  expect(region).toHaveFocus();
  expect(region.scrollTop).toBe(0);
  expect(screen.getByText('Step 1 of 4: File')).toHaveAttribute('aria-live', 'polite');
  region.scrollTop = 190;
  await user.click(screen.getByRole('button', { name: 'Open saved review' }));
  expect(region).toHaveFocus();
  expect(region.scrollTop).toBe(0);
  expect(screen.getByText('Step 4 of 4: Review')).toHaveAttribute('aria-live', 'polite');
  expect(api.status).toHaveBeenCalledTimes(1);
  expect(api.review).toHaveBeenCalledTimes(1);
  expect(api.start).not.toHaveBeenCalled();
  expect(api.reassess).not.toHaveBeenCalled();
});
