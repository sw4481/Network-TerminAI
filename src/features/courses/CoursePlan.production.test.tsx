import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import userEvent from '@testing-library/user-event';
import { CoursePlan } from './CoursePlan';
import { CourseProductionAction } from './CourseProductionAction';
import type { Approval, Capabilities, CourseDetail, Job, Syllabus } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
const provider = { provider: 'vllm', model: 'Fixture model', destination: 'http://localhost:8000/v1', config_fingerprint: 'provider-A' };
const artifact = { sha256: 'a'.repeat(64), bytes: 20 };
const estimate = { known: false, currency: null, estimated_micros: null, maximum_micros: null, basis: 'Unknown' };
const syllabus: Syllabus = { schema_version: 1, title: 'Fixture syllabus', source_fingerprint: 'source', analysis_manifest: artifact, coverage: artifact, lessons: [], exclusions: [], conflicts: [], provider, production_estimate: estimate, prompt_version: '1' };
const caps = { platform: 'test', ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'generation', 'export', 'video'].map(key => [key, { available: true, reason: null }])) } as Capabilities;
let detail: CourseDetail;
let approval: Approval;
let job: Job;
let analysisComplete: boolean;
const run = async (action?: () => Promise<unknown>) => { try { await action?.(); } catch { /* Workspace intentionally reports and swallows failures. */ } };
const showProgress = vi.fn();
beforeEach(() => {
  detail = { course: { id: 'fixture', title: 'Fixture', revision: 3, intake: { baseline: '', goals: 'Learn', study_minutes: 30, mode: 'concise', generate_videos: false }, plan: structuredClone(syllabus), fingerprint: 'scope-A', active_approval_id: null }, sources: [], state: 'awaiting_approval', jobs: [], costs: { currency: 'USD', authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false }, progress: { revision: 3, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [], content_approval_bound: true };
  approval = { id: 'returned-approval', course_id: 'fixture', revision: 4, intake: detail.course.intake, plan: syllabus, fingerprint: 'returned-scope', budget: { currency: 'USD', limit_micros: 0 } };
  job = { id: 'generation', course_id: 'fixture', revision: 4, approval_id: approval.id, kind: 'generation', state: 'queued', sequence: 1, stage: 'queued', completed_items: 0, total_items: null, tasks: [], error: null };
  analysisComplete = true;
  showProgress.mockReset();
  vi.mocked(invoke).mockReset().mockImplementation(async command => {
    if (command === 'course_plan_get') return { course: detail.course, syllabus: detail.course.plan, analysis_complete: analysisComplete, blockers: [] };
    if (command === 'course_plan_approve') return approval;
    if (command === 'course_generate_start') return job;
    throw Error(`Unexpected ${command}`);
  });
});
afterEach(cleanup);
const view = (capabilities = caps) => <CoursePlan detail={detail} capabilities={capabilities} run={run} busy={false} showCosts={false} onShowProgress={showProgress} />;
async function authorize() {
  await screen.findByRole('button', { name: 'Approve syllabus & generate' });
  fireEvent.click(screen.getByLabelText(/I verified the saved production configuration/));
}
const mutations = () => vi.mocked(invoke).mock.calls.filter(([name]) => /approve|generate_start/.test(name));
it('does nothing on mount and approves then starts with the returned approval and revision in one explicit click', async () => {
  render(view());
  await authorize();
  expect(mutations()).toHaveLength(0);
  fireEvent.click(screen.getByRole('button', { name: 'Approve syllabus & generate' }));
  await waitFor(() => expect(showProgress).toHaveBeenCalledWith(job));
  expect(invoke).toHaveBeenCalledWith('course_plan_approve', { request: { course_id: 'fixture', expected_revision: 3, fingerprint: 'scope-A', provider_fingerprint: 'provider-A', budget: { currency: 'USD', limit_micros: 0 }, pricing: { kind: 'no_provider_charge', currency: 'USD', provenance: 'User verified the saved production configuration has no provider monetary charge.', acknowledged: true }, accept_unknown_pricing: true } });
  expect(invoke).toHaveBeenCalledWith('course_generate_start', { request: { course_id: 'fixture', expected_revision: 4, approval_id: 'returned-approval' } });
});
it('keeps the old manual workflow collapsed and opens and focuses it from the keyboard without authorizing anything', async () => {
  const user = userEvent.setup();
  render(view());
  await screen.findByRole('button', { name: 'Approve syllabus & generate' });
  const summary = screen.getByText('Advanced approval controls');
  expect(summary.closest('details')).not.toHaveAttribute('open');
  expect(screen.getByLabelText(/I reviewed the saved syllabus/)).not.toBeVisible();
  const opener = screen.getByRole('button', { name: 'Advanced approval details' });
  opener.focus();
  await user.keyboard('{Enter}');
  expect(summary.closest('details')).toHaveAttribute('open');
  expect(screen.getByRole('region', { name: 'Advanced production approval' })).toHaveFocus();
  expect(screen.getByLabelText(/I reviewed the saved syllabus/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Continue to generation' })).not.toBeInTheDocument();
  expect(mutations()).toHaveLength(0);
});
it('starts an existing bound approval without asking for another pricing form or approval', async () => {
  detail.course.active_approval_id = 'existing';
  render(view());
  const button = await screen.findByRole('button', { name: 'Generate course' });
  expect(button).toBeEnabled();
  expect(mutations()).toHaveLength(0);
  fireEvent.click(button);
  await waitFor(() => expect(showProgress).toHaveBeenCalledWith(job));
  expect(mutations()).toEqual([['course_generate_start', { request: { course_id: 'fixture', expected_revision: 3, approval_id: 'existing' } }]]);
});
it('single-flights a double click through approval and generation', async () => {
  let resolve!: (value: Approval) => void;
  vi.mocked(invoke).mockImplementation(async command => command === 'course_plan_get' ? { syllabus, analysis_complete: true, blockers: [] } : command === 'course_plan_approve' ? new Promise<Approval>(done => { resolve = done; }) : job);
  render(view()); await authorize();
  const button = screen.getByRole('button', { name: 'Approve syllabus & generate' });
  fireEvent.click(button); fireEvent.click(button);
  await waitFor(() => expect(resolve).toBeTypeOf('function'));
  resolve(approval);
  await waitFor(() => expect(showProgress).toHaveBeenCalled());
  expect(mutations().map(([name]) => name)).toEqual(['course_plan_approve', 'course_generate_start']);
});
it('reports approval failure and never starts generation', async () => {
  vi.mocked(invoke).mockImplementation(async command => { if (command === 'course_plan_get') return { syllabus, analysis_complete: true, blockers: [] }; throw Error('Approval rejected'); });
  render(view()); await authorize(); fireEvent.click(screen.getByRole('button', { name: 'Approve syllabus & generate' }));
  expect(await screen.findByText(/Approval failed:.*Approval rejected/)).toBeVisible();
  expect(mutations().map(([name]) => name)).toEqual(['course_plan_approve']);
});
it('retains the returned approval after start failure, even when run swallows errors', async () => {
  let attempts = 0;
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_plan_get') return { syllabus, analysis_complete: true, blockers: [] };
    if (command === 'course_plan_approve') return approval;
    if (++attempts === 1) throw Error('Compiler stopped');
    return job;
  });
  render(view()); await authorize(); fireEvent.click(screen.getByRole('button', { name: 'Approve syllabus & generate' }));
  expect(await screen.findByText(/Generation start failed:.*Compiler stopped/)).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Start generation' }));
  await waitFor(() => expect(showProgress).toHaveBeenCalledWith(job));
  expect(mutations().map(([name]) => name)).toEqual(['course_plan_approve', 'course_generate_start', 'course_generate_start']);
  expect(mutations()[2][1]).toEqual({ request: { course_id: 'fixture', expected_revision: 4, approval_id: 'returned-approval' } });
});
it.each(['unknown', 'overrun', 'native', 'analysis', 'compiler', 'dirty'] as const)('blocks production for %s', async reason => {
  detail.course.active_approval_id = 'existing';
  if (reason === 'unknown') detail.costs.unknown_count = 1;
  if (reason === 'overrun') detail.costs.overrun = true;
  if (reason === 'native') detail.course.plan!.provider.provider = 'unsupported';
  if (reason === 'analysis') analysisComplete = false;
  render(view(reason === 'compiler' ? { ...caps, generation: { available: false, reason: 'Compiler unavailable' } } : caps));
  const button = await screen.findByRole('button', { name: 'Generate course' });
  if (reason === 'dirty') fireEvent.change(screen.getByLabelText('Syllabus title'), { target: { value: 'Unsaved' } });
  expect(button).toBeDisabled();
  expect(mutations()).toHaveLength(0);
});
it.each(['running', 'failed', 'interrupted', 'cancelled', 'needs_review', 'completed'] as const)('routes existing %s generation to progress, never starts another job', async state => {
  detail.course.active_approval_id = 'existing';
  detail.jobs = [{ ...job, revision: 3, approval_id: 'existing', state }];
  render(view());
  fireEvent.click(await screen.findByRole('button', { name: 'View course progress and recovery' }));
  expect(showProgress).toHaveBeenCalledWith();
  expect(mutations()).toHaveLength(0);
});
it('requires a new explicit no-charge acknowledgement after source scope changes and does not resurrect it on reverting', async () => {
  const initial = detail;
  const { rerender } = render(view()); await authorize();
  expect(screen.getByRole('button', { name: 'Approve syllabus & generate' })).toBeEnabled();
  detail = { ...detail, course: { ...detail.course, fingerprint: 'new-sources' } };
  rerender(view());
  expect(screen.getByLabelText(/I verified the saved production configuration/)).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Approve syllabus & generate' })).toBeDisabled();
  detail = initial; rerender(view());
  expect(screen.getByLabelText(/I verified the saved production configuration/)).not.toBeChecked();
  expect(mutations()).toHaveLength(0);
});
it('requires source-bound reapproval for a historical approval rather than starting its old revision', async () => {
  detail.course.active_approval_id = 'historical'; detail.content_approval_bound = false;
  render(view()); await authorize();
  fireEvent.click(screen.getByRole('button', { name: 'Approve syllabus & generate' }));
  await waitFor(() => expect(showProgress).toHaveBeenCalledWith(job));
  expect(mutations().map(([name]) => name)).toEqual(['course_plan_approve', 'course_generate_start']);
  expect(mutations()[1][1]).toEqual({ request: { course_id: 'fixture', expected_revision: 4, approval_id: 'returned-approval' } });
});
it('treats missing content-binding metadata as unknown and refreshes metadata without approving or starting', async () => {
  detail.course.active_approval_id = 'existing';
  delete detail.content_approval_bound;
  const refresh = vi.fn(run);
  render(<CoursePlan detail={detail} capabilities={caps} run={refresh} busy={false} showCosts={false} />);
  expect(await screen.findByText('Approval status could not be verified.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Approve syllabus & generate' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Generate course' })).not.toBeInTheDocument();
  expect(screen.queryByLabelText(/I verified the saved production configuration/)).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Refresh approval status' }));
  await waitFor(() => expect(refresh).toHaveBeenCalledExactlyOnceWith());
  expect(mutations()).toHaveLength(0);
});
it('also blocks advanced generation when active approval content binding is unknown', async () => {
  detail.course.active_approval_id = 'existing';
  delete detail.content_approval_bound;
  render(view());
  fireEvent.click(await screen.findByText('Advanced approval controls'));
  expect(screen.getByText('Approval status could not be verified.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Generate course' })).not.toBeInTheDocument();
  const advancedStart = screen.getByRole('button', { name: 'Generate all approved lessons' });
  expect(advancedStart).toBeDisabled();
  fireEvent.click(advancedStart);
  expect(mutations()).toHaveLength(0);
});
it.each(['provider', 'source', 'revision', 'course'] as const)('clears all metered terms on a known-estimate %s change, requiring fresh authorization', async change => {
  detail.course.plan!.production_estimate = { known: true, currency: 'USD', estimated_micros: 100, maximum_micros: 200, basis: 'Fixture' };
  const production = () => <CourseProductionAction detail={detail} plan={detail.course.plan!} capabilities={caps} complete blockers={[]} dirty={false} loading={false} busy={false} run={run} />;
  const { rerender } = render(production());
  fireEvent.change(screen.getByLabelText('Production pricing policy'), { target: { value: 'metered' } });
  fireEvent.change(screen.getByLabelText('Production currency'), { target: { value: 'USD' } });
  fireEvent.change(screen.getByLabelText('Production course-total spending ceiling'), { target: { value: '10' } });
  fireEvent.change(screen.getByLabelText('Production input micros per million tokens'), { target: { value: '1000' } });
  fireEvent.change(screen.getByLabelText('Production output micros per million tokens'), { target: { value: '2000' } });
  fireEvent.change(screen.getByLabelText('Production tariff provenance'), { target: { value: 'Old tariff' } });
  expect(screen.getByRole('button', { name: 'Approve syllabus & generate' })).toBeEnabled();
  detail = structuredClone(detail);
  if (change === 'provider') detail.course.plan!.provider.config_fingerprint = 'provider-B';
  if (change === 'source') detail.course.plan!.source_fingerprint = 'source-B';
  if (change === 'revision') detail.course.revision += 1;
  if (change === 'course') detail.course.id = 'other-course';
  rerender(production());
  const button = screen.getByRole('button', { name: 'Approve syllabus & generate' });
  expect(button).toBeDisabled();
  expect(screen.getByLabelText('Production pricing policy')).toHaveValue('');
  fireEvent.click(button);
  expect(mutations()).toHaveLength(0);
  fireEvent.change(screen.getByLabelText('Production pricing policy'), { target: { value: 'metered' } });
  for (const label of ['Production currency', 'Production course-total spending ceiling', 'Production input micros per million tokens', 'Production output micros per million tokens', 'Production tariff provenance']) expect(screen.getByLabelText(label)).toHaveValue('');
  expect(button).toBeDisabled();
  fireEvent.change(screen.getByLabelText('Production currency'), { target: { value: 'USD' } });
  fireEvent.change(screen.getByLabelText('Production course-total spending ceiling'), { target: { value: '20' } });
  fireEvent.change(screen.getByLabelText('Production input micros per million tokens'), { target: { value: '3000' } });
  fireEvent.change(screen.getByLabelText('Production output micros per million tokens'), { target: { value: '4000' } });
  expect(button).toBeDisabled();
  fireEvent.change(screen.getByLabelText('Production tariff provenance'), { target: { value: 'Fresh tariff' } });
  expect(button).toBeEnabled();
  expect(mutations()).toHaveLength(0);
  fireEvent.click(button);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('course_plan_approve', { request: { course_id: detail.course.id, expected_revision: detail.course.revision, fingerprint: detail.course.fingerprint, provider_fingerprint: detail.course.plan!.provider.config_fingerprint, budget: { currency: 'USD', limit_micros: 20000000 }, pricing: { kind: 'metered', currency: 'USD', input_micros_per_million: 3000, output_micros_per_million: 4000, provenance: 'Fresh tariff' }, accept_unknown_pricing: false } }));
});
it('validates paid tariff, currency, provenance, unknown estimate and cumulative ceiling with costs hidden', async () => {
  render(view()); await screen.findByRole('button', { name: 'Approve syllabus & generate' });
  const button = screen.getByRole('button', { name: 'Approve syllabus & generate' });
  fireEvent.change(screen.getByLabelText('Production pricing policy'), { target: { value: 'metered' } });
  fireEvent.change(screen.getByLabelText('Production currency'), { target: { value: 'USD' } });
  fireEvent.change(screen.getByLabelText('Production course-total spending ceiling'), { target: { value: '10' } });
  fireEvent.change(screen.getByLabelText('Production input micros per million tokens'), { target: { value: '1000' } });
  fireEvent.change(screen.getByLabelText('Production output micros per million tokens'), { target: { value: '2000' } });
  expect(button).toBeDisabled();
  fireEvent.change(screen.getByLabelText('Production tariff provenance'), { target: { value: 'Fixture tariff 2026-11' } });
  expect(button).toBeDisabled();
  fireEvent.click(screen.getByLabelText(/I acknowledge the unknown production/));
  expect(button).toBeEnabled();
  for (const value of ['usd', 'US', 'EUR']) {
    fireEvent.change(screen.getByLabelText('Production currency'), { target: { value } });
    expect(button).toBeDisabled();
  }
  fireEvent.change(screen.getByLabelText('Production currency'), { target: { value: 'USD' } });
  for (const value of ['-1', '9007199254740992', '1.0000001']) {
    fireEvent.change(screen.getByLabelText('Production course-total spending ceiling'), { target: { value } });
    expect(button).toBeDisabled();
  }
  fireEvent.change(screen.getByLabelText('Production course-total spending ceiling'), { target: { value: '10' } });
  fireEvent.click(button);
  await waitFor(() => expect(showProgress).toHaveBeenCalledWith(job));
  expect(invoke).toHaveBeenCalledWith('course_plan_approve', { request: { course_id: 'fixture', expected_revision: 3, fingerprint: 'scope-A', provider_fingerprint: 'provider-A', budget: { currency: 'USD', limit_micros: 10000000 }, pricing: { kind: 'metered', currency: 'USD', input_micros_per_million: 1000, output_micros_per_million: 2000, provenance: 'Fixture tariff 2026-11' }, accept_unknown_pricing: true } });
});
it.each(['provider', 'source', 'dirty'] as const)('rejects in-flight approval if %s changes', async change => {
  let resolve!: (value: Approval) => void;
  vi.mocked(invoke).mockImplementation(async command => command === 'course_plan_get' ? { syllabus, analysis_complete: true, blockers: [] } : command === 'course_plan_approve' ? new Promise<Approval>(done => { resolve = done; }) : job);
  const { rerender } = render(view()); await authorize();
  fireEvent.click(screen.getByRole('button', { name: 'Approve syllabus & generate' }));
  await waitFor(() => expect(resolve).toBeTypeOf('function'));
  if (change === 'dirty') fireEvent.change(screen.getByLabelText('Syllabus title'), { target: { value: 'Changed' } });
  else { detail = { ...detail, course: { ...detail.course, fingerprint: `changed-${change}`, ...(change === 'provider' ? { plan: { ...syllabus, provider: { ...provider, config_fingerprint: 'provider-B' } } } : {}) } }; rerender(view()); }
  resolve(approval);
  expect(await screen.findByText(/scope changed/i)).toBeVisible();
  expect(mutations().map(([name]) => name)).toEqual(['course_plan_approve']);
});
