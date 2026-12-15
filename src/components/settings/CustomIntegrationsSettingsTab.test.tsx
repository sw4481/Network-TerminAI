import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const definition: CustomIntegrationDefinition = {
  name: 'Example API', description: 'Complete device API', instructions: 'Inspect the catalog first.',
  servers: ['https://api.example.test/v1'], auth: { type: 'api_key', name: 'X-Key', location: 'header' },
  fields: [{ key: 'tenant', label: 'Tenant', required: true, secret: false, default: '', location: 'header', name: 'X-Tenant' }],
  operations: [
    { id: 'listDevices', method: 'GET', path: '/devices', summary: 'List devices', read_only: true },
    { id: 'deleteDevice', method: 'DELETE', path: '/devices/{id}', summary: 'Delete device', read_only: false },
  ], test_operation: 'listDevices', sources: ['uploaded-api.json'], warnings: ['External references need review.'],
};
const record: CustomIntegrationRecord = {
  id: 'example', draft: definition, active: null, values: {}, configured: false,
  tested: false, enabled: false, architect_enabled: false, revision: 1,
};

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === 'custom_integrations_list') return [];
    if (command === 'custom_integrations_build') return { reply: 'Review the complete draft.', definition, questions: ['Is this the right API?'] };
    throw new Error(`Unexpected command ${command}`);
  });
});

describe('Custom Integrations UI seam (mock IPC)', () => {
  it('builds and refines a complete inactive catalog from conversation and pasted docs', async () => {
    render(<CustomIntegrationsSettingsTab />);
    const user = userEvent.setup();
    await integrationStep('Describe');
    await user.selectOptions(screen.getByLabelText('Documentation URL format'), 'structured');
    await user.type(screen.getByLabelText('Request or revision'), 'Connect all device APIs');
    await user.type(screen.getByLabelText('Documentation URL'), 'https://docs.example.test/openapi.json');
    await user.type(screen.getByLabelText('Paste documentation'), 'Example API docs');
    await user.click(screen.getByRole('button', { name: 'Generate draft' }));
    expect(await screen.findByRole('heading', { name: 'Example API' })).toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith('custom_integrations_build', {
      message: 'Connect all device APIs', documents: [{ url: 'https://docs.example.test/openapi.json' }, { name: 'Pasted documentation', text: 'Example API docs' }],
      history: [], current: null, id: null, jobId: expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i),
    });
    expect(screen.getByText('2 documented operations')).toBeInTheDocument();
    const operations = within(screen.getByRole('list', { name: 'Documented operations' }));
    expect(operations.getByText('GET /devices')).toBeInTheDocument();
    expect(operations.getByText('DELETE /devices/{id}')).toBeInTheDocument();
    expect(screen.getByText('uploaded-api.json')).toBeInTheDocument();
    expect(screen.getByText('External references need review.')).toBeInTheDocument();
    expect(screen.getByText('Is this the right API?')).toBeInTheDocument();
    await integrationStep('Connect');
    expect(screen.queryByLabelText('API key')).not.toBeInTheDocument();
    expect(screen.getByText(/Save this imported draft.*native authentication choices/i)).toBeInTheDocument();
    expect(screen.getByLabelText('Tenant')).toBeRequired();
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Activate' })).toBeDisabled();
    await integrationStep('Describe');
    await user.type(screen.getByLabelText('Request or revision'), 'Use the regional API');
    await user.click(screen.getByRole('button', { name: 'Revise draft' }));
    await waitFor(() => expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'custom_integrations_build').at(-1)).toEqual(['custom_integrations_build', expect.objectContaining({
      message: 'Use the regional API', current: definition,
      history: [{ role: 'user', content: 'Connect all device APIs' }, { role: 'assistant', content: 'Review the complete draft.' }],
    })]));
    expect(invoke).not.toHaveBeenCalledWith('custom_integrations_activate', expect.anything());
  });
});
