import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { IssuesReportPanel } from './IssuesReportPanel';
import type { IssuesReportView } from './issuesReport';
import { decodeSourceExcerpt, type SourceExcerptRequest } from './sourceEvidence';
afterEach(cleanup);
const binding = { sourceSha256: 'a'.repeat(64), contextKey: 'b'.repeat(64), assessmentDigest: 'c'.repeat(64) };
const view: IssuesReportView = { binding, totalDiagnosticCount: 2, totalAffectedLocations: 1, findings: [{ key: 'protocol_services:unsupported_field', component: 'protocol_services', code: 'unsupported_field', title: 'Unsupported service setting', category: 'migration_blocker', whatFound: 'A recorded service field needs review.', whyMatters: 'Traffic matching must be preserved.', nextStep: 'Review the recorded service configuration.', diagnosticCount: 2, affectedCount: 1, blocksMigration: true, aiAvailable: true, examples: [{ label: 'Source location', startLine: 10, endLine: 14 }] }] };
const text = '    edit "SYNTHETIC_SERVICE"\r\n        set category "Network Services"\r\n        set protocol TCP/UDP\r\n        set tcp-portrange 443\r\n    next\r\n';

const request: SourceExcerptRequest = { identity: { projectId: 'p', jobId: 'j', attempt: 1, generation: 1 }, binding, findingKey: view.findings[0].key, exampleIndex: 0, offsetLine: 0 };
function response() { return { binding: { ...binding }, findingKey: request.findingKey, exampleIndex: 0, sourceStartLine: 10, sourceEndLine: 14, startLine: 10, endLine: 14, text, redacted: false, nextOffsetLine: null as number | null }; }
it.each(['wrong-binding','wrong-finding','wrong-example','wrong-offset','bad-next','oversized','extra-path'] as const)('rejects invalid source evidence: %s', scenario => {
  const r = response();
  if (scenario === 'wrong-binding') r.binding.assessmentDigest = 'd'.repeat(64);
  if (scenario === 'wrong-finding') r.findingKey = 'nat:other';
  if (scenario === 'wrong-example') r.exampleIndex = 1;
  if (scenario === 'wrong-offset') r.startLine = 11;
  if (scenario === 'bad-next') r.nextOffsetLine = 0;
  if (scenario === 'oversized') r.text = 'x'.repeat(65537);
  if (scenario === 'extra-path') (r as unknown as Record<string, unknown>).path = '/untrusted';
  expect(() => decodeSourceExcerpt(r, request)).toThrow();
});
it('decodes exact source text without normalizing whitespace', () => {
  expect(decodeSourceExcerpt(response(), request).text).toBe(text);
});
it('loads exact saved source configuration lazily and never includes it in an AI request', async () => {
  const load = vi.fn().mockResolvedValue({ binding, findingKey: view.findings[0].key, exampleIndex: 0, sourceStartLine: 10, sourceEndLine: 14, startLine: 10, endLine: 14, text, redacted: false, nextOffsetLine: null });
  const advice = vi.fn();
  render(<IssuesReportPanel {...{ view, onGetAdvice: advice, onGetSource: load }} />);
  expect(load).not.toHaveBeenCalled();
  await userEvent.click(screen.getByText(/Where to look in the source|Source configuration/));
  const code = await screen.findByTestId('source-config-0');
  expect(code.textContent).toBe(text);
  expect(load).toHaveBeenCalledExactlyOnceWith(view.findings[0].key, 0, 0);
  expect(advice).not.toHaveBeenCalled();
});

it('does not render a source response after the report is removed', async () => {
  let resolve!: (value: unknown) => void;
  const load = vi.fn().mockReturnValue(new Promise(done => { resolve = done; }));
  const { unmount } = render(<IssuesReportPanel {...{ view, onGetAdvice: vi.fn(), onGetSource: load }} />);
  fireEvent.click(screen.getByText(/Where to look in the source|Source configuration/));
  await waitFor(() => expect(load).toHaveBeenCalled());
  unmount();
  resolve({ binding, findingKey: view.findings[0].key, exampleIndex: 0, sourceStartLine: 10, sourceEndLine: 14, startLine: 10, endLine: 14, text, redacted: false, nextOffsetLine: null });
  await Promise.resolve();
  expect(screen.queryByText(/SYNTHETIC_SERVICE/)).toBeNull();
});
