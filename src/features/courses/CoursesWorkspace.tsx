import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import { courseCall, isActiveJob, money } from "./api";
import type { Capabilities, Course, CourseDetail, Intake, Job } from "./types";
import { CourseSources } from "./CourseSources";
import { CoursePlan } from "./CoursePlan";
import { CourseReader } from "./CourseReader";
import { CourseLiabilities } from "./CourseLiabilities";
import "./courses.css";

export const LEARNING_MENU_EVENT = "menu:open-learning";
export type CoursesWorkspaceProps = { onClose: () => void };
export type RunCourseAction = (action?: () => Promise<unknown>) => Promise<void>;
export function GenerationProgress({ job, compact = false }: { job: Job; compact?: boolean }) {
  const active = isActiveJob(job);
  const lessons = job.tasks.filter(task => task.key.startsWith('lesson_'));
  const ready = lessons.filter(task => task.state === 'completed').length;
  const failed = ['failed', 'interrupted', 'needs_review'].includes(job.state);
  const title = job.state === 'cancelling' ? 'Stopping generation…' : active ? 'Generating lessons…' : job.state === 'completed' ? 'Generation complete' : `Generation ${job.state.replace(/_/g, ' ')}`;
  return <section className={`courses-generation-progress${compact ? ' is-compact' : ''}`} role={compact ? 'group' : failed ? 'alert' : 'status'} aria-label={compact ? 'Live generation status' : 'Generation progress'} aria-live={compact ? 'off' : 'polite'} tabIndex={-1}>
    {active && <progress aria-label="Active generation step" />}<strong>{title}</strong>
    <span>{job.total_items === null ? 'Preparing lesson tasks…' : `${job.completed_items} of ${job.total_items} steps complete`}</span>
    {!compact && <>{lessons.length > 0 && <p>{ready} of {lessons.length} lessons generated. Generated drafts need source review; completed writing steps are not factual approval.</p>}{active && <p>The current model step can take several minutes. Progress updates automatically; do not click Generate again.</p>}{job.error && <p>{job.error}</p>}</>}
  </section>;
}
const newIntake = (): Intake => ({ baseline: "", goals: "", study_minutes: 30, mode: "concise", generate_videos: false });
const errorMessage = (error: unknown) => error instanceof Error ? error.message : String(error);
const courseStage = (detail: CourseDetail) => {
  const savedLessons = (detail.outputs?.revision === detail.course.revision && detail.outputs.assets.some(asset => asset.role === 'lesson')) || detail.jobs.some(job => job.revision === detail.course.revision && job.kind === 'generation' && job.tasks.some(task => task.key.startsWith('lesson_') && task.state === 'completed'));
  return savedLessons ? 'Read' : detail.course.plan ? 'Syllabus' : 'Sources';
};

function presentReadiness(items: string[], lessonIds: string[]) {
  const known = new Set(lessonIds), pending = new Set<string>();
  const suffix = ':support_review';
  const issues = items.filter(item => {
    const id = item.endsWith(suffix) ? item.slice(0, -suffix.length) : '';
    if (id && known.has(id)) { pending.add(id); return false; }
    return true;
  });
  return { issues, reviewCount: pending.size, reviewLabel: `${pending.size} ${pending.size === 1 ? 'lesson' : 'lessons'} awaiting source review` };
}

