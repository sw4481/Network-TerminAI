import { afterEach, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { RequirementsReviewPanel } from './RequirementsReviewPanel';
afterEach(cleanup);
it('renders every counted group beyond fifty without claiming individual identity preservation', () => {
  const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' };
  const requirements = Array.from({ length: 58 }, (_, i) => ({ id: `rg_${i}`, component: 'identity' as const,
    family: 'identity' as const, label: `Group ${i}`, status: 'UNVERIFIED' as const,
    requirementCode: 'exact_manager_domain_device_supported_release' as const, occurrenceCount: i === 0 ? 8568 : 1 }));
  render(<RequirementsReviewPanel binding={binding} view={{ binding, requirements, totalOccurrences: 8625 }} />);
  expect(screen.getByText('Observed 8625 unverified requirement occurrences across 58 groups.')).toBeTruthy();
  expect(screen.getAllByRole('listitem')).toHaveLength(58);
  expect(screen.getByText('Group 57')).toBeTruthy();
  expect(screen.queryByText(/Showing first/)).toBeNull();
});
it('distinguishes observed compact zero from a missing or stale binding', () => {
  const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' };
  const view = { binding, requirements: [], totalOccurrences: 0 };
  const { rerender } = render(<RequirementsReviewPanel binding={binding} view={view} />);
  expect(screen.getByText('Observed 0 unverified requirement occurrences across 0 groups.')).toBeTruthy();
  rerender(<RequirementsReviewPanel binding={{ ...binding, assessmentDigest: 'new' }} view={view} />);
  expect(screen.getByText(/Unknown\/unlisted/)).toBeTruthy();
  expect(screen.queryByText(/Observed 0/)).toBeNull();
});
