import { afterEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import type { SourceQuestionsPanelProps } from './SourceQuestionsPanel';
const captured = vi.hoisted(() => ({ callback: undefined as SourceQuestionsPanelProps['onPropose'] | undefined }));
vi.mock('./SourceQuestionsPanel', async (original) => {
  const actual = await original<typeof import('./SourceQuestionsPanel')>();
  return { ...actual, SourceQuestionsPanel: (p: SourceQuestionsPanelProps) => {
    captured.callback = p.onPropose;
    return <actual.SourceQuestionsPanel {...p} />;
  } };
});
import userEvent from '@testing-library/user-event';
import { MigrationReviewWorkspace, type MigrationReviewWorkspaceProps } from './MigrationReviewWorkspace';

function freeze<T>(value: T): T {
  if (value && typeof value === 'object') { Object.values(value).forEach(freeze); Object.freeze(value); }
  return value;
}
function props(): MigrationReviewWorkspaceProps {
  return freeze({
    assessmentView: { selected: ['network_objects'], approvedDependencies: ['identity'], excluded: ['service_objects', 'interfaces_zones', 'static_routes', 'access_policies', 'nat', 'inspection'], discovered: { identity: 3 }, blockers: ['  <img src=x onerror=alert(1)>  '], questions: [], dependencies: [] },
    questionsView: { binding: { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' }, questions: [{ id: '__proto__', component: 'identity', title: 'Directory product', reason: '  <script>inert</script>  ', kind: 'enum-choice', choices: ['active_directory', 'other', 'unknown'], requiresReimport: false, answered: false }] },
    onProposeScope: vi.fn(), onProposeAnswer: vi.fn(),
  });
}
afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });
const box = (name: string) => {
  const summary = screen.getByText('Adjust categories');
  if (!(summary.parentElement as HTMLDetailsElement).open) fireEvent.click(summary);
  return screen.getByRole('checkbox', { name });
};

it('has useful parent-owned multi-edit drafts and emits only explicit canonical scope on request', async () => {
  const p = props(); const original = JSON.stringify(p); const user = userEvent.setup();
  render(<MigrationReviewWorkspace {...p} />);
  expect(p.onProposeScope).not.toHaveBeenCalled(); expect(p.onProposeAnswer).not.toHaveBeenCalled();
  expect(screen.getByText('Included as source dependency (unverified)')).toBeTruthy();
  await user.click(box('NAT')); await user.click(box('Service objects and groups'));
  expect(box('NAT')).toBeChecked(); expect(box('Service objects and groups')).toBeChecked();
  expect(screen.queryByText('Included as source dependency (unverified)')).toBeNull();
  expect(screen.getByLabelText('Current assessed source scope').textContent).toContain('identity');
  expect(screen.getByText(/PREVIOUS assessment/)).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Propose reassessment' }));
  expect(p.onProposeScope).toHaveBeenCalledExactlyOnceWith({ binding: p.questionsView.binding, selected: ['network_objects', 'service_objects', 'nat'] });
  expect(JSON.stringify(p)).toBe(original);
});

it('keeps only the latest pending answer, clears nonsemantically, and never resolves source questions', async () => {
  const p = props(); const user = userEvent.setup(); render(<MigrationReviewWorkspace {...p} />);
  await user.selectOptions(screen.getByRole('combobox'), 'other');
  await user.selectOptions(screen.getByRole('combobox'), 'unknown');
  expect(screen.getByRole('status')).toHaveTextContent('Pending question drafts: 1');
  expect(screen.getByText('All questions: 1; unresolved: 1; reimport required: 0.')).toBeTruthy();
  await user.selectOptions(screen.getByRole('combobox'), '');
  expect(screen.getByRole('status')).toHaveTextContent('Pending question drafts: 0');
  expect(p.onProposeAnswer).toHaveBeenLastCalledWith({ ...p.questionsView.binding, questionId: '__proto__', choice: null });
  expect(p.questionsView.questions[0].answered).toBe(false);
});

it('scope edits block answers, discard clears drafts, and empty scope remains nonexecuting', async () => {
  const p = props(); const user = userEvent.setup(); render(<MigrationReviewWorkspace {...p} />);
  await user.selectOptions(screen.getByRole('combobox'), 'other');
  await user.click(box('NAT'));
  expect(screen.queryByRole('combobox')).toBeNull();
  expect(screen.getByText(/Scope changed — reassessment needed/)).toBeTruthy();
  expect(screen.getByRole('status')).toHaveTextContent('Pending question drafts: 0');
  await user.click(screen.getByRole('button', { name: 'Discard scope draft' }));
  expect(screen.getByRole('combobox')).toHaveValue('');
  await user.click(screen.getByRole('button', { name: 'Clear selection' }));
  await user.click(screen.getByRole('button', { name: 'Propose reassessment' }));
  expect(p.onProposeScope).toHaveBeenLastCalledWith({ binding: p.questionsView.binding, selected: [] });
  expect(screen.getByText(/No categories selected/)).toBeTruthy();
});

it.each(['sourceSha256', 'contextKey', 'assessmentDigest'] as const)('resets all drafts immediately on %s change without callbacks', async (key) => {
  const p = props(); const user = userEvent.setup(); const { rerender } = render(<MigrationReviewWorkspace {...p} />);
  await user.selectOptions(screen.getByRole('combobox'), 'other');
  const next = { ...p, questionsView: { ...p.questionsView, binding: { ...p.questionsView.binding, [key]: 'new' } } };
  rerender(<MigrationReviewWorkspace {...next} />);
  expect(screen.getByRole('combobox')).toHaveValue('');
  await user.click(box('NAT'));
  rerender(<MigrationReviewWorkspace {...p} />);
  expect(box('NAT')).not.toBeChecked(); expect(screen.getByRole('combobox')).toHaveValue('');
  expect(p.onProposeAnswer).toHaveBeenCalledTimes(1); expect(p.onProposeScope).not.toHaveBeenCalled();
});

it('rejects unknown IDs, invalid choices, wrong full bindings and late callbacks without growing drafts', async () => {
  const p = props(); const user = userEvent.setup(); const { rerender } = render(<MigrationReviewWorkspace {...p} />);
  const callback = captured.callback!;
  const valid = { ...p.questionsView.binding, questionId: '__proto__', choice: 'other' };
  act(() => {
    callback({ ...valid, questionId: 'unknown' }); callback({ ...valid, choice: 'invalid' });
    for (const key of ['sourceSha256', 'contextKey', 'assessmentDigest'] as const) callback({ ...valid, [key]: 'stale' });
  });
  expect(p.onProposeAnswer).not.toHaveBeenCalled();
  await user.click(box('NAT'));
  act(() => callback(valid));
  await user.click(screen.getByRole('button', { name: 'Discard scope draft' }));
  act(() => callback(valid));
  const beforeRebind = captured.callback!;
  rerender(<MigrationReviewWorkspace {...p} questionsView={{ ...p.questionsView, binding: { ...p.questionsView.binding, contextKey: 'new' } }} />);
  act(() => beforeRebind(valid));
  expect(screen.getByRole('status')).toHaveTextContent('Pending question drafts: 0');
  expect(p.onProposeAnswer).not.toHaveBeenCalled();
});

it('uses keyboard controls and inert text with no network or native calls', async () => {
  const fetch = vi.fn(); const invoke = vi.fn(); vi.stubGlobal('fetch', fetch); vi.stubGlobal('__TAURI_INTERNALS__', { invoke });
  const p = props(); const user = userEvent.setup(); const { container } = render(<MigrationReviewWorkspace {...p} />);
  box('NAT').focus(); await user.keyboard(' '); expect(box('NAT')).toBeChecked();
  expect(container.querySelector('script, img')).toBeNull();
  expect(container.textContent).toContain('  <img src=x onerror=alert(1)>  ');
  expect(screen.getByText('Target validation: Unverified')).toBeTruthy();
  expect(fetch).not.toHaveBeenCalled(); expect(invoke).not.toHaveBeenCalled();
});