export function CoursesWorkspace({ onClose }: CoursesWorkspaceProps) {
  const [courses, setCourses] = useState<Course[]>([]);
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [detail, setDetail] = useState<CourseDetail | null>(null);
  const [tab, setTab] = useState("Sources");
  const [libraryOpen, setLibraryOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [showCosts, setShowCosts] = useState(() => { try { return localStorage.getItem('courses.showCosts') === 'true'; } catch { return false; } });
  const changeCosts = (value: boolean) => { setShowCosts(value); try { localStorage.setItem('courses.showCosts', String(value)); } catch { /* A display preference must work without storage. */ } };
  const openSpending = () => { changeCosts(true); setSettingsOpen(true); };
  const openedCourse = useRef<string | null>(null);
  const main = useRef<HTMLElement>(null);
  const hasSavedPlan = !!detail?.course.plan;
  const readiness = presentReadiness(detail?.blockers ?? [], detail?.course.plan?.lessons.map(lesson => lesson.id) ?? []);
  useLayoutEffect(() => {
    if (!main.current) return;
    main.current.scrollTop = 0;
    if (tab === 'Progress') {
      const status = Array.from(main.current.querySelectorAll<HTMLElement>('.courses-generation-progress')).find(node => !node.closest('[hidden],details:not([open])'));
      status?.scrollIntoView?.({ block: 'start' });
      status?.focus({ preventScroll: true });
    }
  }, [tab, selected, hasSavedPlan]);
  const showProgress = (job?: Job) => {
    if (job) setDetail(current => current?.course.id === job.course_id ? { ...current, state: 'generating', jobs: [job, ...current.jobs.filter(saved => saved.id !== job.id)] } : current);
    setTab('Progress');
  };
  const [planDirty, setPlanDirty] = useState(false);
  const dialog = useRef<HTMLDivElement>(null);
  const modal = useRef<HTMLDialogElement>(null);
  const selection = useRef(0);
  const query = useRef(0);

  const loadLibrary = useCallback(async () => {
    setLoading(true); setError(null);
    try {
      const [list, caps] = await Promise.all([courseCall("course_list"), courseCall("course_capabilities")]);
      setCourses(list); setCapabilities(caps);
    } catch (e) { setError(errorMessage(e)); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void loadLibrary(); }, [loadLibrary]);
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    const overflow = document.documentElement.style.overflow;
    document.documentElement.style.overflow = 'hidden';
    const element = modal.current;
    const native = typeof element?.showModal === 'function';
    if (element) { if (native) element.showModal(); else element.setAttribute('open', ''); }
    dialog.current?.querySelector<HTMLButtonElement>("button")?.focus();
    return () => {
      selection.current++;
      if (native && element?.open) element.close();
      document.documentElement.style.overflow = overflow;
      const remaining = Array.from(document.querySelectorAll<HTMLElement>('dialog[open],[role="dialog"][aria-modal="true"]')).filter(other => other !== element && !element?.contains(other) && !other.closest('[hidden],[inert],[aria-hidden="true"]')).pop();
      const target = remaining?.querySelector<HTMLElement>('button:not(:disabled),input:not(:disabled),select:not(:disabled),textarea:not(:disabled),a[href],[tabindex="0"]');
      (target ?? previous)?.focus();
    };
  }, []);
  useEffect(() => {
    const element = dialog.current;
    if (element && !element.contains(document.activeElement)) element.querySelector<HTMLButtonElement>('button')?.focus();
  }, [creating, selected, detail, tab]);
  const refresh = useCallback(async () => {
    if (!selected) return;
    const version = selection.current;
    const request = ++query.current;
    try {
      const next = await courseCall("course_get", { course_id: selected });
      if (version === selection.current && request === query.current) {
        setDetail(next);
        if (openedCourse.current !== next.course.id) {
          openedCourse.current = next.course.id;
          setTab(courseStage(next));
        }
        setCourses(list => list.map(c => c.id === next.course.id ? next.course : c));
      }
    } catch (e) { if (version === selection.current && request === query.current) throw e; }
  }, [selected]);
  useEffect(() => {
    selection.current++; setDetail(null); setError(null);
    if (!selected) return;
    void refresh().catch(e => setError(errorMessage(e)));
  }, [selected, refresh]);
  const active = detail?.jobs.some(isActiveJob) ?? false;
  const recoveryPending = detail?.jobs.find(job => job.kind === 'generation' && job.revision === detail.course.revision)?.state === 'failed';
  useEffect(() => {
    if ((!active && !recoveryPending) || !selected) return;
    const delay = active ? 1000 : 5000;
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      try { await refresh(); } catch (e) { if (!stopped) setError(errorMessage(e)); }
      if (!stopped) timer = setTimeout(poll, delay);
    };
    timer = setTimeout(poll, delay);
    return () => { stopped = true; clearTimeout(timer); };
  }, [active, recoveryPending, selected, refresh]);
  const run: RunCourseAction = async action => {
    setBusy(true); setError(null);
    try { await action?.(); await refresh(); }
    catch (e) { setError(errorMessage(e)); }
    finally { setBusy(false); }
  };
  const protectDraft = () => {
    if (!planDirty) return true;
    setError('Unsaved syllabus edits are retained. Save or explicitly discard them before closing or switching courses.');
    setTab('Syllabus');
    return false;
  };
  useEffect(() => {
    if (!planDirty) return;
    const warn = (event: BeforeUnloadEvent) => { event.preventDefault(); event.returnValue = ''; };
    window.addEventListener('beforeunload', warn);
    return () => window.removeEventListener('beforeunload', warn);
  }, [planDirty]);
  const trapFocus = (event: KeyboardEvent<HTMLDialogElement>) => {
    event.stopPropagation();
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); if (protectDraft()) onClose(); }
    if (event.key !== "Tab") return;
    const elements = Array.from(dialog.current?.querySelectorAll<HTMLElement>('button:not(:disabled),input:not(:disabled),textarea:not(:disabled),select:not(:disabled),a[href],summary,video[controls],[tabindex="0"]') ?? []).filter(el => !el.closest('[hidden]') && !el.matches(':disabled') && (!el.closest('details:not([open])') || el.tagName === 'SUMMARY'));
    const first = elements[0], last = elements[elements.length - 1];
    if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
  };
  return <dialog ref={modal} className="courses-backdrop" aria-modal="true" aria-labelledby="learning-title" onKeyDown={trapFocus} onCancel={event => { event.preventDefault(); if (protectDraft()) onClose(); }}><div ref={dialog} className="courses-workspace">
    <header className="courses-header"><div><h1 id="learning-title">Learning</h1><p>Your material. A clear path to a course.</p></div><div className="courses-actions"><button onClick={() => { if (protectDraft()) onClose(); }}>Close Learning</button><button aria-expanded={libraryOpen} onClick={() => setLibraryOpen(value => !value)}>Library</button><button aria-expanded={settingsOpen} onClick={() => setSettingsOpen(value => !value)}>Settings</button></div></header>
    {settingsOpen && <section className="courses-settings" aria-label="Learning settings"><h2>Workspace settings</h2><label className="courses-check"><input type="checkbox" checked={showCosts} onChange={event => changeCosts(event.target.checked)} />Show spending controls</label><p>Display only. Hiding controls does not change provider charges, authorizations or safety checks.</p>{detail && <button onClick={() => { setSettingsOpen(false); setTab('Intake'); }}>Edit learning preferences</button>}<button onClick={() => setSettingsOpen(false)}>Close settings</button></section>}
    {error && <div role="alert" className="courses-error">{error}</div>}
    <div className={`courses-layout${libraryOpen || (!selected && !creating) ? ' has-library' : ''}`}><aside hidden={!libraryOpen && !!(selected || creating)} className="courses-library" aria-label="Course library"><button disabled={busy} onClick={() => { if (protectDraft()) { setCreating(true); setSelected(null); } }}>New course</button><button disabled={loading || busy} onClick={() => void loadLibrary()}>Refresh library</button>
      {loading ? <p role="status">Loading library…</p> : courses.length === 0 ? <p>Your course library is empty.</p> : <ul>{courses.map(c => <li key={c.id}><button disabled={busy} aria-label={`${c.title} Revision ${c.revision}`} aria-current={selected === c.id ? "page" : undefined} onClick={() => { if (c.id === selected || protectDraft()) { setCreating(false); setSelected(c.id); setLibraryOpen(false); setTab(detail?.course.id === c.id ? courseStage(detail) : c.plan ? 'Syllabus' : 'Sources'); } }}>{c.title}<small>Revision {c.revision}</small></button></li>)}</ul>}
      {capabilities && <details><summary>Available capabilities</summary><p>Platform: {capabilities.platform}</p>{(["documents", "advanced_documents", "audio_wav", "analysis", "video", "export"] as const).map(key => <p key={key}>{key.replace(/_/g, " ")}: {capabilities[key].available ? "Available" : capabilities[key].reason ?? "Unavailable"}</p>)}</details>}
    </aside><main ref={main} className={`courses-main${tab === 'Read' || tab === 'Progress' ? ' is-reading' : ''}`} aria-busy={busy}>
      {creating ? <IntakeForm capabilities={capabilities} disabled={busy} onSave={(title, intake) => run(async () => { const c = await courseCall("course_create", { title, intake }); setCourses(list => [...list, c]); setCreating(false); setSelected(c.id); })} /> : selected && !detail ? <section><p role="status">{error ? 'Course could not be loaded.' : 'Loading course…'}</p>{error && <button disabled={busy} onClick={() => void run()}>Retry loading course</button>}</section> : detail ? <>
        <header><h2>{detail.course.title}</h2><p>Revision {detail.course.revision} · {detail.state === 'needs_review' && readiness.reviewCount > 0 ? readiness.reviewLabel : detail.state.replace(/_/g, ' ')}</p><button disabled={busy} onClick={() => void run()}>Refresh course</button></header>
        {readiness.issues.length > 0 && <Notice title="Not ready" items={readiness.issues} />}
        {(detail.costs.unknown_count > 0 || detail.costs.overrun) && <section className="courses-notice" role="alert"><strong>{detail.costs.overrun ? 'Spending authorization exceeded.' : 'A submitted request needs reconciliation.'}</strong><p>Further billable work is blocked until this is resolved.</p><button onClick={openSpending}>Review spending authorization</button></section>}
        <details hidden={!showCosts} className="courses-costs" open={detail.costs.unknown_count > 0 || detail.costs.overrun || undefined}><summary>Spending and budget</summary><p>Known charges: {money(detail.costs.known_micros, detail.costs.currency)}</p><p>Held: {money(detail.costs.held_micros, detail.costs.currency)}; remaining: {detail.costs.remaining_micros !== null && detail.costs.remaining_micros < 0 ? `Over budget by ${money(-detail.costs.remaining_micros, detail.costs.currency)}` : money(detail.costs.remaining_micros, detail.costs.currency)}</p><p>Unknown requests: {detail.costs.unknown_count}</p>{detail.costs.overrun && <p role="alert">Actual charges exceed the authorized budget. Review before approving more work.</p>}{detail.costs.unknown_count > 0 && <p role="alert">Unknown charges block further billable work until reconciled. Retrying does not settle this liability.</p>}<CourseLiabilities detail={detail} run={run} busy={busy} /></details>
        <nav className="courses-tabs" aria-label="Course steps">{[['Sources', 'Material'], ['Syllabus', 'Outline'], ['Read', 'Course']].map(([name, label], index) => <button key={name} aria-label={label} aria-current={tab === name || (name === 'Read' && tab === 'Progress') ? 'step' : undefined} onClick={() => setTab(name)}><span className="courses-step-number">{index + 1}</span>{label}</button>)}</nav>
        <div key={detail.course.id}>
          {tab === "Intake" && <IntakeForm key={detail.course.revision} course={detail.course} capabilities={capabilities} disabled={busy || planDirty} onSave={(title, intake) => run(() => courseCall("course_intake_save", { course_id: detail.course.id, expected_revision: detail.course.revision, title, intake }))} />}
          {tab === "Sources" && <><p className="courses-stage-intro">Add documents or a public page. AI processing requires your approval.</p><details><summary>Learning preferences</summary><IntakeForm key={detail.course.revision} course={detail.course} capabilities={capabilities} disabled={busy || planDirty} onSave={(title, intake) => run(() => courseCall('course_intake_save', { course_id: detail.course.id, expected_revision: detail.course.revision, title, intake }))} /></details><CourseSources detail={detail} capabilities={capabilities} run={run} busy={busy || planDirty} /><div className="courses-next"><p>{planDirty ? 'Save or discard outline edits before changing material.' : detail.sources.length ? `${detail.sources.length} sources retained. Ready to shape your outline.` : 'Add at least one source to continue.'}</p><button className="courses-primary" disabled={!detail.sources.length || active || busy || planDirty} onClick={() => setTab('Syllabus')}>Continue to outline</button></div></>}
          <div hidden={tab !== "Syllabus"}><CoursePlan detail={detail} capabilities={capabilities} run={run} busy={busy} showCosts={showCosts} onShowCosts={() => changeCosts(true)} onDirtyChange={setPlanDirty} onShowProgress={showProgress} /></div>
          {(tab === 'Progress' || tab === 'Read') && <>{detail.jobs.find(job => job.kind === 'generation' && isActiveJob(job)) && <GenerationProgress job={detail.jobs.find(job => job.kind === 'generation' && isActiveJob(job))!} />}<details className="courses-job-details" open={tab === 'Progress' || undefined}><summary>Work status and recovery</summary><CourseJobs detail={detail} run={run} busy={busy} showCosts={showCosts} /></details><CourseReader detail={detail} capabilities={capabilities} run={run} busy={busy} /></>}
        </div>
      </> : <section className="courses-welcome"><h2>A course, grounded in your sources.</h2><p>Bring your material, review an outline, then generate lessons you can read and export.</p><ol className="courses-welcome-steps"><li>Add documents or public pages</li><li>Review the proposed lesson outline</li><li>Read, source-review and export your course</li></ol><p>Start with New course in your library. Videos are off by default.</p></section>}
    </main></div>
  </div></dialog>;
}

