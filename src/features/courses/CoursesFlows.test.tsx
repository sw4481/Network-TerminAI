import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { CoursesWorkspace } from './CoursesWorkspace';
import type { CourseDetail, Job, Lesson, Syllabus } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const provider = { provider: 'vllm', model: 'chosen-model', destination: 'https://provider.example/v1', config_fingerprint: 'provider-v1' };
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, basis: 'No supplied tariff', known: false };
const artifact = { sha256: 'a'.repeat(64), bytes: 100 };
const plan: Syllabus = { schema_version: 1, title: 'Routing', source_fingerprint: 'sources-v1', analysis_manifest: artifact, coverage: artifact, lessons: [{ id: 'lesson-1', title: 'Route selection', objectives: ['Understand route selection'], prerequisites: [], study_minutes: 30, evidence_ids: ['source-1:0'], video: { selected: false, rationale: null, estimated_seconds: null, estimate } }], exclusions: [], conflicts: ['Two sources disagree'], provider, production_estimate: estimate, prompt_version: '1' };
let detail: CourseDetail;
let commandExtra: (command: string, args: unknown) => unknown;
let getOverride: (() => Promise<CourseDetail> | CourseDetail) | null;
beforeEach(() => {
  detail = { course: { id: 'course-1', title: 'Routing', revision: 2, intake: { baseline: '', goals: 'Learn', study_minutes: 30, mode: 'full', generate_videos: false }, plan, fingerprint: 'content-v2', active_approval_id: 'approval-1' }, content_approval_bound: true, state: 'awaiting_approval', sources: [{ id: 'source-1', metadata: { title: 'Routing guide', kind: 'txt', origin: { kind: 'local', display_name: 'routing.txt' }, sha256: artifact.sha256, bytes: 20, extractor_version: '1', warnings: ['machine_transcript'] }, quality: 'partial', sections: 1 }], jobs: [], costs: { currency: 'USD', authorized_micros: 2000000, known_micros: 100, held_micros: 0, unknown_count: 0, remaining_micros: 1999900, overrun: false }, progress: { revision: 2, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
  getOverride = null;
  commandExtra = command => { throw Error(`Unexpected ${command}`); };
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'course_list') return [detail.course];
    if (command === 'course_capabilities') return { ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'generation', 'export', 'video'].map(key => [key, { available: key !== 'video', reason: key === 'video' ? 'No trusted renderer configured' : null }])), platform: 'test' };
    if (command === 'course_get') return getOverride ? getOverride() : structuredClone(detail);
    if (command === 'course_plan_get') return { course: detail.course, syllabus: detail.course.plan, analysis_complete: true, blockers: [] };
    if (command === 'course_analysis_disclosure') return { course_id: 'course-1', revision: 2, source_fingerprint: 'sources-v1', provider, section_count: 1, text_bytes: 20, estimate, warnings: [], pricing: null };
    return commandExtra(command, args);
  });
});
afterEach(cleanup);
async function selectTab(name: string) {
  render(<CoursesWorkspace onClose={() => {}} />);
  fireEvent.click(await screen.findByRole('button', { name: /Routing Revision/ }));
  const step = ({ Sources: 'Material', Syllabus: 'Outline', Read: 'Course', Progress: 'Course' } as Record<string, string>)[name];
  fireEvent.click(await screen.findByRole('button', { name: step }));
  if (name === 'Progress') fireEvent.click(screen.getByText('Work status and recovery'));
  if (name === 'Read') fireEvent.click(screen.getByText('Export your course · Reading pages / Slides / Both'));
  if (name === 'Sources') fireEvent.click(screen.getByText('More options: documentation site import'));
  fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
  if (!(screen.getByLabelText('Show spending controls') as HTMLInputElement).checked) fireEvent.click(screen.getByLabelText('Show spending controls'));
  fireEvent.click(screen.getByRole('button', { name: 'Close settings' }));
}
function fillPricing() {
  fireEvent.change(screen.getByLabelText('Currency (three uppercase letters)'), { target: { value: 'USD' } });
  fireEvent.change(screen.getByLabelText('Course-total spending ceiling'), { target: { value: '2.5' } });
  fireEvent.change(screen.getByLabelText('Pricing policy'), { target: { value: 'no_provider_charge' } });
  fireEvent.change(screen.getByLabelText('Pricing provenance'), { target: { value: 'User verified provider agreement' } });
  fireEvent.click(screen.getByLabelText(/I verified this configuration/));
  fireEvent.click(screen.getByLabelText(/I acknowledge unknown/));
}
it('requires explicit destination, tariff and separate analysis authorization without producing an approval', async () => {
  detail.course.active_approval_id = null;
  detail.content_approval_bound = false;
  commandExtra = command => { if (command === 'course_analyze_start') return {}; throw Error(command); };
  await selectTab('Syllabus');
  fireEvent.click(await screen.findByRole('button', { name: 'Review analysis destination and cost' }));
  await screen.findByText('https://provider.example/v1');
  const analyze = await screen.findByRole('button', { name: 'Authorize source analysis' });
  expect(analyze).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/Authorize sending retained source/));
  expect(analyze).toBeDisabled();
  fillPricing();
  expect(analyze).toBeEnabled();
  fireEvent.click(analyze);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_analyze_start', { request: { course_id: 'course-1', expected_revision: 2, authorization: { source_fingerprint: 'sources-v1', provider_fingerprint: 'provider-v1', budget: { currency: 'USD', limit_micros: 2500000 }, pricing: { kind: 'no_provider_charge', currency: 'USD', provenance: 'User verified provider agreement', acknowledged: true }, accept_unknown_pricing: true, allow_external_processing: true } } }));
  expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'course_plan_approve' || cmd === 'course_generate_start')).toBe(false);
});
it('opens live progress at the top immediately after a successful generation start', async () => {
  const job: Job = { id: 'generation-job', course_id: detail.course.id, revision: detail.course.revision, approval_id: 'approval-1', kind: 'generation', state: 'running', sequence: 1, stage: 'generation', completed_items: 0, total_items: 2, tasks: [], error: null };
  commandExtra = command => { if (command === 'course_generate_start') { detail.jobs = [job]; detail.state = 'generating'; return job; } throw Error(command); };
  await selectTab('Syllabus');
  fireEvent.click(await screen.findByText('Advanced approval controls'));
  const generate = await screen.findByRole('button', { name: 'Generate all approved lessons' });
  await waitFor(() => expect(generate).toBeEnabled());
  const main = document.querySelector<HTMLElement>('.courses-main')!;
  main.scrollTop = 5000;
  fireEvent.click(generate);
  expect(await screen.findByRole('status', { name: 'Generation progress' })).toHaveTextContent('0 of 2 steps complete');
  expect(screen.getByRole('button', { name: 'Course', current: 'step' })).toBeInTheDocument();
  expect(main.scrollTop).toBe(0);
  expect(screen.getByRole('status', { name: 'Generation progress' })).toHaveFocus();
  expect(document.activeElement?.closest('[hidden]')).toBeNull();
});
it('queries paginated all-section coverage and invalidates production controls on edits', async () => {
  commandExtra = (command, args) => { if (command === 'course_coverage_get') return { entries: [{ evidence_id: `source-1:${(args as { request: { offset: number } }).request.offset}`, category: 'unresolved', lesson_ids: [], reason: 'Unreadable final section' }], total: 51 }; throw Error(command); };
  await selectTab('Syllabus');
  fireEvent.click(await screen.findByRole('button', { name: 'Inspect all-section coverage' }));
  expect(await screen.findByText(/Unreadable final section/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Next coverage' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_coverage_get', { request: { course_id: 'course-1', revision: 2, offset: 50, limit: 50 } }));
  fireEvent.change(screen.getByLabelText('Lesson 1 title'), { target: { value: 'Changed title' } });
  fireEvent.click(screen.getByText('Advanced approval controls'));
  expect(screen.getByRole('button', { name: 'Generate all approved lessons' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Approve immutable production plan' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Save syllabus as new revision' })).toBeEnabled();
});
it('opens saved lessons without inference, renders inert Markdown and saves only explicit manual completion', async () => {
  const lesson: Lesson = { schema_version: 1, id: 'lesson-1', title: 'Route selection', objectives: ['Understand'], explanation_markdown: '<script>alert(1)</script>\n\n[unsafe](javascript:alert(1))\n\n![tracker](https://tracking.example/pixel)\n\nRetained explanation', worked_examples: [{ title: 'A worked example', hypothetical: true, steps: ['Compare candidates'], result: 'Select route', citations: [] }], misconceptions: [], diagrams: [], citations: [{ evidence_id: 'source-1:0', quote: 'Exact source words' }], conflicts: [], limitations: [], provider, prompt_version: '1' };
  commandExtra = (command, args) => {
    if (command === 'course_lesson_get') return { lesson, media: null, validation: { state: 'passed', checks: [], issues: [] } };
    if (command === 'course_progress_save') { detail.progress = (args as { request: { progress: typeof detail.progress } }).request.progress; return detail.progress; }
    if (command === 'course_source_get') return { source: detail.sources[0], sections: [{ ordinal: 0, locator: { kind: 'lines', start: 1, end: 2 }, status: 'ready', text: 'Exact source words' }], total: 1 };
    throw Error(command);
  };
  await selectTab('Read');
  fireEvent.click(screen.getByRole('button', { name: 'Route selection' }));
  expect(await screen.findByText('Retained explanation')).toBeInTheDocument();
  expect(document.querySelector('script')).toBeNull();
  expect(screen.queryByRole('img')).toBeNull();
  expect(screen.queryByRole('link', { name: 'unsafe' })).toBeNull();
  expect(vi.mocked(invoke).mock.calls.some(([cmd]) => /analyze_start|generate_start|progress_save/.test(cmd))).toBe(false);
  fireEvent.click(screen.getByText('Source citations (1)'));
  fireEvent.click(screen.getByRole('button', { name: 'Source 1 / Routing guide' }));
  expect(await screen.findByText('Routing guide')).toBeInTheDocument();
  expect(screen.getByText('machine_transcript')).toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Mark complete manually' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_progress_save', { request: { course_id: 'course-1', expected_revision: 2, progress: { revision: 2, last_lesson_id: 'lesson-1', position: 0, completed_lesson_ids: ['lesson-1'] } } }));
  expect(await screen.findByRole('button', { name: 'Unmark completion' })).toBeInTheDocument();
});
it('imports multiple native-selected files without authorizing inference', async () => {
  vi.mocked(open).mockResolvedValueOnce(['/selected/guide.pdf', '/selected/notes.md']);
  commandExtra = command => { if (command === 'course_add_sources') return {}; throw Error(command); };
  await selectTab('Sources');
  fireEvent.click(screen.getByRole('button', { name: 'Choose source files' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_add_sources', { request: { course_id: 'course-1', expected_revision: 2, sources: [{ kind: 'file', path: '/selected/guide.pdf', title: null, extractor: 'basic' }, { kind: 'file', path: '/selected/notes.md', title: null, extractor: 'basic' }] } }));
  expect(vi.mocked(invoke).mock.calls.some(([cmd]) => /analyze_start|plan_approve|generate_start/.test(cmd))).toBe(false);
});

it('requires reviewed original crawl indices before starting a finite documentation import', async () => {
  detail.jobs = [{ id: 'crawl-job', course_id: 'course-1', revision: 2, approval_id: null, kind: 'crawl', state: 'completed', sequence: 1, stage: 'Preview ready', completed_items: 1, total_items: 1, tasks: [], error: null, result: { crawl_id: 'crawl-1' } }];
  const crawl = { id: 'crawl-1', course_id: 'course-1', expected_revision: 2, root: 'https://docs.example/guide/', scope_path: '/guide/', candidates: ['https://docs.example/guide/a', 'https://docs.example/guide/b'], approved: null as string[] | null, discovery_truncated: true, status: 'preview' };
  commandExtra = (command, args) => {
    if (command === 'course_crawl_get') return { plan: crawl, pages: [] };
    if (command === 'course_crawl_approve') { expect((args as { request: { selected_indices: number[] } }).request.selected_indices).toEqual([1]); return { ...crawl, approved: [crawl.candidates[1]], status: 'approved' }; }
    if (command === 'course_crawl_start') return {};
    throw Error(command);
  };
  await selectTab('Sources');
  fireEvent.click(screen.getByRole('button', { name: 'Review crawl crawl-1' }));
  expect(await screen.findByRole('button', { name: 'Import approved scope' })).toBeDisabled();
  expect(screen.getByText(/Discovery was truncated/)).toBeInTheDocument();
  fireEvent.click(screen.getByLabelText('https://docs.example/guide/b'));
  fireEvent.click(screen.getByRole('button', { name: 'Approve selected URLs' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Import approved scope' })).toBeEnabled());
  fireEvent.click(screen.getByRole('button', { name: 'Import approved scope' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_crawl_start', { request: { course_id: 'course-1', expected_revision: 2, crawl_id: 'crawl-1' } }));
});

it('exports only after native destination selection with explicit incomplete and overwrite flags', async () => {
  vi.mocked(open).mockResolvedValueOnce('/chosen/export');
  commandExtra = command => { if (command === 'course_export') return {}; throw Error(command); };
  await selectTab('Read');
  expect(screen.getByRole('button', { name: 'Choose export folder' })).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/Allow explicitly incomplete/));
  fireEvent.click(screen.getByRole('button', { name: 'Choose export folder' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_export', { request: { course_id: 'course-1', expected_revision: 2, destination: '/chosen/export', overwrite: false, allow_incomplete: true } }));
});

it('refreshes the syllabus after saved analysis completes without changing revision', async () => {
  detail.course.plan = null;
  detail.jobs = [{ id: 'analysis-1', course_id: 'course-1', revision: 2, approval_id: null, kind: 'analysis', state: 'running', sequence: 1, stage: 'Analyzing', completed_items: 0, total_items: 1, error: null, tasks: [] }];
  await selectTab('Syllabus');
  await screen.findByText(/No saved syllabus yet/);
  detail.course.plan = plan;
  detail.jobs[0] = { ...detail.jobs[0], state: 'completed', sequence: 2, completed_items: 1 };
  expect(await screen.findByLabelText('Lesson 1 title', {}, { timeout: 2500 })).toHaveValue('Route selection');
});

it('does not let an older in-flight poll replace a newer saved course response', async () => {
  detail.jobs = [{ id: 'analysis-1', course_id: 'course-1', revision: 2, approval_id: null, kind: 'analysis', state: 'running', sequence: 1, stage: 'Analyzing', completed_items: 0, total_items: 1, error: null, tasks: [] }];
  await selectTab('Progress');
  const oldDetail = structuredClone(detail);
  let resolveOld!: (value: CourseDetail) => void;
  let requested = false;
  getOverride = () => { requested = true; return new Promise<CourseDetail>(resolve => { resolveOld = resolve; }); };
  await waitFor(() => expect(requested).toBe(true), { timeout: 2000 });
  detail.course = { ...detail.course, title: 'Newer saved state' };
  detail.jobs = [];
  getOverride = null;
  fireEvent.click(screen.getByRole('button', { name: 'Refresh course' }));
  await screen.findByRole('heading', { name: 'Newer saved state' });
  await act(async () => { resolveOld(oldDetail); });
  expect(screen.getByRole('heading', { name: 'Newer saved state' })).toBeInTheDocument();
});

it('shows unknown liability and requires acknowledgement before individual task retry', async () => {
  detail.costs.unknown_count = 1;
  detail.jobs = [{ id: 'job-1', course_id: 'course-1', revision: 2, approval_id: 'approval-1', kind: 'generation', state: 'needs_review', sequence: 8, stage: 'Review unknown charge', completed_items: 0, total_items: 1, error: 'Usage unavailable', tasks: [{ key: 'lesson-1', attempt: 1, kind: 'text', state: 'interrupted', error: 'Unknown provider result' }] }];
  commandExtra = command => { if (command === 'course_task_retry') return detail.jobs[0]; throw Error(command); };
  await selectTab('Progress');
  expect(screen.getByText(/Unknown charges block further/)).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Retry lesson-1' })).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/I understand retries/));
  expect(screen.getByRole('button', { name: 'Retry lesson-1' })).toBeDisabled();
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'course_task_retry')).toBe(false);
  detail.costs.unknown_count = 0;
  fireEvent.click(screen.getByRole('button', { name: 'Refresh course' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Retry lesson-1' })).toBeEnabled());
  fireEvent.click(screen.getByRole('button', { name: 'Retry lesson-1' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_task_retry', { request: { course_id: 'course-1', expected_revision: 2, job_id: 'job-1', task_key: 'lesson-1', acknowledge_possible_duplicate_charge: true } }));
});
