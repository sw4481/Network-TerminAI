import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { CitationMarkdown, citationLocator, citationTitle, lessonCitations, reviewBoilerplate, type PresentedCitation } from './citationPresentation';
import { open } from '@tauri-apps/plugin-dialog';
import { courseCall } from './api';
import type { Capabilities, CourseDetail, LessonView, ReviewDecision, SourceRecord, SourceSection } from './types';
import { Notice, type RunCourseAction } from './CoursesWorkspace';

type Props = { detail: CourseDetail; capabilities: Capabilities | null; run: RunCourseAction; busy: boolean };
export function CourseReader({ detail, capabilities, run, busy }: Props) {
  const ref = { course_id: detail.course.id, expected_revision: detail.course.revision };
  const [current, setCurrent] = useState<string | null>(null);
  const [lessonSearch, setLessonSearch] = useState('');
  const completionDescriptionId = useId();
  const [content, setContent] = useState<LessonView | null>(null);
  const [reviewAcknowledged, setReviewAcknowledged] = useState(false);
  const [reviewNote, setReviewNote] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [overwrite, setOverwrite] = useState(false);
  const [incomplete, setIncomplete] = useState(false);
  const [presentation, setPresentation] = useState<'pages' | 'slides' | 'both'>('pages');
  const [media, setMedia] = useState<{ video: string; captions: string; transcript: string } | null>(null);
  const reader = useRef<HTMLDivElement>(null);
  const readingPosition = useRef(0);
  const reviewNoticeId = useId();
  const epoch = useRef(0);
  const lessons = detail.course.plan?.lessons ?? [];
  const visibleLessons = lessons.map((lesson, index) => ({ lesson, index })).filter(({ lesson }) => lesson.title.toLocaleLowerCase().includes(lessonSearch.trim().toLocaleLowerCase()));
  useLayoutEffect(() => {
    epoch.current++;
    setCurrent(null); setContent(null); setMedia(null); setError(null); setLoading(false); setLessonSearch('');
    setReviewAcknowledged(false); setReviewNote(''); readingPosition.current = 0;
    return () => { epoch.current++; };
  }, [detail.course.id, detail.course.revision, detail.course.active_approval_id]);
  useLayoutEffect(() => {
    const node = reader.current;
    if (!content || !node) return;
    node.focus({ preventScroll: true });
    node.scrollTop = readingPosition.current * Math.max(0, node.scrollHeight - node.clientHeight);
  }, [content]);
  useEffect(() => { if (!media) return; return () => { URL.revokeObjectURL(media.video); URL.revokeObjectURL(media.captions); }; }, [media]);
  const load = async (lesson_id: string, resume = false) => {
    const version = ++epoch.current;
    setLoading(true); setError(null); setContent(null); setMedia(null); setCurrent(lesson_id); setReviewAcknowledged(false); setReviewNote('');
    try {
      const next = await courseCall('course_lesson_get', { course_id: ref.course_id, revision: ref.expected_revision, lesson_id });
      if (version !== epoch.current) return;
      readingPosition.current = resume && next.validation.state === 'passed' ? detail.progress.position : 0;
      setContent(next);
    } catch (e) { if (version === epoch.current) setError(String(e)); }
    finally { if (version === epoch.current) setLoading(false); }
  };
  const [inspected, setInspected] = useState<PresentedCitation | null>(null);
  const evidencePanel = useRef<HTMLElement>(null);
  useEffect(() => { setInspected(null); }, [content]);
  useEffect(() => { if (inspected) evidencePanel.current?.focus(); }, [inspected]);
  const citations = content ? lessonCitations(content.lesson, detail) : [];
  const issues = content?.validation.issues.filter(issue => !reviewBoilerplate.has(issue)) ?? [];
  const limitations = content?.lesson.limitations.filter(issue => !reviewBoilerplate.has(issue)) ?? [];
  const technical = [...new Set([...(content?.validation.issues ?? []), ...(content?.lesson.limitations ?? [])].filter(issue => reviewBoilerplate.has(issue)))];
  const markdown = (text: string) => <CitationMarkdown text={text} citations={citations} inspect={citation => setInspected({ ...citation })} />;
  const reviewTarget = content?.review_target;
  const reviewStale = !!reviewTarget && (reviewTarget.course_id !== ref.course_id || reviewTarget.revision !== ref.expected_revision || reviewTarget.approval_id !== detail.course.active_approval_id);
  const reviewingBlocked = busy || loading || reviewStale || detail.jobs.some(job => ['running', 'cancelling', 'queued'].includes(job.state));
  const reviewNoteValid = new TextEncoder().encode(reviewNote.trim()).length <= 2048;
  const review = (decision: ReviewDecision) => {
    if (!reviewTarget || reviewingBlocked || !reviewAcknowledged || !reviewNoteValid || (decision === 'needs_correction' && !reviewNote.trim())) return;
    const version = epoch.current;
    void run(async () => {
      try {
        const next = await courseCall('course_lesson_review_save', { target: reviewTarget, expected_review_id: content?.review?.id ?? null, decision, note: reviewNote, acknowledge_source_review: true });
        if (version !== epoch.current) return;
        readingPosition.current = 0; setContent(next); setReviewAcknowledged(false); setReviewNote(''); setError(null);
      } catch (e) { if (version === epoch.current) setError(String(e)); }
    });
  };
  const progress = (completed = detail.progress.completed_lesson_ids) => ({ revision: ref.expected_revision, last_lesson_id: current, position: reader.current && reader.current.scrollHeight > reader.current.clientHeight ? Math.min(1, Math.max(0, reader.current.scrollTop / (reader.current.scrollHeight - reader.current.clientHeight))) : 0, completed_lesson_ids: completed });
  const loadMedia = () => run(async () => {
    const version = epoch.current;
    const result = await Promise.all((['video', 'captions', 'transcript'] as const).map(kind => courseCall('course_media_get', { course_id: ref.course_id, revision: ref.expected_revision, lesson_id: current!, kind })));
    if (version !== epoch.current) return;
    const expected = ['video/mp4', 'text/vtt', 'text/plain'];
    result.forEach((item, i) => { if (item.mime !== expected[i] || !Number.isSafeInteger(item.bytes) || item.bytes < 1 || item.bytes > 256 * 1024 * 1024) throw new Error('Invalid course media response'); });
    const bytes = result.map(item => { const decoded = Uint8Array.from(atob(item.data_base64), c => c.charCodeAt(0)); if (decoded.length !== item.bytes) throw new Error('Incomplete course media response'); return decoded; });
    setMedia({ video: URL.createObjectURL(new Blob([bytes[0]], { type: 'video/mp4' })), captions: URL.createObjectURL(new Blob([bytes[1]], { type: 'text/vtt' })), transcript: new TextDecoder().decode(bytes[2]) });
  });
  return <section className="courses-reading-workspace"><h3>Your course</h3><p>Choose a saved lesson to read. Reading completion and factual source review are separate.</p>
    {detail.progress.last_lesson_id && <button disabled={busy || loading} onClick={() => void load(detail.progress.last_lesson_id!, true)}>Resume saved reading position</button>}
    {!lessons.length && <p>No approved lessons to read yet.</p>}<div className="courses-reading-grid"><aside className="courses-lesson-sidebar" aria-label="Find a lesson"><label className="courses-lesson-search">Search lessons<input type="search" value={lessonSearch} onChange={event => setLessonSearch(event.target.value)} /></label><p className="courses-lesson-count" aria-live="polite">{visibleLessons.length} of {lessons.length} lessons</p><span id={completionDescriptionId} hidden>Marked complete manually</span><nav className="courses-lesson-list" aria-label="Lessons">{visibleLessons.map(({ lesson, index }) => <button key={lesson.id} disabled={busy || loading} aria-current={current === lesson.id ? 'page' : undefined} aria-describedby={detail.progress.completed_lesson_ids.includes(lesson.id) ? completionDescriptionId : undefined} onClick={() => void load(lesson.id)}><span className="courses-lesson-ordinal" aria-hidden="true">{String(index + 1).padStart(2, '0')}</span><span className="courses-lesson-title">{lesson.title}{detail.progress.completed_lesson_ids.includes(lesson.id) && <small className="courses-lesson-completed" aria-hidden="true">Marked complete</small>}</span></button>)}{!visibleLessons.length && lessons.length > 0 && <p>No lessons match your search.</p>}</nav></aside>
    <div className="courses-reading-content">{!content && !loading && lessons.length > 0 && <section className="courses-reader-empty"><h2>Make room to learn.</h2><p>Your saved lessons are listed alongside. Open one to read, inspect its evidence and record your own review.</p></section>}{loading && <p role="status">Loading saved lesson…</p>}{error && <p role="alert">{error}</p>}
    {content && <><div className="courses-actions"><button disabled={busy} onClick={() => void run(() => courseCall('course_progress_save', { ...ref, progress: progress() }))}>Save reading position</button><button disabled={busy} onClick={() => void run(() => courseCall('course_progress_save', { ...ref, progress: progress(detail.progress.completed_lesson_ids.includes(current!) ? detail.progress.completed_lesson_ids.filter(id => id !== current) : [...detail.progress.completed_lesson_ids, current!]) }))}>{detail.progress.completed_lesson_ids.includes(current!) ? 'Unmark completion' : 'Mark complete manually'}</button></div>
      <div className="courses-reader" ref={reader} tabIndex={0} role="region" aria-label="Lesson reader" aria-describedby={content.validation.state !== 'passed' ? reviewNoticeId : undefined}>
      <h2>{content.lesson.title}</h2>
      {content.validation.state === 'passed' && content.lesson.prompt_version !== 'courses-native-1' && <p>Historical saved validation: this output has not been re-certified by the native compiler.</p>}
      {content.validation.state !== 'passed' && <section id={reviewNoticeId} className="courses-draft-note" role="note" aria-label="Unverified lesson draft"><strong>Unverified draft · Needs source review</strong><p>Generated, not factually verified. Reading completion does not approve its factual content.</p><details key={current}><summary>Why source review matters</summary><p>Compare its claims, worked demonstration, and source-reference cautions with the retained evidence. Other lessons can be generated independently. Source commands are reference material, not instructions to execute.</p></details></section>}
      {content.review && <section role="note" aria-label="Local source review"><h3>{content.review.decision === 'accepted' ? 'Source reviewed by local operator' : 'Needs correction — local source review'}</h3><p>Recorded <time dateTime={content.review.created_at}>{content.review.created_at}</time>. This records an explicit source comparison, not automated factual certification.</p>{content.review.note && <p>{content.review.note}</p>}</section>}
      <details key={current} className="courses-reader-objectives"><summary>Learning objectives</summary><ul>{content.lesson.objectives.map((objective, index) => <li key={index}>{objective}</li>)}</ul></details>{!!issues.length && <Notice title="Source review issues" items={issues} />}<details key={`technical-${current}`}><summary>Technical review details</summary><p>Saved validation state: {content.validation.state}</p>{!!content.validation.checks.length && <ul>{content.validation.checks.map((check, index) => <li key={index}>{check}</li>)}</ul>}{!!technical.length && <ul>{technical.map(issue => <li key={issue}>{issue}</li>)}</ul>}</details>
      {content.validation.state === 'passed' && !content.review && <p className="courses-reader-metadata">Validation: passed</p>}
      {markdown(content.lesson.explanation_markdown)}
      {content.lesson.worked_examples.map((example, i) => <article key={i}><h3>{example.title}</h3>{example.hypothetical && <p>Hypothetical worked example</p>}<ol>{example.steps.map((step, j) => <li key={j}>{markdown(step)}</li>)}</ol>{markdown(example.result)}</article>)}
      {!!content.lesson.misconceptions.length && <Notice title="Common misconceptions" items={content.lesson.misconceptions} />}{content.lesson.diagrams.map((diagram, i) => <figure key={i}><figcaption>{diagram.title}</figcaption><pre>{diagram.body}</pre></figure>)}
      <Citations citations={citations} detail={detail} />{!!content.lesson.conflicts.length && <Notice title="Conflicts" items={content.lesson.conflicts} />}{!!limitations.length && <Notice title="Limitations" items={limitations} />}<p>Generated with {content.lesson.provider.provider} / {content.lesson.provider.model}.</p></div>
      {inspected && <section ref={evidencePanel} role="region" tabIndex={-1} aria-label="Selected retained source"><CitationEvidence key={inspected.id} citation={inspected} detail={detail} autoInspect /></section>}
      {reviewTarget && <details key={current} className="courses-review-details"><summary>Review this lesson against its sources</summary><fieldset disabled={reviewingBlocked} className="courses-review"><legend>Review this saved lesson against its sources</legend><p>Open the source citations above and compare every claim and worked demonstration. Acceptance records your review of this exact lesson and source version; it does not certify truth automatically. Reading completion is separate.</p>{reviewStale && <p role="alert">This lesson view is stale. Reopen the current lesson before reviewing.</p>}{detail.jobs.some(job => ['running', 'cancelling', 'queued'].includes(job.state)) && <p>Finish the active course operation before recording a source review.</p>}<label className="courses-check"><input type="checkbox" checked={reviewAcknowledged} onChange={event => setReviewAcknowledged(event.target.checked)} />I compared this lesson with its retained source evidence.</label><label>Review note (required for correction)<textarea maxLength={2048} value={reviewNote} onChange={event => setReviewNote(event.target.value)} /></label>{!reviewNoteValid && <p role="alert">Review notes must fit within 2,048 UTF-8 bytes.</p>}<div className="courses-actions"><button disabled={!reviewAcknowledged || !reviewNoteValid} onClick={() => review('accepted')}>Accept as reviewed</button><button disabled={!reviewAcknowledged || !reviewNote.trim() || !reviewNoteValid} onClick={() => review('needs_correction')}>Needs correction</button></div></fieldset></details>}
      {content.media && <section><h3>Narrated lesson</h3><button disabled={busy || !!media} onClick={() => void loadMedia()}>Load saved video, captions and transcript</button>{media && <><video controls preload="metadata" src={media.video}><track kind="captions" src={media.captions} srcLang="en" label="English captions" default /></video><details><summary>Transcript</summary><pre>{media.transcript}</pre></details></>}</section>}
    </>}
    </div></div><details className="courses-export"><summary>Export your course · Reading pages / Slides / Both</summary><p>Export saved HTML and Markdown with citations and local media, not original source files. A course/revision subfolder is created inside your chosen folder; the chosen folder itself is never replaced.</p><label>Output format<select aria-label="Export output format" disabled={busy} value={presentation} onChange={e => setPresentation(e.target.value as 'pages' | 'slides' | 'both')}><option value="pages">Reading pages</option><option value="slides">Slides</option><option value="both">Both</option></select></label><p>Slides reflow saved content without AI generation or changing source approval or reviews. Slides include a static reading fallback; both formats retain Markdown.</p><label className="courses-check"><input type="checkbox" checked={overwrite} onChange={e => setOverwrite(e.target.checked)} />Replace an existing course export</label><label className="courses-check"><input type="checkbox" checked={incomplete} onChange={e => setIncomplete(e.target.checked)} />Allow explicitly incomplete export with missing-output notice</label><button disabled={busy || !capabilities?.export.available || (!detail.outputs && !incomplete)} onClick={() => void run(async () => { const destination = await open({ directory: true, multiple: false, title: 'Choose course export destination' }); if (typeof destination === 'string') await courseCall('course_export', { ...ref, destination, overwrite, allow_incomplete: incomplete, ...(presentation === 'pages' ? {} : { presentation }) }); })}>Choose export folder</button>{!capabilities?.export.available && <p>{capabilities?.export.reason ?? 'Checking export availability…'}</p>}</details>
  </section>;
}

