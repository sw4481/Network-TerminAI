import { afterEach, expect, it } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { AssessmentReviewPanel, type AssessmentReviewView } from './AssessmentReviewPanel';

afterEach(cleanup);

const base: AssessmentReviewView = {
  selected: ['access_policies'], discovered: {}, blockers: [], questions: [], dependencies: [],
};

it('summarizes a known excluded identity dependency beyond the 50 visible detail rows', () => {
  render(<AssessmentReviewPanel view={{ ...base, dependencies: [
    ...Array.from({ length: 50 }, () => ({ dependent: 'nat' as const, required: 'network_objects' as const, reason: 'Excluded dependent' })),
    { dependent: 'access_policies', required: 'identity', reason: 'Retained identity beyond detail limit' },
  ] }} onProposeSelection={() => { throw new Error('No proposal expected'); }} />);
  const dependencies = screen.getByRole('region', { name: 'Required dependencies' });
  expect(within(dependencies).getByText('Known blocked dependency edges: 1.')).toBeTruthy();
  expect(within(dependencies).getByText('Excluded required categories: AD identity bindings and prerequisites.')).toBeTruthy();
  expect(screen.queryByText('Retained identity beyond detail limit')).toBeNull();
  expect(screen.getByText('Only the first 50 dependencies are shown; review is incomplete.')).toBeTruthy();
});

it('summarizes all selected-dependent blocked edges, deduplicates categories and ignores excluded dependents', () => {
  render(<AssessmentReviewPanel view={{ ...base, dependencies: [
    ...Array.from({ length: 50 }, () => ({ dependent: 'nat' as const, required: 'inspection' as const, reason: 'Excluded dependent' })),
    { dependent: 'access_policies', required: 'identity', reason: 'First retained identity match' },
    { dependent: 'access_policies', required: 'identity', reason: 'Second retained identity match' },
    { dependent: 'access_policies', required: 'network_objects', reason: 'Retained object match' },
    { dependent: 'access_policies', required: 'access_policies', reason: 'Already included but unresolved' },
  ] }} onProposeSelection={() => { throw new Error('No proposal expected'); }} />);
  const dependencies = screen.getByRole('region', { name: 'Required dependencies' });
  expect(within(dependencies).getByText('Known blocked dependency edges: 3.')).toBeTruthy();
  expect(within(dependencies).getByText('Excluded required categories: Network objects and groups, AD identity bindings and prerequisites.')).toBeTruthy();
  expect(screen.getByText('Including a dependency is not resolving it. Existing target equivalents are unverified.')).toBeTruthy();
  fireEvent.click(screen.getByText('Adjust categories'));
  expect(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' })).not.toBeChecked();
});
