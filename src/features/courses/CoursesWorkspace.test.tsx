import { beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, cleanup } from '@testing-library/react';
import { afterEach } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { CoursesWorkspace } from './CoursesWorkspace';
import { courseCall, parseMicros, safeCourseLink } from './api';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const capabilities = Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'video', 'export'].map(key => [key, { available: key !== 'video', reason: key === 'video' ? 'Licensed renderer unavailable' : null }]));
const course = { id: 'c1', title: 'Routing', revision: 1, intake: { baseline: '', goals: 'Learn routing', study_minutes: 30, mode: 'concise', generate_videos: false }, plan: null, fingerprint: 'fp1', active_approval_id: null };
const detail = { course, state: 'draft', sources: [], jobs: [], costs: { currency: null, authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false }, progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
beforeEach(() => {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'course_list') return [];
    if (command === 'course_capabilities') return { ...capabilities, platform: 'test' };
    if (command === 'course_create') return course;
    if (command === 'course_get') return detail;
    if (command === 'course_plan_get') return { course, syllabus: null, analysis_complete: false, blockers: [] };
    throw new Error(`Unexpected IPC ${command}`);
  });
});
afterEach(cleanup);

describe('Learning workspace', () => {
  it('creates an intake with videos explicitly off and no inference', async () => {
    render(<CoursesWorkspace onClose={() => {}} />);
    await screen.findByText('Your course library is empty.');
    fireEvent.click(screen.getByRole('button', { name: 'New course' }));
    expect(screen.getByLabelText('Generate videos')).not.toBeChecked();
    fireEvent.change(screen.getByLabelText('Course title'), { target: { value: 'Routing' } });
    fireEvent.change(screen.getByLabelText('Study goals'), { target: { value: 'Learn routing' } });
    fireEvent.click(screen.getByRole('button', { name: 'Create course' }));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_create', { request: { title: 'Routing', intake: course.intake } }));
    expect(vi.mocked(invoke).mock.calls.some(([name]) => /analyze_start|generate_start/.test(name))).toBe(false);
  });

  it('labels the modal, focuses Close, and handles Escape without starting work', async () => {
    const onClose = vi.fn();
    render(<CoursesWorkspace onClose={onClose} />);
    await screen.findByText('Your course library is empty.');
    const dialog = screen.getByRole('dialog', { name: 'Learning' });
    expect(screen.getByRole('button', { name: 'Close Learning' })).toHaveFocus();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledOnce();
    expect(vi.mocked(invoke).mock.calls.some(([name]) => /start|create|save/.test(name))).toBe(false);
  });

  it('surfaces an IPC failure and allows retry without inventing a library', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('Library unavailable'));
    render(<CoursesWorkspace onClose={() => {}} />);
    expect(await screen.findByRole('alert')).toHaveTextContent('Library unavailable');
    fireEvent.click(screen.getByRole('button', { name: 'Refresh library' }));
    expect(await screen.findByText('Your course library is empty.')).toBeInTheDocument();
  });
});

it('rejects unsafe numeric wire values rather than displaying rounded budgets or sending invalid input', async () => {
  vi.mocked(invoke).mockResolvedValueOnce([{ ...course, revision: Number.MAX_SAFE_INTEGER + 1 }]);
  await expect(courseCall('course_list')).rejects.toThrow(/numeric/);
  await expect(courseCall('course_create', { title: 'Routing', intake: { ...course.intake, mode: 'concise', study_minutes: NaN } })).rejects.toThrow(/numeric/);
  expect(invoke).toHaveBeenCalledTimes(1);
});

it('rejects overflow/negative money and unsafe content links', () => {
  expect(parseMicros('0.000001')).toBe(1);
  expect(() => parseMicros('-1')).toThrow();
  expect(() => parseMicros('9007199254740992')).toThrow();
  expect(() => parseMicros('1e3')).toThrow();
  expect(safeCourseLink('javascript:alert(1)')).toBeUndefined();
  expect(safeCourseLink('https://name:pass@example.org/')).toBeUndefined();
  expect(safeCourseLink('file:///etc/passwd')).toBeUndefined();
  expect(safeCourseLink('https://example.org/guide')).toBe('https://example.org/guide');
});
