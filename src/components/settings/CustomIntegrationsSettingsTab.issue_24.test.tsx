import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';

const definition: CustomIntegrationDefinition = {
  name: 'Example Native API', description: 'Synthetic strict catalog', instructions: '',
  servers: ['https://api.example.test'], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'list', method: 'GET', path: '/devices', read_only: true }],
  test_operation: 'list', sources: [], warnings: [],
};
let record: CustomIntegrationRecord;
const baseInvoke = async (command: string, args?: { enabled: boolean; architectEnabled: boolean }) => {
  if (command === 'custom_integrations_list') return [record];
  if (command === 'vault_list_envelopes' || command === 'agents_list') return [];
  if (command === 'custom_integrations_set_enabled') {
    record = { ...record, enabled: args!.enabled, architect_enabled: args!.architectEnabled, revision: record.revision + 1 };
    return record;
  }
  return null;
};
async function openSaved() {
  const view = render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: new RegExp(`${definition.name} —`) });
  await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), record.id);
  await integrationStep('Activate');
  return view;
}
beforeEach(() => {
  record = { id: 'example', draft: definition, active: definition, values: { reviewed_reads: ['list'] },
    configured: true, tested: true, enabled: true, architect_enabled: false, revision: 1 };
  invoke.mockReset(); invoke.mockImplementation(baseInvoke);
});

describe('issue #24 custom integration Architect opt-in', () => {
  it('defaults off for an installed integration and never opts in merely by opening settings', async () => {
    await openSaved();
    const checkbox = screen.getByRole('checkbox', { name: 'Use in Network Architect' });
    expect(checkbox).not.toBeChecked(); expect(checkbox).not.toBeDisabled();
    expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_set_enabled')).toBe(false);
    expect(screen.getByText(/strict.*catalog.*native/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
  });
  it('explains the strict native catalog and vetted-read boundary without implying full legacy tool access', async () => {
    await openSaved();
    expect(screen.getByText(/strict catalog.*native/i)).toHaveTextContent(/all supported operations.*exact approval.*vetted built-in inventory reads only/i);
    expect(screen.getByText(/Legacy Python.*SSH.*MCP.*proxy.*query.*shell.*blocked/i)).toBeInTheDocument();
    expect(screen.getByText(/Built-in standalone agents.*built-in-only Network Architect.*unchanged/i)).toBeInTheDocument();
    expect(screen.queryByText(/mixed Network Architect execution follow later/i)).not.toBeInTheDocument();
  });
  it('persists opt-in across reopening and opt-out preserves standalone enabled state', async () => {
    const view = await openSaved();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Use in Network Architect' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_set_enabled', { id: 'example', enabled: true, architectEnabled: true });
    await waitFor(() => expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeChecked());
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), '');
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'example');
    await integrationStep('Activate');
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeChecked();
    view.unmount();
    await openSaved();
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeChecked();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Use in Network Architect' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_set_enabled', { id: 'example', enabled: true, architectEnabled: false });
    await waitFor(() => expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked());
    expect(record.enabled).toBe(true);
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
  });
  it('waits for native acknowledgement and displays the returned record rather than optimistic success', async () => {
    let acknowledge!: (value: CustomIntegrationRecord) => void;
    invoke.mockImplementation((command, args) => command === 'custom_integrations_set_enabled'
      ? new Promise<CustomIntegrationRecord>(resolve => { acknowledge = resolve; }) : baseInvoke(command, args));
    await openSaved();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Use in Network Architect' }));
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeDisabled();
    await act(async () => acknowledge({ ...record, architect_enabled: true }));
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeDisabled();
  });
  it.each([false, true])('retains confirmed opt-in=%s when native persistence fails', async optedIn => {
    record = { ...record, architect_enabled: optedIn };
    invoke.mockImplementation((command, args) => command === 'custom_integrations_set_enabled'
      ? Promise.reject(new Error('Native setting save failed')) : baseInvoke(command, args));
    await openSaved();
    await userEvent.click(screen.getByRole('checkbox', { name: 'Use in Network Architect' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Native setting save failed');
    const checkbox = screen.getByRole('checkbox', { name: 'Use in Network Architect' });
    if (optedIn) expect(checkbox).toBeChecked(); else expect(checkbox).not.toBeChecked();
    expect(checkbox).not.toBeDisabled();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    expect(record.enabled).toBe(true);
  });
  it.each([
    { enabled: false, active: null },
    { enabled: true, active: null },
  ])('prevents opt-in on an inactive or uninstalled saved draft: %j', async state => {
    record = { ...record, ...state, architect_enabled: false };
    await openSaved();
    const checkbox = screen.getByRole('checkbox', { name: 'Use in Network Architect' });
    expect(checkbox).toBeDisabled(); expect(checkbox).not.toBeChecked();
    await userEvent.click(checkbox);
    expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_set_enabled')).toBe(false);
  });
  it('disables both standalone and Architect explicitly when disabling the integration', async () => {
    record = { ...record, architect_enabled: true };
    await openSaved();
    await userEvent.click(screen.getByRole('button', { name: 'Disable integration' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_set_enabled', { id: 'example', enabled: false, architectEnabled: false });
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeDisabled();
  });
});
