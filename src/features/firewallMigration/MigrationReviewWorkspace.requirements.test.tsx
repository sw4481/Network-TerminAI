import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MigrationReviewWorkspace, type MigrationReviewWorkspaceProps } from './MigrationReviewWorkspace';

afterEach(cleanup);
const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' };
const requirement = { id: 'r', component: 'identity' as const, family: 'identity' as const, label: 'Directory prerequisite', status: 'UNVERIFIED' as const };
const props = () => ({
  assessmentView: { selected: ['network_objects'], approvedDependencies: [], excluded: [], discovered: {}, blockers: [], questions: [], dependencies: [] },
  questionsView: { binding, questions: [{ id: 'q', component: 'identity', title: 'Directory product', reason: 'Unknown', kind: 'enum-choice', choices: ['other'], answered: false, requiresReimport: false }] },
  requirementsView: { binding, requirements: [requirement] },
  onProposeAnswer: vi.fn(), onProposeScope: vi.fn(),
} satisfies MigrationReviewWorkspaceProps);

it('renders supplied requirements without changing source question counts or auto-calling callbacks, and retains previous facts on scope edits', async () => {
  const p = props(); const user = userEvent.setup(); render(<MigrationReviewWorkspace {...p} />);
  expect(screen.getByText('Directory prerequisite')).toBeTruthy();
  expect(screen.getByText('All questions: 1; unresolved: 1; reimport required: 0.')).toBeTruthy();
  const region = screen.getByRole('region', { name: 'Target/runtime requirements review' });
  expect(within(region).queryByRole('button')).toBeNull();
  await user.selectOptions(screen.getByRole('combobox'), 'other');
  expect(screen.getByRole('status')).toHaveTextContent('Pending question drafts: 1');
  expect(within(region).getByText('UNVERIFIED')).toBeTruthy();
  await user.click(screen.getByText('Adjust categories'));
  await user.click(screen.getByRole('checkbox', { name: 'NAT' }));
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(within(region).getByText(/PREVIOUS assessment — not fresh draft requirements/)).toBeTruthy();
  expect(within(region).getByText('Directory prerequisite')).toBeTruthy();
  expect(screen.getAllByRole('alert')).toHaveLength(1);
  expect(p.onProposeScope).not.toHaveBeenCalled();
  expect(p.onProposeAnswer).toHaveBeenCalledTimes(1);
});
