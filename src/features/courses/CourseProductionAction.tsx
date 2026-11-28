import { useEffect, useId, useRef, useState } from 'react';
import { courseCall, isActiveJob, money, parseMicros } from './api';
import { Field, type RunCourseAction } from './CoursesWorkspace';
import type { Approval, Budget, Capabilities, CourseDetail, Job, PricingPolicy, Syllabus } from './types';

type Props = {
  detail: CourseDetail; plan: Syllabus; capabilities: Capabilities | null;
  complete: boolean; blockers: string[]; dirty: boolean; loading: boolean;
  busy: boolean; run: RunCourseAction; onShowProgress?: (job?: Job) => void;
};

const emptyPaidTerms = { policy: '', currency: '', ceiling: '', input: '', output: '', provenance: '' };

export function CourseProductionAction({ detail, plan, capabilities, complete, blockers, dirty, loading, busy, run, onShowProgress }: Props) {
  const helpId = useId();
  // Production authorization is deliberately separate from source-analysis consent.
  const scope = JSON.stringify([detail.course, detail.sources, plan, dirty, capabilities?.generation, complete, blockers, loading, detail.costs, detail.jobs.map(job => [job.id, job.revision, job.state])]);
  const current = useRef(scope);
  const version = useRef(0);
  if (current.current !== scope) { current.current = scope; version.current += 1; }
  const binding = `${version.current}:${scope}`;
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const flight = useRef(false);
  const [pending, setPending] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [approved, setApproved] = useState<{ scope: string; value: Approval } | null>(null);
  const [started, setStarted] = useState<{ scope: string; job: Job } | null>(null);
  const [noChargeScope, setNoChargeScope] = useState('');
  const [paidTerms, setPaidTerms] = useState({ ...emptyPaidTerms, scope: '' });
  // Scope changes render empty terms immediately, before any effect or further click.
  const paid = paidTerms.scope === binding ? paidTerms : { ...emptyPaidTerms, scope: binding };
  const { policy, currency, ceiling, input, output, provenance } = paid;
  const editPaid = (patch: Partial<typeof emptyPaidTerms>) => setPaidTerms({ ...paid, ...patch, scope: binding });
  const [unknownScope, setUnknownScope] = useState('');
  const noCharge = noChargeScope === binding;
  const acceptUnknown = noCharge || unknownScope === binding;
  const retainedApproval = approved?.scope === binding ? approved.value : null;
  const activeApproval = detail.course.active_approval_id && detail.content_approval_bound === true ? detail.course.active_approval_id : null;
  const approvalUnknown = !retainedApproval && !!detail.course.active_approval_id && typeof detail.content_approval_bound !== 'boolean';
  const generation = detail.jobs.find(job => job.kind === 'generation' && (isActiveJob(job) || job.revision === detail.course.revision)) ?? (started?.scope === binding ? started.job : null);
  const activeJob = detail.jobs.find(isActiveJob);
  let budget: Budget | null = null;
  let pricing: PricingPolicy | null = null;
  try {
    if (noCharge) {
      budget = { currency: /^[A-Z]{3}$/.test(detail.costs.currency ?? '') ? detail.costs.currency! : 'USD', limit_micros: detail.costs.authorized_micros ?? detail.costs.known_micros + detail.costs.held_micros };
      pricing = { kind: 'no_provider_charge', currency: budget.currency, provenance: 'User verified the saved production configuration has no provider monetary charge.', acknowledged: true };
    } else if (/^[A-Z]{3}$/.test(currency) && policy === 'metered') {
      budget = { currency, limit_micros: parseMicros(ceiling) };
      if (provenance.trim() && /^\d+$/.test(input) && /^\d+$/.test(output) && Number.isSafeInteger(Number(input)) && Number.isSafeInteger(Number(output))) {
        pricing = { kind: 'metered', currency, input_micros_per_million: Number(input), output_micros_per_million: Number(output), provenance: provenance.trim() };
      }
    }
  } catch { /* Incomplete fields never authorize production. */ }
  const needsApproval = !retainedApproval && !activeApproval && !approvalUnknown;
  const reasons = [
    ...(detail.course.plan && (detail.course.plan.provider.config_fingerprint !== plan.provider.config_fingerprint || detail.course.plan.source_fingerprint !== plan.source_fingerprint) ? ['The saved provider or source scope changed. Reload the saved syllabus before generation.'] : []),
    ...(busy || activeJob ? ['Wait for the current course operation to finish.'] : []),
    ...(loading ? ['Load the saved syllabus successfully before generation.'] : []),
    ...(dirty ? ['Save or discard your syllabus edits before generation.'] : []),
    ...(!complete || blockers.length ? ['Resolve the analysis and coverage blockers before generation.', ...blockers] : []),
    ...(!['vllm', 'openai', 'nvidia'].includes(plan.provider.provider) ? ['Native generation requires a supported OpenAI-compatible saved provider (vllm, openai or nvidia).'] : []),
    ...(!capabilities?.generation?.available ? [`Native compiler unavailable: ${capabilities?.generation?.reason ?? 'checking the separately installed compiler…'}`] : []),
    ...(detail.costs.unknown_count > 0 ? ['Reconcile outstanding unknown requests in Spending and budget before generation.'] : []),
    ...(detail.costs.overrun ? ['The course spending ceiling has been exceeded. Review Spending and budget before generation.'] : []),
    ...(needsApproval && (!budget || !pricing) ? ['Explicitly verify no provider charge or enter a metered tariff and cumulative course-total ceiling below.'] : []),
    ...(needsApproval && !plan.production_estimate.known && !acceptUnknown ? ['Acknowledge the unknown production estimate before approval.'] : []),
    ...(needsApproval && budget && (budget.limit_micros < detail.costs.known_micros + detail.costs.held_micros || (detail.costs.currency && budget.currency !== detail.costs.currency)) ? ['The ceiling must cover cumulative known and held spending in the ledger currency.'] : []),
    ...(needsApproval && budget && pricing?.kind === 'metered' && plan.production_estimate.currency && plan.production_estimate.currency !== budget.currency ? ['The production estimate and spending authorization must use the same currency.'] : []),
    ...(needsApproval && budget && pricing?.kind === 'metered' && (plan.production_estimate.maximum_micros ?? plan.production_estimate.estimated_micros ?? 0) > budget.limit_micros - detail.costs.known_micros - detail.costs.held_micros ? ['The production estimate exceeds the remaining cumulative spending ceiling.'] : []),
  ];
  const start = () => {
    if (flight.current || reasons.length || generation || approvalUnknown) return;
    flight.current = true;
    setPending(true); setFailure(null);
    const clickedVersion = version.current;
    const stillCurrent = () => mounted.current && version.current === clickedVersion;
    void run(async () => {
      let phase = 'Approval';
      try {
        let approvalId = retainedApproval?.id ?? activeApproval;
        let revision = retainedApproval?.revision ?? detail.course.revision;
        if (!approvalId) {
          const result = await courseCall('course_plan_approve', {
            course_id: detail.course.id, expected_revision: detail.course.revision,
            fingerprint: detail.course.fingerprint, provider_fingerprint: plan.provider.config_fingerprint,
            budget: budget!, pricing: pricing!, accept_unknown_pricing: acceptUnknown,
          });
          if (!stillCurrent()) throw Error('Course scope changed during approval. Review the saved syllabus before starting generation.');
          setApproved({ scope: binding, value: result });
          approvalId = result.id; revision = result.revision;
        }
        phase = 'Generation start';
        if (!stillCurrent()) throw Error('Course scope changed. Review the saved syllabus before starting generation.');
        const job = await courseCall('course_generate_start', { course_id: detail.course.id, expected_revision: revision, approval_id: approvalId });
        if (stillCurrent()) { setStarted({ scope: binding, job }); onShowProgress?.(job); }
      } catch (error) {
        if (mounted.current) setFailure(`${phase} failed: ${String(error)}`);
        throw error; // Workspace reports this too, but intentionally swallows its rejection.
      }
    }).finally(() => { flight.current = false; if (mounted.current) setPending(false); });
  };
  return <><section className="courses-production-action" aria-label="Approve and generate course">
    <h4>{generation ? 'Course production' : approvalUnknown ? 'Verify production approval' : needsApproval ? 'Approve your syllabus and generate' : 'Your syllabus is approved'}</h4>
    <p><strong>{plan.lessons.length} lessons</strong> · {plan.lessons.filter(lesson => lesson.video.selected).length} selected videos · all-section coverage recorded · {plan.exclusions.length} exclusions · {plan.conflicts.length} source conflicts</p>
    <p>Saved production destination: <strong>{plan.provider.provider} / {plan.provider.model}</strong> · {plan.provider.destination}</p>
    {generation ? <><p>Generation {generation.state.replace(/_/g, ' ')}. Use the existing job for progress, saved drafts and recovery; no new whole-course job will be started.</p><button className="courses-primary" onClick={() => onShowProgress?.()}>View course progress and recovery</button></> : approvalUnknown ? <><p>Approval status could not be verified.</p><p>Refresh the saved approval metadata before authorizing any production requests. Refreshing does not approve or start generation.</p><button disabled={busy || pending} onClick={() => void run()}>Refresh approval status</button>{!!reasons.length && <ul aria-label="Generation requirements">{reasons.map((reason, index) => <li key={`${index}:${reason}`}>{reason}</li>)}</ul>}</> : <>
      {needsApproval && <>
        <p id={helpId}>By clicking “Approve syllabus &amp; generate”, you approve this saved lesson sequence, coverage, exclusions, conflicts, video scope and production destination, and authorize generation under the pricing below. This does not authorize a new source analysis. Drafts still need source review.</p>
        {detail.content_approval_bound === false && <p>Historical approval is not bound to retained source text. This creates a new source-bound revision and approval; historical outputs are not re-certified.</p>}
        {!!plan.exclusions.length && <p>Exclusions: {plan.exclusions.join('; ')}</p>}
        {!!plan.conflicts.length && <p>Source conflicts: {plan.conflicts.join('; ')}</p>}
        <fieldset disabled={busy || pending || !!activeJob}>
          <legend>Production authorization</legend>
          <label className="courses-check"><input type="checkbox" checked={noCharge} onChange={event => { setNoChargeScope(event.target.checked ? binding : ''); editPaid({ policy: '' }); }} />I verified the saved production configuration has no provider monetary charge. This applies only to {plan.provider.model} at {plan.provider.destination} (configuration {plan.provider.config_fingerprint}). I acknowledge usage estimates may be unknown and the spending ledger still applies; a local address alone is not proof.</label>
          {!noCharge && <>
            <Field label="Production pricing policy"><select value={policy} onChange={event => editPaid({ policy: event.target.value })}><option value="">Choose a pricing policy</option><option value="metered">User-supplied metered tariff</option></select></Field>
            {policy === 'metered' && <>
              <Field label="Production currency"><input maxLength={3} value={currency} onChange={event => editPaid({ currency: event.target.value })} /></Field>
              <Field label="Production course-total spending ceiling"><input inputMode="decimal" value={ceiling} onChange={event => editPaid({ ceiling: event.target.value })} /></Field>
              <Field label="Production input micros per million tokens"><input inputMode="numeric" value={input} onChange={event => editPaid({ input: event.target.value })} /></Field>
              <Field label="Production output micros per million tokens"><input inputMode="numeric" value={output} onChange={event => editPaid({ output: event.target.value })} /></Field>
              <Field label="Production tariff provenance"><input value={provenance} onChange={event => editPaid({ provenance: event.target.value })} /></Field>
              <p>Ceilings are cumulative, not top-ups. Tariffs are estimates, not a provider hard cap. Submitted work may still charge after cancellation.</p>
            </>}
            {!plan.production_estimate.known && <label className="courses-check"><input type="checkbox" checked={unknownScope === binding} onChange={event => setUnknownScope(event.target.checked ? binding : '')} />I acknowledge the unknown production price/usage estimate; this does not waive the spending ledger.</label>}
          </>}
          {budget && <p>Cumulative course-total ceiling: {money(budget.limit_micros, budget.currency)}.</p>}
        </fieldset>
      </>}
      {failure && <p role="alert">{failure}</p>}
      {!!reasons.length && <ul aria-label="Generation requirements">{reasons.map((reason, index) => <li key={`${index}:${reason}`}>{reason}</li>)}</ul>}
      {pending && <p role="status">{approved || activeApproval ? 'Starting generation…' : 'Approving syllabus, then starting generation…'}</p>}
    </>}
  </section>{!generation && !approvalUnknown && <div className="courses-production-primary"><button className="courses-primary" aria-describedby={needsApproval ? helpId : undefined} disabled={pending || reasons.length > 0} onClick={start}>{pending ? 'Starting course…' : needsApproval ? 'Approve syllabus & generate' : retainedApproval ? 'Start generation' : 'Generate course'}</button></div>}</>;
}
