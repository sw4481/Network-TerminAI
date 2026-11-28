import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CourseReader } from './CourseReader';
import { CoursePlan } from './CoursePlan';
import type { Capabilities, CourseDetail, Lesson, Syllabus } from './types';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const provider = { provider: 'vllm', model: 'saved-model', destination: 'https://provider.example/v1', config_fingerprint: 'a'.repeat(64) };
const artifact = { sha256: 'b'.repeat(64), bytes: 10 };
const estimate = { currency: null, estimated_micros: null, maximum_micros: null, basis: 'Unknown', known: false };
const plan: Syllabus = { schema_version: 1, title: 'Source', source_fingerprint: 'c'.repeat(64), analysis_manifest: artifact, coverage: artifact, lessons: [{ id: 'lesson', title: 'Border logic', objectives: ['Read the source'], prerequisites: [], study_minutes: 10, evidence_ids: ['source:1'], video: { selected: false, rationale: null, estimated_seconds: null, estimate } }], exclusions: [], conflicts: [], provider, production_estimate: estimate, prompt_version: '1' };
const detail: CourseDetail = { course: { id: 'course', title: 'Source', revision: 1, intake: { baseline: 'new', goals: 'learn', study_minutes: 10, mode: 'concise', generate_videos: false }, plan, fingerprint: 'd'.repeat(64), active_approval_id: 'approval' }, state: 'needs_review', sources: [], jobs: [], costs: { currency: 'USD', authorized_micros: 0, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: 0, overrun: false }, progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
const lesson: Lesson = { schema_version: 1, id: 'lesson', title: 'Border logic', objectives: ['Read the source'], explanation_markdown: 'Saved native explanation.', worked_examples: [{ title: 'Worked example', hypothetical: false, steps: ['Source demonstration'], result: 'Stated outcome', citations: [] }], misconceptions: [], diagrams: [], citations: [], conflicts: [], limitations: ['Source figure references remain unresolved.'], provider, prompt_version: 'courses-native-1' };
const caps: Capabilities = { ...Object.fromEntries(['documents', 'advanced_documents', 'audio_wav', 'analysis', 'video', 'export'].map(key => [key, { available: true, reason: null }])), generation: { available: false, reason: 'Configure the isolated native compiler first.' }, platform: 'test' } as Capabilities;
const run = async (action?: () => Promise<unknown>) => { await action?.(); };
let passed = false;
const scrollIntoView = vi.fn();
const originalScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');
beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { configurable: true, value: scrollIntoView });
  scrollIntoView.mockClear();
  passed = false;
  vi.mocked(invoke).mockReset().mockImplementation(async command => {
    if (command === 'course_lesson_get') return { lesson: { ...lesson, prompt_version: passed ? 'courses-1' : lesson.prompt_version }, media: null, validation: { state: passed ? 'passed' : 'needs_review', checks: [], issues: passed ? [] : ['Review the source-specific claims.'] } };
    if (command === 'course_plan_get') return { course: detail.course, syllabus: plan, analysis_complete: true, blockers: [] };
    throw Error('Unexpected command');
  });
});
afterEach(() => {
  cleanup();
  if (originalScrollIntoView) Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', originalScrollIntoView);
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

it('focuses the committed reader even when an animation frame runs before React commits', async () => {
  const frame = vi.spyOn(window, 'requestAnimationFrame').mockImplementation(callback => { callback(0); return 1; });
  try {
    render(<CourseReader detail={detail} capabilities={caps} run={run} busy={false} />);
    fireEvent.click(screen.getByRole('button', { name: 'Border logic' }));
    const reader = await screen.findByRole('region', { name: 'Lesson reader' });
    expect(reader).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    expect(reader.firstElementChild).toBe(screen.getByRole('heading', { name: 'Border logic', level: 2 }));
    expect(reader.firstElementChild?.nextElementSibling).toBe(screen.getByRole('note', { name: 'Unverified lesson draft' }));
    expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['course_lesson_get']);
  } finally { frame.mockRestore(); }
});

it('opens an unverified draft with a clear source-review banner and no inference or approval', async () => {
  render(<CourseReader detail={detail} capabilities={caps} run={run} busy={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Border logic' }));
  expect(await screen.findByRole('note', { name: 'Unverified lesson draft' })).toHaveTextContent('not factually verified');
  expect(screen.getByText('Saved native explanation.')).toBeInTheDocument();
  expect(screen.getByRole('note')).toHaveTextContent('does not approve its factual content');
  const reader = screen.getByRole('region', { name: 'Lesson reader' });
  expect(reader).toContainElement(screen.getByRole('note'));
  expect(reader).toHaveAccessibleDescription(/not factually verified/);
  await waitFor(() => expect(reader).toHaveFocus());
  expect(vi.mocked(invoke).mock.calls.map(([name]) => name)).toEqual(['course_lesson_get']);
});

it('resumes an unverified draft at its associated warning rather than scrolling past it', async () => {
  const height = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(1000);
  const client = vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(200);
  try {
    render(<CourseReader detail={{ ...detail, progress: { ...detail.progress, last_lesson_id: 'lesson', position: 0.8 } }} capabilities={caps} run={run} busy={false} />);
    fireEvent.click(screen.getByRole('button', { name: 'Resume saved reading position' }));
    const reader = await screen.findByRole('region', { name: 'Lesson reader' });
    await waitFor(() => expect(reader).toHaveFocus());
    expect(reader.scrollTop).toBe(0);
    expect(reader.firstElementChild).toBe(screen.getByRole('heading', { name: 'Border logic', level: 2 }));
    expect(reader.firstElementChild?.nextElementSibling).toBe(screen.getByRole('note', { name: 'Unverified lesson draft' }));
  } finally { height.mockRestore(); client.mockRestore(); }
});

it('restores a passed lesson reading position after the reader commits', async () => {
  passed = true;
  const height = vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(1000);
  const client = vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(200);
  try {
    render(<CourseReader detail={{ ...detail, progress: { ...detail.progress, last_lesson_id: 'lesson', position: 0.8 } }} capabilities={caps} run={run} busy={false} />);
    fireEvent.click(screen.getByRole('button', { name: 'Resume saved reading position' }));
    const reader = await screen.findByRole('region', { name: 'Lesson reader' });
    expect(reader).toHaveFocus();
    expect(reader.scrollTop).toBe(640);
    expect(scrollIntoView).not.toHaveBeenCalled();
  } finally { height.mockRestore(); client.mockRestore(); }
});

it('blocks an unsupported provider before a generation command even with the compiler installed', async () => {
  const unsupported = { ...plan, provider: { ...provider, provider: 'anthropic' } };
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_plan_get') return { course: { ...detail.course, plan: unsupported }, syllabus: unsupported, analysis_complete: true, blockers: [] };
    throw Error('Unexpected command');
  });
  render(<CoursePlan detail={{ ...detail, course: { ...detail.course, plan: unsupported } }} capabilities={{ ...caps, generation: { available: true, reason: null } }} run={run} busy={false} />);
  fireEvent.click(await screen.findByText('Advanced approval controls'));
  await screen.findByText(/Native compilation requires an OpenAI-compatible saved provider/);
  expect(screen.getByRole('button', { name: 'Generate all approved lessons' })).toBeDisabled();
  expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'course_generate_start')).toBe(false);
});

