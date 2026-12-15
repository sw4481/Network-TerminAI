import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep, integrationDetails } from './customIntegrationTestNavigation';

const documented = 'https://documented.example.test/api/v1';
const scope = 'native-owned-scope-a';
const definition: CustomIntegrationDefinition = {
  name: 'Endpoint API', description: '', instructions: '', servers: [documented], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true, connection_test_without_arguments: true, effective_servers: [{ url: documented }] }],
  test_operation: 'health', sources: ['api.json'], warnings: [], endpoint_binding_required: true,
};
const candidate = (): CustomIntegrationRecord => ({
  id: 'endpoint', draft: structuredClone(definition), active: { ...definition, endpoint_binding: { server_scope: scope, api_base_url: 'https://installed.example.test/api/v1', insecure_http_acknowledged: false } },
  active_revision: 1, revision: 2, has_pending_replacement: true, enabled: true, architect_enabled: false, configured: false, tested: false,
  values: { reviewed_reads: ['health'] }, active_values: { reviewed_reads: ['health'] }, test_receipt: null,
  authentication: { schemes: [], operations: [], api_origins: [], ca_origins: [], configured: false, vault_unlocked: false, requires_reentry: true, reentry_reason: 'Save an explicit API endpoint first', tls: [],
    endpoint_options: [{ scope, documented_servers: [{ url: documented }], operation_count: 1 }], endpoint_binding_required: true, endpoint_binding_error: 'API endpoint has not been bound' },
  builder: { messages: [], documents: [{ name: 'api.json', text: '{"openapi":"3.0.0"}' }], questions: [], job_id: 'saved', status: 'completed', generation: 1 },
});
let current: CustomIntegrationRecord;
beforeEach(() => {
  current = candidate(); invoke.mockReset();
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return [current];
    if (command === 'custom_integrations_build') return new Promise(() => {});
    if (command === 'custom_integrations_save') {
      current = { ...current, draft: args.definition, revision: 3, tested: false, authentication: { ...current.authentication!, api_origins: [new URL(args.definition.endpoint_binding.api_base_url).origin], endpoint_binding_required: true, endpoint_binding_error: null } };
      return current;
    }
    return [];
  });
});
async function open() {
  render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Endpoint API — active' });
  await userEvent.selectOptions(screen.getByLabelText('Saved integrations'), 'endpoint');
  await integrationStep('Connect');
}
it('allows reviewed read testing when native endpoint policy stays required but the saved binding is resolved', async () => {
  current.draft.auth = { type: 'none' };
  current.draft.endpoint_binding = { server_scope: scope, api_base_url: 'https://candidate.example.test/api/v1', insecure_http_acknowledged: false };
  current.configured = true;
  current.authentication = { ...current.authentication!, configured: true, requires_reentry: false, reentry_reason: null,
    api_origins: ['https://candidate.example.test'], endpoint_binding_required: true, endpoint_binding_error: null,
    operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: [], scopes: {}, supported: true, reason: null }] }] };
  await open();
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  const reviewed = screen.getByRole('checkbox', { name: /I reviewed GET \/health as non-mutating/ });
  expect(reviewed).toBeEnabled(); expect(reviewed).toBeChecked();
  await integrationStep('Test');
  expect(screen.getByLabelText('Connection test operation')).toHaveValue('health');
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled();
  expect(current.authentication.endpoint_binding_required).toBe(true);
  expect(current.authentication.endpoint_binding_error).toBeNull();
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(name))).toBe(false);
});
it('uses fresh native binding metadata for read review when documented server declarations are empty', async () => {
  current.draft.servers = []; current.draft.auth = { type: 'none' };
  current.draft.operations[0].effective_servers = []; current.draft.operations[0].read_only = false; current.values.reviewed_reads = [];
  current.draft.endpoint_binding = { server_scope: scope, api_base_url: 'https://candidate.example.test/api/v1', insecure_http_acknowledged: false };
  current.authentication = { ...current.authentication!, configured: true, requires_reentry: false, reentry_reason: null, api_origins: ['https://candidate.example.test'], endpoint_binding_required: true, endpoint_binding_error: null,
    operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: [], scopes: {}, supported: true, reason: null }] }] };
  await open();
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  const review = screen.getByRole('checkbox', { name: /I reviewed GET \/health as non-mutating/ });
  expect(review).toBeEnabled();
  await userEvent.click(review);
  await integrationStep('Test');
  expect(screen.getByLabelText('Connection test operation')).toHaveValue('health');
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_test', 'custom_integrations_activate'].includes(name))).toBe(false);
});
it('clears pending credentials when a native refresh changes the API prefix even on the same origin', async () => {
  current.draft.endpoint_binding = { server_scope: scope, api_base_url: 'https://candidate.example.test/old-prefix', insecure_http_acknowledged: false };
  current.authentication = { ...current.authentication!, api_origins: ['https://candidate.example.test'], endpoint_binding_required: true, endpoint_binding_error: null,
    schemes: [{ id: 'basic', type: 'basic', supported: true, configured: false, reason: null, fields: [{ name: 'password', label: 'Endpoint password' }] }],
    operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: ['basic'], scopes: {}, supported: true, reason: null }] }] };
  let finish!: (value: CustomIntegrationRecord[]) => void; let lists = 0;
  invoke.mockImplementation((command: string) => command === 'custom_integrations_list' ? ++lists === 1 ? Promise.resolve([current]) : new Promise(resolve => { finish = resolve; }) : Promise.resolve([]));
  await open();
  fireEvent.change(screen.getByLabelText('Endpoint password'), { target: { value: 'pending-owned-input' } });
  expect(screen.getByLabelText('Endpoint password')).toHaveValue('pending-owned-input');
  const changed = { ...current, revision: 3, draft: { ...current.draft, endpoint_binding: { ...current.draft.endpoint_binding, api_base_url: 'https://candidate.example.test/new-prefix' } } };
  await act(async () => finish([changed]));
  expect(screen.queryByDisplayValue('pending-owned-input')).not.toBeInTheDocument();
  expect(screen.getByText(/credential realm changed externally/i)).toBeInTheDocument();
  expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_configure')).toBe(false);
});
it('requires a native scope choice and resets HTTP acknowledgement on every URL or scope edit', async () => {
  current.authentication!.endpoint_options!.push({ scope: 'native-owned-scope-b', documented_servers: ['https://other-docs.example.test/prefix'], operation_count: 2 });
  await open();
  const select = screen.getByLabelText('API server scope');
  expect(select).toHaveValue('');
  const url = screen.getByLabelText('API base URL (including documented prefix)');
  fireEvent.change(url, { target: { value: 'http://appliance.example.test:8080/api/v1' } });
  const ack = screen.getByRole('checkbox', { name: /I understand HTTP exposes credentials and API payloads/ });
  await userEvent.click(ack);
  expect(screen.getByRole('button', { name: 'Save API endpoint' })).toBeDisabled();
  await userEvent.selectOptions(select, scope);
  expect(ack).not.toBeChecked(); await userEvent.click(ack);
  expect(screen.getByRole('button', { name: 'Save API endpoint' })).toBeEnabled();
  await userEvent.selectOptions(select, 'native-owned-scope-b');
  expect(ack).not.toBeChecked(); await userEvent.click(ack);
  fireEvent.change(url, { target: { value: 'http://appliance.example.test:8080/api/v2' } });
  expect(ack).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Save API endpoint' })).toBeDisabled();
  expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_save')).toBe(false);
});
it('does not invent installed actual origins from documented declarations or require HTTP acknowledgement for HTTPS', async () => {
  delete current.active!.endpoint_binding;
  await open();
  expect(screen.getByLabelText('Installed API endpoint')).toHaveTextContent('Not separately reported');
  expect(screen.getByLabelText('Installed API endpoint')).not.toHaveTextContent(documented);
  fireEvent.change(screen.getByLabelText('API base URL (including documented prefix)'), { target: { value: 'https://candidate.example.test/required/prefix' } });
  expect(screen.queryByRole('checkbox', { name: /I understand HTTP exposes/ })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Save API endpoint' }));
  await waitFor(() => expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_save')).toBe(true));
  const saved = invoke.mock.calls.find(([name]) => name === 'custom_integrations_save')![1].definition;
  expect(saved.endpoint_binding).toEqual({ server_scope: scope, api_base_url: 'https://candidate.example.test/required/prefix', insecure_http_acknowledged: false });
  expect(saved.servers).toEqual(definition.servers);
});
it('does not forward a saved private API binding into documentation-agent current input', async () => {
  current.draft.endpoint_binding = { server_scope: scope, api_base_url: 'https://candidate-private.example.test/api/v2', insecure_http_acknowledged: false };
  current.authentication!.endpoint_binding_required = false; current.authentication!.endpoint_binding_error = null;
  await open();
  await integrationStep('Describe');
  fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve the public documentation inventory' } });
  await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
  const request = invoke.mock.calls.find(([name]) => name === 'custom_integrations_build')![1];
  expect(request.current).not.toHaveProperty('endpoint_binding');
  expect(JSON.stringify(request)).not.toContain('candidate-private.example.test');
  expect(current.draft.endpoint_binding.api_base_url).toBe('https://candidate-private.example.test/api/v2');
});
it('saves an explicit candidate endpoint without credentials, configuration, testing, activation or changing documented servers', async () => {
  await open();
  const endpoint = screen.getByLabelText('API base URL (including documented prefix)');
  expect(endpoint).toHaveValue('');
  expect(screen.getByLabelText('API server scope')).toHaveValue(scope);
  expect(screen.getByLabelText('Documented endpoint candidates')).toHaveTextContent(documented);
  expect(screen.getByLabelText('Installed API endpoint')).toHaveTextContent('https://installed.example.test/api/v1');
  await integrationStep('Describe');
  fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Keep this unsent revision request' } });
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{"openapi":"3.1.0","paths":{}}' } });
  await userEvent.upload(screen.getByLabelText('Upload API documents'), new File(['{"openapi":"3.1.0","paths":{}}'], 'pending.json', { type: 'application/json' }));
  await screen.findByText('pending.json');
  await integrationStep('Connect');
  fireEvent.change(endpoint, { target: { value: 'http://appliance.example.test:8080/api/v1' } });
  const acknowledgement = screen.getByRole('checkbox', { name: /I understand HTTP exposes credentials and API payloads/ });
  expect(acknowledgement).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Save API endpoint' })).toBeDisabled();
  await userEvent.click(acknowledgement);
  await userEvent.click(screen.getByRole('button', { name: 'Save API endpoint' }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: 'endpoint', definition: { ...definition,
    endpoint_binding: { server_scope: scope, api_base_url: 'http://appliance.example.test:8080/api/v1', insecure_http_acknowledged: true } } }));
  expect(current.draft.servers).toEqual([documented]); expect(current.draft.operations[0].effective_servers).toEqual([{ url: documented }]);
  await integrationStep('Describe');
  expect(screen.getByLabelText('Request or revision')).toHaveValue('Keep this unsent revision request');
  expect(screen.getByLabelText('Paste documentation')).toHaveValue('{"openapi":"3.1.0","paths":{}}');
  expect(within(screen.getByRole('list', { name: 'Uploaded API documents' })).getByText('pending.json')).toBeInTheDocument();
  await integrationStep('Connect');
  expect(screen.getByLabelText('Candidate actual API origins')).toHaveTextContent('http://appliance.example.test:8080');
  expect(screen.getByLabelText('Installed API endpoint')).toHaveTextContent('https://installed.example.test/api/v1');
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate', 'custom_integrations_set_enabled', 'custom_integrations_build'].includes(name))).toBe(false);
});
