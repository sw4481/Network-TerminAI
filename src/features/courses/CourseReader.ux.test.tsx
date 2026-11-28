import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CourseReader } from './CourseReader';
import type { CourseDetail, LessonView } from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const provider = { provider: 'vllm', model: 'fixture', destination: 'https://provider.example', config_fingerprint: 'a'.repeat(64) };
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, basis: 'Unknown', known: false };
const artifact = { sha256: 'b'.repeat(64), bytes: 1 };
const detail: CourseDetail = {
  course: { id: 'course', title: 'Synthetic course', revision: 1, active_approval_id: 'approval', fingerprint: 'a'.repeat(64), intake: { baseline: '', goals: 'Learn', study_minutes: 10, mode: 'concise', generate_videos: false }, plan: { schema_version: 1, title: 'Synthetic course', source_fingerprint: 'a'.repeat(64), analysis_manifest: artifact, coverage: artifact, lessons: Array.from({ length: 109 }, (_, i) => ({ id: `lesson-${i}`, title: i === 108 ? 'Distinctive final lesson with a full long title that must remain readable' : `Synthetic topic ${i + 1}`, objectives: [], prerequisites: [], study_minutes: 10, evidence_ids: [], video: { selected: false, rationale: null, estimated_seconds: null, estimate } })), exclusions: [], conflicts: [], provider, production_estimate: estimate, prompt_version: '1' } },
  state: 'needs_review', sources: [], jobs: [], blockers: [], outputs: null,
  progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: ['lesson-0'] },
  costs: { currency: null, authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false },
};
const view: LessonView = { lesson: { schema_version: 1, id: 'lesson-108', title: 'Synthetic selected lesson', objectives: [], explanation_markdown: 'Saved explanation, not a command to execute.', worked_examples: [], misconceptions: [], diagrams: [], citations: [], conflicts: [], limitations: [], provider, prompt_version: 'courses-native-1' }, validation: { state: 'needs_review', checks: [], issues: [] }, media: null, review_target: { course_id: 'course', revision: 1, approval_id: 'approval', lesson_id: 'lesson-108', lesson_sha256: 'a'.repeat(64), validation_sha256: 'b'.repeat(64), source_content_sha256: 'c'.repeat(64) } };
const run = async (action?: () => Promise<unknown>) => { await action?.(); };
beforeEach(() => { vi.mocked(invoke).mockReset().mockResolvedValue(structuredClone(view)); });
afterEach(cleanup);
async function openLesson() {
  fireEvent.click(screen.getByRole('button', { name: /Distinctive final lesson/ }));
  await screen.findByRole('region', { name: 'Lesson reader' });
}
it('filters 109 full lesson titles without fetching, preserves selection and exposes completion separately', async () => {
  render(<CourseReader detail={detail} capabilities={null} run={run} busy={false} />);
  const nav = screen.getByRole('navigation', { name: 'Lessons' });
  expect(within(nav).getAllByRole('button')).toHaveLength(109);
  expect(within(nav).getByRole('button', { name: 'Synthetic topic 1' })).toHaveAccessibleDescription('Marked complete manually');
  const search = screen.getByRole('searchbox', { name: 'Search lessons' });
  fireEvent.change(search, { target: { value: ' DISTINCTIVE ' } });
  expect(screen.getByText('1 of 109 lessons')).toBeInTheDocument();
  expect(within(nav).getAllByRole('button')).toHaveLength(1);
  expect(invoke).not.toHaveBeenCalled();
  await openLesson();
  expect(within(nav).getByRole('button')).toHaveAttribute('aria-current', 'page');
  fireEvent.change(search, { target: { value: 'no matching synthetic title' } });
  expect(screen.getByText('0 of 109 lessons')).toBeInTheDocument();
  expect(screen.getByText('No lessons match your search.')).toBeInTheDocument();
  expect(screen.getByRole('region', { name: 'Lesson reader' })).toHaveTextContent('Saved explanation');
  fireEvent.change(search, { target: { value: '' } });
  expect(within(nav).getByRole('button', { name: /Distinctive final lesson/ })).toHaveAttribute('aria-current', 'page');
  expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['course_lesson_get']);
});
it('keeps explicit draft safety visible while warning and review details start collapsed', async () => {
  render(<CourseReader detail={detail} capabilities={null} run={run} busy={false} />);
  await openLesson();
  const reader = screen.getByRole('region', { name: 'Lesson reader' });
  const note = screen.getByRole('note', { name: 'Unverified lesson draft' });
  expect(reader).toHaveFocus();
  expect(reader).toHaveAccessibleDescription(/not factually verified/);
  expect(reader.firstElementChild).toBe(screen.getByRole('heading', { name: 'Synthetic selected lesson', level: 2 }));
  expect(screen.getByText('Learning objectives').closest('details')!.open).toBe(false);
  expect(note).toHaveTextContent('does not approve its factual content');
  const warning = screen.getByText('Why source review matters').closest('details')!;
  const review = screen.getByText('Review this lesson against its sources').closest('details')!;
  expect(warning.open).toBe(false); expect(review.open).toBe(false);
  // happy-dom exposes closed native-details descendants to role queries; verify their accessible-tree exclusion in the real-browser reader checks.
  fireEvent.click(screen.getByText('Why source review matters'));
  expect(warning.open).toBe(true);
  fireEvent.click(screen.getByText('Why source review matters'));
  expect(note).toBeVisible();
  fireEvent.click(screen.getByText('Review this lesson against its sources'));
  expect(screen.getByRole('button', { name: 'Accept as reviewed' })).toBeDisabled();
  fireEvent.click(screen.getByLabelText('I compared this lesson with its retained source evidence.'));
  expect(screen.getByRole('button', { name: 'Accept as reviewed' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Needs correction' })).toBeDisabled();
  expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['course_lesson_get']);
});
it('retains stale-target guards inside the collapsed review disclosure', async () => {
  vi.mocked(invoke).mockResolvedValue({ ...view, review_target: { ...view.review_target!, approval_id: 'old-approval' } });
  render(<CourseReader detail={detail} capabilities={null} run={run} busy={false} />);
  await openLesson();
  fireEvent.click(screen.getByText('Review this lesson against its sources'));
  expect(screen.getByRole('alert')).toHaveTextContent('stale');
  const acknowledgement = screen.getByLabelText('I compared this lesson with its retained source evidence.');
  expect(acknowledgement).toBeDisabled();
  fireEvent.click(acknowledgement);
  fireEvent.click(screen.getByRole('button', { name: 'Accept as reviewed' }));
  expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['course_lesson_get']);
});
