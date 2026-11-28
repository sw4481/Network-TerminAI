import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useState } from 'react';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CoursesWorkspace } from './CoursesWorkspace';
import type { CourseDetail, Syllabus } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, basis: 'Unknown', known: false };
const artifact = { sha256: 'a'.repeat(64), bytes: 10 };
const plan: Syllabus = { schema_version: 1, title: 'Saved syllabus', source_fingerprint: 'source', analysis_manifest: artifact, coverage: artifact, lessons: [], exclusions: [], conflicts: [], provider: { provider: 'test', model: 'test', destination: 'local', config_fingerprint: 'config' }, production_estimate: estimate, prompt_version: '1' };
let detail: CourseDetail;
let planFailures: number;
beforeEach(() => {
  planFailures = 0;
  detail = { course: { id: 'course-1', title: 'Recovery', revision: 1, intake: { baseline: '', goals: 'Learn', study_minutes: 30, mode: 'concise', generate_videos: false }, plan, fingerprint: 'fingerprint', active_approval_id: null }, state: 'awaiting_approval', sources: [], jobs: [], costs: { currency: null, authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false }, progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_list') return [detail.course];
    if (command === 'course_capabilities') return { platform: 'test', ...Object.fromEntries(['documents','advanced_documents','audio_wav','analysis','video','export'].map(name => [name, { available: false, reason: 'Not configured' }])) };
    if (command === 'course_get') return structuredClone(detail);
    if (command === 'course_plan_get') { if (planFailures-- > 0) throw Error('Temporary syllabus read failure'); return { course: detail.course, syllabus: detail.course.plan, analysis_complete: true, blockers: [] }; }
    throw Error(`Unexpected IPC: ${command}`);
  });
});
afterEach(cleanup);
async function select() {
  fireEvent.click(await screen.findByRole('button', { name: 'Recovery Revision 1' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Outline' }));
  await screen.findByLabelText('Syllabus title');
}
it('keeps syllabus edits across tabs and a saved revision update until explicit discard', async () => {
  const close = vi.fn();
  render(<CoursesWorkspace onClose={close} />);
  await select();
  fireEvent.change(screen.getByLabelText('Syllabus title'), { target: { value: 'My unsaved syllabus' } });
  fireEvent.click(screen.getByRole('button', { name: 'Material' }));
  fireEvent.click(screen.getByRole('button', { name: 'Outline' }));
  expect(await screen.findByLabelText('Syllabus title')).toHaveValue('My unsaved syllabus');
  detail.course = { ...detail.course, revision: 2, plan: { ...plan, title: 'New saved syllabus' } };
  fireEvent.click(screen.getByRole('button', { name: 'Refresh course' }));
  await screen.findByText('Revision 2 · awaiting approval');
  expect(screen.getByLabelText('Syllabus title')).toHaveValue('My unsaved syllabus');
  fireEvent.click(screen.getByRole('button', { name: 'Close Learning' }));
  expect(close).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Discard unsaved syllabus edits' }));
  await waitFor(() => expect(screen.getByLabelText('Syllabus title')).toHaveValue('New saved syllabus'));
  fireEvent.click(screen.getByRole('button', { name: 'Close Learning' }));
  expect(close).toHaveBeenCalledOnce();
});
it('retries a transient syllabus read without needing a new revision', async () => {
  planFailures = 1;
  render(<CoursesWorkspace onClose={() => {}} />);
  fireEvent.click(await screen.findByRole('button', { name: 'Recovery Revision 1' }));
  fireEvent.click(await screen.findByRole('button', { name: 'Outline' }));
  const retry = await screen.findByRole('button', { name: 'Retry loading syllabus' });
  expect(screen.queryByText(/No saved syllabus yet/)).not.toBeInTheDocument();
  fireEvent.click(retry);
  expect(await screen.findByLabelText('Syllabus title')).toHaveValue('Saved syllabus');
});
it('requires explicit task retry for failed generation and disables dispatch for unknown liability', async () => {
  detail.costs.unknown_count = 1;
  detail.jobs = [{ id: 'job-1', course_id: 'course-1', revision: 1, approval_id: 'approval', kind: 'generation', state: 'failed', sequence: 1, stage: 'Support failed', completed_items: 0, total_items: 1, error: null, tasks: [{ key: 'support-1', attempt: 1, kind: 'text', state: 'failed', error: 'Unsupported output' }] }];
  render(<CoursesWorkspace onClose={() => {}} />);
  await select();
  fireEvent.click(screen.getByRole('button', { name: 'Course' }));
  fireEvent.click(screen.getByText('Work status and recovery'));
  expect(screen.queryByRole('button', { name: 'Resume generation' })).not.toBeInTheDocument();
  fireEvent.click(screen.getByLabelText(/I understand retries/));
  expect(screen.getByRole('button', { name: 'Retry support-1' })).toBeDisabled();
});
it('returns focus to a remaining modal rather than its inert background opener', async () => {
  function Harness() {
    const [open, setOpen] = useState(true);
    return <><div role="dialog" aria-modal="true" aria-label="Other modal"><button>Other modal close</button></div>{open && <CoursesWorkspace onClose={() => setOpen(false)} />}</>;
  }
  render(<Harness />);
  await screen.findByRole('button', { name: 'Recovery Revision 1' });
  fireEvent.click(screen.getByRole('button', { name: 'Close Learning' }));
  expect(screen.getByRole('button', { name: 'Other modal close' })).toHaveFocus();
});
it('guides stopped imports and exports to reselect inputs instead of offering rejected resume', async () => {
  detail.jobs = (['import','export'] as const).map((kind, index) => ({ id: `job-${index}`, course_id: 'course-1', revision: 1, approval_id: null, kind, state: 'interrupted', sequence: 1, stage: 'Interrupted', completed_items: 0, total_items: 1, tasks: [], error: null }));
  render(<CoursesWorkspace onClose={() => {}} />);
  await select();
  fireEvent.click(screen.getByRole('button', { name: 'Course' }));
  fireEvent.click(screen.getByText('Work status and recovery'));
  expect(screen.queryByRole('button', { name: 'Resume import' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Resume export' })).not.toBeInTheDocument();
  expect(screen.getByText(/Reselect source inputs/)).toBeInTheDocument();
  expect(screen.getByText(/Reselect the export folder/)).toBeInTheDocument();
});
