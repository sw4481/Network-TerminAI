import { useLayoutEffect, useRef, useState } from 'react';
import { AssessmentReviewPanel, migrationFeatureLabel, type AssessmentReviewView, type MigrationFeature } from './AssessmentReviewPanel';
import { SourceQuestionsPanel, type SourceQuestionBinding, type SourceQuestionProposal, type SourceQuestionView } from './SourceQuestionsPanel';

import { RequirementsReviewPanel, type RequirementsReviewView } from './RequirementsReviewPanel';

export type MigrationReviewWorkspaceProps = Readonly<{
  requirementsView?: RequirementsReviewView;
  assessmentView: AssessmentReviewView & Required<Pick<AssessmentReviewView, 'approvedDependencies' | 'excluded'>>;
  questionsView: Readonly<{ binding: SourceQuestionBinding; questions: readonly SourceQuestionView[] }>;
  onProposeScope: (proposal: Readonly<{ binding: SourceQuestionBinding; selected: readonly MigrationFeature[] }>) => void;
  onProposeAnswer: (proposal: SourceQuestionProposal) => void;
}>;

// The complete category vocabulary, not newly discovered source facts.
const FEATURES: readonly MigrationFeature[] = ['network_objects', 'service_objects', 'interfaces_zones',
  'static_routes', 'access_policies', 'nat', 'identity', 'inspection'];
const bindingKey = (b: SourceQuestionBinding) => JSON.stringify([b.sourceSha256, b.contextKey, b.assessmentDigest]);

export function MigrationReviewWorkspace(props: MigrationReviewWorkspaceProps) {
  return <DraftWorkspace key={bindingKey(props.questionsView.binding)} {...props} />;
}

function DraftWorkspace({ assessmentView: source, questionsView, requirementsView, onProposeScope, onProposeAnswer }: MigrationReviewWorkspaceProps) {
  const { binding, questions } = questionsView;
  const [selected, setSelected] = useState<readonly MigrationFeature[]>(() => [...source.selected]);
  const [answers, setAnswers] = useState<ReadonlyMap<string, SourceQuestionProposal>>(() => new Map());
  const changed = FEATURES.some((f) => selected.includes(f) !== source.selected.includes(f));
  // Commit-time liveness + scope epoch rejects retained child callbacks, including after discard.
  const live = useRef(false);
  const epoch = useRef(0);
  const current = useRef({ binding, questions, changed });
  useLayoutEffect(() => {
    live.current = true;
    current.current = { binding, questions, changed };
    return () => { live.current = false; };
  });
  const renderedEpoch = epoch.current;
  const editScope = (next: readonly MigrationFeature[]) => {
    if (!live.current || renderedEpoch !== epoch.current) return;
    epoch.current += 1;
    setSelected(FEATURES.filter((f) => next.includes(f)));
    setAnswers(new Map());
  };
  const proposeAnswer = (proposal: SourceQuestionProposal) => {
    const now = current.current;
    if (!live.current || renderedEpoch !== epoch.current || now.changed ||
        bindingKey(proposal) !== bindingKey(now.binding)) return;
    const q = now.questions.find((item) => item.id === proposal.questionId);
    if (!q || q.answered || q.requiresReimport || q.kind !== 'enum-choice' ||
        q.choices.length === 0 || q.choices.length > 16 ||
        (proposal.choice !== null && !q.choices.includes(proposal.choice))) return;
    const copy = { ...now.binding, questionId: q.id, choice: proposal.choice };
    setAnswers((previous) => {
      const next = new Map(previous);
      if (copy.choice === null) next.delete(q.id); else next.set(q.id, copy);
      return next;
    });
    onProposeAnswer({ ...copy });
  };
  const panelView: AssessmentReviewView = changed ? {
    ...source, selected, approvedDependencies: [], excluded: FEATURES.filter((f) => !selected.includes(f)),
  } : { ...source, selected };

  return <section className="fm-assessment" aria-label="Migration draft workspace">
    <h2>Assessment overview</h2>
    <ul className="fm-review-summary" aria-label="Assessment summary">
      <li>Explicit categories: {source.selected.length}</li>
      <li>Review questions: {questions.length}</li>
      <li>Source blockers: {source.blockers.length}</li>
    </ul>
    <details className="fm-review-scope"><summary>Assessed scope · read only</summary>
    <section aria-label="Current assessed source scope">
      <p>Explicit: {source.selected.map(migrationFeatureLabel).join(', ') || 'none'}</p>
      <p>Source-approved dependencies (unverified): {source.approvedDependencies.map(migrationFeatureLabel).join(', ') || 'none'}</p>
      <p>Source exclusions: {source.excluded.map(migrationFeatureLabel).join(', ') || 'none'}</p>
    </section>
    </details>
    {changed && <>
      <h3>DRAFT explicit selection</h3>
      <p>Draft exclusions (category complement, not new assessed facts): {FEATURES.filter((f) => !selected.includes(f)).map(migrationFeatureLabel).join(', ') || 'none'}</p>
      <p role="alert">Scope changed — reassessment needed. Source dependency decisions do not carry into this draft. Old questions cannot be answered.</p>
      <p>PREVIOUS assessment counts, blockers and dependency facts below are not fresh draft results; dependency status is only a draft scope comparison.</p>
    </>}
    <AssessmentReviewPanel view={panelView} onProposeSelection={editScope} />
    <button type="button" disabled={!changed} onClick={() => editScope(source.selected)}>Discard scope draft</button>
    <button type="button" disabled={!changed} onClick={() => onProposeScope({ binding: { ...binding }, selected: [...selected] })}>Propose reassessment</button>
    <details><summary>Draft rules and validation</summary>
      <p>Trusted minimized projection only. Drafts are proposals, not accepted source inputs or execution scope.</p>
      <p>No job started. Proposing reassessment does not run analysis, save changes, approve anything or establish execution scope.</p>
      <p>Future native validation must recheck full source/context/assessment bindings, scope and questions.
      Persisted approval invalidation is not implemented here.</p>
    </details>
    <p role="status">Pending question drafts: {answers.size}. Not saved; source unresolved counts are unchanged.</p>
    {!changed && <SourceQuestionsPanel binding={binding} questions={questions}
      proposals={[...answers.values()]} onPropose={proposeAnswer} />}
    <RequirementsReviewPanel binding={binding} view={requirementsView} staleForDraft={changed} />
  </section>;
}
