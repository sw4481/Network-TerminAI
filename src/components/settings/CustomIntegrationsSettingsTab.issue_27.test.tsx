import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep, integrationDetails } from './customIntegrationTestNavigation';

const definition: CustomIntegrationDefinition = {
  name: 'Builder API', description: 'Native canonical catalogue', instructions: '', servers: ['https://builder.example.test'],
  auth: { type: 'basic' }, fields: [], operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true }],
  test_operation: 'health', sources: ['api.yaml'], warnings: [], coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 },
};
const record: CustomIntegrationRecord = {
  id: 'builder', draft: definition, active: definition, values: { reviewed_reads: ['health'], vault_envelope_id: 'envelope' },
  configured: true, tested: true, enabled: true, architect_enabled: false, revision: 1,
};
const baseInvoke = async (command: string) => {
  if (command === 'custom_integrations_list') return [record];
  if (command === 'vault_list_envelopes') return [{ id: 'envelope', name: 'Synthetic Envelope' }];
  if (command === 'custom_integrations_save' || command === 'custom_integrations_configure') return record;
  return null;
};
async function openSaved(item = record) {
  invoke.mockImplementation(command => command === 'custom_integrations_list' ? Promise.resolve([item]) : baseInvoke(command));
  const view = render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  await screen.findByRole('option', { name: 'Builder API — active' });
  await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), item.id);
  await integrationStep('Connect');
  return view;
}
beforeEach(() => { invoke.mockReset(); invoke.mockImplementation(baseInvoke); });

