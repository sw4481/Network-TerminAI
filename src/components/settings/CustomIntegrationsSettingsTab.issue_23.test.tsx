import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep, integrationDetails } from './customIntegrationTestNavigation';
const definition: CustomIntegrationDefinition = {
  name: 'Static API', description: 'Synthetic catalog', instructions: '', servers: ['https://api.example.test'],
  auth: { type: 'basic' }, fields: [], test_operation: null, sources: [], warnings: [],
  operations: [
    { id: 'read', method: 'GET', path: '/devices', read_only: true },
    { id: 'search', method: 'POST', path: '/search', read_only: true, request_body: { type: 'object' } },
    { id: 'write', method: 'PATCH', path: '/devices', read_only: false, request_body: { type: 'object' } },
    { id: 'remove', method: 'DELETE', path: '/devices', read_only: true },
    { id: 'unknown', method: 'TRACE', path: '/trace', read_only: true, unsupported_reason: 'Unsupported method' },
    { id: 'parameterized', method: 'GET', path: '/devices/{id}', read_only: true, unsupported_reason: 'Path parameters are not supported' },
  ],
};
beforeEach(() => {
  invoke.mockReset(); invoke.mockImplementation(async command => {
    if (command === 'custom_integrations_list' || command === 'vault_list_envelopes') return [];
    if (command === 'custom_integrations_build') return { reply: 'Review the draft', definition, questions: [] };
    if (command === 'custom_integrations_save') return { id: 'example', draft: definition, values: {}, configured: false };
    return null;
  });
});
it('offers unchecked GET/POST non-mutating review, keeps writes approval-required, and limits the test selector', async () => {
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  const user = userEvent.setup();
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{}' } });
  await user.click(screen.getByRole('button', { name: 'Generate draft' }));
  await screen.findByRole('heading', { name: 'Static API' });
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  const get = screen.getByRole('checkbox', { name: 'I reviewed GET /devices as non-mutating' });
  const post = screen.getByRole('checkbox', { name: 'I reviewed POST /search as non-mutating' });
  expect(get).not.toBeChecked(); expect(post).not.toBeChecked();
  expect(screen.getAllByRole('checkbox')).toHaveLength(2);
  const operations = screen.getByRole('list', { name: 'Documented operations' });
  expect(within(operations).getByText('PATCH /devices').closest('li')).toHaveTextContent('Approval required');
  expect(within(operations).getByText('DELETE /devices').closest('li')).toHaveTextContent('Approval required');
  expect(within(operations).getByText('GET /devices').closest('li')).toHaveTextContent('Approval required');
  await integrationStep('Test');
  const select = screen.getByRole('combobox', { name: 'Connection test operation' });
  expect(within(select).getAllByRole('option')).toHaveLength(3);
  expect(within(select).getByRole('option', { name: 'GET /devices' })).toBeInTheDocument();
  expect(within(select).getByRole('option', { name: 'POST /search' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  await integrationStep('Review');
  await user.click(post);
  await integrationStep('Test');
  expect(within(select).getByRole('option', { name: 'POST /search' })).toBeInTheDocument();
  expect(within(select).queryByRole('option', { name: 'PATCH /devices' })).not.toBeInTheDocument();
  await user.selectOptions(select, 'search');
  await integrationStep('Review');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: null, definition: expect.objectContaining({
    test_operation: 'search', operations: expect.arrayContaining([
      expect.objectContaining({ id: 'search', read_only: true }),
      expect.objectContaining({ id: 'remove', read_only: false }),
    ]),
  }) });
  expect(screen.getByText(/static GET.*POST.*PUT.*PATCH.*DELETE/i)).toBeInTheDocument();
  expect(screen.getByText(/supported parameterized paths.*URL-encoded forms.*multipart uploads/i)).toBeInTheDocument();
  expect(screen.getByText(/Architect supports direct calls and delegated specialists through the same native approval boundary/i)).toBeInTheDocument();
});
it('reviews a body-required POST but only selects and saves an argumentless GET as the connection test', async () => {
  const requiredDefinition = { ...definition, test_operation: 'search', operations: definition.operations.map(operation => operation.id === 'search'
    ? { ...operation, request_body: { required: true, content: { 'application/json': { schema: { type: 'object' } } } } } : operation) };
  invoke.mockImplementation(async command => {
    if (command === 'custom_integrations_list' || command === 'vault_list_envelopes') return [];
    if (command === 'custom_integrations_build') return { reply: 'Review the draft', definition: requiredDefinition, questions: [] };
    if (command === 'custom_integrations_save') return { id: 'example', draft: requiredDefinition, values: {}, configured: false };
    return null;
  });
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  const user = userEvent.setup();
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{}' } });
  await user.click(screen.getByRole('button', { name: 'Generate draft' }));
  await screen.findByRole('heading', { name: 'Static API' });
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed GET /devices as non-mutating' }));
  await user.click(screen.getByRole('checkbox', { name: 'I reviewed POST /search as non-mutating' }));
  await integrationStep('Test');
  const select = screen.getByRole('combobox', { name: 'Connection test operation' });
  expect(within(select).queryByRole('option', { name: 'POST /search' })).not.toBeInTheDocument();
  expect(select).toHaveValue('');
  expect(screen.getByText(/connection test.*required.*bod/i)).toBeInTheDocument();
  await user.selectOptions(select, 'read');
  await integrationStep('Review');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: null, definition: expect.objectContaining({
    test_operation: 'read', operations: expect.arrayContaining([
      expect.objectContaining({ id: 'read', read_only: true }),
      expect.objectContaining({ id: 'search', read_only: true }),
    ]),
  }) });
});
it('invalidates a saved required-body test and saves no test until an eligible operation is selected', async () => {
  const requiredDefinition = { ...definition, test_operation: 'search', operations: definition.operations.map(operation => operation.id === 'search'
    ? { ...operation, request_body: { required: true } } : operation) };
  invoke.mockImplementation(async command => {
    if (command === 'custom_integrations_list') return [{ id: 'saved', draft: requiredDefinition, values: { reviewed_reads: ['search'] }, configured: true, tested: true, enabled: false }];
    if (command === 'vault_list_envelopes') return [];
    if (command === 'custom_integrations_save') return { id: 'saved', draft: requiredDefinition, values: {}, configured: false };
    return null;
  });
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  const user = userEvent.setup();
  await screen.findByRole('option', { name: 'Static API — inactive' });
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'saved');
  await integrationStep('Test');
  expect(screen.getByRole('combobox', { name: 'Connection test operation' })).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  await integrationStep('Activate');
  expect(screen.getByRole('button', { name: 'Activate' })).toBeDisabled();
  await integrationStep('Review');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: 'saved', definition: expect.objectContaining({ test_operation: null }) });
});
