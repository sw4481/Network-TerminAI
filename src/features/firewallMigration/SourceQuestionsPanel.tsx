import { useId } from 'react';
import './AssessmentReviewPanel.css';

export type SourceQuestionBinding = Readonly<{
  sourceSha256: string;
  contextKey: string;
  assessmentDigest: string;
}>;

export type SourceQuestionView = Readonly<{
  id: string;
  component: 'nat' | 'identity' | 'inspection';
  title: string;
  reason: string;
  kind: 'enum-choice' | 'relationship' | 'ambiguous';
  choices: readonly string[];
  requiresReimport: boolean;
  answered: boolean;
  displayAnswer?: string;
}>;

export type SourceQuestionProposal = SourceQuestionBinding & Readonly<{
  questionId: string;
  choice: string | null;
}>;

export type SourceQuestionsPanelProps = Readonly<{
  binding: SourceQuestionBinding;
  questions: readonly SourceQuestionView[];
  proposals: readonly SourceQuestionProposal[];
  onPropose: (proposal: SourceQuestionProposal) => void;
}>;

// Minimized presentation only: the future parent must project validated v3 facts.
export function SourceQuestionsPanel({ binding, questions, proposals, onPropose }: SourceQuestionsPanelProps) {
  const id = useId();
  const unresolved = questions.filter((q) => !q.answered || q.requiresReimport || q.displayAnswer === undefined || q.displayAnswer === 'unknown').length;
  const reimport = questions.filter((q) => q.requiresReimport).length;
  return <section className="fm-assessment" aria-label="Source questions">
    <h2>Source questions</h2>
    <p>Source-fact proposals only — not approval or a material override. Nothing is saved or executed.</p>
    <p>Source coverage: unresolved. Effective behavior: unresolved. Target equivalence: unresolved. AD enforcement: unresolved.</p>
    <p>No verification or wizard readiness is established. Native validation must check the question, source, context and decision again.</p>
    <p>All questions: {questions.length}; unresolved: {unresolved}; reimport required: {reimport}.</p>
    <p>Proposals do not resolve questions; answered source facts are not independent verification.</p>
    {questions.length === 0 && <p>No questions supplied; unresolved facts may remain.</p>}
    {/* ponytail: show 50 rows; a separately approved paged parent is needed for larger reviews. */}
    <div className="fm-assessment-categories">{questions.slice(0, 50).map((q, index) => {
      const editable = !q.answered && !q.requiresReimport && q.kind === 'enum-choice' &&
        q.choices.length > 0 && q.choices.length <= 16;
      // Ordered proposal history: the latest full-binding match wins, including null clears.
      let draft: SourceQuestionProposal | undefined;
      for (let i = proposals.length - 1; i >= 0; i -= 1) {
        const p = proposals[i];
        if (p.questionId === q.id && p.sourceSha256 === binding.sourceSha256 &&
            p.contextKey === binding.contextKey && p.assessmentDigest === binding.assessmentDigest) {
          draft = p;
          break;
        }
      }
      const choice = editable && draft?.choice != null && q.choices.includes(draft.choice) ? draft.choice : '';
      const noteId = `${id}-${index}-note`;
      return <fieldset key={q.id}>
        <legend>{q.title}</legend>
        <p>{q.component}</p>
        <p>{q.reason}</p>
        {q.answered && <>
          <p>Answered source fact — not independently verified.</p>
          <p>{q.displayAnswer === undefined ? 'Answer display not supplied.' : `Source answer: ${q.displayAnswer}`}</p>
        </>}
        {q.requiresReimport ? <p>Unresolved — source reimport required; no answer bypass is available.</p> :
          !q.answered && !editable && <p>Unresolved — a validated enum choice is unavailable; relationship or ambiguous mappings require separate review or source reimport.</p>}
        {editable && <>
          <label htmlFor={`${id}-${index}`}>{q.title}</label>
          <select id={`${id}-${index}`} value={choice} aria-describedby={noteId} onChange={(event) => {
            const value = event.currentTarget.value;
            if (value !== '' && !q.choices.includes(value)) return;
            onPropose({ sourceSha256: binding.sourceSha256, contextKey: binding.contextKey,
              assessmentDigest: binding.assessmentDigest, questionId: q.id, choice: value === '' ? null : value });
          }}>
            <option value="">Choose a source fact…</option>
            {q.choices.map((value) => <option key={value} value={value}>{value}</option>)}
          </select>
          <p id={noteId}>Selection proposes a source fact only; clear selection is not a semantic answer.</p>
        </>}
        {(choice === 'unknown' || q.displayAnswer === 'unknown') && <p className="fm-assessment-warning">Unknown remains unresolved; no verification is established.</p>}
      </fieldset>;
    })}</div>
    {questions.length > 50 && <p>Only the first 50 questions are shown; review is incomplete. Hidden questions remain in the all-question summary.</p>}
  </section>;
}
