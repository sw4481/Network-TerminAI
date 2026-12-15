import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord, CustomIntegrationAuthentication } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep, integrationDetails } from './customIntegrationTestNavigation';

const definition: CustomIntegrationDefinition = {
  name: 'Authentication API', description: 'Native-owned authentication catalog', instructions: '', servers: ['https://api.example.test'],
  auth: { type: 'basic' }, fields: [], operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true, connection_test_without_arguments: true }],
  test_operation: 'health', sources: ['api.yaml'], warnings: [], coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 },
};
const basic = { id: 'basic', type: 'basic' as const, supported: true, reason: null, configured: true,
  fields: [{ name: 'username', label: 'Username' }, { name: 'password', label: 'Password' }] };
function makeRecord(scheme: CustomIntegrationAuthentication['schemes'][number] = basic) {
  return {
    id: 'auth', draft: definition, active: definition, values: { vault_envelope_id: 'envelope', reviewed_reads: ['health'], auth: { selections: { health: 0 }, oauth: {} } },
    configured: true, tested: true, enabled: true, architect_enabled: true, revision: 1,
    authentication: { schemes: [scheme], operations: [{ id: 'health', selection: 0, alternatives: [{ index: 0, scheme_ids: [scheme.id], scopes: {}, supported: true, reason: null }] }],
      api_origins: ['https://api.example.test'], ca_origins: ['https://api.example.test'], configured: true, vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [] },
  } as CustomIntegrationRecord;
}
let current: CustomIntegrationRecord;
const baseInvoke = async (command: string, args?: Record<string, unknown>) => {
  if (command === 'custom_integrations_list') return [current];
  if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Synthetic Envelope' }];
  if (command === 'custom_integrations_save') return { ...current, draft: args?.definition };
  if (command === 'custom_integrations_configure') return { ...current, configured: true, enabled: false, tested: false, architect_enabled: false, revision: current.revision + 1 };
  if (command === 'agents_list') return [];
  return null;
};
async function open() {
  const view = render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Authentication API — active' });
  await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'auth');
  await integrationStep('Connect');
  return view;
}
beforeEach(() => { current = makeRecord(); invoke.mockReset(); invoke.mockImplementation(baseInvoke); });

