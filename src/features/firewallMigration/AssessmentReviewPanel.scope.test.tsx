import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AssessmentReviewPanel, type AssessmentReviewView, type MigrationFeature } from './AssessmentReviewPanel';

afterEach(cleanup);
const base: AssessmentReviewView = {
  selected: ['access_policies'], discovered: {}, blockers: [], questions: [],
  dependencies: [{ dependent: 'access_policies', required: 'identity', reason: 'Retained identity match' }],
};
// Structural extension lets RED exercise the existing runtime, not a missing type member.
function show(scope: AssessmentReviewView & {
  approvedDependencies?: readonly MigrationFeature[];
  excluded?: readonly MigrationFeature[];
}) {
  const onProposeSelection = vi.fn();
  render(<AssessmentReviewPanel view={scope} onProposeSelection={onProposeSelection} />);
  fireEvent.click(screen.getByText('Adjust categories'));
  return onProposeSelection;
}
const group = (name: string) => within(screen.getByRole('group', { name }));

it('distinguishes source-approved identity from explicit selection and exclusion without verifying it', () => {
  show({ ...base, approvedDependencies: ['identity'], excluded: ['nat'] });
  expect(group('Access-control policies/rules').getByText('Selected')).toBeTruthy();
  expect(group('AD identity bindings and prerequisites').getByText('Included as source dependency (unverified)')).toBeTruthy();
  expect(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' })).not.toBeChecked();
  expect(group('NAT').getByText('Excluded')).toBeTruthy();
  expect(group('Inspection-policy mappings').getByText('Unknown')).toBeTruthy();
  expect(screen.queryByText(/Known blocked dependency edges:/)).toBeNull();
  expect(screen.getByText(/Included but unresolved: Access-control/)).toBeTruthy();
  expect(screen.getByText('Target validation: Unverified')).toBeTruthy();
});

it('blocks nested requirements of an approved dependency, including beyond the detail cap', () => {
  show({ ...base, approvedDependencies: ['identity'], excluded: ['interfaces_zones'],
    dependencies: [...Array.from({ length: 50 }, () => base.dependencies[0]),
      { dependent: 'identity', required: 'interfaces_zones', reason: 'Identity transport' }],
  });
  expect(screen.getByText('Known blocked dependency edges: 1.')).toBeTruthy();
  expect(screen.getByText('Excluded required categories: Interfaces, subinterfaces and zones.')).toBeTruthy();
});

it('uses active approved dependents and requirements in dependency details', () => {
  show({ ...base, approvedDependencies: ['identity'], excluded: ['interfaces_zones'], dependencies: [
    { dependent: 'identity', required: 'interfaces_zones', reason: 'Identity transport' },
  ] });
  expect(screen.getByText(/Blocked: AD identity bindings and prerequisites requires Interfaces/)).toBeTruthy();
});

it.each([
  { approvedDependencies: [] as readonly MigrationFeature[] },
  { excluded: ['nat'] as readonly MigrationFeature[] },
])('does not invent excluded facts from partial scope %j', (scope) => {
  show({ ...base, ...scope });
  expect(group('AD identity bindings and prerequisites').getByText('Unknown')).toBeTruthy();
  expect(screen.getByText(/Required categories with unknown scope: AD identity/)).toBeTruthy();
  expect(screen.queryByText(/Excluded required categories:/)).toBeNull();
});

it('proposes only explicit changes and clear, never unions or removes approved dependencies', async () => {
  const user = userEvent.setup();
  const propose = show({ ...base, approvedDependencies: ['identity'], excluded: ['nat'] });
  await user.click(screen.getByRole('checkbox', { name: 'NAT' }));
  expect(propose).toHaveBeenLastCalledWith(['access_policies', 'nat']);
  await user.click(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' }));
  expect(propose).toHaveBeenLastCalledWith(['access_policies', 'identity']);
  await user.click(screen.getByRole('checkbox', { name: 'Access-control policies/rules' }));
  expect(propose).toHaveBeenLastCalledWith([]);
  await user.click(screen.getByRole('button', { name: 'Clear selection' }));
  expect(propose).toHaveBeenLastCalledWith([]);
  expect(group('AD identity bindings and prerequisites').getByText('Included as source dependency (unverified)')).toBeTruthy();
});

it('does not label effective scope objects-only when a nonobject source dependency is active', () => {
  show({ ...base, selected: ['network_objects'], approvedDependencies: ['identity'], excluded: [], dependencies: [] });
  expect(screen.queryByText(/Objects-only scope/)).toBeNull();
});
