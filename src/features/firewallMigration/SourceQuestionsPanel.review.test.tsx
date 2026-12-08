import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { SourceQuestionsPanel, type SourceQuestionProposal, type SourceQuestionView } from './SourceQuestionsPanel';

const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' } as const;
const question: SourceQuestionView = { id: 'q', component: 'identity', title: 'Directory product', reason: 'Missing fact', kind: 'enum-choice', choices: ['active_directory', 'other', 'unknown'], requiresReimport: false, answered: false };
afterEach(cleanup);

it('counts answered-without-display conservatively, while known displayed answers can leave the unresolved count', () => {
  render(<SourceQuestionsPanel binding={binding} questions={[
    { ...question, answered: true },
    { ...question, id: 'known', answered: true, displayAnswer: 'active_directory' },
    { ...question, id: 'unknown', answered: true, displayAnswer: 'unknown' },
  ]} proposals={[]} onPropose={vi.fn()} />);
  expect(screen.getByText('All questions: 3; unresolved: 2; reimport required: 0.')).toBeTruthy();
  expect(screen.getByText('Answer display not supplied.')).toBeTruthy();
  expect(screen.getAllByText('Answered source fact — not independently verified.')).toHaveLength(3);
});

it.each(['other', null])('uses the latest fully bound proposal %s, including clear, without mutating the readonly history', (latest) => {
  const changed: SourceQuestionProposal = Object.freeze({ ...binding, questionId: 'q', choice: latest });
  const cleared: SourceQuestionProposal = Object.freeze({ ...binding, questionId: 'q', choice: null });
  const history: readonly SourceQuestionProposal[] = Object.freeze([
    Object.freeze({ ...binding, questionId: 'q', choice: 'active_directory' }), changed,
  ]);
  const onPropose = vi.fn();
  const { rerender } = render(<SourceQuestionsPanel binding={binding} questions={[question]} proposals={history} onPropose={onPropose} />);
  expect(screen.getByRole('combobox')).toHaveValue(latest ?? '');
  const withClear = Object.freeze([...history, cleared]);
  rerender(<SourceQuestionsPanel binding={binding} questions={[question]} proposals={withClear} onPropose={onPropose} />);
  expect(screen.getByRole('combobox')).toHaveValue('');
  const withUnrelated = Object.freeze([...withClear,
    ...(['sourceSha256', 'contextKey', 'assessmentDigest'] as const).map((key) => Object.freeze({ ...binding, [key]: 'stale', questionId: 'q', choice: 'unknown' })),
    Object.freeze({ ...binding, questionId: 'other-question', choice: 'unknown' }),
  ]);
  rerender(<SourceQuestionsPanel binding={binding} questions={[question]} proposals={withUnrelated} onPropose={onPropose} />);
  expect(screen.getByRole('combobox')).toHaveValue('');
  expect(history).toEqual([{ ...binding, questionId: 'q', choice: 'active_directory' }, changed]);
  expect(withClear).toEqual([...history, cleared]);
  expect(onPropose).not.toHaveBeenCalled();
});
