import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AssessmentReviewPanel } from './AssessmentReviewPanel';
import { MigrationReviewWorkspace } from './MigrationReviewWorkspace';
import type { MigrationReviewWorkspaceProps } from './MigrationReviewWorkspace';
afterEach(cleanup);
const props: MigrationReviewWorkspaceProps = {
  assessmentView: { selected: ['access_policies'], approvedDependencies: ['identity'], excluded: ['static_routes'], discovered: {}, blockers: ['Retained policy blocker'], questions: ['Resolve source policy'], dependencies: [{ dependent: 'access_policies', required: 'identity', reason: 'Directory binding' }] },
  questionsView: { binding: { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' }, questions: [] },
  onProposeAnswer: vi.fn(), onProposeScope: vi.fn(),
};
it('keeps source-backed blockers, questions and dependencies visible while category adjustment starts collapsed', async () => {
  render(<AssessmentReviewPanel view={props.assessmentView} onProposeSelection={vi.fn()} />);
  expect(screen.getByText('Retained policy blocker')).toBeVisible();
  expect(screen.getByText('Resolve source policy')).toBeVisible();
  expect(screen.getByText('Directory binding')).toBeVisible();
  expect(screen.getByText(/Source-backed review/)).toBeVisible();
  expect(screen.getByText('Adjust categories').closest('details')).not.toHaveAttribute('open');
  for (const checkbox of screen.getAllByRole('checkbox')) expect(checkbox).not.toBeVisible();
  await userEvent.setup().click(screen.getByText('Adjust categories'));
  expect(screen.getByRole('checkbox', { name: 'Access-control policies/rules' })).toBeChecked();
});
it('summarizes supplied facts and exposes human-readable assessed scope without raw category IDs', async () => {
  render(<MigrationReviewWorkspace {...props} />);
  expect(screen.getByText('Explicit categories: 1')).toBeVisible();
  expect(screen.getByText('Review questions: 0')).toBeVisible();
  expect(screen.getByText('Source blockers: 1')).toBeVisible();
  const scope = screen.getByLabelText('Current assessed source scope');
  expect(scope.closest('details')).not.toHaveAttribute('open');
  await userEvent.setup().click(screen.getByText('Assessed scope · read only'));
  expect(scope).toBeVisible();
  expect(scope.textContent).toContain('Access-control policies/rules');
  expect(scope.textContent).toContain('AD identity bindings and prerequisites');
  expect(scope.textContent).toContain('Static routes');
  expect(scope.textContent).not.toMatch(/access_policies|static_routes/);
  expect(screen.queryByText('DRAFT explicit selection')).toBeNull();
});
