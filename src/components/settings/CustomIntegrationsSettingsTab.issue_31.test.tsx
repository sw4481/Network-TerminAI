import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition } from '../../lib/customIntegrations';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';

const active: CustomIntegrationDefinition = {
  name: 'Revision API', description: 'Installed inventory', instructions: 'Use native API tools.',
  servers: ['https://api.example.test'], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true, connection_test_without_arguments: true }],
  test_operation: 'health', sources: ['api.yaml'], warnings: [],
  coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 },
};
const draft = { ...active, description: 'Expanded inventory', operations: [...active.operations,
  { id: 'change', method: 'POST', path: '/widgets', read_only: false }] };
const candidate = {
  id: 'revision', active, draft, active_revision: 1, revision: 3,
  values: { vault_envelope_id: 'envelope', reviewed_reads: ['health'] }, active_values: { reviewed_reads: ['health'] },
  configured: true, tested: true, active_tested: true, enabled: true, architect_enabled: true,
  test_receipt: 'exact-test-receipt-3',
  replacement_review: { operations: { added: ['change'], removed: [], changed: [] },
    destinations: { changed: false }, auth: { changed: false }, settings: { changed: false },
    side_effects: { changed: true }, new_authority: ['POST /widgets requires exact native approval'] },
};

beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) => {
    if (command === 'custom_integrations_list') return [candidate];
    if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
    if (command === 'agents_list') return [];
    if (command === 'custom_integrations_activate') return { ...candidate, active: draft, active_revision: 3 };
    return null;
  });
});