export function Notice({ title, items }: { title: string; items: string[] }) { return <section className="courses-notice"><h3>{title}</h3><ul>{items.map((item, i) => <li key={i}>{item}</li>)}</ul></section>; }
export function Field({ label, children }: { label: string; children: ReactNode }) { return <label className="courses-field"><span>{label}</span>{children}</label>; }

function IntakeForm({ course, capabilities, disabled, onSave }: { course?: Course; capabilities: Capabilities | null; disabled: boolean; onSave: (title: string, intake: Intake) => Promise<void> }) {
  const [title, setTitle] = useState(course?.title ?? "");
  const [intake, setIntake] = useState<Intake>(course?.intake ?? newIntake());
  const set = <K extends keyof Intake>(key: K, value: Intake[K]) => setIntake(prev => ({ ...prev, [key]: value }));
  return <form className="courses-form" onSubmit={e => { e.preventDefault(); void onSave(title.trim(), intake); }}><h2>{course ? "Edit intake" : "New course"}</h2><fieldset disabled={disabled}>
    <Field label="Course title"><input required maxLength={512} value={title} onChange={e => setTitle(e.target.value)} /></Field>
    <Field label="Starting knowledge"><textarea maxLength={16000} value={intake.baseline} onChange={e => set("baseline", e.target.value)} /></Field>
    <Field label="Study goals"><textarea required maxLength={16000} value={intake.goals} onChange={e => set("goals", e.target.value)} /></Field>
    <Field label="Study time (minutes)"><input type="number" min="1" max="100000" step="1" required value={intake.study_minutes} onChange={e => set("study_minutes", Number(e.target.value))} /></Field>
    <Field label="Coverage depth"><select value={intake.mode} onChange={e => set("mode", e.target.value as Intake["mode"])}><option value="concise">Concise essentials</option><option value="full">Full explanations and demonstrations</option></select></Field>
    <label className="courses-check"><input type="checkbox" checked={intake.generate_videos} disabled={!capabilities?.video.available && !intake.generate_videos} onChange={e => set("generate_videos", e.target.checked)} />Generate videos</label>
    {!capabilities?.video.available && <p>{capabilities?.video.reason ?? "Checking video availability…"}</p>}
    <p>Off means no narration or video jobs. Changing an approved course creates a new revision and requires a new approval. Already submitted requests may still charge.</p>
    <button type="submit" disabled={!title.trim() || !intake.goals.trim() || !Number.isSafeInteger(intake.study_minutes) || intake.study_minutes < 1}>{course ? "Save new revision" : "Create course"}</button>
  </fieldset></form>;
}