it('does not relabel a previously passed lesson as an unverified draft', async () => {
  passed = true;
  render(<CourseReader detail={detail} capabilities={caps} run={run} busy={false} />);
  fireEvent.click(screen.getByRole('button', { name: 'Border logic' }));
  await screen.findByText('Saved native explanation.');
  expect(screen.queryByRole('note', { name: 'Unverified lesson draft' })).not.toBeInTheDocument();
  expect(screen.getByText('Validation: passed')).toBeInTheDocument();
  expect(screen.getByText(/Historical saved validation/)).toHaveTextContent('not been re-certified');
});

it('requires visible explicit legacy reapproval before generating a new source-bound revision', async () => {
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'course_plan_get') return { course: detail.course, syllabus: plan, analysis_complete: true, blockers: [] };
    if (command === 'course_plan_approve') return { id: 'new-approval', revision: 2, source_content_sha256: 'f'.repeat(64) };
    throw Error('Unexpected command');
  });
  render(<CoursePlan detail={{ ...detail, content_approval_bound: false }} capabilities={{ ...caps, generation: { available: true, reason: null } }} run={run} busy={false} />);
  fireEvent.click(await screen.findByText('Advanced approval controls'));
  const note = await screen.findByRole('note', { name: 'Content-bound reapproval' });
  expect(note).toHaveTextContent('creates a new immutable revision');
  expect(note).toHaveTextContent('not re-certified');
  const approve = screen.getByRole('button', { name: 'Reapprove as a new source-bound revision' });
  expect(approve).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Generate all approved lessons' })).toBeDisabled();
  expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'course_plan_approve')).toBe(false);
  fireEvent.change(screen.getByLabelText('Currency (three uppercase letters)'), { target: { value: 'USD' } });
  fireEvent.change(screen.getByLabelText('Course-total spending ceiling'), { target: { value: '0' } });
  fireEvent.change(screen.getByLabelText('Pricing policy'), { target: { value: 'no_provider_charge' } });
  fireEvent.change(screen.getByLabelText('Pricing provenance'), { target: { value: 'Explicit local policy' } });
  fireEvent.click(screen.getByLabelText(/I verified this configuration/));
  fireEvent.click(screen.getByLabelText(/I acknowledge unknown/));
  fireEvent.click(screen.getByLabelText(/I reviewed the saved syllabus/));
  expect(approve).toBeEnabled();
  fireEvent.click(approve);
  await screen.findByRole('button', { name: 'Reapprove as a new source-bound revision' });
  expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'course_plan_approve')).toBe(true);
  expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'course_generate_start')).toBe(false);
});

it('does not silently use the legacy writer when the optional compiler is unavailable', async () => {
  render(<CoursePlan detail={detail} capabilities={caps} run={run} busy={false} />);
  fireEvent.click(await screen.findByText('Advanced approval controls'));
  expect(await screen.findByText('Configure the isolated native compiler first.')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Generate all approved lessons' })).toBeDisabled();
  expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'course_generate_start')).toBe(false);
});
