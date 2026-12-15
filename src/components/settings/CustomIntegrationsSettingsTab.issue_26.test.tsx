import { fireEvent, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep, integrationDetails } from './customIntegrationTestNavigation';

const definition: CustomIntegrationDefinition = {
  name: 'Catalog API', description: 'All documented operations, not an execution guarantee.', instructions: '',
  servers: ['https://catalog.example.test'], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'list', method: 'GET', path: '/devices', summary: 'List devices', read_only: true }],
  test_operation: 'list', sources: ['original.json'], warnings: [],
};
const record: CustomIntegrationRecord = {
  id: 'catalog', draft: definition, active: definition, values: {}, configured: true,
  tested: true, enabled: true, architect_enabled: false, revision: 1,
};
const baseInvoke = async (command: string) => {
  if (command === 'custom_integrations_list' || command === 'vault_list_envelopes') return [];
  if (command === 'custom_integrations_build') return { reply: 'Review every operation', definition, questions: [] };
  if (command === 'custom_integrations_save') return { ...record, configured: false };
  return null;
};
async function build() {
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{}' } });
  await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
  await screen.findByRole('heading', { name: 'Catalog API' });
}
async function openSaved(item = record) {
  invoke.mockImplementation(command => command === 'custom_integrations_list' ? Promise.resolve([item]) : baseInvoke(command));
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  await screen.findByRole('option', { name: 'Catalog API — active' });
  await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), item.id);
  await integrationStep('Review');
}
beforeEach(() => { invoke.mockReset(); invoke.mockImplementation(baseInvoke); });