function CourseJobs({ detail, run, busy, showCosts }: { detail: CourseDetail; run: RunCourseAction; busy: boolean; showCosts: boolean }) {
  const [acknowledged, setAcknowledged] = useState(false);
  const ref = { course_id: detail.course.id, expected_revision: detail.course.revision };
  const generation = detail.jobs.find(job => job.kind === 'generation' && job.revision === detail.course.revision);
  return <section className="courses-job-progress-view"><h3>Production and import jobs</h3>{generation && !isActiveJob(generation) && <GenerationProgress job={generation} />}<p>Progress is read from saved jobs. Closing Learning does not cancel a job. Cancellation stops pending work.{showCosts && ' Submitted remote requests may still charge.'}</p>
    {detail.jobs.some(job => job.tasks.some(task => ['failed', 'interrupted', 'needs_review'].includes(task.state))) && <label className="courses-check"><input type="checkbox" checked={acknowledged} onChange={e => setAcknowledged(e.target.checked)} />I understand retries may cause duplicate charges; unknown liabilities still require reconciliation.</label>}
    {!detail.jobs.length && <p>No jobs yet.</p>}{detail.jobs.map(job => <article className="courses-job" key={job.id}><h4>{job.kind} · {job.state}</h4><p>{job.stage}: {job.completed_items}{job.total_items === null ? " items completed (total unknown)" : ` of ${job.total_items} items`}</p>{job.error && <p role="alert">{job.error}</p>}
      <JobResult job={job} detail={detail} />
      <div className="courses-actions">{isActiveJob(job) && <button disabled={busy || job.state === "cancelling"} onClick={() => void run(() => courseCall("course_job_cancel", { course_id: ref.course_id, job_id: job.id }))}>Cancel {job.kind}</button>}
      {["interrupted", "cancelled", "failed", "needs_review"].includes(job.state) && (job.kind === 'import' ? <p>Reselect source inputs in Sources to retry the unfinished imports. Completed sources are retained.</p> : job.kind === 'export' ? <p>Reselect the export folder in Read to retry export.</p> : job.kind === 'generation' && job.tasks.some(task => ['failed', 'interrupted'].includes(task.state)) ? <p>Review possible duplicate charges, then retry the stopped task below. Do not start a new generation job.</p> : <button disabled={busy || detail.costs.unknown_count > 0 || job.revision !== ref.expected_revision} onClick={() => void run(() => courseCall("course_job_resume", { ...ref, job_id: job.id }))}>Resume {job.kind}</button>)}</div>
      {job.tasks.length > 0 && <details open={!isActiveJob(job)}><summary>Technical task details and retry controls ({job.tasks.length})</summary><ul>{job.tasks.map(task => <li key={task.key}>{task.key} · attempt {task.attempt} · {task.state}{task.error && <p role="alert">{task.error}</p>}{["failed", "interrupted", "needs_review"].includes(task.state) && <button disabled={busy || detail.costs.unknown_count > 0 || !acknowledged || job.revision !== ref.expected_revision} onClick={() => void run(() => courseCall("course_task_retry", { ...ref, job_id: job.id, task_key: task.key, acknowledge_possible_duplicate_charge: acknowledged }))}>Retry {task.key}</button>}</li>)}</ul></details>}
    </article>)}
  </section>;
}
function JobResult({ job, detail }: { job: Job; detail: CourseDetail }) {
  const current = job.revision === detail.course.revision;
  const readiness = presentReadiness(job.result?.missing_outputs ?? [], current ? detail.course.plan?.lessons.map(lesson => lesson.id) ?? [] : []);
  const missing = readiness.issues.length > 0 ? <Notice title="Missing outputs" items={readiness.issues} /> : null;
  return <>{job.result?.import_results && <ol>{job.result.import_results.map(item => <li key={item.index}>Input {item.index + 1}: {item.source_id ? 'Imported' : item.error ?? 'Not completed'}</li>)}</ol>}{job.result?.export_directory_label && <p>Export destination: {job.result.export_directory_label}</p>}{readiness.reviewCount > 0 && <p>Source review is tracked per lesson, separately from generation progress.</p>}{!current && missing ? <details><summary>Historical output details</summary>{missing}</details> : missing}</>;
}