describe('issue #28 native authentication and public CA UI (synthetic IPC)', () => {
  it.each([
    { id: 'HeaderKey', type: 'api_key', name: 'X-Access-Key', location: 'header', field: 'api_key', label: 'API key' },
    { id: 'QueryKey', type: 'api_key', name: 'access_key', location: 'query', field: 'api_key', label: 'API key' },
    { id: 'BearerAuth', type: 'bearer', field: 'token', label: 'Bearer token' },
  ])('uses native $type/$location metadata and keeps raw credential fields out of connection values', async scheme => {
    current = makeRecord({ ...scheme, supported: true, reason: null, configured: true, fields: [{ name: scheme.field, label: scheme.label }] } as typeof basic);
    await open();
    const group = screen.getByRole('group', { name: `Credentials for ${scheme.id}` });
    const input = within(group).getByLabelText(scheme.label);
    expect(input).toHaveAttribute('type', 'password'); expect(input).toHaveValue('');
    if (scheme.location) expect(group).toHaveTextContent(`Sent in ${scheme.location}: ${scheme.name}`);
    expect(group).toHaveTextContent(/Stored credentials configured/);
    await userEvent.type(input, 'RAW-AUTH-SECRET');
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.credentials).toEqual({ schemes: { [scheme.id]: { [scheme.field]: 'RAW-AUTH-SECRET' } } });
    expect(configured.values.auth).toEqual({ selections: { health: 0 }, oauth: {} });
    expect(JSON.stringify(configured.values)).not.toContain('RAW-AUTH-SECRET');
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    await integrationStep('Connect');
  });
  it('requires an explicit supported native OR choice, keeps AND diagnostics visible and supports deliberate public None without a vault', async () => {
    const header = { id: 'HeaderKey', type: 'api_key' as const, supported: true, configured: false, reason: null, fields: [{ name: 'api_key', label: 'API key' }], name: 'X-Api-Key', location: 'header' as const };
    current = makeRecord(header);
    current = { ...current, draft: { ...definition, auth: { type: 'unsupported' } }, configured: false, values: { reviewed_reads: ['health'] },
      authentication: { ...current.authentication!, configured: false, vault_unlocked: false, operations: [{ id: 'health', selection: null, alternatives: [
        { index: 0, scheme_ids: ['HeaderKey'], scopes: {}, supported: true, reason: null },
        { index: 1, scheme_ids: ['HeaderKey', 'basic'], scopes: {}, supported: false, reason: 'Authentication AND combinations are unsupported' },
        { index: 2, scheme_ids: [], scopes: {}, supported: true, reason: null },
      ] }] } };
    await open();
    await integrationStep('Review');
    await integrationDetails('Operation details and source evidence');
    const choice = screen.getByRole('combobox', { name: 'Authentication for GET /health (health)' });
    expect(choice).toHaveValue('');
    expect(screen.getByRole('option', { name: /Authentication AND combinations are unsupported/ })).toBeDisabled();
    expect(screen.queryByRole('group', { name: 'Credentials for HeaderKey' })).not.toBeInTheDocument();
    await integrationStep('Connect');
    const requirements = screen.getByRole('region', { name: 'Connection requirements' });
    expect(requirements).toBeVisible();
    expect(requirements).toHaveTextContent(/Choose a documented authentication method/);
    const save = screen.getByRole('button', { name: /^Save (?:connection|draft)$/ });
    expect(save).toBeDisabled();
    await userEvent.click(save);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await integrationStep('Review');
    await userEvent.selectOptions(choice, '2');
    invoke.mockImplementation((command, args) => command === 'custom_integrations_configure'
      ? Promise.resolve({ ...current, values: args.values, configured: true, tested: false, enabled: false, architect_enabled: false, revision: 2,
        authentication: { ...current.authentication!, configured: true, operations: [{ ...current.authentication!.operations[0], selection: 2 }] } }) : baseInvoke(command, args));
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_configure', { id: 'auth', values: { reviewed_reads: ['health'], auth: { selections: { health: 2 }, oauth: {} } }, credentials: { schemes: {} } });
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled();
    await integrationStep('Connect');
    expect(screen.queryByRole('group', { name: 'Credentials for HeaderKey' })).not.toBeInTheDocument();
  });
  it('reviews native OAuth URLs, client authentication and scopes without freeform token origins or secret metadata', async () => {
    current = makeRecord({ id: 'OAuthClient', type: 'oauth2', supported: true, configured: false, reason: null,
      fields: [{ name: 'client_id', label: 'Client ID' }, { name: 'client_secret', label: 'Client secret' }],
      oauth: { token_url: 'https://login.example.test/token', token_urls: ['https://login.example.test/token', 'https://regional-login.example.test/token'], scopes: ['inventory:read', 'inventory:write'], client_auth: ['basic', 'form'] } });
    current.authentication!.ca_origins.push('https://login.example.test', 'https://regional-login.example.test');
    await open();
    const group = screen.getByRole('group', { name: 'Credentials for OAuthClient' });
    const token = within(group).getByRole('combobox', { name: 'OAuth token URL' });
    expect(within(token).getAllByRole('option')).toHaveLength(2);
    await userEvent.selectOptions(token, 'https://regional-login.example.test/token');
    expect(group).toHaveTextContent('Token origin: https://regional-login.example.test');
    await userEvent.selectOptions(within(group).getByRole('combobox', { name: 'OAuth client authentication' }), 'form');
    await userEvent.click(within(group).getByRole('checkbox', { name: 'Scope inventory:read' }));
    await userEvent.type(within(group).getByLabelText('Client ID'), 'PRIVATE-CLIENT-ID');
    await userEvent.type(within(group).getByLabelText('Client secret'), 'PRIVATE-CLIENT-SECRET');
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/Review.*OAuth token URL/i);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await userEvent.click(within(group).getByRole('checkbox', { name: 'I reviewed the token URL, origin, scopes and client authentication' }));
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.values.auth.oauth).toEqual({ OAuthClient: { token_url: 'https://regional-login.example.test/token', client_auth: 'form', scopes: ['inventory:read'], reviewed: true } });
    expect(configured.credentials).toEqual({ schemes: { OAuthClient: { client_id: 'PRIVATE-CLIENT-ID', client_secret: 'PRIVATE-CLIENT-SECRET' } } });
    expect(JSON.stringify(configured.values)).not.toContain('PRIVATE-');
    expect(within(group).getByLabelText('Client secret')).toHaveValue('');
  });
  it('preserves untouched individual fields by omission and sends only the explicit nonblank replacement', async () => {
    await open();
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_configure').at(-1)![1].credentials).toEqual({ schemes: {} });
    const group = screen.getByRole('group', { name: 'Credentials for basic' });
    await userEvent.type(within(group).getByLabelText('Username'), 'replacement-user');
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_configure').at(-1)![1].credentials).toEqual({ schemes: { basic: { username: 'replacement-user' } } });
    expect(within(group).getByLabelText('Password')).toHaveValue('');
  });
  it('confirms credential removal inline and changes stored status only after native acknowledgement', async () => {
    let acknowledge!: (value: CustomIntegrationRecord) => void;
    invoke.mockImplementation((command, args) => command === 'custom_integrations_clear_credentials'
      ? new Promise(resolve => { acknowledge = resolve; }) : baseInvoke(command, args));
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Clear stored credentials…' }));
    const confirmation = screen.getByRole('group', { name: 'Confirm credential removal' });
    expect(confirmation).toHaveTextContent(/disable.*Network Architect.*pending requests/i);
    expect(confirmation).toHaveTextContent(/does not undo remote/i);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_clear_credentials')).toBe(false);
    await userEvent.click(within(confirmation).getByRole('button', { name: 'Clear credentials and disable integration' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_clear_credentials', { id: 'auth' });
    expect(screen.getByText(/Native credential status: configured/)).toBeInTheDocument();
    expect(screen.queryByText(/Stored credentials cleared;/)).not.toBeInTheDocument();
    await act(async () => acknowledge({ ...current, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 2,
      authentication: { ...current.authentication!, configured: false, schemes: [{ ...basic, configured: false }] } }));
    expect(await screen.findByText(/Stored credentials cleared;/)).toBeInTheDocument();
    expect(screen.getByText(/Native credential status: not configured/)).toBeInTheDocument();
    await integrationStep('Activate');
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).not.toBeChecked();
    await integrationStep('Connect');
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Connect');
    expect(screen.queryByRole('group', { name: 'Confirm credential removal' })).not.toBeInTheDocument();
  });
  it('keeps confirmed credential status and recovery controls when locked-vault removal fails', async () => {
    current.authentication!.vault_unlocked = false;
    invoke.mockImplementation((command, args) => command === 'custom_integrations_clear_credentials'
      ? Promise.reject(new Error('Vault locked. Unlock the selected envelope and retry.')) : baseInvoke(command, args));
    await open();
    expect(screen.getByText(/Vault locked.*Open the Vault view/)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Clear stored credentials…' }));
    await userEvent.click(screen.getByRole('button', { name: 'Clear credentials and disable integration' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/Unlock.*retry/);
    expect(screen.getByText(/Native credential status: configured/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Keep credentials' })).toBeEnabled();
    expect(screen.queryByText(/Stored credentials cleared;/)).not.toBeInTheDocument();
  });
  it.each([
    ['private key', '-----BEGIN PRIVATE KEY-----\nPRIVATE\n-----END PRIVATE KEY-----', /public.*CA.*certificate|private key/i],
    ['size', 'x'.repeat(256 * 1024 + 1), /256 KiB/],
    ['certificate count', '-----BEGIN CERTIFICATE-----\nYQ==\n-----END CERTIFICATE-----\n'.repeat(9), /8.*certificates/],
  ])('rejects a public CA %s violation without changing native trust or making product calls', async (_kind, text, error) => {
    await open();
    await userEvent.upload(screen.getByLabelText('Trusted server certificate / CA bundle file'), new File([text], 'untrusted.pem', { type: 'application/x-pem-file' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(error);
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('saves user-selected public CA bytes only for the exact native-known origin, never for a separate token origin', async () => {
    current.authentication!.ca_origins.push('https://login.example.test');
    const pem = '-----BEGIN CERTIFICATE-----\nYQ==\n-----END CERTIFICATE-----\n';
    invoke.mockImplementation((command, args) => command === 'custom_integrations_configure'
      ? Promise.resolve({ ...current, configured: true, tested: false, enabled: false, architect_enabled: false, revision: 2,
        authentication: { ...current.authentication!, tls: [{ origin: 'https://api.example.test', configured: true }] } }) : baseInvoke(command, args));
    await open();
    const origin = screen.getByRole('combobox', { name: 'Certificate trust origin' });
    expect(within(origin).getAllByRole('option')).toHaveLength(2);
    await userEvent.selectOptions(origin, 'https://api.example.test');
    await userEvent.upload(screen.getByLabelText('Trusted server certificate / CA bundle file'), new File([pem], 'public-root.pem', { type: 'application/x-pem-file' }));
    expect(await screen.findByText(/public-root.pem/)).toBeInTheDocument();
    expect(document.body.textContent).not.toContain(pem);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.values.tls).toEqual([{ origin: 'https://api.example.test', ca_pem: pem }]);
    expect(configured.values.tls.some((entry: { origin: string }) => entry.origin === 'https://login.example.test')).toBe(false);
    expect(screen.getByText('https://api.example.test — trusted server certificates configured.')).toBeInTheDocument();
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Activate replacement' })).toBeDisabled();
    await integrationStep('Connect');
  });
  it('keeps pending certificate material out of the AI request and source definition', async () => {
    const pem = '-----BEGIN CERTIFICATE-----\nYQ==\n-----END CERTIFICATE-----\n';
    await open();
    await userEvent.upload(screen.getByLabelText('Trusted server certificate / CA bundle file'), new File([pem], 'private-connection-root.pem', { type: 'application/x-pem-file' }));
    await screen.findByText(/private-connection-root.pem/);
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? new Promise(() => {}) : baseInvoke(command));
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve the public description' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(JSON.stringify(args)).not.toContain('BEGIN CERTIFICATE');
    expect(JSON.stringify(args)).not.toContain('private-connection-root.pem');
    expect(args).not.toHaveProperty('tls');
  });
  it('queues explicit removal for a previously trusted origin and waits for configuration acknowledgement', async () => {
    current.authentication!.tls = [{ origin: 'https://old.example.test', configured: true }];
    let acknowledge!: (value: CustomIntegrationRecord) => void;
    invoke.mockImplementation((command, args) => command === 'custom_integrations_configure'
      ? new Promise(resolve => { acknowledge = resolve; }) : baseInvoke(command, args));
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Remove trust for https://old.example.test' }));
    expect(screen.getByText('https://old.example.test — trusted server certificates configured.')).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1].values.tls).toEqual([{ origin: 'https://old.example.test', clear: true }]);
    expect(screen.getByText('https://old.example.test — trusted server certificates configured.')).toBeInTheDocument();
    await act(async () => acknowledge({ ...current, tested: false, enabled: false, architect_enabled: false, revision: 2, authentication: { ...current.authentication!, tls: [] } }));
    expect(screen.queryByText('https://old.example.test — trusted server certificates configured.')).not.toBeInTheDocument();
  });
  it('shows native realm re-entry requirements and never carries pending fields into another authentication choice', async () => {
    current.authentication!.requires_reentry = true;
    current.authentication!.reentry_reason = 'Destination origin changed';
    current.authentication!.schemes.push({ id: 'BearerAuth', type: 'bearer', supported: true, configured: false, reason: null, fields: [{ name: 'token', label: 'Bearer token' }] });
    current.authentication!.operations[0].alternatives.push({ index: 1, scheme_ids: ['BearerAuth'], scopes: {}, supported: true, reason: null });
    invoke.mockImplementation((command, args) => command === 'custom_integrations_configure'
      ? Promise.reject(new Error('Full credential re-entry required for the changed authentication context.')) : baseInvoke(command, args));
    await open();
    expect(screen.getByText(/Credential re-entry required: Destination origin changed/)).toBeInTheDocument();
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Connect');
    await userEvent.type(within(screen.getByRole('group', { name: 'Credentials for basic' })).getByLabelText('Password'), 'OLD-PRIVATE-PASSWORD');
    await integrationStep('Review');
    await integrationDetails('Operation details and source evidence');
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Authentication for GET /health (health)' }), '1');
    await integrationStep('Connect');
    const bearer = screen.getByLabelText('Bearer token');
    expect(bearer).toHaveValue('');
    expect(bearer).toBeRequired();
    expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent('Enter Bearer token.');
    const save = screen.getByRole('button', { name: /^Save (?:connection|draft)$/ });
    expect(save).toBeDisabled();
    await userEvent.click(save);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    expect(JSON.stringify(invoke.mock.calls)).not.toContain('OLD-PRIVATE-PASSWORD');
    await userEvent.type(bearer, 'NEW-SYNTHETIC-BEARER');
    expect(save).toBeEnabled();
    await userEvent.click(save);
    expect(await screen.findByRole('alert')).toHaveTextContent(/Full credential re-entry required/);
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.credentials).toEqual({ schemes: { BearerAuth: { token: 'NEW-SYNTHETIC-BEARER' } } });
    expect(JSON.stringify(configured)).not.toContain('OLD-PRIVATE-PASSWORD');
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Connect');
  });
  it('persists a replacement catalog for native authentication review before any connection configuration', async () => {
    const replacement = { ...definition, name: 'Service B', servers: ['https://service-b.example.test'] };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_import') return Promise.resolve({ reply: 'Imported B', definition: replacement, questions: [] });
      if (command === 'custom_integrations_save') return Promise.resolve({ ...current, draft: args!.definition, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 2,
        authentication: { ...current.authentication!, api_origins: ['https://service-b.example.test'], ca_origins: ['https://service-b.example.test'], configured: false, requires_reentry: true, reentry_reason: 'Destination origin changed' } });
      return baseInvoke(command, args);
    });
    await open();
    await userEvent.type(screen.getByLabelText('Password'), 'PRIVATE-SERVICE-A-PASSWORD');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'Service B specification' } });
    await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
    await screen.findByRole('heading', { name: 'Service B' });
    expect(screen.queryByLabelText('Password')).not.toBeInTheDocument();
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(screen.getByText(/Review the native authentication choices/)).toBeInTheDocument();
    expect(screen.getByLabelText('Password')).toHaveValue('');
    expect(screen.getByText(/API origins: https:\/\/service-b.example.test/)).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
  });
  it('does not treat an unsupported-only security contract as public None when no vault is selected', async () => {
    current = makeRecord({ id: 'UnknownAuth', type: 'unsupported', supported: false, configured: false, reason: 'Unknown authentication scheme', fields: [] });
    current = { ...current, configured: false, values: { reviewed_reads: [] }, draft: { ...definition, auth: { type: 'unsupported' }, operations: [{ ...definition.operations[0], unsupported_reason: 'Unknown authentication scheme' }] },
      authentication: { ...current.authentication!, configured: false, vault_unlocked: false, operations: [{ id: 'health', selection: null, alternatives: [{ index: 0, scheme_ids: ['UnknownAuth'], scopes: {}, supported: false, reason: 'Unknown authentication scheme' }] }] } };
    await open();
    expect(screen.getByRole('button', { name: 'Save connection' })).toBeDisabled();
    await integrationStep('Review');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: 'auth', definition: {
      ...current.draft, test_operation: null, operations: current.draft.operations.map(operation => ({ ...operation, read_only: false })),
    } });
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Connect');
  });
  it.each(['vault', 'string', 'enum', 'boolean', 'integer', 'number'])('clears pending credentials at the shared realm boundary when %s settings change', async kind => {
    current.draft = { ...definition, fields: [
      { key: 'tenant', source_id: 'tenant', label: 'Tenant', location: 'header', name: 'X-Tenant', type: 'string', default: 'tenant-a' },
      { key: 'mode', source_id: 'mode', label: 'Mode', location: 'query', name: 'mode', type: 'string', default: 'audit', enum: ['audit', 'strict'] },
      { key: 'flag', source_id: 'flag', label: 'Flag', location: 'query', name: 'flag', type: 'boolean', default: false },
      { key: 'limit', source_id: 'limit', label: 'Limit', location: 'query', name: 'limit', type: 'integer', default: 0 },
      { key: 'ratio', source_id: 'ratio', label: 'Ratio', location: 'query', name: 'ratio', type: 'number', default: 1.5 },
    ] };
    invoke.mockImplementation((command, args) => command === 'vault_list_envelopes' ? Promise.resolve([{ id: 'envelope', name: 'Synthetic Envelope' }, { id: 'other', name: 'Other Envelope' }]) : baseInvoke(command, args));
    await open();
    await userEvent.type(screen.getByLabelText('Password'), 'OLD-REALM-PRIVATE-SECRET');
    if (kind === 'vault') await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Vault envelope' }), 'other');
    if (kind === 'string') fireEvent.change(screen.getByLabelText('Tenant'), { target: { value: 'tenant-b' } });
    if (kind === 'enum') await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Mode' }), screen.getByRole('option', { name: 'strict', exact: true }));
    if (kind === 'boolean') await userEvent.click(screen.getByRole('checkbox', { name: 'Flag' }));
    if (kind === 'integer') fireEvent.change(screen.getByRole('spinbutton', { name: 'Limit' }), { target: { value: '1' } });
    if (kind === 'number') fireEvent.change(screen.getByRole('spinbutton', { name: 'Ratio' }), { target: { value: '2.5' } });
    expect(screen.getByLabelText('Password')).toHaveValue('');
    expect(screen.getByText(/realm changed.*Re-enter.*credentials/i)).toBeInTheDocument();
    await integrationStep('Connect');
    const save = screen.getByRole('button', { name: /^Save (?:connection|draft)$/ });
    if (kind === 'vault') {
      expect(screen.getByLabelText('Username')).toBeRequired();
      expect(screen.getByLabelText('Password')).toBeRequired();
      expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent('Enter Username.');
      expect(screen.getByRole('region', { name: 'Connection requirements' })).toHaveTextContent('Enter Password.');
      expect(save).toBeDisabled();
      await userEvent.click(save);
      expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
      await userEvent.type(screen.getByLabelText('Username'), 'NEW-VAULT-SYNTHETIC-USER');
      await userEvent.type(screen.getByLabelText('Password'), 'NEW-VAULT-SYNTHETIC-PASSWORD');
      expect(save).toBeEnabled();
    }
    await userEvent.click(save);
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.credentials).toEqual(kind === 'vault'
      ? { schemes: { basic: { username: 'NEW-VAULT-SYNTHETIC-USER', password: 'NEW-VAULT-SYNTHETIC-PASSWORD' } } }
      : { schemes: {} });
    if (kind === 'vault') expect(configured.values.vault_envelope_id).toBe('other');
    expect(JSON.stringify(configured)).not.toContain('OLD-REALM-PRIVATE-SECRET');
  });
  it.each([true, false])('uses native stale-cipher evidence rather than overall anonymous configuration for Clear visibility: stale=%s', async stale => {
    current.authentication = { ...current.authentication!, configured: true, requires_reentry: stale, reentry_reason: stale ? 'Stored credential context is incompatible' : null,
      schemes: stale ? [{ ...basic, configured: false }] : [],
      operations: [{ id: 'health', selection: stale ? 0 : 1, alternatives: [{ index: stale ? 0 : 1, scheme_ids: stale ? ['basic'] : [], scopes: {}, supported: true, reason: null }] }] };
    if (!stale) current.values = { reviewed_reads: ['health'], auth: { selections: { health: 1 }, oauth: {} } };
    invoke.mockImplementation((command, args) => command === 'custom_integrations_clear_credentials'
      ? Promise.resolve({ ...current, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 2,
        authentication: { ...current.authentication!, configured: false, requires_reentry: false } }) : baseInvoke(command, args));
    await open();
    if (!stale) { expect(screen.queryByRole('button', { name: 'Clear stored credentials…' })).not.toBeInTheDocument(); return; }
    await userEvent.click(screen.getByRole('button', { name: 'Clear stored credentials…' }));
    await userEvent.click(screen.getByRole('button', { name: 'Clear credentials and disable integration' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_clear_credentials', { id: 'auth' });
    expect(await screen.findByText(/Stored credentials cleared;/)).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
  });
  it('gates credential entry for a new imported Basic catalog until its persisted native summary is reviewed', async () => {
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([]);
      if (command === 'custom_integrations_import') return Promise.resolve({ reply: 'Imported', definition, questions: [] });
      if (command === 'custom_integrations_save') return Promise.resolve({ ...current, active: null, enabled: false, tested: false, configured: false, draft: args!.definition,
        authentication: { ...current.authentication!, configured: false, schemes: [{ ...basic, configured: false }] } });
      return baseInvoke(command, args);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'Basic API specification' } });
    await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
    await screen.findByRole('heading', { name: 'Authentication API' });
    expect(screen.queryByLabelText('Username')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Password')).not.toBeInTheDocument();
    expect(screen.getByText(/Save this imported draft.*native authentication choices/i)).toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('list', { name: 'Documented operations' })).toHaveTextContent('GET /health');
    await integrationStep('Connect');
    await userEvent.click(screen.getByRole('button', { name: /^Save (?:connection|draft)$/ }));
    expect(screen.getByRole('combobox', { name: 'Vault envelope' })).toBeEnabled();
    expect(screen.getByRole('group', { name: 'Credentials for basic' })).toBeInTheDocument();
    expect(screen.getByLabelText('Password')).toHaveValue('');
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
  });
  it('refreshes ordinary native vault-unlock status on reselect without requiring a builder job', async () => {
    const locked = { ...current, authentication: { ...current.authentication!, vault_unlocked: false } };
    const other = { ...makeRecord(), id: 'other', draft: { ...definition, name: 'Other API' } };
    let records = [locked, other];
    invoke.mockImplementation((command, args) => command === 'custom_integrations_list' ? Promise.resolve(records) : baseInvoke(command, args));
    await open();
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Connect');
    const picker = screen.getByRole('combobox', { name: 'Saved integrations' });
    await userEvent.selectOptions(picker, 'other');
    records = [{ ...locked, authentication: { ...locked.authentication, vault_unlocked: true } }, other];
    await userEvent.selectOptions(picker, 'auth');
    await integrationStep('Test');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled());
    expect(screen.queryByText(/Vault locked.*Open the Vault view/)).not.toBeInTheDocument();
    expect(screen.getByLabelText('Password')).toHaveValue('');
  });
  it('merges ordinary auth status while preserving dirty B inputs and ignores a late A refresh', async () => {
    const draft = { ...definition, name: 'Other API', servers: ['https://other.example.test'], fields: [{ key: 'tenant', source_id: 'tenant', label: 'Tenant', location: 'header' as const, name: 'X-Tenant', type: 'string' as const, default: 'native-b' }],
      operations: [...definition.operations, { id: 'details', method: 'GET', path: '/details', read_only: true, connection_test_without_arguments: true }] };
    const other = { ...makeRecord(), id: 'other', draft, values: { ...current.values, reviewed_reads: ['health', 'details'], settings: { tenant: 'saved-b' } },
      authentication: { ...current.authentication!, api_origins: ['https://other.example.test'], ca_origins: ['https://other.example.test'], vault_unlocked: false,
        operations: [...current.authentication!.operations, { ...current.authentication!.operations[0], id: 'details' }] } };
    let requests = 0;
    let finishA!: (value: CustomIntegrationRecord[]) => void;
    let finishB!: (value: CustomIntegrationRecord[]) => void;
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') {
        requests++;
        if (requests === 2) return new Promise(resolve => { finishA = resolve; });
        if (requests === 3) return new Promise(resolve => { finishB = resolve; });
        return Promise.resolve([current, other]);
      }
      return baseInvoke(command, args);
    });
    await open();
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'other');
    await integrationStep('Connect');
    fireEvent.change(screen.getByLabelText('Tenant'), { target: { value: 'edited-b' } });
    await integrationStep('Test');
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Connection test operation' }), 'details');
    await integrationStep('Review');
    await integrationDetails('Operation details and source evidence');
    await userEvent.click(screen.getByRole('checkbox', { name: 'I reviewed GET /health as non-mutating' }));
    await integrationStep('Connect');
    await userEvent.type(screen.getByLabelText('Password'), 'B-PENDING-PRIVATE-SECRET');
    await act(async () => finishB([current, { ...other, authentication: { ...other.authentication, vault_unlocked: true } }]));
    expect(screen.queryByText(/Vault locked.*Open the Vault view/)).not.toBeInTheDocument();
    expect(screen.getByLabelText('Tenant')).toHaveValue('edited-b');
    expect(screen.getByLabelText('Password')).toHaveValue('B-PENDING-PRIVATE-SECRET');
    await integrationStep('Test');
    expect(screen.getByRole('combobox', { name: 'Connection test operation' })).toHaveValue('details');
    await integrationStep('Review');
    expect(screen.getByRole('checkbox', { name: 'I reviewed GET /health as non-mutating' })).not.toBeChecked();
    await act(async () => finishA([current, other]));
    expect(screen.getByRole('heading', { name: 'Other API' })).toBeInTheDocument();
    await integrationStep('Connect');
    expect(screen.getByLabelText('Password')).toHaveValue('B-PENDING-PRIVATE-SECRET');
    expect(screen.getByRole('combobox', { name: 'Saved integrations' })).toHaveValue('other');
  });
  it('clears pending credentials and requires native review when a late refresh reports an external realm change', async () => {
    current.draft = { ...definition, fields: [{ key: 'tenant', source_id: 'tenant', label: 'Tenant', location: 'header', name: 'X-Tenant', type: 'string', default: 'native-a' }] };
    let requests = 0;
    let finish!: (value: CustomIntegrationRecord[]) => void;
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return ++requests === 2 ? new Promise(resolve => { finish = resolve; }) : Promise.resolve([current]);
      return baseInvoke(command, args);
    });
    await open();
    fireEvent.change(screen.getByLabelText('Tenant'), { target: { value: 'keep-local-edit' } });
    await userEvent.type(screen.getByLabelText('Password'), 'REALM-A-PENDING-SECRET');
    const changed = { ...current, revision: 2, draft: { ...current.draft, servers: ['https://changed.example.test'] },
      authentication: { ...current.authentication!, api_origins: ['https://changed.example.test'], ca_origins: ['https://changed.example.test'], requires_reentry: true, reentry_reason: 'Native destination context changed' } };
    await act(async () => finish([changed]));
    expect(screen.getByLabelText('Tenant')).toHaveValue('keep-local-edit');
    expect(screen.queryByLabelText('Password')).not.toBeInTheDocument();
    expect(screen.getByText(/realm changed externally.*credentials.*cleared/i)).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
  });
  it('does not send pending native authentication credentials into metadata generation', async () => {
    current = makeRecord();
    await open();
    const credentials = screen.getByRole('group', { name: 'Credentials for basic' });
    await userEvent.type(within(credentials).getByLabelText('Password'), 'PRIVATE-PENDING-PASSWORD');
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? new Promise(() => {}) : baseInvoke(command));
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve the public description' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(JSON.stringify(args)).not.toContain('PRIVATE-PENDING-PASSWORD');
    expect(args).not.toHaveProperty('credentials');
    expect(args).not.toHaveProperty('authentication');
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_configure')).toBe(false);
  });
});
