import { afterEach, expect, it } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { AssessmentReviewPanel } from './AssessmentReviewPanel';

afterEach(cleanup);
it('labels the production review as source-backed without implying execution', () => {
  render(<AssessmentReviewPanel view={{ selected: [], discovered: {}, blockers: [], questions: [], dependencies: [] }} onProposeSelection={() => {}} />);
  expect(screen.getByText('Source-backed review — selection proposals only. No changes are saved or executed.')).toBeTruthy();
});
