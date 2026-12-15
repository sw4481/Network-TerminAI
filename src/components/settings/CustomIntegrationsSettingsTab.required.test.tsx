import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CustomIntegrationRecord } from '../../lib/customIntegrations';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';

const scope = 'a'.repeat(64);
function integration(): CustomIntegrationRecord {
  return {
    id: 'required-n8n', draft: { name: 'n8n API', description: '', instructions: '', servers: ['/api/v1'], auth: { type: 'api_key', name: 'X-N8N-API-KEY', location: 'header' }, fields: [],
      endpoint_binding_required: true, endpoint_binding: { server_scope: scope, api_base_url: 'http://appliance.example.test:5678/api/v1', insecure_http_acknowledged: true },
      operations: [{ id: 'workflows', method: 'GET', path: '/workflows', read_only: false, connection_test_without_arguments: true, effective_servers: [{ url: '/api/v1' }] }],
      test_operation: null, sources: ['api.json'], warnings: [], coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 } },
    active: null, revision: 1, configured: false, tested: false, enabled: false, architect_enabled: false,
    values: { vault_envelope_id: 'n8n-vault', reviewed_reads: [], auth: { selections: { workflows: 0 }, oauth: {} } },
    authentication: { schemes: [{ id: 'ApiKeyAuth', type: 'api_key', supported: true, configured: false, reason: null, name: 'X-N8N-API-KEY', location: 'header', fields: [{ name: 'api_key', label: 'api key' }] }],
      operations: [{ id: 'workflows', selection: 0, alternatives: [{ index: 0, scheme_ids: ['ApiKeyAuth'], scopes: {}, supported: true, reason: null }] }],
      api_origins: ['http://appliance.example.test:5678'], ca_origins: [], configured: false, vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [],
      endpoint_binding_required: true, endpoint_binding_error: null, endpoint_options: [{ scope, documented_servers: [{ url: '/api/v1' }], operation_count: 1 }] },
  };
}
let current: CustomIntegrationRecord;
beforeEach(() => {
  current = integration(); invoke.mockReset();
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return [current];
    if (command === 'vault_list_envelopes') return [{ id: 'n8n-vault', name: 'N8N' }];
    if (command === 'custom_integrations_save') { current = { ...current, draft: args.definition, revision: current.revision + 1 }; return current; }
    if (command === 'custom_integrations_configure') {
      if (!args.values.reviewed_reads?.length) throw new Error('Explicitly review at least one operation as non-mutating');
      if (!args.values.reviewed_reads.includes(current.draft.test_operation)) throw new Error('Select a reviewed operation as the connection test');
      if (!current.authentication!.schemes[0].configured && !args.credentials.schemes?.ApiKeyAuth?.api_key) throw new Error('Missing required credential: api_key');
      current = { ...current, values: args.values, configured: true, authentication: { ...current.authentication!, configured: true, schemes: current.authentication!.schemes.map(scheme => ({ ...scheme, configured: true })) } };
      return current;
    }
    return [];
  });
});
async function openConnection() {
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'n8n API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  await user.click(screen.getByRole('button', { name: 'Step 3: Connect' }));
  return user;
}

it('explains and blocks the missing initial read before a selected unlocked vault and API key can be saved', async () => {
  const user = await openConnection();
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  expect(screen.getByLabelText('Vault envelope')).toHaveValue('n8n-vault');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent(/initial.*read/i);
  expect(screen.getByRole('region', { name: 'Connection requirements' })).toBeVisible();
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});

it('marks a new API key as required even without native field-required metadata and explains why selecting a vault is not enough', async () => {
  const user = await openConnection();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Initial safe read' }), 'workflows');
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed this initial request as non-mutating' }));
  const key = screen.getByLabelText('api key', { exact: true });
  expect(key).toBeRequired();
  expect(within(screen.getByRole('group', { name: 'Credentials for ApiKeyAuth' })).getByText('Required', { exact: true })).toBeVisible();
  expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent(/api key/i);
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  await user.type(key, 'synthetic-only');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeEnabled();
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
});

