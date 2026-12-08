import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { AssessmentReviewPanel, type AssessmentReviewView } from './AssessmentReviewPanel';

const empty: AssessmentReviewView = {
  selected: [], discovered: {}, blockers: [], questions: [], dependencies: [],
};

beforeEach(() => {
  vi.stubGlobal('fetch', vi.fn(() => { throw new Error('Network forbidden'); }));
  vi.stubGlobal('__TAURI_INTERNALS__', { invoke: vi.fn(() => { throw new Error('IPC forbidden'); }) });
});
afterEach(() => {
  expect(fetch).not.toHaveBeenCalled();
  expect((window as unknown as { __TAURI_INTERNALS__: { invoke: ReturnType<typeof vi.fn> } }).__TAURI_INTERNALS__.invoke).not.toHaveBeenCalled();
  cleanup();
  vi.unstubAllGlobals();
});

function show(view: AssessmentReviewView = empty) {
  const onProposeSelection = vi.fn();
  const result = render(<AssessmentReviewPanel view={view} onProposeSelection={onProposeSelection} />);
  fireEvent.click(screen.getByText('Adjust categories'));
  return { ...result, onProposeSelection };
}

function category(name: string) {
  return screen.getByRole('group', { name });
}

describe('fixture-only assessment review', () => {
  it('shows nine categories, empty selection and unknown rather than fabricated zero or support', () => {
    show();
    expect(screen.getAllByRole('group').filter(group => group.tagName === 'FIELDSET')).toHaveLength(9);
    expect(within(category('Network objects and groups')).getByText('Discovered: Unknown')).toBeTruthy();
    expect(within(category('Network objects and groups')).getByText('Supported: Unknown')).toBeTruthy();
    expect(screen.getByText('No categories selected. No execution scope is authorized.')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Select all supported' })).toBeDisabled();
    expect(screen.getByText(/does not certify category-level support/)).toBeTruthy();
  });

  it('distinguishes explicit zero, partial counts and unknown remaining categories', () => {
    show({ ...empty, discovered: { network_objects: 0, service_objects: 3 } });
    expect(within(category('Network objects and groups')).getByText('Discovered: 0')).toBeTruthy();
    expect(within(category('Service objects and groups')).getByText('Discovered: 3')).toBeTruthy();
    expect(within(category('NAT')).getByText('Discovered: Unknown')).toBeTruthy();
    expect(within(category('Service objects and groups')).getByText('Unsupported or blocked: Unknown')).toBeTruthy();
  });

  it('proposes explicit selection only, without local acceptance or hidden dependencies', async () => {
    const user = userEvent.setup();
    const { onProposeSelection } = show({ ...empty,
      dependencies: [{ dependent: 'access_policies', required: 'identity', reason: 'Retained user match' }],
    });
    await user.click(screen.getByRole('checkbox', { name: 'Access-control policies/rules' }));
    expect(onProposeSelection).toHaveBeenCalledWith(['access_policies']);
    expect(screen.getByRole('checkbox', { name: 'Access-control policies/rules' })).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' })).not.toBeChecked();
    expect(within(category('AD identity bindings and prerequisites')).getByText('Excluded')).toBeTruthy();
  });

  it('keeps an excluded required identity dependency visibly blocked', async () => {
    const user = userEvent.setup();
    const { onProposeSelection } = show({ ...empty, selected: ['access_policies'],
      dependencies: [{ dependent: 'access_policies', required: 'identity', reason: 'Retained user match' }],
    });
    expect(screen.getByText(/Blocked: Access-control policies\/rules requires AD identity/)).toBeTruthy();
    expect(screen.getByText('Retained user match')).toBeTruthy();
    expect(screen.getByText('Mandatory identity capability: unresolved.')).toBeTruthy();
    await user.click(screen.getByRole('button', { name: 'Clear selection' }));
    expect(onProposeSelection).toHaveBeenCalledWith([]);
    expect(screen.getByRole('checkbox', { name: 'Access-control policies/rules' })).toBeChecked();
  });

  it('proposes removing identity without re-including it, then reflects the caller-owned blocked scope', async () => {
    const user = userEvent.setup();
    const view: AssessmentReviewView = { ...empty, selected: ['access_policies', 'identity'],
      dependencies: [{ dependent: 'access_policies', required: 'identity', reason: 'Required match' }],
    };
    const { onProposeSelection, rerender } = show(view);
    expect(screen.getByText(/Included but unresolved:/)).toBeTruthy();
    await user.click(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' }));
    expect(onProposeSelection).toHaveBeenCalledWith(['access_policies']);
    expect(screen.getByRole('checkbox', { name: 'AD identity bindings and prerequisites' })).toBeChecked();
    rerender(<AssessmentReviewPanel view={{ ...view, selected: ['access_policies'] }} onProposeSelection={onProposeSelection} />);
    expect(screen.getByText(/Blocked: Access-control policies\/rules requires/)).toBeTruthy();
    expect(within(category('AD identity bindings and prerequisites')).getByText('Excluded')).toBeTruthy();
  });

  it('bounds visible rows and discloses incomplete review without treating omitted facts as resolved', () => {
    show({ ...empty, blockers: Array.from({ length: 51 }, (_, i) => `Blocker ${i}`),
      questions: Array.from({ length: 51 }, (_, i) => `Question ${i}`),
      dependencies: Array.from({ length: 51 }, (_, i) => ({ dependent: 'access_policies', required: 'identity', reason: `Reason ${i}` })),
    });
    expect(screen.getByText('Blocker 49')).toBeTruthy();
    expect(screen.queryByText('Blocker 50')).toBeNull();
    for (const name of ['blockers', 'questions', 'dependencies']) {
      expect(screen.getByText(`Only the first 50 ${name} are shown; review is incomplete.`)).toBeTruthy();
    }
  });

  it('warns that an objects-only proposal is not a cutover', () => {
    show({ ...empty, selected: ['network_objects', 'service_objects'] });
    expect(screen.getByText(/Objects-only scope is resource migration, not a firewall cutover/)).toBeTruthy();
    expect(screen.getAllByText('Selected')).toHaveLength(2);
  });

  it('keeps source issues and questions inert, with no links, HTML or executable canary', () => {
    const canary = '<img src=x onerror="fetch(\'https://invalid.example\')"> {{7*7}} $(id)';
    const { container } = show({ ...empty, blockers: [canary], questions: [canary] });
    expect(screen.getAllByText(canary)).toHaveLength(2);
    expect(container.querySelector('img, script, a, iframe')).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it('supports native keyboard selection and labels without submitting a surrounding form', async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn((event) => event.preventDefault());
    const onProposeSelection = vi.fn();
    render(<form onSubmit={onSubmit}><AssessmentReviewPanel view={empty} onProposeSelection={onProposeSelection} /></form>);
    await user.click(screen.getByText('Adjust categories'));
    const checkbox = screen.getByRole('checkbox', { name: 'Network objects and groups' });
    checkbox.focus();
    await user.keyboard(' ');
    expect(onProposeSelection).toHaveBeenCalledWith(['network_objects']);
    screen.getByRole('button', { name: 'Clear selection' }).focus();
    await user.keyboard('{Enter}');
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it('never upgrades empty issues to source completeness, target validation or execution authority', () => {
    show();
    expect(screen.getByText('Source assessment: partial coverage; assessment only.')).toBeTruthy();
    for (const label of ['Target validation', 'Deployment', 'Live enforcement']) {
      expect(screen.getByText(`${label}: Unverified`)).toBeTruthy();
    }
    expect(screen.getByText(/No source authenticity, target equivalence, approval or execution authority/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: /deploy|approve|execute|import/i })).toBeNull();
    expect(screen.getByText('No blockers supplied; this is not readiness evidence.')).toBeTruthy();
    expect(screen.getByText('No questions supplied; unresolved facts may remain.')).toBeTruthy();
  });
});
