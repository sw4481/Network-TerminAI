import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CoursesWorkspace } from './CoursesWorkspace';
import type { CourseDetail, Syllabus } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const artifact = { sha256: 'a'.repeat(64), bytes: 1 };
const provider = { provider: 'vllm', model: 'fixture', destination: 'https://example.invalid', config_fingerprint: 'provider' };
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, known: false, basis: 'Unknown' };
const plan: Syllabus = { schema_version: 1, title: 'Saved course', source_fingerprint: 'source', analysis_manifest: artifact, coverage: artifact, lessons: Array.from({ length: 93 }, (_, i) => ({ id: `part_1_${i}`, title: `Saved lesson ${i + 1}`, objectives: ['Learn'], prerequisites: [], study_minutes: 10, evidence_ids: [], video: { selected: false, rationale: null, estimated_seconds: null, estimate } })), exclusions: [], conflicts: [], provider, production_estimate: estimate, prompt_version: 'source_roles_v1' };
let detail: CourseDetail;
beforeEach(() => {
  const markers = plan.lessons.map(lesson => `${lesson.id}:support_review`);
  detail = { course: { id: 'course', title: 'Saved course', revision: 5, intake: { baseline: '', goals: 'Learn', study_minutes: 30, mode: 'concise', generate_videos: false }, plan, fingerprint: 'scope', active_approval_id: 'approval' }, state: 'needs_review', sources: [], blockers: [...markers], content_approval_bound: true, progress: { revision: 5, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, costs: { currency: 'USD', authorized_micros: 0, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: 0, overrun: false }, outputs: { schema_version: 1, course_id: 'course', revision: 5, approval_id: 'approval', fingerprint: 'scope', assets: plan.lessons.map(lesson => ({ role: 'lesson', lesson_id: lesson.id, artifact, mime: 'application/json' })), validation: { state: 'needs_review', checks: [], issues: [] }, missing_outputs: [...markers] }, jobs: [{ id: 'job', course_id: 'course', revision: 5, approval_id: 'approval', kind: 'generation', state: 'needs_review', sequence: 2, stage: 'needs_review', completed_items: 372, total_items: 372, tasks: [], error: null, result: { missing_outputs: [...markers] } }] };
  vi.mocked(invoke).mockReset().mockImplementation(async command => {
    if (command === 'course_list') return [detail.course];
    if (command === 'course_capabilities') return { platform: 'fixture', ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'generation', 'export', 'video'].map(key => [key, { available: true, reason: null }])) };
    if (command === 'course_get') return structuredClone(detail);
    if (command === 'course_plan_get') return { course: detail.course, syllabus: plan, analysis_complete: true, blockers: [] };
    throw Error(`Unexpected mutation or read: ${command}`);
  });
});
afterEach(cleanup);
async function openCourse() {
  render(<CoursesWorkspace onClose={() => {}} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Saved course Revision 5' }));
  await screen.findByRole('button', { name: 'Refresh course' });
}
it('replaces 93 routine review codes with a compact status without changing stored review state', async () => {
  const original = structuredClone(detail.blockers);
  await openCourse();
  expect(screen.queryByRole('heading', { name: 'Not ready' })).not.toBeInTheDocument();
  expect(screen.getByText(/Revision 5.*93 lessons awaiting source review/)).toBeInTheDocument();
  fireEvent.click(screen.getByText('Work status and recovery'));
  expect(screen.queryByText(/:support_review/)).not.toBeInTheDocument();
  expect(screen.queryByRole('heading', { name: 'Missing outputs' })).not.toBeInTheDocument();
  expect(detail.blockers).toEqual(original);
  expect(detail.state).toBe('needs_review');
  expect(vi.mocked(invoke).mock.calls.every(([command]) => ['course_list', 'course_capabilities', 'course_get', 'course_plan_get'].includes(command))).toBe(true);
});
it('keeps historical output codes in closed technical details rather than assigning them to the current outline', async () => {
  detail.jobs[0].revision = 3;
  detail.jobs[0].result!.missing_outputs = ['part_1_0:support_review', 'Historical missing video'];
  await openCourse();
  fireEvent.click(screen.getByText('Work status and recovery'));
  const history = screen.getByText('Historical output details').closest('details')!;
  expect(history.open).toBe(false);
  expect(within(history).getByText('part_1_0:support_review')).not.toBeVisible();
  fireEvent.click(screen.getByText('Historical output details'));
  expect(within(history).getByText('Historical missing video')).toBeVisible();
  expect(within(history).getByText('part_1_0:support_review')).toBeVisible();
});
it('deduplicates live review markers and does not present old job counts as current review progress', async () => {
  detail.blockers = ['part_1_0:support_review', 'part_1_0:support_review'];
  await openCourse();
  expect(screen.getByText(/Revision 5.*1 lesson awaiting source review/)).toBeInTheDocument();
  fireEvent.click(screen.getByText('Work status and recovery'));
  expect(screen.queryByText(/93 lessons awaiting source review/)).not.toBeInTheDocument();
});
it('keeps real missing-output, integrity and unrecognized review errors visible', async () => {
  detail.blockers.push('part_1_0:lesson_or_validation', 'Approved evidence integrity failed.', 'unknown_lesson:support_review');
  detail.jobs[0].result!.missing_outputs!.push('part_1_0:lesson_or_validation');
  await openCourse();
  const notice = screen.getByRole('heading', { name: 'Not ready' }).closest('section')!;
  expect(within(notice).getByText('part_1_0:lesson_or_validation')).toBeVisible();
  expect(within(notice).getByText('Approved evidence integrity failed.')).toBeVisible();
  expect(within(notice).getByText('unknown_lesson:support_review')).toBeVisible();
  expect(within(notice).queryByText('part_1_0:support_review')).not.toBeInTheDocument();
  fireEvent.click(screen.getByText('Work status and recovery'));
  const missing = screen.getByRole('heading', { name: 'Missing outputs' }).closest('section')!;
  expect(within(missing).getByText('part_1_0:lesson_or_validation')).toBeVisible();
});
