import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { Agent } from '../lib/tauri';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../lib/customIntegrations';
import { useAgentsStore } from '../state/agentsStore';

const ipc = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => ipc(...args),
  Channel: class { onmessage?: (event: unknown) => void; },
}));
import { Settings } from './Settings';
import { AgentPanel } from '../components/AgentPanel';
import { integrationStep, integrationDetails } from '../components/settings/customIntegrationTestNavigation';

const draft: CustomIntegrationDefinition = {
  name: 'Lab API', description: 'Synthetic complete inventory', instructions: 'Use reviewed reads.',
  servers: ['https://api.example.test/v1'], auth: { type: 'basic' }, fields: [],
  operations: [
    { id: 'list', method: 'GET', path: '/devices', read_only: false },
    { id: 'delete', method: 'DELETE', path: '/devices/{id}', read_only: false },
  ], test_operation: 'list', sources: ['Pasted OpenAPI JSON'], warnings: [],
};
const agent: Agent = {
  id: 'custom-integration-synthetic', name: 'Lab API', description: '', systemPrompt: '',
  executionMode: 'react-code', engine: 'deepagents', attachedSkills: [], attachedTools: [],
  attachedMcpServers: [], allowedCommands: [], body: '', path: '',
};

function basicAuthentication(definition: CustomIntegrationDefinition, configured: boolean): NonNullable<CustomIntegrationRecord['authentication']> {
  return {
    schemes: [{ id: 'basic', type: 'basic', supported: true, configured, reason: null,
      fields: [{ name: 'username', label: 'Username' }, { name: 'password', label: 'Password' }] }],
    operations: definition.operations.map(operation => ({ id: operation.id, selection: 0,
      alternatives: [{ index: 0, scheme_ids: ['basic'], scopes: {}, supported: true, reason: null }] })),
    api_origins: ['https://api.example.test'], ca_origins: ['https://api.example.test'], configured,
    vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [],
  };
}

beforeEach(() => {
  useAgentsStore.setState({ agents: [], activeAgentByTab: {}, pendingMentionByTab: {} });
  ipc.mockReset();
});

it('saves only the reviewed safe subset and its selected connection test through mounted settings (synthetic IPC)', async () => {
  const imported = { ...draft, operations: [
    { id: 'reset', method: 'GET', path: '/admin/reset', read_only: false },
    ...draft.operations,
  ], test_operation: 'reset' };
  let record: CustomIntegrationRecord | null = null;
  ipc.mockImplementation(async (command: string, args: Record<string, unknown> = {}) => {
    if (command === 'ai_get_config') return { provider: 'ollama', model: 'synthetic', apiKey: '', baseUrl: '', maxAgentSteps: 10 };
    if (command === 'ai_list_models') return ['synthetic'];
    if (command === 'custom_integrations_list') return record ? [record] : [];
    if (command === 'vault_list_envelopes') return [{ id: 'lab-vault', name: 'Lab Vault', createdAt: 1, updatedAt: 1, autoUnlock: false }];
    if (command === 'custom_integrations_build') return { reply: 'Review every operation.', definition: structuredClone(imported), questions: [] };
    if (command === 'custom_integrations_save') {
      record = { id: agent.id, draft: args.definition as CustomIntegrationDefinition, active: null, values: {},
        configured: false, tested: false, enabled: false, architect_enabled: false, revision: 1,
        authentication: basicAuthentication(args.definition as CustomIntegrationDefinition, false) };
      return record;
    }
    if (command === 'custom_integrations_configure') {
      record = { ...record!, values: args.values as CustomIntegrationRecord['values'], configured: true, tested: false,
        authentication: basicAuthentication(record!.draft, true) };
      return record;
    }
    return null;
  });
  const user = userEvent.setup();
  render(<Settings isOpen onClose={() => {}} />);
  await user.click(screen.getByRole('button', { name: 'Custom Integrations' }));
  await integrationStep('Describe');
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{"openapi":"3.0.3"}' } });
  await user.click(screen.getByRole('button', { name: 'Generate draft' }));
  await screen.findByRole('heading', { name: 'Lab API' });
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  const operations = within(screen.getByRole('list', { name: 'Documented operations' }));
  const reset = operations.getByRole('checkbox', { name: 'I reviewed GET /admin/reset as non-mutating' });
  const devices = operations.getByRole('checkbox', { name: 'I reviewed GET /devices as non-mutating' });
  expect(reset).not.toBeChecked();
  expect(devices).not.toBeChecked();
  await integrationStep('Test');
  const testOperation = screen.getByRole('combobox', { name: 'Connection test operation' });
  expect(testOperation).toHaveValue('reset');
  expect(within(testOperation).getAllByRole('option').map(option => option.textContent)).toEqual([
    'Choose an operation to review', 'GET /admin/reset', 'GET /devices',
  ]);
  expect(screen.getByRole('checkbox', { name: 'I reviewed GET /admin/reset as non-mutating' })).not.toBeChecked();
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  await integrationStep('Review');
  await user.click(devices);
  await integrationStep('Test');
  expect(within(testOperation).getAllByRole('option').map(option => option.textContent)).toEqual([
    'Choose an operation to review', 'GET /admin/reset', 'GET /devices',
  ]);
  await user.selectOptions(testOperation, 'list');
  await integrationStep('Review');
  await user.click(devices);
  await integrationStep('Test');
  expect(testOperation).toHaveValue('');
  await integrationStep('Review');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await screen.findByRole('status');
  expect(record!.draft.test_operation).toBeNull();
  expect(record!.enabled).toBe(false);
  expect(ipc.mock.calls.filter(([command]) => command === 'custom_integrations_configure')).toHaveLength(0);
  await user.click(devices);
  await integrationStep('Test');
  expect(testOperation).toHaveValue('');
  await user.selectOptions(testOperation, 'list');
  await integrationStep('Connect');
  await user.selectOptions(screen.getByLabelText('Vault envelope'), 'lab-vault');
  await user.type(screen.getByLabelText('Username'), 'synthetic-user');
  await user.type(screen.getByLabelText('Password'), 'synthetic-password');
  await user.click(screen.getByRole('button', { name: 'Save connection' }));
  await integrationStep('Test');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled());
  expect(record!.draft).toMatchObject({ test_operation: 'list', operations: [
    { id: 'reset', read_only: false }, { id: 'list', read_only: true }, { id: 'delete', read_only: false },
  ] });
  expect(ipc).toHaveBeenCalledWith('custom_integrations_configure', {
    id: agent.id, values: { vault_envelope_id: 'lab-vault', reviewed_reads: ['list'], auth: { selections: { reset: 0, list: 0, delete: 0 }, oauth: {} } },
    credentials: { schemes: { basic: { username: 'synthetic-user', password: 'synthetic-password' } } },
  });
  await integrationStep('Review');
  expect(reset).not.toBeChecked();
  await integrationStep('Connect');
  expect(screen.getByLabelText('Password')).toHaveValue('');
}, 15_000); // Complete review/connect/test journey; allow for hosted-runner contention.

