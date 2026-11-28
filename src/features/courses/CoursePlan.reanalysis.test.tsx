import { useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { invoke } from '@tauri-apps/api/core';
import { CoursePlan } from './CoursePlan';
import type { Capabilities, CourseDetail, Syllabus } from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
afterEach(() => { cleanup(); vi.mocked(invoke).mockReset(); });
const provider = { provider: 'vllm', model: 'fixture', destination: 'https://example.invalid', config_fingerprint: 'provider' };
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, known: false, basis: 'Unknown' };
const plan: Syllabus = { schema_version: 1, title: 'Unchanged course', source_fingerprint: 'source', analysis_manifest: { sha256: 'a'.repeat(64), bytes: 1 }, coverage: { sha256: 'b'.repeat(64), bytes: 1 }, lessons: [], exclusions: [], conflicts: [], provider, production_estimate: estimate, prompt_version: '1' };
const capabilities = { platform: 'test', ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'generation', 'export', 'video'].map(key => [key, { available: true, reason: null }])) } as Capabilities;
function setup(reject = false, refreshBlocked = false) {
  let current: CourseDetail = { course: { id: 'course', title: 'Unchanged course', revision: 3, intake: { baseline: 'new', goals: 'Learn', study_minutes: 30, mode: 'concise', generate_videos: false }, plan, fingerprint: 'approved-scope', active_approval_id: 'approval' }, sources: [{ id: 'source', metadata: { title: 'Retained book', kind: 'pdf', origin: { kind: 'local', display_name: 'book.pdf' }, sha256: 'c'.repeat(64), bytes: 100, extractor_version: 'fixture' }, quality: 'ready', sections: 104 }], state: 'needs_review', jobs: [], outputs: null, blockers: [], content_approval_bound: true, costs: { currency: 'USD', authorized_micros: 0, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: 0, overrun: false }, progress: { revision: 3, last_lesson_id: null, position: 0, completed_lesson_ids: [] } };
  const original = structuredClone(current.course);
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === 'course_plan_get') return { course: current.course, syllabus: current.course.plan, analysis_complete: !!current.course.plan, blockers: [] };
    if (name === 'course_reanalysis_prepare') {
      if (reject) throw Error('Saved revision changed; refresh before rebuilding.');
      expect(args).toEqual({ request: { course_id: 'course', expected_revision: 3, fingerprint: 'approved-scope' } });
      current = { ...current, state: 'draft', content_approval_bound: false, course: { ...current.course, revision: 4, fingerprint: '', plan: null, active_approval_id: null } };
      return current.course;
    }
    if (name === 'course_analysis_disclosure') {
      if (current.course.active_approval_id) throw Error('Create an unapproved revision before new analysis.');
      return { course_id: 'course', revision: 4, source_fingerprint: 'source', provider, section_count: 104, text_bytes: 1000, estimate, warnings: [], pricing: null };
    }
    throw Error(`Unexpected command: ${String(name)}`);
  });
  function Harness() {
    const [detail, setDetail] = useState(current);
    const [error, setError] = useState('');
    const run = async (action?: () => Promise<unknown>) => {
      try { await action?.(); if (refreshBlocked && current.course.revision === 4) throw Error('Refresh failed after preparation.'); setDetail({ ...current }); }
      catch (failure) { setError(String(failure)); }
    };
    return <>{error && <p role="alert">{error}</p>}<CoursePlan detail={detail} capabilities={capabilities} run={run} busy={false} showCosts={false} /></>;
  }
  render(<Harness />);
  return { original, getCurrent: () => current.course, allowRefresh: () => { refreshBlocked = false; } };
}
it('explicitly stages a same-title rebuild while keeping analysis and generation separately authorized', async () => {
  const { original, getCurrent } = setup();
  const user = userEvent.setup();
  await screen.findByRole('button', { name: 'Generate course' });
  await user.click(screen.getByText(/Provider and analysis settings/));
  await user.click(screen.getByRole('button', { name: /rebuild outline/i }));
  await screen.findByRole('button', { name: 'Review analysis destination' });
  expect(getCurrent()).toMatchObject({ title: original.title, intake: original.intake, revision: 4, plan: null, active_approval_id: null });
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  expect(vi.mocked(invoke).mock.calls.filter(([name]) => /reanalysis_prepare|analysis_disclosure|analyze_start|generate_start|plan_approve/.test(String(name))).map(([name]) => name)).toEqual(['course_reanalysis_prepare']);
  await user.click(screen.getByRole('button', { name: 'Review analysis destination' }));
  await screen.findByText(/104 retained sections/);
  expect(screen.getByRole('checkbox', { name: /Authorize sending retained source text/ })).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Authorize source analysis' })).toBeDisabled();
});
it('blocks obsolete approval actions if preparation succeeds but the workspace refresh fails', async () => {
  const { allowRefresh } = setup(false, true);
  const user = userEvent.setup();
  await screen.findByRole('button', { name: 'Generate course' });
  await user.click(screen.getByText(/Provider and analysis settings/));
  await user.click(screen.getByRole('button', { name: /rebuild outline/i }));
  await screen.findByText(/Refresh failed after preparation/);
  expect(screen.queryByRole('button', { name: 'Generate course' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Approve immutable production plan' })).not.toBeInTheDocument();
  const refresh = screen.getByRole('button', { name: 'Refresh rebuilt outline' });
  allowRefresh();
  await user.click(refresh);
  await screen.findByRole('button', { name: 'Review analysis destination' });
  expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'course_reanalysis_prepare')).toHaveLength(1);
});
it('leaves the approved course intact when rebuild preparation is stale or rejected', async () => {
  const { original, getCurrent } = setup(true);
  const user = userEvent.setup();
  await screen.findByRole('button', { name: 'Generate course' });
  await user.click(screen.getByText(/Provider and analysis settings/));
  await user.click(screen.getByRole('button', { name: /rebuild outline/i }));
  await waitFor(() => expect(screen.getByRole('alert')).toHaveTextContent('Saved revision changed'));
  expect(getCurrent()).toEqual(original);
  expect(vi.mocked(invoke).mock.calls.some(([name]) => /analysis_disclosure|analyze_start|generate_start/.test(String(name)))).toBe(false);
});
