import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { SourceQuestionsPanel, type SourceQuestionBinding, type SourceQuestionView, type SourceQuestionsPanelProps } from './SourceQuestionsPanel';

const binding: SourceQuestionBinding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'assessment' };
const question: SourceQuestionView = { id: 'opaque-id', component: 'identity', title: 'Directory product', reason: 'Missing source fact', kind: 'enum-choice', choices: ['active_directory', 'other', 'unknown'], requiresReimport: false, answered: false };
function props(overrides: Partial<SourceQuestionsPanelProps> = {}): SourceQuestionsPanelProps {
  return { binding, questions: [question], proposals: [], onPropose: vi.fn(), ...overrides };
}
beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(() => { throw new Error('Network forbidden'); }));
  vi.stubGlobal('__TAURI_INTERNALS__', { invoke: vi.fn(() => { throw new Error('IPC forbidden'); }) });
});
afterEach(() => {
  expect(fetch).not.toHaveBeenCalled();
  expect((window as unknown as { __TAURI_INTERNALS__: { invoke: ReturnType<typeof vi.fn> } }).__TAURI_INTERNALS__.invoke).not.toHaveBeenCalled();
  cleanup(); vi.unstubAllGlobals();
});
it('starts with an explicit placeholder and emits only bound literal proposals, including separate clear', async () => {
  const p = props(); const user = userEvent.setup(); render(<SourceQuestionsPanel {...p} />);
  const select = screen.getByRole('combobox', { name: question.title });
  expect(select).toHaveValue(''); expect(screen.getByRole('option', { name: 'Choose a source fact…' })).toBeTruthy();
  expect(p.onPropose).not.toHaveBeenCalled();
  await user.tab(); expect(select).toHaveFocus();
  await user.selectOptions(select, 'active_directory');
  expect(p.onPropose).toHaveBeenLastCalledWith({ ...binding, questionId: question.id, choice: 'active_directory' });
  await user.selectOptions(select, '');
  expect(p.onPropose).toHaveBeenLastCalledWith({ ...binding, questionId: question.id, choice: null });
  expect(select).toHaveValue(''); // Parent, not local state, owns proposals.
});
it.each(['sourceSha256', 'contextKey', 'assessmentDigest'] as const)('ignores stale controlled proposals after %s changes', (key) => {
  const p = props({ proposals: [{ ...binding, questionId: question.id, choice: 'other' }] });
  const { rerender } = render(<SourceQuestionsPanel {...p} />);
  expect(screen.getByRole('combobox')).toHaveValue('other');
  rerender(<SourceQuestionsPanel {...p} binding={{ ...binding, [key]: 'changed' }} />);
  expect(screen.getByRole('combobox')).toHaveValue(''); expect(p.onPropose).not.toHaveBeenCalled();
});
it('rejects non-whitelisted drafts and events; unknown remains unresolved', async () => {
  const p = props({ proposals: [{ ...binding, questionId: question.id, choice: 'invented' }] });
  const { rerender } = render(<SourceQuestionsPanel {...p} />);
  const select = screen.getByRole('combobox'); expect(select).toHaveValue('');
  const option = document.createElement('option'); option.value = 'invented'; select.appendChild(option);
  fireEvent.change(select, { target: { value: 'invented' } }); expect(p.onPropose).not.toHaveBeenCalled();
  await userEvent.setup().selectOptions(select, 'unknown');
  expect(p.onPropose).toHaveBeenLastCalledWith({ ...binding, questionId: question.id, choice: 'unknown' });
  rerender(<SourceQuestionsPanel {...p} proposals={[{ ...binding, questionId: question.id, choice: 'unknown' }]} />);
  expect(screen.getByText(/Unknown remains unresolved/)).toBeTruthy();
});
it('offers no bypass for reimport, relationship, ambiguous, empty or oversized choices', () => {
  const rows: SourceQuestionView[] = [
    { ...question, id: 'reimport', requiresReimport: true },
    { ...question, id: 'relationship', kind: 'relationship' },
    { ...question, id: 'ambiguous', kind: 'ambiguous' },
    { ...question, id: 'empty', choices: [] },
    { ...question, id: 'oversized', choices: Array.from({ length: 17 }, (_, i) => `value${i}`) },
  ];
  render(<SourceQuestionsPanel {...props({ questions: rows })} />);
  expect(screen.queryByRole('combobox')).toBeNull(); expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.getByText('All questions: 5; unresolved: 5; reimport required: 1.')).toBeTruthy();
  expect(screen.getAllByText(/Unresolved —/)).toHaveLength(5);
});
it('shows answered source facts without inventing an answer or independent verification', () => {
  render(<SourceQuestionsPanel {...props({ questions: [{ ...question, answered: true }, { ...question, id: 'provided', answered: true, displayAnswer: 'unknown' }] })} />);
  expect(screen.queryByRole('combobox')).toBeNull(); expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.getAllByText('Answered source fact — not independently verified.')).toHaveLength(2);
  expect(screen.getByText('Answer display not supplied.')).toBeTruthy();
  expect(screen.getByText('Source answer: unknown')).toBeTruthy();
  expect(screen.getByText(/Source coverage: unresolved/)).toBeTruthy();
});
it('renders titles, reasons and choices as inert text', () => {
  const injection = '<img src=x onerror=alert(1)>';
  const { container } = render(<SourceQuestionsPanel {...props({ questions: [{ ...question, title: injection, reason: injection, choices: [injection] }] })} />);
  expect(screen.getByRole('combobox', { name: injection })).toBeTruthy();
  expect(screen.getByRole('option', { name: injection })).toBeTruthy();
  expect(container.querySelector('img,script')).toBeNull();
});
it('caps visible questions while counting unresolved and reimport across all questions, never counting proposals as answers', () => {
  const questions = Array.from({ length: 52 }, (_, i) => ({ ...question, id: `q${i}`, title: `Question ${i}`, answered: i < 50, displayAnswer: i < 50 ? 'active_directory' : undefined, requiresReimport: i === 51 }));
  render(<SourceQuestionsPanel {...props({ questions, proposals: [{ ...binding, questionId: 'q50', choice: 'other' }] })} />);
  expect(screen.getAllByRole('group')).toHaveLength(50);
  expect(screen.queryByText('Question 50')).toBeNull();
  expect(screen.getByText('All questions: 52; unresolved: 2; reimport required: 1.')).toBeTruthy();
  expect(screen.getByText(/Only the first 50 questions are shown; review is incomplete/)).toBeTruthy();
  expect(screen.getByText(/not approval or a material override/)).toBeTruthy();
});
