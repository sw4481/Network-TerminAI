import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CourseLiabilities } from './CourseLiabilities';
import type { CostEntry, CourseDetail } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const entry: CostEntry = { request_id: 'ledger-1', course_id: 'course-1', revision: 1, approval_id: 'approval-1', task_key: 'lesson-1', attempt: 2, currency: 'USD', max_micros: 100, actual_micros: null, state: 'unknown', usage: { input_tokens: null, output_tokens: null, provider_request_id: 'provider-1' }, settled_revision: null };
let detail: CourseDetail;
let entries: CostEntry[];
const run = vi.fn(async (action?: () => Promise<unknown>) => { await action?.(); });
beforeEach(() => {
  detail = { course: { id: 'course-1', title: 'Course', revision: 2, intake: { baseline: '', goals: '', study_minutes: 30, mode: 'concise', generate_videos: false }, plan: null, fingerprint: 'fp', active_approval_id: null }, state: 'needs_review', sources: [], jobs: [], costs: { currency: 'USD', authorized_micros: 100, known_micros: 0, held_micros: 100, unknown_count: 1, remaining_micros: 0, overrun: false }, progress: { revision: 2, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
  entries = [structuredClone(entry)]; run.mockClear(); vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_costs_get') return structuredClone(entries);
    if (command === 'course_cost_reconcile') { entries = [{ ...entry, state: 'known', actual_micros: 0 }]; return entries[0]; }
    throw Error(`Unexpected IPC ${command}`);
  });
});
afterEach(cleanup);
async function open() { fireEvent.click(screen.getByRole('button', { name: 'Review individual charges' })); fireEvent.click(await screen.findByRole('button', { name: 'Verify charge ledger-1' })); }
function fill() {
  fireEvent.change(screen.getByLabelText('Verified actual amount (USD)'), { target: { value: '0' } });
  fireEvent.change(screen.getByLabelText('Verification provenance'), { target: { value: 'Provider billing record checked today' } });
}
it('makes no automatic IPC and requires verified-charge acknowledgement even for zero, preserving the exact unknown snapshot', async () => {
  render(<CourseLiabilities detail={detail} run={run} busy={false} />);
  expect(invoke).not.toHaveBeenCalled(); await open();
  expect(screen.getByText('Actual: Unknown')).toBeInTheDocument(); fill();
  expect(screen.getByRole('button', { name: 'Reconcile verified charge' })).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/I verified the actual charge/));
  fireEvent.click(screen.getByRole('button', { name: 'Reconcile verified charge' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_cost_reconcile', { request: { course_id: 'course-1', expected_revision: 2, expected: entry, actual_micros: 0, usage: { input_tokens: null, output_tokens: null, provider_request_id: 'provider-1' }, acknowledge_verified_charge: true, provenance: 'Provider billing record checked today' } }));
  await screen.findByText('Actual: USD 0.000000');
  expect(screen.queryByRole('button', { name: 'Verify charge ledger-1' })).not.toBeInTheDocument();
  expect(run).toHaveBeenCalled();
});
it('retains unknown charge and operator corrections after backend rejection, and rejects unsafe usage', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_costs_get') return structuredClone(entries);
    throw Error('Ledger changed; refresh before reconciling');
  });
  render(<CourseLiabilities detail={detail} run={run} busy={false} />); await open(); fill();
  fireEvent.change(screen.getByLabelText('Verified input tokens (blank means unknown)'), { target: { value: '9007199254740992' } });
  fireEvent.click(screen.getByLabelText(/I verified the actual charge/));
  expect(screen.getByRole('button', { name: 'Reconcile verified charge' })).toBeDisabled();
  fireEvent.change(screen.getByLabelText('Verified input tokens (blank means unknown)'), { target: { value: '0' } });
  expect(screen.getByRole('button', { name: 'Reconcile verified charge' })).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/I verified the actual charge/));
  fireEvent.click(screen.getByRole('button', { name: 'Reconcile verified charge' }));
  await screen.findByRole('alert');
  expect(screen.getByText('Actual: Unknown')).toBeInTheDocument();
  expect(screen.getByLabelText('Verified actual amount (USD)')).toHaveValue('0');
  expect(screen.getByLabelText('Verification provenance')).toHaveValue('Provider billing record checked today');
  expect(screen.getByLabelText('Verified provider request ID')).toHaveAttribute('readonly');
  fireEvent.change(screen.getByLabelText('Verification provenance'), { target: { value: 'x'.repeat(4097) } });
  fireEvent.click(screen.getByLabelText(/I verified the actual charge/));
  expect(screen.getByRole('button', { name: 'Reconcile verified charge' })).toBeDisabled();
});
it('clears snapshots on revision change and blocks reconciliation while jobs are active or entry is known', async () => {
  const view = render(<CourseLiabilities detail={detail} run={run} busy={false} />); await open(); fill();
  fireEvent.click(screen.getByLabelText(/I verified the actual charge/));
  detail = { ...detail, jobs: [{ id: 'job', course_id: 'course-1', revision: 2, approval_id: null, kind: 'analysis', state: 'running', sequence: 1, stage: '', completed_items: 0, total_items: null, tasks: [], error: null }] };
  view.rerender(<CourseLiabilities detail={detail} run={run} busy={false} />);
  expect(screen.getByRole('button', { name: 'Reconcile verified charge' })).toBeDisabled();
  detail = { ...detail, course: { ...detail.course, revision: 3 }, jobs: [] };
  view.rerender(<CourseLiabilities detail={detail} run={run} busy={false} />);
  expect(screen.queryByLabelText('Verification provenance')).not.toBeInTheDocument();
  entries = [{ ...entry, state: 'known', actual_micros: 0 }];
  fireEvent.click(screen.getByRole('button', { name: 'Review individual charges' }));
  await screen.findByText('Actual: USD 0.000000');
  expect(screen.queryByRole('button', { name: 'Verify charge ledger-1' })).not.toBeInTheDocument();
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'course_cost_reconcile')).toBe(false);
});
