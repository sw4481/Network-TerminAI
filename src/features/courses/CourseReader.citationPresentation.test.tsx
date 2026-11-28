import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { CourseReader } from './CourseReader';
import type { CourseDetail, LessonView, Locator } from './types';
import { citationLocator } from './citationPresentation';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
afterEach(cleanup);
it.each<[Locator, string]>([
  [{ kind: 'pdf', page: 3 }, 'Page 3'],
  [{ kind: 'pdf_pages', pages: [2, 4] }, 'Pages 2, 4'],
  [{ kind: 'pdf_pages', pages: [2] }, 'Page 2'],
  [{ kind: 'lines', start: 2, end: 5 }, 'Lines 2–5'],
  [{ kind: 'lines', start: 2, end: 2 }, 'Line 2'],
  [{ kind: 'document', block: 4, heading: 'Overview' }, 'Block 4 · Overview'],
  [{ kind: 'html', block: 2, heading: null }, 'Block 2'],
  [{ kind: 'slide', slide: 7 }, 'Slide 7'],
  [{ kind: 'sheet', index: 2, name: 'Synthetic data' }, 'Sheet 2 · Synthetic data'],
  [{ kind: 'time', start_ms: 62500, end_ms: 125000 }, '1:02.500–2:05'],
])('presents retained locator %j as %s', (locator, label) => {
  expect(citationLocator(locator)).toBe(label);
});
const source = { id: 'synthetic', metadata: { title: 'Synthetic reference', origin: { kind: 'local', display_name: 'reference.txt' }, warnings: [] } };
const detail = { course: { id: 'course', revision: 1, active_approval_id: 'approval', plan: { lessons: [{ id: 'lesson', title: 'Synthetic lesson' }] } }, sources: [source], jobs: [], progress: { completed_lesson_ids: [] }, outputs: null } as unknown as CourseDetail;
const boilerplate = 'Automated structural checks do not establish factual support for every claim; human review is required.';
async function openReader(quote = 'Exact words', suffix = '') {
  const view = { lesson: { title: 'Synthetic lesson', prompt_version: 'courses-native-1', objectives: [], explanation_markdown: 'Read [synthetic:0]. Unknown [invented:0].\n\n`[synthetic:0]`\n\n> [synthetic:0]\n\n"[synthetic:0]"\n\n```text\n[synthetic:0]\n```' + suffix, worked_examples: [{ title: 'Demo', steps: ['Compare [synthetic:0].'], result: 'See [synthetic:0].', citations: [{ evidence_id: 'synthetic:0', quote: 'second quote' }] }], citations: [{ evidence_id: 'synthetic:0', quote }], diagrams: [], misconceptions: [], conflicts: ['Sources disagree.'], limitations: ['Only a table of contents was retained.'], provider: { provider: 'fixture', model: 'fixture' } }, validation: { state: 'needs_review', checks: ['exact_quote_check'], issues: [boilerplate, 'Missing substantive evidence.', `${boilerplate} Extra issue.`] }, media: null } as unknown as LessonView;
  vi.mocked(invoke).mockReset().mockImplementation(async command => {
    if (command === 'course_lesson_get') return view;
    if (command === 'course_source_get') return { source, sections: [{ ordinal: 0, text: 'Exact words and second quote', locator: { kind: 'lines', start: 1, end: 1 } }] };
    throw Error('Unexpected command');
  });
  render(<CourseReader detail={detail} capabilities={null} busy={false} run={async action => { await action?.(); }} />);
  fireEvent.click(screen.getByRole('button', { name: 'Synthetic lesson' }));
  await screen.findByRole('region', { name: 'Lesson reader' });
}
it('binds exact lesson references to owned quote-checked evidence without rewriting code or quotations', async () => {
  await openReader();
  const reader = screen.getByRole('region', { name: 'Lesson reader' });
  const controls = within(reader).getAllByRole('button', { name: 'Source 1 / Synthetic reference' });
  expect(controls.length).toBeGreaterThanOrEqual(3);
  expect(within(reader).getByText('Unresolved source')).toBeVisible();
  expect(reader.querySelectorAll('code')[0]).toHaveTextContent('[synthetic:0]');
  expect(reader.querySelector('blockquote')).toHaveTextContent('[synthetic:0]');
  expect(within(reader).getByText('"[synthetic:0]"')).toBeVisible();
  expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'course_source_get')).toHaveLength(0);
  fireEvent.click(controls[0]);
  await screen.findByText('Exact words and second quote');
  expect(screen.getByText('Line 1')).toBeVisible();
  expect(screen.queryByText('Source numbers navigate retained evidence; they do not verify claims.')).not.toBeInTheDocument();
  expect(screen.getByText('Exact words', { selector: 'blockquote' })).toBeInTheDocument();
  expect(screen.getByText('second quote', { selector: 'blockquote' })).toBeInTheDocument();
  expect(vi.mocked(invoke).mock.calls.find(([name]) => name === 'course_source_get')?.[1]).toEqual({ request: { course_id: 'course', source_id: 'synthetic', offset: 0, limit: 1 } });
});
it('rejects a mismatched quotation rather than showing evidence as verified', async () => {
  await openReader('Not retained');
  fireEvent.click(screen.getAllByRole('button', { name: 'Source 1 / Synthetic reference' })[0]);
  expect(await screen.findByRole('alert')).toHaveTextContent('Citation excerpt could not be verified');
  expect(screen.queryByText('Exact words and second quote')).not.toBeInTheDocument();
});
it('does not bind authored internal links, unrelated brackets, or an unassigned ordinal', async () => {
  await openReader('Exact words', '\n\n[forged](#course-source) [ordinary bracket] [synthetic:1]\n\n[[synthetic:0]][guide]\n\n[guide]: https://example.test');
  const ordinaryLink = screen.getByRole('link', { name: '[synthetic:0]' });
  expect(ordinaryLink.querySelector('button')).toBeNull();
  expect(screen.queryByRole('link', { name: 'forged' })).not.toBeInTheDocument();
  expect(screen.getByText(/ordinary bracket/)).toBeVisible();
  expect(screen.getAllByText('Unresolved source')).toHaveLength(2);
  expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'course_source_get')).toHaveLength(0);
});
it.each(['source identity', 'ordinal', 'second quotation'])('rejects a response with a mismatched %s', async mismatch => {
  await openReader();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command !== 'course_source_get') throw Error('Unexpected command');
    return { source: mismatch === 'source identity' ? { ...source, id: 'foreign' } : source, sections: [{ ordinal: mismatch === 'ordinal' ? 1 : 0, text: mismatch === 'second quotation' ? 'Exact words only' : 'Exact words and second quote' }] };
  });
  fireEvent.click(screen.getAllByRole('button', { name: 'Source 1 / Synthetic reference' })[0]);
  expect(await screen.findByRole('alert')).toHaveTextContent('Citation excerpt could not be verified');
});
it('preserves quotation spans across Markdown formatting and focuses inspection outside reading progress', async () => {
  await openReader('Exact words', '\n\n"**[synthetic:0]**" and “*[synthetic:0]*” and ‘[synthetic:0]’.');
  const reader = screen.getByRole('region', { name: 'Lesson reader' });
  expect(reader.querySelector('strong > button')).toBeNull();
  expect(reader.querySelector('em > button')).toBeNull();
  expect(within(reader).getAllByRole('button', { name: 'Source 1 / Synthetic reference' })).toHaveLength(4);
  fireEvent.click(within(reader).getAllByRole('button', { name: 'Source 1 / Synthetic reference' })[0]);
  const panel = await screen.findByRole('region', { name: 'Selected retained source' });
  expect(panel).toHaveFocus();
  expect(reader).not.toContainElement(panel);
});
it('groups only exact known boilerplate and preserves specific warnings and conflicts', async () => {
  await openReader();
  expect(screen.queryByText('Validation: needs_review')).not.toBeInTheDocument();
  const technical = screen.getByText(boilerplate).closest('details');
  expect(technical).not.toHaveAttribute('open');
  expect(technical).toHaveTextContent('Saved validation state: needs_review');
  expect(technical).toHaveTextContent('exact_quote_check');
  expect(screen.getByText('Missing substantive evidence.')).toBeVisible();
  expect(screen.getByText(`${boilerplate} Extra issue.`)).toBeVisible();
  expect(screen.getByText('Only a table of contents was retained.')).toBeVisible();
  expect(screen.getByText('Sources disagree.')).toBeVisible();
  await waitFor(() => expect(screen.getAllByRole('note', { name: 'Unverified lesson draft' })).toHaveLength(1));
});