function Citations({ citations, detail }: { citations: PresentedCitation[]; detail: CourseDetail }) {
  return <details className="courses-citations"><summary>Source citations ({citations.length})</summary><p>Retained-source excerpts are navigation aids, not claim-level proof. Inspect the full retained section to compare the lesson's claims; an excerpt alone does not establish factual support.</p>{citations.map(citation => <CitationEvidence key={citation.id} citation={citation} detail={detail} />)}</details>;
}
function CitationEvidence({ citation, detail, autoInspect = false }: { citation: PresentedCitation; detail: CourseDetail; autoInspect?: boolean }) {
  const [evidence, setEvidence] = useState<{ source: SourceRecord; section: SourceSection } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const resolve = async () => {
    setLoading(true); setError(null); setEvidence(null);
    try {
      const source_id = citation.source?.id, ordinal = citation.ordinal;
      if (!source_id || !Number.isSafeInteger(ordinal) || ordinal < 0 || !detail.sources.some(source => source.id === source_id)) throw new Error('Citation source is not part of this revision');
      const response = await courseCall('course_source_get', { course_id: detail.course.id, source_id, offset: ordinal, limit: 1 });
      const section = response.sections[0];
      if (response.source.id !== source_id || !section || section.ordinal !== ordinal || citation.quotes.some(quote => !section.text.includes(quote))) throw new Error('Citation excerpt could not be verified');
      if (mounted.current) setEvidence({ source: response.source, section });
    } catch (e) { if (mounted.current) setError(String(e)); } finally { if (mounted.current) setLoading(false); }
  };
  useEffect(() => { if (autoInspect) void resolve(); }, []);
  return <article>{citation.source ? <button disabled={loading} onClick={() => void resolve()}>{loading ? 'Resolving citation…' : citationTitle(citation)}</button> : <p>Unresolved source</p>}{error && <p role="alert">{error}</p>}{evidence && <><h4>{evidence.source.metadata.title}</h4><p>{evidence.source.metadata.origin.kind === 'web' ? evidence.source.metadata.origin.display_url : evidence.source.metadata.origin.display_name}</p><p>{citationLocator(evidence.section.locator)}</p>{!!evidence.source.metadata.warnings?.length && <Notice title="Source quality warnings" items={evidence.source.metadata.warnings} />}{citation.quotes.length ? citation.quotes.map(quote => <blockquote key={quote}>{quote}</blockquote>) : <p>Locator-only citation (no quotation).</p>}<details><summary>Retained section</summary><p className="courses-excerpt">{evidence.section.text}</p></details></>}<details><summary>Citation technical details</summary><code>{citation.id}</code>{evidence && <pre>{JSON.stringify(evidence.section.locator)}</pre>}</details></article>;
}