describe('issue #31 reviewed replacement UI (synthetic IPC)', () => {
  it('shows native legacy recovery and blocks installed enable without inferring a reconstructed connection', async () => {
    const recovery = 'Installed connection cannot be reconstructed safely. Configure, test and activate a reviewed replacement.';
    const native = { ...candidate, active_values: null, active_tested: false, enabled: false, architect_enabled: false,
      configured: false, tested: false, test_receipt: null, has_pending_replacement: true, active_recovery: recovery };
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [native];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — inactive' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    await integrationStep('Review');
    expect(screen.getByRole('alert')).toHaveTextContent(recovery);
    await integrationStep('Activate');
    const enable = screen.getByRole('button', { name: 'Enable installed version' });
    expect(enable).toBeDisabled();
    await userEvent.click(enable);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_set_enabled')).toBe(false);
    expect(screen.getByRole('group', { name: 'Replacement review' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    await integrationStep('Review');
    expect(screen.getByRole('button', { name: 'Save draft' })).toBeEnabled();
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('requires replacement acknowledgement and sends the exact tested revision and receipt', async () => {
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    const review = screen.getByRole('group', { name: 'Replacement review' });
    expect(review).toHaveTextContent('Active revision 1');
    expect(review).toHaveTextContent('Draft revision 3');
    expect(within(review).getByRole('list', { name: 'Newly exposed authority' })).toHaveTextContent('POST /widgets requires exact native approval');
    const activate = screen.getByRole('button', { name: 'Activate replacement' });
    expect(activate).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeChecked();
    await userEvent.click(within(review).getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' }));
    expect(activate).toBeEnabled();
    await userEvent.click(activate);
    expect(invoke).toHaveBeenCalledWith('custom_integrations_activate', {
      id: 'revision', expectedRevision: 3, testReceipt: 'exact-test-receipt-3',
    });
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_activate')).toHaveLength(1);
    expect(await screen.findByRole('status')).toHaveTextContent('Tested replacement activated');
    expect(screen.queryByRole('group', { name: 'Replacement review' })).not.toBeInTheDocument();
  });
  it('clears replacement acknowledgement after native activation is rejected instead of leaving a retry preapproved', async () => {
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [candidate];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_activate') throw new Error('Revision changed; reopen and test the current draft.');
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    const acknowledge = screen.getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' });
    await userEvent.click(acknowledge);
    await userEvent.click(screen.getByRole('button', { name: 'Activate replacement' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Revision changed');
    expect(acknowledge).not.toBeChecked();
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_activate')).toHaveLength(1);
  });
  it('reenables the installed version without activating an incomplete replacement draft', async () => {
    const disabled = { ...candidate, enabled: false, architect_enabled: false, configured: false, tested: false, test_receipt: null };
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [disabled];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_set_enabled') return { ...disabled, enabled: true };
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — inactive' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    await userEvent.click(screen.getByRole('button', { name: 'Enable installed version' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_set_enabled', { id: 'revision', enabled: true, architectEnabled: false });
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
    expect(await screen.findByRole('status')).toHaveTextContent('separate draft was not activated');
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked();
  });
  it('refreshes native revocation state when credential removal fails after disabling the installed version', async () => {
    const basic = { id: 'basic', type: 'basic', supported: true, configured: true, reason: null,
      fields: [{ name: 'username', label: 'Username' }, { name: 'password', label: 'Password' }] };
    const authentication = { schemes: [basic], operations: ['health', 'change'].map(id => ({ id, selection: 0,
      alternatives: [{ index: 0, scheme_ids: ['basic'], scopes: {}, supported: true, reason: null }] })),
      api_origins: ['https://api.example.test'], ca_origins: ['https://api.example.test'], configured: true,
      vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [] };
    let native = { ...candidate, authentication };
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [native];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_clear_credentials') {
        native = { ...native, enabled: false, architect_enabled: false, configured: false, tested: false,
          authentication: { ...authentication, configured: false, requires_reentry: true, schemes: [{ ...basic, configured: false }] } };
        throw new Error('Authority revoked; ciphertext cleanup failed. Retry credential removal.');
      }
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: 'Clear stored credentials…' }));
    await userEvent.click(screen.getByRole('button', { name: 'Clear credentials and disable integration' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('ciphertext cleanup failed');
    expect(screen.getByText(/Native credential status: not configured/)).toBeInTheDocument();
    await integrationStep('Activate');
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked();
    expect(screen.getByRole('button', { name: 'Enable installed version' })).toBeInTheDocument();
  });
  it.each([true, false])('uses native pending-replacement=%s rather than revision equality or enabled status', async pending => {
    const native = { ...candidate, active_revision: 3, has_pending_replacement: pending, enabled: pending,
      architect_enabled: false, test_receipt: pending ? 'credential-change-receipt' : null };
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [native];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: `Revision API — ${pending ? 'active' : 'inactive'}` });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    if (pending) {
      const review = screen.getByRole('group', { name: 'Replacement review' });
      await userEvent.click(within(review).getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' }));
      expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeEnabled();
    } else {
      expect(screen.queryByRole('group', { name: 'Replacement review' })).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Enable installed version' })).toBeEnabled();
    }
  });
  it('refreshes an invalidated test receipt after a fresh native connection test fails', async () => {
    let failed = false;
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [{ ...candidate, tested: !failed, test_receipt: failed ? null : candidate.test_receipt }];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_test') { failed = true; throw new Error('Fresh connection test failed; previous receipt invalidated.'); }
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    await userEvent.click(screen.getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' }));
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeEnabled();
    await integrationStep('Test');
    await userEvent.click(screen.getByRole('button', { name: 'Test connection' }));
    await integrationStep('Activate');
    expect(await screen.findByRole('alert')).toHaveTextContent('previous receipt invalidated');
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    expect(screen.getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' })).not.toBeChecked();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
  });
  it('reflects an installed replacement when native activation commits but obsolete credential cleanup fails', async () => {
    let committed = false;
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') return [committed
        ? { ...candidate, active: draft, active_revision: 3, has_pending_replacement: false, test_receipt: null, replacement_review: null }
        : candidate];
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_activate') {
        committed = true;
        throw new Error('Integration activated; obsolete ciphertext cleanup failed. Retry credential cleanup.');
      }
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    await userEvent.click(screen.getByRole('checkbox', { name: 'I reviewed this replacement and its newly exposed authority' }));
    await userEvent.click(screen.getByRole('button', { name: 'Activate replacement' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Integration activated; obsolete ciphertext cleanup failed');
    expect(screen.queryByRole('group', { name: 'Replacement review' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Activate replacement' })).not.toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'agents_list')).toBe(true);
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_activate')).toHaveLength(1);
  });
  it('blocks first installation when a failed fresh test is followed by an unavailable native metadata refresh', async () => {
    let failed = false;
    const initial = { ...candidate, active: null, active_revision: null, enabled: false, architect_enabled: false };
    invoke.mockImplementation(async (command: string) => {
      if (command === 'custom_integrations_list') {
        if (failed) throw new Error('Native metadata unavailable');
        return [initial];
      }
      if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Test vault' }];
      if (command === 'custom_integrations_test') { failed = true; throw new Error('Fresh test failed; previous receipt invalidated.'); }
      return [];
    });
    render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Revision API — inactive' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'revision');
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Activate' })).toBeEnabled();
    await integrationStep('Test');
    await userEvent.click(screen.getByRole('button', { name: 'Test connection' }));
    await integrationStep('Activate');
    expect(await screen.findByRole('alert')).toHaveTextContent('Native state refresh failed');
    expect(screen.getByRole('button', { name: 'Activate' })).toBeDisabled();
    await userEvent.click(screen.getByRole('button', { name: 'Activate' }));
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
  });
});