describe('issue #26 complete structured catalog UI (synthetic IPC)', () => {
  it('uploads multiple JSON/YAML files alongside pasted source without filesystem paths or automatic installation', async () => {
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    const input = screen.getByLabelText('Upload API documents');
    expect(input).toHaveAttribute('multiple');
    expect(input).toHaveAttribute('accept', expect.stringContaining('.yaml'));
    const json = '{"openapi":"3.0.3","paths":{}}';
    const yaml = 'swagger: "2.0"\npaths: {}\n';
    await userEvent.upload(input, [new File([json], 'first.json', { type: 'application/json' }), new File([yaml], 'second.yaml', { type: 'application/yaml' })]);
    await screen.findByText('first.json'); await screen.findByText('second.yaml');
    const pasted = 'openapi: 3.1.0\npaths: {}';
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: pasted } });
    await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
    await screen.findByRole('heading', { name: 'Catalog API' });
    expect(invoke).toHaveBeenCalledWith('custom_integrations_build', {
      message: 'Create an agent for all documented REST operations in the supplied specifications; ask for missing details.', documents: [{ name: 'first.json', text: json }, { name: 'second.yaml', text: yaml }, { name: 'Pasted documentation', text: pasted }], history: [], current: null,
      id: null, jobId: expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i),
    });
    await integrationDetails('Operation details and source evidence');
    expect(screen.getByRole('checkbox', { name: 'I reviewed GET /devices as non-mutating' })).not.toBeChecked();
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate', 'custom_integrations_save'].includes(command))).toBe(false);
    expect(screen.getByText(/OpenAPI.*Swagger.*JSON.*YAML/)).toBeInTheDocument();
  });
  it.each([
    ['document', () => [new File(['x'.repeat(2 * 1024 * 1024 + 1)], 'too-large.json')], /2 MiB/],
    ['count', () => Array.from({ length: 17 }, (_, index) => new File(['{}'], `${index}.json`)), /16/],
    ['combined', () => Array.from({ length: 5 }, (_, index) => new File(['x'.repeat(2 * 1024 * 1024)], `${index}.json`)), /8 MiB/],
  ] as const)('rejects an excessive %s upload recoverably without replacing the working draft', async (_kind, files, error) => {
    await openSaved();
    await integrationStep('Describe');
    await userEvent.upload(screen.getByLabelText('Upload API documents'), files());
    expect(await screen.findByRole('alert')).toHaveTextContent(error);
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Catalog API' })).toBeInTheDocument();
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
    await integrationStep('Describe');
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_build')).toBe(false);
    await userEvent.upload(screen.getByLabelText('Upload API documents'), new File(['{}'], 'recovered.json'));
    expect(await screen.findByText('recovered.json')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
  it('rejects oversized UTF-8 pasted text visibly instead of silently truncating the source', async () => {
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    const pasted = screen.getByLabelText('Paste documentation');
    fireEvent.change(pasted, { target: { value: '{}' } });
    fireEvent.change(pasted, { target: { value: 'é'.repeat(1024 * 1024 + 1) } });
    expect(await screen.findByRole('alert')).toHaveTextContent(/2 MiB.*previous source.*unchanged/i);
    expect(pasted).toHaveValue('{}');
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_build')).toBe(false);
  });
  it('retains uploaded sources and the current active draft when native import rejects malformed data', async () => {
    await openSaved();
    await integrationStep('Describe');
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? Promise.reject(new Error('Malformed YAML; previous draft was not replaced')) : baseInvoke(command));
    await userEvent.upload(screen.getByLabelText('Upload API documents'), new File(['malformed: ['], 'broken.yaml'));
    await screen.findByText('broken.yaml');
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Malformed YAML');
    expect(screen.getByText('broken.yaml')).toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Catalog API' })).toBeInTheDocument();
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
    await integrationStep('Describe');
    expect(invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')?.[1].current).toEqual(definition);
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate', 'custom_integrations_save'].includes(command))).toBe(false);
  });
  it('searches every operation field and pages large inventories without filtering or truncating the saved catalog', async () => {
    const large = { ...definition, operations: [
      ...Array.from({ length: 203 }, (_, index) => ({ id: `list-${index}`, method: 'GET', path: `/devices/${index}`, summary: `List group ${index}`, read_only: true })),
      { id: 'adminErase', method: 'DELETE', path: '/administration/all', summary: 'Erase all administrative records', read_only: false, unsupported_reason: 'External reference unresolved' },
      { id: 'bulkCreate', method: 'POST', path: '/bulk', summary: 'Bulk create', read_only: false },
    ] };
    invoke.mockImplementation(command => command === 'custom_integrations_build' ? Promise.resolve({ reply: 'Complete catalog', definition: large, questions: [] }) : baseInvoke(command));
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await build();
    const list = screen.getByRole('list', { name: 'Documented operations' });
    expect(within(list).getAllByRole('listitem')).toHaveLength(100);
    expect(screen.getByText('Showing 1–100 of 205 matching operations (205 total).')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await userEvent.click(screen.getByRole('button', { name: 'Next page' }));
    expect(within(list).getAllByRole('listitem')).toHaveLength(5);
    expect(screen.getByText('DELETE /administration/all')).toBeInTheDocument();
    const search = screen.getByRole('searchbox', { name: 'Search documented operations' });
    for (const text of ['adminErase', 'DELETE', '/administration/all', 'Erase all administrative', 'External reference unresolved']) {
      fireEvent.change(search, { target: { value: text } });
      expect(within(list).getAllByRole('listitem')).toHaveLength(1);
      expect(screen.getByText('DELETE /administration/all')).toBeInTheDocument();
    }
    expect(within(list).queryByRole('checkbox')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    const saved = invoke.mock.calls.find(([command]) => command === 'custom_integrations_save')![1].definition;
    expect(saved.operations).toHaveLength(205);
    expect(saved.operations.find((operation: { id: string }) => operation.id === 'adminErase')).toEqual(large.operations[203]);
    expect(saved.operations.every((operation: { read_only: boolean }) => operation.read_only === false)).toBe(true);
  });
  it('reopens coverage, unsupported authentication and full source/contract metadata without claiming execution completeness', async () => {
    const evidence = { source: 'catalog.yaml', pointer: '/paths/~1administration/delete', hash: 'sha256-synthetic', version: '3.1.0' };
    const operation = { id: 'adminErase', method: 'DELETE', path: '/administration', summary: 'Administrative write', read_only: false,
      unsupported_reason: 'Unsupported security requirement', source_evidence: [evidence], definition_version: '3.1.0', documented_id: 'adminErase',
      effective_servers: [{ url: 'https://admin.example.test', description: 'Operation override' }], effective_security: [{ custom: ['admin'] }],
      security_schemes: { custom: { type: 'mutualTLS' } }, parameters: [], request_body: null,
      media_types: { request: [], response: ['application/json'] }, diagnostics: ['Unresolved reference retained'], documented_contract: { deprecated: true },
    };
    const draft = { ...definition, auth: { type: 'unsupported' as const }, operations: [operation], sources: ['catalog.yaml'],
      warnings: ['Conflicting operation definitions retained'], coverage: { complete: false, source_count: 2, known_operations: 1, unsupported_operations: 1 } };
    await openSaved({ ...record, draft });
    expect(screen.getByText(/Incomplete inventory coverage/)).toBeInTheDocument();
    expect(screen.getByText(/2 sources.*1 known.*1 unsupported/)).toBeInTheDocument();
    expect(screen.getByText(/complete inventory is not a promise that every operation can run/i)).toBeInTheDocument();
    expect(screen.getByText('Conflicting operation definitions retained')).toBeInTheDocument();
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await integrationStep('Review');
    const details = screen.getByText('Operation details and source evidence').closest('details')!;
    await userEvent.click(within(details).getByText('Operation details and source evidence'));
    expect(within(details).getByLabelText('Operation contract and evidence').textContent).toBe(JSON.stringify(operation, null, 2));
    await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: 'catalog', definition: expect.objectContaining({ operations: [operation], coverage: draft.coverage, auth: { type: 'unsupported' } }) });
  });
  it('reviews every credential destination and distinguishes identical read paths on different operation servers', async () => {
    const base = 'https://base.example.test';
    const override = 'https://override.example.test';
    const draft = { ...definition, servers: [base], operations: [
      { id: 'baseHealth', method: 'GET', path: '/health', summary: 'Base health', read_only: false, effective_servers: [{ url: base }] },
      { id: 'overrideHealth', method: 'GET', path: '/health', summary: 'Override health', read_only: false, effective_servers: [{ url: override }] },
    ] };
    await openSaved({ ...record, draft });
    const destinations = screen.getByRole('heading', { name: 'API destinations' }).nextElementSibling as HTMLElement;
    expect(within(destinations).getByText(base)).toBeInTheDocument();
    expect(within(destinations).getByText(override)).toBeInTheDocument();
    expect(within(destinations).getAllByRole('listitem')).toHaveLength(2);
    await integrationDetails('Operation details and source evidence');
    const baseRead = screen.getByRole('checkbox', { name: `I reviewed GET /health as non-mutating — ${base}` });
    const overrideRead = screen.getByRole('checkbox', { name: `I reviewed GET /health as non-mutating — ${override}` });
    expect(baseRead).not.toBeChecked(); expect(overrideRead).not.toBeChecked();
    expect(baseRead.closest('li')).toHaveTextContent(base);
    expect(overrideRead.closest('li')).toHaveTextContent(override);
    await userEvent.click(overrideRead);
    expect(baseRead).not.toBeChecked(); expect(overrideRead).toBeChecked();
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_test', 'custom_integrations_configure', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('keeps malformed effective-server evidence inspectable without crashing or treating it as an approved destination', async () => {
    const draft = JSON.parse(JSON.stringify({ ...definition, operations: [{ ...definition.operations[0], effective_servers: [null, {}, { url: 42 }] }] }));
    await openSaved({ ...record, draft });
    expect(screen.getByRole('heading', { name: 'API destinations' }).nextElementSibling).toHaveTextContent(definition.servers[0]);
    expect(screen.getByText(/Documented destination unavailable/)).toBeInTheDocument();
    await integrationDetails('Operation details and source evidence');
    expect(screen.getByRole('checkbox', { name: /I reviewed GET \/devices as non-mutating/ })).toBeDisabled();
    const details = screen.getByText('Operation details and source evidence').closest('details')!;
    await userEvent.click(within(details).getByText('Operation details and source evidence'));
    expect(within(details).getByLabelText('Operation contract and evidence').textContent).toBe(JSON.stringify(draft.operations[0], null, 2));
  });
  it.each([false, true])('uses inventory completeness=%s, not unsupported count or health success, to gate activation', async complete => {
    const draft = { ...definition, operations: [...definition.operations, {
      id: 'unsupportedAdmin', method: 'DELETE', path: '/administration', read_only: false, unsupported_reason: 'Unsupported operation contract',
    }], coverage: { complete, source_count: 1, known_operations: 2, unsupported_operations: 1 } };
    const inactive = { ...record, draft, active: null, enabled: false, test_receipt: 'tested-catalog-revision-1', values: { reviewed_reads: ['list'] } };
    invoke.mockImplementation(command => command === 'custom_integrations_list' ? Promise.resolve([inactive]) : baseInvoke(command));
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await screen.findByRole('option', { name: 'Catalog API — inactive' });
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'catalog');
    await integrationStep('Review');
    expect(screen.getByRole('list', { name: 'Documented operations' })).toHaveTextContent('DELETE /administration');
    await integrationStep('Test');
    expect(screen.getByRole('button', { name: 'Test connection' })).not.toBeDisabled();
    await integrationStep('Activate');
    const activate = screen.getByRole('button', { name: 'Activate' });
    if (complete) {
      expect(activate).not.toBeDisabled();
    } else {
      expect(activate).toBeDisabled();
      expect(screen.getByText(/Resolve.*inventory diagnostics.*reimport.*activation/i)).toBeInTheDocument();
      await userEvent.click(activate);
      expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_activate')).toBe(false);
      await integrationStep('Review');
      await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
      expect(invoke).toHaveBeenCalledWith('custom_integrations_save', { id: 'catalog', definition: draft });
    }
  });
});
