import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CoursesWorkspace } from './CoursesWorkspace';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
afterEach(cleanup);

it('keeps focus and Escape inside Learning after submitting a form unmounts its focused button', async () => {
  const course = { id: 'fixture', title: 'Local fixture', revision: 1, intake: { baseline: '', goals: 'Learn', study_minutes: 30, mode: 'concise', generate_videos: false }, plan: null, fingerprint: 'a'.repeat(64), active_approval_id: null };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_list') return [];
    if (command === 'course_capabilities') return { platform: 'fixture', ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'video', 'export'].map(key => [key, { available: false, reason: 'Offline fixture' }])) };
    if (command === 'course_create') return course;
    if (command === 'course_get') return { course, state: 'draft', sources: [], jobs: [], costs: { currency: null, authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false }, progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
    throw new Error(`Unexpected IPC ${command}`);
  });
  const close = vi.fn();
  render(<CoursesWorkspace onClose={close} />);
  await screen.findByText('Your course library is empty.');
  fireEvent.click(screen.getByRole('button', { name: 'New course', exact: true }));
  fireEvent.change(screen.getByLabelText('Course title'), { target: { value: course.title } });
  fireEvent.change(screen.getByLabelText('Study goals'), { target: { value: 'Learn' } });
  const submit = screen.getByRole('button', { name: 'Create course' });
  submit.focus();
  fireEvent.click(submit);
  await screen.findByRole('heading', { name: course.title, exact: true });
  const dialog = screen.getByRole('dialog', { name: 'Learning' });
  await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
  fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
  expect(close).toHaveBeenCalledOnce();
});