it('mounts settings and installs a reviewed Basic integration into the normal picker (synthetic IPC)', async () => {
  let record: CustomIntegrationRecord | null = null;
  let finishRun: (() => void) | undefined;
  ipc.mockImplementation(async (command: string, args: Record<string, unknown> = {}) => {
    if (command === 'ai_get_config') return { provider: 'ollama', model: 'synthetic', apiKey: '', baseUrl: '', maxAgentSteps: 10 };
    if (command === 'ai_list_models') return ['synthetic'];
    if (command === 'custom_integrations_list') return record ? [record] : [];
    if (command === 'vault_list_envelopes') return [{ id: 'lab-vault', name: 'Lab Vault', createdAt: 1, updatedAt: 1, autoUnlock: false }];
    if (command === 'custom_integrations_build') return { reply: 'Review every operation.', definition: structuredClone(draft), questions: [] };
    if (command === 'custom_integrations_save') {
      record = { id: agent.id, draft: args.definition as CustomIntegrationDefinition, active: null, values: {},
        configured: false, tested: false, enabled: false, architect_enabled: false, revision: 1,
        authentication: basicAuthentication(args.definition as CustomIntegrationDefinition, false) };
      return record;
    }
    if (command === 'custom_integrations_configure') {
      record = { ...record!, values: args.values as CustomIntegrationRecord['values'], configured: true, tested: false,
        authentication: basicAuthentication(record!.draft, true) };
      return record;
    }
    if (command === 'custom_integrations_test') {
      record = { ...record!, tested: true, test_receipt: 'synthetic-exact-test-receipt' };
      return { ok: true, revision: record.revision, test_receipt: record.test_receipt, message: 'Connection succeeded; this does not verify every operation.' };
    }
    if (command === 'custom_integrations_activate') {
      expect(args).toEqual({ id: agent.id, expectedRevision: record!.revision, testReceipt: record!.test_receipt });
      record = { ...record!, active: record!.draft, active_revision: record!.revision, has_pending_replacement: false, test_receipt: null, enabled: true };
      return record;
    }
    if (command === 'custom_integrations_set_enabled') {
      record = { ...record!, enabled: false };
      return record;
    }
    if (command === 'agents_list') return record?.enabled ? [agent] : [];
    if (command === 'custom_integrations_list_files') return [];
    if (command === 'ai_messages_by_tab_agent') return [];
    if (command === 'agent_react_code_run') return new Promise<void>(resolve => { finishRun = resolve; });
    if (command === 'agent_chat_cancel') { finishRun?.(); return null; }
    return null;
  });
  const user = userEvent.setup();
  render(<Settings isOpen onClose={() => {}} />);
  await user.click(screen.getByRole('button', { name: 'Custom Integrations' }));
  await integrationStep('Describe');
  await user.type(screen.getByLabelText('Request or revision'), 'List the lab devices');
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{"openapi":"3.0.3"}' } });
  await user.click(screen.getByRole('button', { name: 'Generate draft' }));
  await screen.findByRole('heading', { name: 'Lab API' });
  expect(screen.getByText('DELETE /devices/{id}')).toBeInTheDocument();
  await integrationStep('Activate');
  expect(screen.getByRole('button', { name: 'Activate' })).toBeDisabled();
  await integrationStep('Review');
  await user.click(screen.getByRole('button', { name: 'Save draft' }));
  await integrationStep('Connect');
  await screen.findByRole('group', { name: 'Credentials for basic' });
  await integrationStep('Review');
  await integrationDetails('Operation details and source evidence');
  await user.click(within(screen.getByRole('list', { name: 'Documented operations' })).getByRole('checkbox', { name: 'I reviewed GET /devices as non-mutating' }));
  await integrationStep('Test');
  await user.selectOptions(screen.getByLabelText('Connection test operation'), 'list');
  await integrationStep('Connect');
  await user.selectOptions(screen.getByLabelText('Vault envelope'), 'lab-vault');
  await user.type(screen.getByLabelText('Username'), 'synthetic-user');
  await user.type(screen.getByLabelText('Password'), 'synthetic-password');
  await user.click(screen.getByRole('button', { name: 'Save connection' }));
  expect(screen.getByLabelText('Password')).toHaveValue('');
  await integrationStep('Test');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  await integrationStep('Activate');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Activate' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Activate' }));
  await waitFor(() => expect(useAgentsStore.getState().agents.some(item => item.id === agent.id)).toBe(true));
  const configure = ipc.mock.calls.find(([command]) => command === 'custom_integrations_configure')!;
  expect(configure[1]).toMatchObject({ id: agent.id, values: { vault_envelope_id: 'lab-vault', reviewed_reads: ['list'] },
    credentials: { schemes: { basic: { username: 'synthetic-user', password: 'synthetic-password' } } } });
  const build = ipc.mock.calls.find(([command]) => command === 'custom_integrations_build')!;
  expect(JSON.stringify(build)).not.toContain('synthetic-password');
  const panel = render(<AgentPanel tabId="issue-22-tab" isOpen onToggle={() => {}} />);
  const picker = await within(panel.container).findByRole('combobox', { name: 'Active agent for this tab' });
  await within(panel.container).findByRole('option', { name: 'Lab API' });
  await user.selectOptions(picker, agent.id);
  expect(picker).toHaveValue(agent.id);
  await user.type(within(panel.container).getByRole('textbox'), 'List devices');
  await user.click(within(panel.container).getByRole('button', { name: 'Send' }));
  await waitFor(() => expect(ipc.mock.calls.some(([command]) => command === 'agent_react_code_run')).toBe(true));
  const dispatch = ipc.mock.calls.find(([command]) => command === 'agent_react_code_run')![1];
  expect(dispatch).toMatchObject({ agentId: agent.id, tabId: 'issue-22-tab', runId: expect.any(String) });
  expect(JSON.stringify(dispatch)).not.toContain('synthetic-password');
  await user.click(within(panel.container).getByRole('button', { name: /Stop/ }));
  await waitFor(() => expect(ipc).toHaveBeenCalledWith('agent_chat_cancel', {
    tabId: 'issue-22-tab', runId: dispatch.runId,
  }));

  await user.click(screen.getByRole('button', { name: 'Disable integration' }));
  await waitFor(() => expect(useAgentsStore.getState().agents).toEqual([]));
  expect(useAgentsStore.getState().activeAgentByTab['issue-22-tab']).toBe(agent.id);
  await user.type(within(panel.container).getByRole('textbox'), 'List devices after disable');
  await user.click(within(panel.container).getByRole('button', { name: 'Send' }));
  expect(ipc.mock.calls.filter(([command]) => command === 'agent_chat_stream')).toHaveLength(0);
  await waitFor(() => expect(ipc.mock.calls.filter(([command]) => command === 'agent_react_code_run')).toHaveLength(2));
  const staleDispatch = ipc.mock.calls.filter(([command]) => command === 'agent_react_code_run')[1][1];
  expect(staleDispatch).toMatchObject({ agentId: agent.id, tabId: 'issue-22-tab', runId: expect.any(String) });
  expect(staleDispatch.runId).not.toBe(dispatch.runId);
  await user.click(within(panel.container).getByRole('button', { name: /Stop/ }));
  await waitFor(() => expect(ipc).toHaveBeenCalledWith('agent_chat_cancel', {
    tabId: 'issue-22-tab', runId: staleDispatch.runId,
  }));
}, 15_000); // Complete install/run/revoke journey; allow for hosted-runner contention.
