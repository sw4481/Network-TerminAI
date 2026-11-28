import { useEffect, useId, useRef, useState } from 'react';
import { courseCall, isActiveJob, money, parseMicros } from './api';
import { CourseProductionAction } from './CourseProductionAction';
import type { AnalysisDisclosure, Budget, Capabilities, CourseDetail, CoverageEntry, Job, PricingPolicy, Syllabus } from './types';
import { Field, GenerationProgress, Notice, type RunCourseAction } from './CoursesWorkspace';

type Props = { detail: CourseDetail; capabilities: Capabilities | null; run: RunCourseAction; busy: boolean; showCosts?: boolean; onShowCosts?: () => void; onDirtyChange?: (dirty: boolean) => void; onShowProgress?: (job?: Job) => void };
export function CoursePlan({ detail, capabilities, run, busy, showCosts = true, onShowCosts, onDirtyChange, onShowProgress }: Props) {
  const ref = { course_id: detail.course.id, expected_revision: detail.course.revision };
  const pricingSection = useRef<HTMLDivElement>(null);
  const providerSetup = useRef<HTMLDetailsElement>(null);
  const approvalSection = useRef<HTMLDivElement>(null);
  const approvalHelpId = useId();
  const jumpTo = (target: HTMLElement | null) => {
    for (let enclosing = target?.closest('details'); enclosing; enclosing = enclosing.parentElement?.closest('details')) enclosing.open = true;
    target?.scrollIntoView?.({ block: 'start' });
    target?.focus({ preventScroll: true });
  };
  const activeJob = detail.jobs.find(isActiveJob);
  const latestAnalysis = detail.jobs.find(job => job.kind === 'analysis' && job.revision === ref.expected_revision);
  const latestGeneration = detail.jobs.find(job => job.kind === 'generation' && job.revision === ref.expected_revision);
  const needsContentReapproval = !!detail.course.active_approval_id && detail.content_approval_bound === false;
  const generationNeedsRecovery = latestGeneration?.approval_id === detail.course.active_approval_id && !!latestGeneration && ['failed', 'interrupted', 'cancelled', 'needs_review'].includes(latestGeneration.state);
  const [plan, setPlan] = useState<Syllabus | null>(null);
  const [complete, setComplete] = useState(false);
  const [loading, setLoading] = useState(true);
  const [reload, setReload] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [blockers, setBlockers] = useState<string[]>([]);
  const [disclosure, setDisclosure] = useState<AnalysisDisclosure | null>(null);
  const [coverage, setCoverage] = useState<{ entries: CoverageEntry[]; total: number; offset: number } | null>(null);
  const [dirty, setDirty] = useState(false);
  const dirtyRef = useRef(false);
  const savedPlan = useRef<Syllabus | null>(null);
  const [newSavedVersion, setNewSavedVersion] = useState(false);
  const [preparedRebuild, setPreparedRebuild] = useState<{ scope: string; revision: number } | null>(null);
  const rebuildScope = JSON.stringify([ref.course_id, ref.expected_revision, detail.course.fingerprint]);
  useEffect(() => { onDirtyChange?.(dirty); }, [dirty, onDirtyChange]);
  const [external, setExternal] = useState(false);
  const [unknown, setUnknown] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [currency, setCurrency] = useState('');
  const [limit, setLimit] = useState('');
  const [kind, setKind] = useState('');
  const [inputRate, setInputRate] = useState('');
  const [outputRate, setOutputRate] = useState('');
  const [provenance, setProvenance] = useState('');
  const [freeAcknowledged, setFreeAcknowledged] = useState(false);
  const [selfOperated, setSelfOperated] = useState(false);
  const [attestedProvider, setAttestedProvider] = useState('');
  const currentProvider = (disclosure?.provider ?? plan?.provider)?.config_fingerprint;
  useEffect(() => {
    if (selfOperated && attestedProvider !== currentProvider) {
      setSelfOperated(false); setFreeAcknowledged(false); setKind(''); setUnknown(false); setConfirmed(false);
    }
  }, [selfOperated, attestedProvider, currentProvider]);
  const attestSelfOperated = (checked: boolean) => {
    setSelfOperated(checked); setAttestedProvider(checked ? currentProvider ?? '' : ''); setConfirmed(false); setFreeAcknowledged(checked); setUnknown(checked);
    setKind(checked ? 'no_provider_charge' : '');
    setProvenance(checked ? 'User attests: I operate this provider and it does not charge per request.' : '');
    if (checked) { setCurrency(/^[A-Z]{3}$/.test(detail.costs.currency ?? '') ? detail.costs.currency! : 'USD'); setLimit('0'); }
  };
  const completedAnalysis = detail.jobs.filter(job => job.kind === 'analysis' && job.state === 'completed').map(job => `${job.id}:${job.sequence}`).join('|');
  useEffect(() => {
    let stopped = false;
    setLoading(true); setError(null);
    void courseCall('course_plan_get', { course_id: ref.course_id }).then(result => { if (!stopped) {
      savedPlan.current = result.syllabus;
      if (dirtyRef.current) setNewSavedVersion(true);
      else { setPlan(result.syllabus); setConfirmed(false); setDisclosure(null); setCoverage(null); }
      setComplete(result.analysis_complete); setBlockers(result.blockers); setLoading(false);
    } }, e => { if (!stopped) { setError(String(e)); setLoading(false); } });
    return () => { stopped = true; };
  }, [ref.course_id, ref.expected_revision, completedAnalysis, reload]);
  const getCoverage = (offset: number) => run(async () => setCoverage({ ...await courseCall('course_coverage_get', { course_id: ref.course_id, revision: ref.expected_revision, offset, limit: 50 }), offset }));
  let budget: Budget | null = null, pricing: PricingPolicy | null = null;
  try {
    if (/^[A-Z]{3}$/.test(currency)) budget = { currency, limit_micros: parseMicros(limit) };
    if (budget && provenance.trim()) {
      if (kind === 'no_provider_charge' && freeAcknowledged && (!selfOperated || attestedProvider === currentProvider)) pricing = { kind, currency, provenance: provenance.trim(), acknowledged: true };
      if (kind === 'metered' && /^\d+$/.test(inputRate) && /^\d+$/.test(outputRate) && Number.isSafeInteger(Number(inputRate)) && Number.isSafeInteger(Number(outputRate))) pricing = { kind, currency, input_micros_per_million: Number(inputRate), output_micros_per_million: Number(outputRate), provenance: provenance.trim() };
    }
  } catch { /* Incomplete fields are not an authorization. */ }
  const productionPricing = selfOperated && attestedProvider !== plan?.provider.config_fingerprint ? null : pricing;
  const productionDestinationDiffers = !!disclosure && !!plan && disclosure.provider.config_fingerprint !== plan.provider.config_fingerprint;
  const edited = (next: Syllabus) => { dirtyRef.current = true; setPlan(next); setDirty(true); setConfirmed(false); };
  const discard = () => { dirtyRef.current = false; setDirty(false); onDirtyChange?.(false); setPlan(savedPlan.current); setConfirmed(false); setCoverage(null); setNewSavedVersion(false); };
  const fetchDisclosure = () => run(async () => { setDisclosure(await courseCall('course_analysis_disclosure', ref)); setExternal(false); setConfirmed(false); });
  const prepareReanalysis = () => run(async () => {
    setDisclosure(null); setExternal(false); setConfirmed(false);
    const prepared = await courseCall('course_reanalysis_prepare', { ...ref, fingerprint: detail.course.fingerprint });
    setPreparedRebuild({ scope: rebuildScope, revision: prepared.revision });
  });
  const provider = disclosure?.provider ?? plan?.provider;
  const nativeProviderSupported = !!plan && ['vllm', 'openai', 'nvidia'].includes(plan.provider.provider);
  const approvalReasons = [
    ...(busy || activeJob ? ['Wait for the current course operation to finish.'] : []),
    ...(loading || error ? ['Load the saved syllabus successfully before approval.'] : []),
    ...(dirty ? ['Save or discard your syllabus edits before approval.'] : []),
    ...(!complete || blockers.length ? ['Resolve the analysis and coverage blockers shown above.'] : []),
    ...(!budget ? ['Enter a valid currency and course-total spending ceiling.'] : []),
    ...(!productionPricing ? [productionDestinationDiffers ? 'The saved production provider differs from the analysis destination. Review and authorize the saved production destination separately.' : 'Choose a pricing policy, enter its provenance and complete its required acknowledgement or rates.'] : []),
    ...(!plan?.production_estimate.known && !unknown ? ['Acknowledge the unknown price/usage estimate in the pricing section.'] : []),
    ...(detail.costs.unknown_count > 0 ? ['Reconcile outstanding unknown requests in Spending and budget.'] : []),
    ...(detail.costs.overrun ? ['The course spending ceiling has been exceeded. Review Spending and budget.'] : []),
    ...(!confirmed ? ['Confirm that you reviewed the saved syllabus and production scope.'] : []),
  ];
  if (preparedRebuild?.scope === rebuildScope) return <section className="courses-outline" role="status"><h3>Outline rebuild prepared</h3><p>Revision {preparedRebuild.revision} is ready for new analysis authorization. The previous approval no longer authorizes the current revision. Refresh the saved course before continuing.</p><button disabled={busy} onClick={() => void run()}>Refresh rebuilt outline</button></section>;
  return <section className="courses-outline"><h3>Shape your course</h3><p>{plan ? 'Review the lesson sequence, coverage and scope before approving production.' : 'Analyze your material to propose a source-grounded lesson outline.'} Analysis and production require separate approvals.</p>{showCosts && <p>Budgets are cumulative course-total ceilings, not top-ups. Submitted work may still charge after cancellation.</p>}{error && <><p role="alert">{error}</p><button disabled={busy || loading} onClick={() => setReload(value => value + 1)}>Retry loading syllabus</button></>}{loading && <p role="status">Loading saved syllabus…</p>}{!!blockers.length && <Notice title="Analysis and plan blockers" items={blockers} />}
    {plan && <CourseProductionAction detail={detail} plan={plan} capabilities={capabilities} complete={complete} blockers={blockers} dirty={dirty} loading={loading || !!error} busy={busy} run={run} onShowProgress={onShowProgress} />}
    {plan && <nav className="courses-plan-nav" aria-label="Syllabus navigation"><button onClick={() => jumpTo(pricingSection.current)}>{showCosts ? 'Go to production pricing' : 'Provider authorization'}</button><button onClick={() => jumpTo(approvalSection.current)}>Advanced approval details</button>{latestGeneration && onShowProgress && <button onClick={() => onShowProgress()}>View generation progress</button>}{latestGeneration && <GenerationProgress job={latestGeneration} compact />}</nav>}
    <details ref={providerSetup} className="courses-provider-setup" open={!plan || undefined}><summary>Provider and analysis settings{!productionPricing && plan ? ' · authorization required' : ''}</summary>{detail.course.active_approval_id && <p>Rebuild outline creates a new unapproved revision with the same title, learning preferences and retained sources. Existing paid outputs remain in history. Analysis and new lesson generation require separate authorization.</p>}<button disabled={busy || !!activeJob || dirty || loading || !!error || !capabilities?.analysis.available || !detail.sources.length} onClick={() => void (detail.course.active_approval_id ? prepareReanalysis() : fetchDisclosure())}>{detail.course.active_approval_id ? 'Rebuild outline' : showCosts ? 'Review analysis destination and cost' : plan ? 'Review destination / rebuild outline' : 'Review analysis destination'}</button>{!capabilities?.analysis.available && <p>{capabilities?.analysis.reason ?? 'Checking analysis availability…'}</p>}
    {provider && <section className="courses-notice"><h4>Processing destination</h4><p>{provider.provider} / {provider.model}</p><p>{provider.destination}</p><details><summary>Provider configuration details</summary><p>Configuration fingerprint: <code>{provider.config_fingerprint}</code></p></details></section>}
    {disclosure && <><p>{disclosure.section_count} retained sections are included in this analysis.{showCosts && <> Estimated analysis: {money(disclosure.estimate.estimated_micros, disclosure.estimate.currency)}. {disclosure.estimate.basis}</>}</p>{!!disclosure.warnings.length && <Notice title="Analysis warnings" items={disclosure.warnings} />}</>}
    {(disclosure || plan) && <div ref={pricingSection} tabIndex={-1} role="region" aria-label="Production pricing and budget" className="courses-pricing-controls"><fieldset disabled={busy || !!activeJob}><legend>Provider authorization</legend><label className="courses-check"><input type="checkbox" checked={selfOperated} onChange={event => attestSelfOperated(event.target.checked)} />I operate this provider and it does not charge per request. I acknowledge usage estimates may be unknown; this is not a billing guarantee.</label>{!showCosts && !selfOperated && <p>Using a paid or externally operated provider? <button onClick={onShowCosts}>Set spending authorization</button></p>}<div hidden={!showCosts}><Field label="Currency (three uppercase letters)"><input value={currency} maxLength={3} onChange={e => { setCurrency(e.target.value); setConfirmed(false); }} /></Field><Field label="Course-total spending ceiling"><input inputMode="decimal" value={limit} onChange={e => { setLimit(e.target.value); setConfirmed(false); }} /></Field><Field label="Pricing policy"><select value={kind} onChange={e => { setKind(e.target.value); setSelfOperated(false); setFreeAcknowledged(false); setConfirmed(false); }}><option value="">Choose an explicit policy</option><option value="metered">User-supplied metered tariff</option><option value="no_provider_charge">Explicitly verified no provider charge</option></select></Field>
      {kind === 'metered' && <><Field label="Input micros per million tokens"><input inputMode="numeric" value={inputRate} onChange={e => { setInputRate(e.target.value); setConfirmed(false); }} /></Field><Field label="Output micros per million tokens"><input inputMode="numeric" value={outputRate} onChange={e => { setOutputRate(e.target.value); setConfirmed(false); }} /></Field><p>Tariffs are user-supplied estimates, not a provider hard cap. Missing usage leaves unknown liability and stops further billable dispatch.</p></>}
      <Field label="Pricing provenance"><textarea value={provenance} onChange={e => { setProvenance(e.target.value); setConfirmed(false); }} placeholder="Tariff source/date or verification of no provider charge" /></Field>
      {kind === 'no_provider_charge' && <label className="courses-check"><input type="checkbox" checked={freeAcknowledged} onChange={e => setFreeAcknowledged(e.target.checked)} />I verified this configuration has no provider monetary charge; local destination alone is not proof.</label>}
      <label className="courses-check"><input type="checkbox" checked={unknown} onChange={e => setUnknown(e.target.checked)} />I acknowledge unknown price/usage may block dispatch; this does not waive the spending ledger.</label></div>
      {disclosure && <><label className="courses-check"><input type="checkbox" checked={external} onChange={e => setExternal(e.target.checked)} />Authorize sending retained source text to the disclosed provider for analysis only</label><button disabled={busy || !!activeJob || detail.costs.unknown_count > 0 || !budget || !pricing || !external || (!disclosure.estimate.known && !unknown)} onClick={() => void run(() => courseCall('course_analyze_start', { ...ref, authorization: { source_fingerprint: disclosure.source_fingerprint, provider_fingerprint: disclosure.provider.config_fingerprint, budget: budget!, pricing: pricing!, accept_unknown_pricing: unknown, allow_external_processing: external } }))}>Authorize source analysis</button></>}
    </fieldset></div>}</details>
    {activeJob && activeJob.kind !== 'generation' && <section className="courses-notice" role="status" aria-live="polite"><progress aria-label={activeJob.kind === 'analysis' ? 'Source analysis progress' : 'Course job progress'} /><p><strong>{activeJob.state === 'cancelling' ? 'Stopping course work…' : activeJob.kind === 'analysis' ? 'Analysis is running…' : 'Course work is running…'}</strong></p><p>Current stage: {activeJob.stage.replace(/_/g, ' ')}. {activeJob.total_items === null ? 'Total progress is not yet available.' : `${activeJob.completed_items} of ${activeJob.total_items} items completed.`} This view updates automatically. Do not authorize again; use Progress to review or cancel the job.</p>{plan && <p>The saved syllabus below is from an earlier analysis; it has not been replaced by this run yet.</p>}</section>}
    {!activeJob && latestAnalysis && ['failed', 'interrupted', 'cancelled', 'needs_review'].includes(latestAnalysis.state) && <section className="courses-notice" role="alert"><p><strong>Analysis {latestAnalysis.state.replace(/_/g, ' ')}.</strong> This run did not replace the saved syllabus.</p>{latestAnalysis.error && <p>{latestAnalysis.error}</p>}{detail.costs.unknown_count > 0 && <p>A submitted request has unknown usage or cost. Review Spending and budget before any further requests.</p>}<p>See Progress for the saved job and recovery options.</p></section>}
    {dirty && <section className="courses-notice"><p>{newSavedVersion ? 'A newer saved version is available. Your unsaved syllabus edits are retained; save them as a new revision or explicitly discard to reload.' : 'Unsaved syllabus edits are retained across tabs. Save or explicitly discard them before closing or switching courses.'}</p><button onClick={discard}>Discard unsaved syllabus edits</button></section>}
    {plan && <>{showCosts && <p>Production estimate: {money(plan.production_estimate.estimated_micros, plan.production_estimate.currency)}. {plan.production_estimate.basis}</p>}<p><strong>{plan.lessons.length} lessons</strong> · {plan.lessons.reduce((total, lesson) => total + lesson.study_minutes, 0)} study minutes · {detail.course.intake.generate_videos ? 'Video selection enabled; media availability is separate' : 'Text course · videos off'}</p><fieldset disabled={busy || !!activeJob || loading || !!error}><legend>Lesson outline</legend><details className="courses-outline-title"><summary>Edit course title · {plan.exclusions.length} exclusions · {plan.conflicts.length} source conflicts</summary><Field label="Syllabus title"><input value={plan.title} onChange={e => edited({ ...plan, title: e.target.value })} /></Field></details>
      {plan.lessons.map((lesson, index) => { const update = (patch: Partial<typeof lesson>) => edited({ ...plan, lessons: plan.lessons.map((l, i) => i === index ? { ...l, ...patch } : l) }); return <details className="courses-lesson-plan" name={`course-outline-${detail.course.id}`} key={lesson.id}><summary><span className="courses-lesson-number">{index + 1}</span><strong>{lesson.title}</strong><small>{lesson.study_minutes} min{lesson.video.selected ? ' · video selected' : ''}</small></summary><Field label={`Lesson ${index + 1} title`}><input value={lesson.title} onChange={e => update({ title: e.target.value })} /></Field><Field label={`Lesson ${index + 1} objectives (one per line)`}><textarea value={lesson.objectives.join('\n')} onChange={e => update({ objectives: e.target.value.split('\n') })} /></Field><Field label={`Lesson ${index + 1} prerequisites (one per line)`}><textarea value={lesson.prerequisites.join('\n')} onChange={e => update({ prerequisites: e.target.value ? e.target.value.split('\n') : [] })} /></Field><Field label={`Lesson ${index + 1} study minutes`}><input type="number" min="1" step="1" value={lesson.study_minutes} onChange={e => update({ study_minutes: Number(e.target.value) })} /></Field><p>Assigned evidence: {lesson.evidence_ids.join(', ')}</p><label className="courses-check"><input type="checkbox" checked={lesson.video.selected} disabled={!detail.course.intake.generate_videos || (!capabilities?.video.available && !lesson.video.selected)} onChange={e => update({ video: { ...lesson.video, selected: e.target.checked } })} />Video for lesson {index + 1}</label><Field label={`Lesson ${index + 1} video rationale`}><textarea value={lesson.video.rationale ?? ''} onChange={e => update({ video: { ...lesson.video, rationale: e.target.value || null } })} /></Field>{showCosts && <p>Video estimate: {money(lesson.video.estimate.estimated_micros, lesson.video.estimate.currency)}</p>}</details>; })}
      {!detail.course.intake.generate_videos && <p>Videos are off. Enable them in Intake to create a new revision before selecting videos.</p>}{!capabilities?.video.available && <p>{capabilities?.video.reason}</p>}
      <Field label="Explicit exclusions (one per line)"><textarea value={plan.exclusions.join('\n')} onChange={e => edited({ ...plan, exclusions: e.target.value ? e.target.value.split('\n') : [] })} /></Field>{!!plan.conflicts.length && <Notice title="Source conflicts" items={plan.conflicts} />}<button disabled={!dirty} onClick={() => void run(async () => { await courseCall('course_plan_save', { ...ref, intake: detail.course.intake, syllabus: plan }); dirtyRef.current = false; setDirty(false); onDirtyChange?.(false); setConfirmed(false); setNewSavedVersion(false); })}>Save syllabus as new revision</button>
      <button onClick={() => void getCoverage(0)}>Inspect all-section coverage</button>{coverage && <section aria-label="All-section coverage"><p>{coverage.total} total entries</p><ul>{coverage.entries.map(entry => <li key={entry.evidence_id}>{entry.evidence_id}: {entry.category.replace(/_/g, ' ')} — {entry.lesson_ids.join(', ')} {entry.reason}</li>)}</ul><button disabled={!coverage.offset} onClick={() => void getCoverage(Math.max(0, coverage.offset - 50))}>Previous coverage</button><button disabled={coverage.offset + coverage.entries.length >= coverage.total} onClick={() => void getCoverage(coverage.offset + 50)}>Next coverage</button></section>}
      <details className="courses-advanced-approval"><summary>Advanced approval controls</summary><div ref={approvalSection} tabIndex={-1} role="region" aria-label="Advanced production approval" className="courses-approval-controls">
      {productionDestinationDiffers && <section className="courses-notice"><p>The saved production plan uses {plan.provider.provider} / {plan.provider.model} at {plan.provider.destination}. Analysis authorization for another destination does not authorize this provider.</p><button onClick={() => { setDisclosure(null); setExternal(false); setConfirmed(false); jumpTo(pricingSection.current); }}>Review saved production destination</button></section>}
      <label className="courses-check"><input type="checkbox" checked={confirmed} onChange={e => setConfirmed(e.target.checked)} />I reviewed the saved syllabus, all-section coverage, exclusions, destination, video scope and cumulative budget</label>
      <section id={approvalHelpId} aria-label="Production approval requirements">{activeJob?.kind === 'generation' ? <p>Production is approved. Follow the live generation status below.</p> : approvalReasons.length > 0 ? <><details><summary>{approvalReasons.length} production requirements remain</summary><ul>{approvalReasons.map(reason => <li key={reason}>{reason}</li>)}</ul></details>{(!budget || !pricing || (!plan.production_estimate.known && !unknown)) && <button onClick={() => jumpTo(pricingSection.current)}>{showCosts ? 'Return to pricing and budget' : 'Complete provider authorization'}</button>}</> : <p>All approval requirements are met.</p>}</section>
      {needsContentReapproval && <section className="courses-notice" role="note" aria-label="Content-bound reapproval"><h4>New source-bound revision required</h4><p>This historical approval identifies sources but does not bind their exact retained text. Reapproving creates a new immutable revision and approval for native generation; it does not modify the old approval. Unchanged completed artifacts and reading progress are preserved as historical outputs, not re-certified by the native compiler. Review the current sources and scope before confirming.</p></section>}
      <button aria-describedby={approvalHelpId} disabled={approvalReasons.length > 0} onClick={() => void run(() => courseCall('course_plan_approve', { ...ref, fingerprint: detail.course.fingerprint, budget: budget!, pricing: productionPricing!, provider_fingerprint: plan.provider.config_fingerprint, accept_unknown_pricing: unknown }))}>{needsContentReapproval ? 'Reapprove as a new source-bound revision' : 'Approve immutable production plan'}</button>
      <button disabled={busy || !!activeJob || loading || !!error || dirty || !complete || !!blockers.length || detail.costs.unknown_count > 0 || detail.costs.overrun || !!latestGeneration || !detail.course.active_approval_id || detail.content_approval_bound !== true || generationNeedsRecovery || needsContentReapproval || !capabilities?.generation?.available || !nativeProviderSupported} onClick={() => void run(async () => { const job = await courseCall('course_generate_start', { ...ref, approval_id: detail.course.active_approval_id! }); onShowProgress?.(job); })}>Generate all approved lessons</button>
      {latestGeneration && <GenerationProgress job={latestGeneration} />}
      {!capabilities?.generation?.available && <p role="status">{capabilities?.generation?.reason ?? 'Checking the separately installed native compiler…'}</p>}
      {plan && !nativeProviderSupported && <p role="status">Native compilation requires an OpenAI-compatible saved provider (vllm, openai or nvidia). Your provider has not been changed and no request has been submitted.</p>}
      <p>Native generation saves reviewable drafts. It does not certify facts or promote drafts to Ready. Selected media remains pending until source review.</p>
      {!detail.course.active_approval_id && <p>Generate becomes available after the production plan is approved.</p>}
      </div></details></fieldset>{latestGeneration && onShowProgress && <button onClick={() => onShowProgress()}>Open generation details and recovery</button>}</>}
    {!loading && !error && !plan && <p>No saved syllabus yet. Import sources, review the destination and explicitly authorize whole-source analysis.</p>}
  </section>;
}