describe('issue #27 persistent metadata builder UI (synthetic IPC)', () => {
  it('configures canonical header/query scalar settings with their JSON types, preserving zero/false and keeping secrets separate', async () => {
    const fields = [
      { key: 'tenant', source_id: 'tenant', label: 'Tenant header', location: 'header', name: 'X-Tenant', type: 'string', required: true, secret: false, default: 'source-tenant', schema: { type: 'string' }, operation_ids: ['health'] },
      { key: 'mode', source_id: 'mode', label: 'Read mode', location: 'query', name: 'mode', type: 'string', required: true, secret: false, default: 'audit', enum: ['audit', 'strict'], schema: { type: 'string', enum: ['audit', 'strict'] }, operation_ids: ['health'] },
      { key: 'enabled', source_id: 'enabled', label: 'Include inactive', location: 'query', name: 'enabled', type: 'boolean', required: true, secret: false, default: false, schema: { type: 'boolean' }, operation_ids: ['health'] },
      { key: 'limit', source_id: 'limit', label: 'Result limit', location: 'query', name: 'limit', type: 'integer', required: true, secret: false, default: 0, schema: { type: 'integer', minimum: 0 }, operation_ids: ['health'] },
      { key: 'ratio', source_id: 'ratio', label: 'Sample ratio', location: 'query', name: 'ratio', type: 'number', required: false, secret: false, default: 1.5, schema: { type: 'number' }, operation_ids: ['health'] },
      { key: 'api_secret', label: 'API secret', location: 'header', name: 'X-Secret', secret: true, default: 'SOURCE-SECRET-MUST-NOT-APPEAR' },
    ];
    const draft = { ...definition, fields } as CustomIntegrationDefinition;
    await openSaved({ ...record, draft, values: { ...record.values, settings: { tenant: 'saved-tenant' } } });
    expect(screen.getByLabelText('Tenant header')).toHaveValue('saved-tenant');
    expect(screen.getByRole('combobox', { name: 'Read mode' })).toHaveDisplayValue('audit');
    expect(screen.getByRole('checkbox', { name: 'Include inactive' })).not.toBeChecked();
    expect(screen.getByRole('spinbutton', { name: 'Result limit' })).toHaveValue(0);
    expect(screen.getByRole('spinbutton', { name: 'Sample ratio' })).toHaveValue(1.5);
    expect(screen.getByLabelText('API secret')).toHaveValue('');
    expect(document.body.textContent).not.toContain('SOURCE-SECRET-MUST-NOT-APPEAR');
    fireEvent.change(screen.getByLabelText('Tenant header'), { target: { value: 'configured-tenant' } });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Read mode' }), screen.getByRole('option', { name: 'strict', exact: true }));
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Result limit' }), { target: { value: '0' } });
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Sample ratio' }), { target: { value: '0.25' } });
    await userEvent.type(screen.getByLabelText('API secret'), 'entered-secret');
    await integrationStep('Review');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_configure', {
      id: 'builder', values: { vault_envelope_id: 'envelope', reviewed_reads: ['health'], settings: { tenant: 'configured-tenant', mode: 'strict', enabled: false, limit: 0, ratio: 0.25 } },
      credentials: { api_secret: 'entered-secret' },
    });
  });
  it('restores persisted conversation, questions and source documents without leaking connection values into the next AI turn', async () => {
    const messages = [{ role: 'user' as const, content: 'Use a useful API title' }, { role: 'assistant' as const, content: 'Which tenant label should I use?' }];
    const documents = [{ name: 'api.yaml', text: 'openapi: 3.1.0\npaths: {}' }];
    await openSaved({ ...record, values: { ...record.values, settings: { tenant: 'PRIVATE-CONNECTION-VALUE' } },
      builder: { messages, documents, questions: ['Which region label?'], job_id: '00000000-0000-4000-8000-000000000001', status: 'completed', generation: 1 } });
    await integrationStep('Describe');
    expect(screen.getByRole('list', { name: 'Conversation' })).toHaveTextContent('Which tenant label should I use?');
    expect(screen.getByRole('list', { name: 'Questions' })).toHaveTextContent('Which region label?');
    expect(screen.getByText('api.yaml', { selector: '.custom-integration-uploads span' })).toBeInTheDocument();
    await integrationStep('Connect');
    await userEvent.type(screen.getByLabelText('Password'), 'PRIVATE-UNSAVED-PASSWORD');
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? new Promise(() => {}) : baseInvoke(command));
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Call it Regional Inventory' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(args).toMatchObject({ id: 'builder', message: 'Call it Regional Inventory', documents: [], history: messages });
    expect(screen.getByText('api.yaml', { selector: '.custom-integration-uploads span' })).toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Questions' })).toHaveTextContent('Which region label?');
    expect(args.current.operations).toEqual(definition.operations);
    expect(args.current.sources).toEqual(definition.sources);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_import_public')).toBe(false);
    expect(args.jobId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i);
    expect(JSON.stringify(args)).not.toContain('PRIVATE-');
    expect(screen.getByRole('button', { name: 'Cancel generation' })).toBeEnabled();
  });
  it('shows independent native progress and cancels the local job while ignoring its late completed promise', async () => {
    let finish!: (value: unknown) => void;
    let jobId = '';
    await openSaved();
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', phase: 'Waiting for configured provider', record: null });
      if (command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: 'cancelled', record });
      return baseInvoke(command);
    });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve the metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(screen.getByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    await screen.findByText('Waiting for configured provider', {}, { timeout: 3000 });
    expect(invoke).toHaveBeenCalledWith('custom_integrations_builder_status', { jobId });
    await userEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_builder_cancel', { jobId });
    expect(await screen.findByText(/Generation cancelled.*no remote rollback/i)).toBeInTheDocument();
    finish({ reply: 'Late answer', definition: { ...definition, name: 'Obsolete replacement' }, questions: [], record: { ...record, draft: { ...definition, name: 'Obsolete replacement' } }, job_id: jobId, status: 'completed' });
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Cancel generation' })).not.toBeInTheDocument());
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Builder API' })).toBeInTheDocument();
    expect(screen.queryByText('Obsolete replacement')).not.toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('keeps a still-pending generation cancellable when native cancellation cannot find the job yet', async () => {
    let jobId = '';
    await openSaved();
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(() => {}); }
      if (command === 'custom_integrations_builder_status' || command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: 'unknown', record: null });
      return baseInvoke(command);
    });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await userEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
    expect(await screen.findByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    expect(screen.queryByText(/Generation cancelled;/)).not.toBeInTheDocument();
    expect(screen.getByRole('status')).toHaveTextContent(/may still be running/);
  });
  it('retains cancellation intent across an unknown acknowledgement and retries when native finds the running job', async () => {
    let jobId = '';
    let cancellations = 0;
    await openSaved();
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(() => {}); }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', record: null });
      if (command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: ++cancellations === 1 ? 'unknown' : 'cancelled', record: null });
      return baseInvoke(command);
    });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await userEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
    expect(screen.getByRole('status')).toHaveTextContent(/Cancellation requested/);
    expect(await screen.findByText(/Generation cancelled.*no remote rollback/i, {}, { timeout: 3000 })).toBeInTheDocument();
    expect(cancellations).toBe(2);
  });
  it('does not apply an old job result after selecting another saved integration', async () => {
    let finish!: (value: unknown) => void;
    let jobId = '';
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([record, other]);
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve this draft' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'other');
    await integrationStep('Review');
    finish({ reply: 'Old job answer', definition: { ...definition, name: 'Stale draft' }, questions: [], record: { ...record, draft: { ...definition, name: 'Stale draft' } }, job_id: jobId, status: 'completed' });
    await waitFor(() => expect(screen.getByRole('heading', { name: 'Other API' })).toBeInTheDocument());
    expect(screen.queryByText('Stale draft')).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Saved integrations' })).toHaveValue('other');
  });
  it('surfaces provider failure recoverably and reopens native-persisted chat/documents without replacing the installed version', async () => {
    const documents = [{ name: 'api.yaml', text: 'openapi: 3.1.0\npaths: {}' }];
    let persisted = record;
    const messages = [{ role: 'user' as const, content: 'Improve metadata' }];
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([persisted]);
      if (command === 'custom_integrations_build') {
        persisted = { ...record, builder: { messages, documents, questions: ['Which tenant name?'], job_id: args.jobId, status: 'failed', error: 'Configured AI provider unavailable. Retry generation.', generation: 1 } };
        return Promise.resolve({ reply: '', definition, questions: ['Which tenant name?'], record: persisted, job_id: args.jobId, status: 'failed', error: persisted.builder.error });
      }
      return baseInvoke(command);
    });
    const view = render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Configured AI provider unavailable');
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
    await integrationStep('Describe');
    expect(screen.getByRole('button', { name: 'Revise draft' })).toBeEnabled();
    view.unmount(); render(<CustomIntegrationsSettingsTab />);
    await screen.findByRole('option', { name: 'Builder API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'builder');
    await integrationStep('Describe');
    expect(screen.getByRole('list', { name: 'Conversation' })).toHaveTextContent('Improve metadata');
    expect(screen.getByRole('list', { name: 'Questions' })).toHaveTextContent('Which tenant name?');
    expect(screen.getByText('api.yaml', { selector: '.custom-integration-uploads span' })).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('tests reviewed fixed scalar settings only when native grants argumentless-test capability', async () => {
    const draft = { ...definition, test_operation: 'fixed', fields: [
      { key: 'tenant', source_id: 'tenant', label: 'Tenant header', type: 'string' as const, location: 'header' as const, name: 'X-Tenant', required: true, secret: false, default: 'tenant-a' },
      { key: 'limit', source_id: 'limit', label: 'Limit', type: 'integer' as const, location: 'query' as const, name: 'limit', required: true, secret: false, default: 0 },
    ], operations: [
      { id: 'fixed', method: 'GET', path: '/fixed-health', read_only: false, parameters: [{ in: 'header', name: 'X-Tenant', schema: { type: 'string' } }, { in: 'query', name: 'limit', schema: { type: 'integer' } }], connection_test_without_arguments: true },
      { id: 'dynamic', method: 'GET', path: '/dynamic', read_only: true, parameters: [{ in: 'query', name: 'runtime' }], connection_test_without_arguments: false },
      { id: 'path', method: 'GET', path: '/devices/{id}', read_only: true, parameters: [{ in: 'path', name: 'id' }], connection_test_without_arguments: false },
      { id: 'body', method: 'POST', path: '/required-body', read_only: true, request_body: { required: true }, connection_test_without_arguments: true },
      { id: 'unsupported', method: 'GET', path: '/unsupported', read_only: true, unsupported_reason: 'Unsupported serialization', connection_test_without_arguments: true },
    ] };
    const item = { ...record, draft, values: { ...record.values, reviewed_reads: ['dynamic', 'path', 'body', 'unsupported'], settings: { tenant: 'tenant-a', limit: 0 } } };
    await openSaved(item);
    await integrationStep('Test');
    const select = screen.getByRole('combobox', { name: 'Connection test operation' });
    expect(within(select).getAllByRole('option')).toHaveLength(2);
    expect(within(select).getByRole('option', { name: 'GET /fixed-health' })).toBeInTheDocument();
    for (const name of ['GET /dynamic', 'GET /devices/{id}', 'POST /required-body', 'GET /unsupported']) {
      expect(within(select).queryByRole('option', { name })).not.toBeInTheDocument();
    }
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Review');
    await integrationDetails('Operation details and source evidence');
    await userEvent.click(screen.getByRole('checkbox', { name: 'I reviewed GET /fixed-health as non-mutating' }));
    await integrationStep('Test');
    expect(within(select).getByRole('option', { name: 'GET /fixed-health' })).toBeInTheDocument();
    expect(within(select).getAllByRole('option')).toHaveLength(2);
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_save') return Promise.resolve({ ...item, draft: args.definition });
      if (command === 'custom_integrations_configure') return Promise.resolve({ ...item, values: args.values });
      if (command === 'custom_integrations_test') return Promise.resolve({ ok: true, message: 'Native health verified' });
      return baseInvoke(command);
    });
    await integrationStep('Review');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    await integrationStep('Test');
    await userEvent.click(screen.getByRole('button', { name: 'Test connection' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_test', { id: 'builder' });
  });
  it.each(['import', 'generation'])('clears service A unsaved credentials when %s replaces the connection contract with service B', async mode => {
    await openSaved();
    await userEvent.type(screen.getByLabelText('Username'), 'service-a-user');
    await userEvent.type(screen.getByLabelText('Password'), 'service-a-password');
    const replacement = { ...definition, name: 'Service B', servers: ['https://service-b.example.test'] };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_import') return Promise.resolve({ reply: 'New service catalog', definition: replacement, questions: [] });
      if (command === 'custom_integrations_build') return Promise.resolve({ reply: 'New service metadata', definition: replacement, questions: [], record: { ...record, draft: replacement }, job_id: args.jobId, status: 'completed' });
      if (command === 'custom_integrations_save') return Promise.resolve({ ...record, draft: args.definition });
      return baseInvoke(command);
    });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'New service B specification' } });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Create service B metadata' } });
    await userEvent.click(screen.getByRole('button', { name: mode === 'import' ? 'Import catalog' : 'Revise draft' }));
    await screen.findByRole('heading', { name: 'Service B' });
    await integrationStep('Connect');
    if (mode === 'import') {
      expect(screen.queryByLabelText('Username')).not.toBeInTheDocument();
      expect(screen.queryByLabelText('Password')).not.toBeInTheDocument();
      expect(screen.getByText(/Save this imported draft.*native authentication choices/i)).toBeInTheDocument();
    } else {
      expect(screen.getByLabelText('Username')).toHaveValue('');
      expect(screen.getByLabelText('Password')).toHaveValue('');
    }
    expect(screen.getByText(/Re-enter.*unsaved credentials/i)).toBeInTheDocument();
    await integrationStep('Review');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.credentials).toEqual({});
    expect(JSON.stringify(configured)).not.toContain('service-a-');
  });
  it('locks conflicting selected-draft edits during generation without blocking another integration', async () => {
    const draft = { ...definition, fields: [{ key: 'tenant', source_id: 'tenant', label: 'Tenant header', type: 'string' as const, location: 'header' as const, name: 'X-Tenant', default: 'tenant-a' }] };
    const current = { ...record, draft };
    const other = { ...current, id: 'other', draft: { ...draft, name: 'Other API' } };
    let jobId = '';
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([current, other]);
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(() => {}); }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', record: null });
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve labels' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await integrationStep('Review');
    await integrationDetails('Operation details and source evidence');
    expect(screen.getByRole('checkbox', { name: 'I reviewed GET /health as non-mutating' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Save draft' })).toBeDisabled();
    expect(screen.getByRole('searchbox', { name: 'Search documented operations' })).toBeEnabled();
    await integrationStep('Connect');
    expect(screen.getByLabelText('Tenant header')).toBeDisabled();
    expect(screen.getByLabelText('Password')).toBeDisabled();
    await integrationStep('Test');
    expect(screen.getByRole('combobox', { name: 'Connection test operation' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Activate');
    expect(screen.getByRole('checkbox', { name: 'Use in Network Architect' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeEnabled();
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'other');
    await integrationStep('Review');
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Other API' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save draft' })).toBeEnabled();
    await integrationStep('Connect');
    expect(screen.getByLabelText('Tenant header')).toBeEnabled();
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled();
  });
  it('sends and displays an explicit all-operations request for sources-only generation', async () => {
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? new Promise(() => {}) : baseInvoke(command));
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    expect(screen.getByRole('button', { name: 'Generate draft' })).toBeDisabled();
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'openapi: 3.1.0\npaths: {}' } });
    await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
    const request = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    const expected = 'Create an agent for all documented REST operations in the supplied specifications; ask for missing details.';
    expect(request.message).toBe(expected);
    expect(request.history).toEqual([]);
    expect(request.documents).toEqual([{ name: 'Pasted documentation', text: 'openapi: 3.1.0\npaths: {}' }]);
    await integrationStep('Describe');
    expect(screen.getByRole('list', { name: 'Conversation' })).toHaveTextContent(expected);
  });
  it('shows required booleans without documented defaults as unset and lets false be chosen directly', async () => {
    const draft = { ...definition, fields: [{ key: 'ack', source_id: 'ack', label: 'Require acknowledgement', type: 'boolean' as const,
      required: true, secret: false, location: 'query' as const, name: 'ack', schema: { type: 'boolean' } }] };
    await openSaved({ ...record, draft });
    const boolean = screen.getByRole('combobox', { name: 'Require acknowledgement' });
    expect(boolean).toHaveDisplayValue('Not configured');
    expect(screen.queryByRole('checkbox', { name: 'Require acknowledgement' })).not.toBeInTheDocument();
    await userEvent.selectOptions(boolean, within(boolean).getByRole('option', { name: 'False', exact: true }));
    expect(boolean).toHaveDisplayValue('False');
    await integrationStep('Review');
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    const configured = invoke.mock.calls.find(([command]) => command === 'custom_integrations_configure')![1];
    expect(configured.values.settings).toEqual({ ack: false });
    const saved = invoke.mock.calls.find(([command]) => command === 'custom_integrations_save')![1].definition;
    expect(saved.fields[0]).not.toHaveProperty('default');
  });
  it('reopens a detached running record with its original job, persisted request and Cancel control', async () => {
    let persisted = record;
    let jobId = '';
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([persisted, other]);
      if (command === 'custom_integrations_build') {
        jobId = args.jobId;
        persisted = { ...record, builder: { messages: [{ role: 'user', content: args.message }], documents: [], questions: [], job_id: jobId, status: 'running', generation: 1 } };
        return new Promise(() => {});
      }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', record_id: 'builder', record: null });
      if (command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: 'cancelled', record: { ...persisted, builder: { ...persisted.builder!, status: 'cancelled' } } });
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    const picker = screen.getByRole('combobox', { name: 'Saved integrations' });
    await userEvent.selectOptions(picker, 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Current A request' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await userEvent.selectOptions(picker, 'other');
    await userEvent.selectOptions(picker, 'builder');
    expect(await screen.findByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    await integrationStep('Describe');
    expect(screen.getByRole('list', { name: 'Conversation' })).toHaveTextContent('Current A request');
    await userEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_builder_cancel', { jobId });
  });
  it('caches native completion for a detached record without overwriting the visible integration', async () => {
    let persisted = record;
    let jobId = '';
    let finish!: (value: unknown) => void;
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([persisted, other]);
      if (command === 'custom_integrations_build') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    const picker = screen.getByRole('combobox', { name: 'Saved integrations' });
    await userEvent.selectOptions(picker, 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Finish A in background' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    await userEvent.selectOptions(picker, 'other');
    persisted = { ...record, draft: { ...definition, name: 'Finished A' }, builder: { messages: [{ role: 'assistant', content: 'Persisted A response' }], documents: [], questions: [], job_id: jobId, status: 'completed', generation: 1 } };
    finish({ reply: 'Persisted A response', definition: persisted.draft, questions: [], record: persisted, job_id: jobId, status: 'completed' });
    await screen.findByRole('option', { name: 'Finished A — active' });
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Other API' })).toBeInTheDocument();
    expect(picker).toHaveValue('other');
    await userEvent.selectOptions(picker, 'builder');
    await integrationStep('Review');
    expect(await screen.findByRole('heading', { name: 'Finished A' })).toBeInTheDocument();
    await integrationStep('Describe');
    expect(screen.getByRole('list', { name: 'Conversation' })).toHaveTextContent('Persisted A response');
  });
  it('discovers a background-created record from running native record_id without replacing the visible integration', async () => {
    let created: CustomIntegrationRecord | null = null;
    let jobId = '';
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([other, ...(created ? [created] : [])]);
      if (command === 'custom_integrations_build') {
        jobId = args.jobId;
        created = { ...record, id: 'created', draft: { ...definition, name: 'New API Draft' }, active: null, enabled: false,
          builder: { messages: [{ role: 'user', content: args.message }], documents: [], questions: [], job_id: jobId, status: 'running', generation: 1 } };
        return new Promise(() => {});
      }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', record_id: 'created', record: null });
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Other API — active' });
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Create a new API agent' } });
    await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
    const picker = screen.getByRole('combobox', { name: 'Saved integrations' });
    await userEvent.selectOptions(picker, 'other');
    await screen.findByRole('option', { name: 'New API Draft — inactive' }, { timeout: 3000 });
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Other API' })).toBeInTheDocument();
    expect(picker).toHaveValue('other');
    await userEvent.selectOptions(picker, 'created');
    expect(await screen.findByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'New API Draft' })).toBeInTheDocument();
  });
  it('keeps cleanup pending recoverable across pending metadata, cancellation and reopening until authoritative termination', async () => {
    let jobId = '';
    let terminal = false;
    let finish!: (value: unknown) => void;
    let persisted = record;
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([persisted, other]);
      if (command === 'custom_integrations_build') {
        jobId = args.jobId;
        persisted = { ...record, builder: { messages: [{ role: 'user', content: args.message }], documents: [], questions: ['Still needed?'], job_id: jobId, status: 'running', generation: 1 } };
        return new Promise(resolve => { finish = resolve; });
      }
      if (command === 'custom_integrations_builder_status') return Promise.resolve(terminal
        ? { job_id: jobId, status: 'cancelled', record: { ...persisted, builder: { ...persisted.builder!, status: 'cancelled' } } }
        : { job_id: jobId, status: 'cleanup_pending', phase: 'finishing', record_id: 'builder', record: null, cleanup_error: 'Native process exit is not confirmed.' });
      if (command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: 'cleanup_pending', phase: 'cancelling', record_id: 'builder', record: null, cleanup_error: 'Cleanup retry is still pending.' });
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Builder API — active' });
    const picker = screen.getByRole('combobox', { name: 'Saved integrations' });
    await userEvent.selectOptions(picker, 'builder');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(await screen.findByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent(/Process termination is not confirmed/i));
    await act(async () => finish({ reply: 'Pending metadata', definition: { ...definition, name: 'Unapplied metadata' }, questions: [],
      record: { ...persisted, draft: { ...definition, name: 'Unapplied metadata' } }, job_id: jobId, status: 'cleanup_pending', phase: 'finishing', cleanup_error: 'Native process exit is not confirmed.' }));
    expect(screen.queryByText('Unapplied metadata')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Cancel generation' }));
    expect(screen.getByRole('status')).toHaveTextContent(/Cleanup retry is still pending/);
    expect(screen.queryByText(/Generation cancelled;/)).not.toBeInTheDocument();
    await userEvent.selectOptions(picker, 'other');
    await userEvent.selectOptions(picker, 'builder');
    expect(await screen.findByRole('button', { name: 'Cancel generation' })).toBeEnabled();
    expect(screen.getByRole('status')).toHaveTextContent(/Process termination is not confirmed/i);
    terminal = true;
    expect(await screen.findByText(/Generation cancelled.*no remote rollback/i, {}, { timeout: 3000 })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Cancel generation' })).not.toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Builder API' })).toBeInTheDocument();
  });
  it('keeps deterministic catalog import separate from configured-model generation', async () => {
    invoke.mockImplementation(command => command === 'custom_integrations_import' ? Promise.resolve({ reply: 'Catalog imported', definition, questions: [] }) : baseInvoke(command));
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'openapi: 3.1.0\npaths: {}' } });
    await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_import', { documents: [{ name: 'Pasted documentation', text: 'openapi: 3.1.0\npaths: {}' }] });
    expect(await screen.findByRole('heading', { name: 'Builder API' })).toBeInTheDocument();
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_build')).toBe(false);
  });
});
