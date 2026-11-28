import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { CourseReader } from './CourseReader';
import type { Capabilities, CourseDetail } from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
afterEach(() => { cleanup(); vi.clearAllMocks(); });
const detail: CourseDetail = {
  course: { id: 'course', title: 'Saved course', revision: 5, intake: { baseline: 'new', goals: 'learn', study_minutes: 10, mode: 'concise', generate_videos: false }, plan: null, fingerprint: 'a'.repeat(64), active_approval_id: 'approval' },
  state: 'needs_review', sources: [], jobs: [], blockers: [], outputs: null,
  progress: { revision: 5, last_lesson_id: null, position: 0, completed_lesson_ids: [] },
  costs: { currency: 'USD', authorized_micros: 0, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: 0, overrun: false },
};
const capabilities = { export: { available: true, reason: null } } as Capabilities;

it.each(['pages', 'slides', 'both'] as const)('exports %s as presentation only, never generating or reviewing', async presentation => {
  vi.mocked(open).mockResolvedValue('/chosen');
  vi.mocked(invoke).mockResolvedValue({});
  render(<CourseReader detail={detail} capabilities={capabilities} run={async action => { await action?.(); }} busy={false} />);
  fireEvent.click(screen.getByText('Export your course · Reading pages / Slides / Both'));
  const select = screen.getByRole('combobox', { name: 'Export output format' });
  expect(select).toHaveValue('pages');
  fireEvent.change(select, { target: { value: presentation } });
  expect(invoke).not.toHaveBeenCalled();
  fireEvent.click(screen.getByLabelText('Allow explicitly incomplete export with missing-output notice'));
  fireEvent.click(screen.getByRole('button', { name: 'Choose export folder' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledExactlyOnceWith('course_export', { request: { course_id: 'course', expected_revision: 5, destination: '/chosen', overwrite: false, allow_incomplete: true, ...(presentation === 'pages' ? {} : { presentation }) } }));
  expect(detail.course.revision).toBe(5);
});
