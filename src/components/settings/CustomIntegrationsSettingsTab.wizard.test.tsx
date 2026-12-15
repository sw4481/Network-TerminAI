import { act, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import type { CustomIntegrationRecord } from '../../lib/customIntegrations';

function draft(): CustomIntegrationRecord {
  return {
    id: 'wizard-draft', draft: { name: 'Workflow API', description: 'A documented workflow service.', instructions: '', servers: ['https://api.example.test'],
      auth: { type: 'basic' }, fields: [], operations: [{ id: 'health', method: 'GET', path: '/health', read_only: false, connection_test_without_arguments: true }],
      test_operation: null, sources: ['api.json'], warnings: [], coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 } },
    active: null, values: {}, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 1,
    authentication: { schemes: [{ id: 'basic', type: 'basic', supported: true, configured: false, reason: null, fields: [{ name: 'password', label: 'API password' }] }],
      operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: ['basic'], scopes: {}, supported: true, reason: null }] }],
      api_origins: ['https://api.example.test'], ca_origins: [], configured: false, vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [] },
  };
}

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue([]);
});

it('starts with one focused documentation step instead of exposing the entire setup at once', async () => {
  render(<CustomIntegrationsSettingsTab />);
  const progress = await screen.findByRole('navigation', { name: 'Integration setup steps' });
  expect(within(progress).getAllByRole('button')).toHaveLength(5);
  expect(within(progress).getByRole('button', { name: 'Step 1: Describe' })).toHaveAttribute('aria-current', 'step');
  expect(screen.getByRole('textbox', { name: 'Request or revision' })).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Documentation URL' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Generate draft' })).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Test connection' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Activate' })).not.toBeInTheDocument();
  expect(screen.getByLabelText('Paste documentation')).not.toBeVisible();
  expect(invoke.mock.calls.every(([command]) => ['custom_integrations_list', 'vault_list_envelopes'].includes(command))).toBe(true);
  await userEvent.click(within(progress).getByRole('button', { name: 'Step 1: Describe' }));
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('shows only the chosen step and keeps unsent documentation and credentials when moving back and forward', async () => {
  const current = draft();
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : []);
  const user = userEvent.setup();
  render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Workflow API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  await user.click(screen.getByRole('button', { name: 'Step 1: Describe' }));
  await user.type(screen.getByLabelText('Request or revision'), 'Keep this unsent revision');
  await user.type(screen.getByLabelText('Documentation URL'), 'https://docs.example.test/start');
  await user.click(screen.getByRole('button', { name: 'Step 2: Review' }));
  expect(screen.getByRole('region', { name: 'Draft preview' })).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Draft connection settings' })).not.toBeInTheDocument();
  expect(screen.queryByRole('region', { name: 'Integration builder' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  await user.type(screen.getByLabelText('API password'), 'pending-synthetic-only');
  await user.click(screen.getByRole('button', { name: 'Step 1: Describe' }));
  expect(screen.getByLabelText('Request or revision')).toHaveValue('Keep this unsent revision');
  expect(screen.getByLabelText('Documentation URL')).toHaveValue('https://docs.example.test/start');
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  expect(screen.getByLabelText('API password')).toHaveValue('pending-synthetic-only');
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_save', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('does not replace an explicitly chosen step when a saved-record refresh arrives late', async () => {
  const current = draft(); current.configured = true; current.authentication!.configured = true;
  let finish!: (items: CustomIntegrationRecord[]) => void; let lists = 0;
  invoke.mockImplementation((command: string) => command === 'custom_integrations_list'
    ? ++lists === 1 ? Promise.resolve([current]) : new Promise(resolve => { finish = resolve; }) : Promise.resolve([]));
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Workflow API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  expect(screen.getByRole('button', { name: 'Step 4: Test' })).toHaveAttribute('aria-current', 'step');
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  await act(async () => finish([{ ...current, revision: 2 }]));
  expect(screen.getByRole('button', { name: 'Step 3: Connect' })).toHaveAttribute('aria-current', 'step');
  expect(screen.getByRole('region', { name: 'Draft connection settings' })).toBeVisible();
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('walks through endpoint confirmation before revealing credentials and never configures during endpoint save', async () => {
  let current = draft();
  current.draft.endpoint_binding_required = true;
  current.authentication = { ...current.authentication!, api_origins: [], endpoint_binding_required: true, endpoint_binding_error: 'Confirm the API address',
    endpoint_options: [{ scope: 'a'.repeat(64), documented_servers: [{ url: '/api/v1' }], operation_count: 1 }] };
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return [current];
    if (command === 'custom_integrations_save') {
      current = { ...current, draft: args.definition, revision: 2, authentication: { ...current.authentication!, api_origins: ['https://instance.example.test'], endpoint_binding_error: null } };
      return current;
    }
    return [];
  });
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Workflow API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  expect(screen.getByLabelText('API base URL (including documented prefix)')).toBeVisible();
  expect(screen.getByLabelText('API password')).not.toBeVisible();
  await user.type(screen.getByLabelText('API base URL (including documented prefix)'), 'https://instance.example.test/api/v1');
  await user.click(screen.getByRole('button', { name: 'Save API endpoint' }));
  expect(await screen.findByLabelText('API password')).toBeVisible();
  expect(current.authentication!.endpoint_binding_required).toBe(true);
  expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_save')).toHaveLength(1);
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('applies one explicitly chosen documented authentication method across matching operations without granting reads or making requests', async () => {
  const current = draft();
  current.draft.operations.push({ id: 'items', method: 'GET', path: '/items', read_only: false, connection_test_without_arguments: true });
  current.authentication!.schemes.push({ id: 'bearer', type: 'bearer', supported: true, configured: false, reason: null, fields: [{ name: 'token', label: 'API bearer token' }] });
  current.authentication!.operations = ['health', 'items'].map(id => ({ id, selection: null, alternatives: [
    { index: 0, scheme_ids: ['basic'], scopes: {}, supported: true, reason: null },
    { index: 1, scheme_ids: ['bearer'], scopes: {}, supported: true, reason: null },
    { index: 2, scheme_ids: ['cookie'], scopes: {}, supported: false, reason: 'Cookie authentication is unsupported' },
  ] }));
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : []);
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Workflow API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  const method = screen.getByRole('combobox', { name: 'Authentication method' });
  expect(within(method).queryByRole('option', { name: /cookie/i })).not.toBeInTheDocument();
  await user.selectOptions(method, within(method).getByRole('option', { name: /Basic/ }));
  await user.type(screen.getByLabelText('API password'), 'pending-synthetic-only');
  await user.selectOptions(method, within(method).getByRole('option', { name: /Bearer/ }));
  expect(screen.getByLabelText('API bearer token')).toHaveValue('');
  await user.selectOptions(method, within(method).getByRole('option', { name: /Basic/ }));
  expect(screen.getByLabelText('API password')).toHaveValue('');
  await user.click(screen.getByRole('button', { name: 'Step 2: Review' }));
  expect(screen.getByLabelText('Authentication for GET /health (health)')).toHaveValue('0');
  expect(screen.getByLabelText('Authentication for GET /items (items)')).toHaveValue('0');
  expect(screen.getAllByRole('checkbox').every(checkbox => !(checkbox as HTMLInputElement).checked)).toBe(true);
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_save', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('requires explicit review, save, test and exact-receipt activation instead of advancing permissions with navigation', async () => {
  let current = draft();
  current.draft.auth = { type: 'none' }; current.configured = true;
  current.authentication = { ...current.authentication!, configured: true, schemes: [], operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: [], scopes: {}, supported: true, reason: null }] }] };
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return [current];
    if (command === 'custom_integrations_save') { current = { ...current, draft: args.definition, revision: current.revision + 1, tested: false, test_receipt: null }; return current; }
    if (command === 'custom_integrations_configure') { current = { ...current, values: args.values, configured: true }; return current; }
    if (command === 'custom_integrations_test') { current = { ...current, tested: true, test_receipt: 'native-safe-receipt' }; return { ok: true, message: 'Connection passed', revision: current.revision, test_receipt: current.test_receipt }; }
    if (command === 'custom_integrations_activate') { current = { ...current, active: structuredClone(current.draft), active_revision: current.revision, has_pending_replacement: false, enabled: true }; return current; }
    return [];
  });
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Workflow API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  expect(screen.getByRole('button', { name: 'Step 4: Test' })).toHaveAttribute('aria-current', 'step');
  await user.selectOptions(screen.getByLabelText('Connection test operation'), 'health');
  const review = screen.getByRole('checkbox', { name: 'I reviewed GET /health as non-mutating' });
  expect(review).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Save test selection' })).toBeDisabled();
  expect(current.draft.operations[0].read_only).toBe(false);
  await user.click(review);
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Save test selection' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled());
  expect(current.values.reviewed_reads).toEqual(['health']);
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_test')).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  expect(await screen.findByRole('heading', { name: 'Connection test passed' })).toBeVisible();
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Continue to Activate' }));
  const activate = await screen.findByRole('button', { name: 'Activate' });
  expect(screen.getByRole('button', { name: 'Step 5: Activate' })).toHaveAttribute('aria-current', 'step');
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
  await user.click(activate);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('custom_integrations_activate', { id: current.id, expectedRevision: 2, testReceipt: 'native-safe-receipt' }));
  expect(current.architect_enabled).toBe(false);
  expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_test')).toHaveLength(1);
});

it('moves a completed generation to catalog review without connecting or activating the API', async () => {
  const current = draft(); let generated = false;
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return generated ? [current] : [];
    if (command === 'custom_integrations_build') { generated = true; return { record: current, definition: current.draft, questions: [], reply: 'Draft ready', status: 'completed', job_id: args.jobId }; }
    return [];
  });
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await user.type(screen.getByLabelText('Documentation URL'), 'https://docs.example.test/start');
  await user.click(screen.getByRole('button', { name: 'Generate draft' }));
  expect(await screen.findByRole('button', { name: 'Step 2: Review' })).toHaveAttribute('aria-current', 'step');
  expect(screen.getByRole('region', { name: 'Draft preview' })).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Draft connection settings' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_save', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});