it('marks vault selection as required for credentialed APIs instead of silently saving only a draft', async () => {
  delete current.values.vault_envelope_id;
  const user = await openConnection();
  const vault = screen.getByRole('combobox', { name: 'Vault envelope' });
  expect(vault).toBeRequired();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Initial safe read' }), 'workflows');
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed this initial request as non-mutating' }));
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent(/vault/i);
  await user.selectOptions(vault, 'n8n-vault');
  expect(screen.getByLabelText('api key', { exact: true })).toHaveValue('');
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeEnabled();
});

it('highlights missing required fixed settings without treating valid zero and false defaults as missing', async () => {
  current.draft.fields = [
    { key: 'tenant', source_id: 'tenant-binding', label: 'Tenant', type: 'string', required: true, location: 'header', name: 'X-Tenant' },
    { key: 'limit', source_id: 'limit-binding', label: 'Limit', type: 'integer', required: true, default: 0, location: 'query', name: 'limit' },
    { key: 'archived', source_id: 'archived-binding', label: 'Include archived', type: 'boolean', required: true, default: false, location: 'query', name: 'archived' },
  ];
  const user = await openConnection();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Initial safe read' }), 'workflows');
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed this initial request as non-mutating' }));
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  const requirements = screen.getByRole('region', { name: 'Connection requirements' });
  expect(requirements).toHaveTextContent('Tenant');
  expect(requirements).not.toHaveTextContent('Limit');
  expect(requirements).not.toHaveTextContent('Include archived');
  expect(screen.getByLabelText('Include archived')).not.toBeRequired();
  await user.type(screen.getByLabelText('Tenant'), 'demo');
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Save connection' }));
  await waitFor(() => expect(current.configured).toBe(true));
  expect(current.values.settings).toEqual({ 'tenant-binding': 'demo', 'limit-binding': 0, 'archived-binding': false });
});

it('does not force compatible stored credentials to be retyped just because another realm needs re-entry', async () => {
  current.configured = true; current.draft.test_operation = 'workflows'; current.draft.operations[0].read_only = true;
  current.values.reviewed_reads = ['workflows']; current.authentication!.configured = true;
  current.authentication!.requires_reentry = true; current.authentication!.reentry_reason = 'Changed realms need re-entry; untouched compatible credentials are preserved.';
  current.authentication!.schemes[0].configured = true;
  const user = await openConnection();
  expect(screen.getByLabelText('api key', { exact: true })).not.toBeRequired();
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Save connection' }));
  await waitFor(() => expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(true));
  const request = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
  expect(request.credentials).toEqual({ schemes: {} });
  expect(screen.getByLabelText('api key', { exact: true })).toHaveValue('');
});

it('requires fresh credential entry when the vault changes rather than promising cross-envelope blank reuse', async () => {
  current.configured = true; current.draft.test_operation = 'workflows'; current.draft.operations[0].read_only = true;
  current.values.reviewed_reads = ['workflows']; current.values.vault_envelope_id = 'old-vault';
  current.authentication!.configured = true; current.authentication!.schemes[0].configured = true;
  const user = await openConnection();
  expect(screen.getByLabelText('api key', { exact: true })).not.toBeRequired();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Vault envelope' }), 'n8n-vault');
  expect(screen.getByLabelText('api key', { exact: true })).toBeRequired();
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent(/api key/i);
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
});

it('explains why Test is disabled instead of leaving a selected vault to look like a completed connection', async () => {
  const user = await openConnection();
  await user.click(screen.getByRole('button', { name: 'Step 4: Test' }));
  const test = screen.getByRole('button', { name: 'Test connection' });
  expect(test).toBeDisabled();
  expect(test).toHaveAccessibleDescription(/save.*connection.*connect/i);
  expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_test')).toBe(false);
});

it('allows the required initial read to be selected and explicitly reviewed in Connect before native configuration', async () => {
  const user = await openConnection();
  await user.type(screen.getByLabelText('api key', { exact: true }), 'synthetic-only');
  const read = screen.getByRole('combobox', { name: 'Initial safe read' });
  await user.selectOptions(read, 'workflows');
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed this initial request as non-mutating' }));
  expect(screen.getByRole('button', { name: 'Save connection' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Save connection' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Continue to test' })).toBeEnabled());
  expect(current.configured).toBe(true);
  expect(current.values.reviewed_reads).toEqual(['workflows']);
  expect(current.draft.test_operation).toBe('workflows');
  expect(current.draft.operations[0].read_only).toBe(true);
  expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_configure')).toHaveLength(1);
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
});
