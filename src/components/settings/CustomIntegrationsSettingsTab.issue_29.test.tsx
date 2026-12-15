import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';

const primary = 'https://specs.example.test/openapi.json';
const reference = 'https://schemas.example.test/common.json';
const provenance = [
  { kind: 'primary' as const, original_url: primary, source_uri: primary, status: 'loaded' as const, hash: 'primary-hash', bytes: 42, redirects: ['https://specs.example.test/start'], connected_address: '93.184.216.34' },
  { kind: 'reference' as const, original_url: reference, source_uri: reference, status: 'loaded' as const, hash: 'reference-hash', bytes: 24, redirects: [] },
];
const cached = {
  name: 'Fetched API', text: '{"openapi":"3.1.0","paths":{"/health":{"get":{}}}}', original_url: primary, source_uri: primary, hash: 'primary-hash', source_provenance: provenance,
  reference_documents: [{ source_uri: reference, original_url: reference, text: '{"openapi":"3.1.0","paths":{"/unrelated":{"get":{}}},"components":{"schemas":{"Node":{"type":"object"}}}}', hash: 'reference-hash', reference_only: true as const, contains_openapi: true, opaque_cache_metadata: { keep: ['all', false, 0] } }],
  source_collection_error: null, opaque_snapshot_metadata: { version: 1, keep: true },
};
const definition: CustomIntegrationDefinition = {
  name: 'Public Source API', description: 'Native canonical primary operation inventory', instructions: '', servers: ['https://api.example.test'], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true }, { id: 'admin', method: 'DELETE', path: '/admin', read_only: false }],
  test_operation: 'health', sources: [primary], warnings: [], source_provenance: provenance,
  coverage: { complete: true, source_count: 1, known_operations: 2, unsupported_operations: 0, reference_documents: 1 },
};
const record: CustomIntegrationRecord = {
  id: 'public-source', draft: definition, active: definition, values: { reviewed_reads: ['health'] }, configured: true, tested: true, enabled: true, architect_enabled: false, revision: 1,
  builder: { messages: [{ role: 'assistant', content: 'Cached source is ready for review.' }], documents: [cached], questions: [], job_id: '00000000-0000-4000-8000-000000000029', status: 'completed', generation: 1 },
};
let current: CustomIntegrationRecord;
const baseInvoke = async (command: string) => {
  if (command === 'custom_integrations_list') return [current];
  if (command === 'vault_list_envelopes') return [];
  if (command === 'custom_integrations_build') return new Promise(() => {});
  return null;
};
async function open() {
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  await screen.findByRole('option', { name: 'Public Source API — active' });
  await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'public-source');
  await integrationStep('Describe');
}
beforeEach(() => { current = record; invoke.mockReset(); invoke.mockImplementation(baseInvoke); });

describe('issue #29 public structured sources UI (synthetic IPC)', () => {
  it('shows primary/reference provenance and preserves opaque cached source metadata when an operator adds a source', async () => {
    await open();
    await integrationStep('Review');
    const evidence = screen.getByRole('list', { name: 'Source collection evidence' });
    expect(evidence).toHaveTextContent(primary); expect(evidence).toHaveTextContent(reference);
    expect(evidence).toHaveTextContent('primary-hash'); expect(evidence).toHaveTextContent('reference-hash');
    expect(screen.getByText(/1.*reference document/)).toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Documented operations' })).not.toHaveTextContent('/unrelated');
    expect(screen.getByText('2 documented operations')).toBeInTheDocument();
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: '{"openapi":"3.1.0","paths":{}}' } });
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Include this additional primary specification' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(args.documents).toEqual([cached, { name: 'Pasted documentation', text: '{"openapi":"3.1.0","paths":{}}' }]);
    expect(args.current.operations).toHaveLength(2);
  });
  it('reuses native snapshots for metadata-only revision without resending documents or re-populating the URL field', async () => {
    await open();
    expect(screen.getByLabelText('Documentation URL')).toHaveValue('');
    expect(screen.getByText('Fetched API', { selector: '.custom-integration-uploads span' })).toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('list', { name: 'Source collection evidence' })).toHaveTextContent('primary-hash');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Only improve the description, reuse saved sources' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(args.documents).toEqual([]);
    expect(args.history).toEqual(record.builder!.messages);
    expect(args.current.source_provenance).toEqual(provenance);
    expect(args.current.operations).toEqual(definition.operations);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_import_public')).toBe(false);
  });
  it('blocks explicit removal of all sources rather than interpreting documents empty as deletion', async () => {
    await open();
    await userEvent.click(screen.getByRole('button', { name: 'Remove Fetched API' }));
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Revise after clearing sources' } });
    expect(screen.getByText(/Add at least one replacement source or discard source edits/i)).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_build')).toBe(false);
    await userEvent.click(screen.getByRole('button', { name: 'Reuse saved sources' }));
    expect(screen.getByText('Fetched API', { selector: '.custom-integration-uploads span' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1].documents).toEqual([]);
  });
  it('does not turn a legacy stored raw URL into a fresh URL request on reopen', async () => {
    current = { ...record, builder: { ...record.builder!, documents: [{ url: primary }] } };
    await open();
    expect(screen.getByLabelText('Documentation URL')).toHaveValue('');
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Use only the saved catalog metadata' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1].documents).toEqual([]);
  });
  it('starts a URL-only pure public import as a cancellable data-only native job', async () => {
    let jobId = '';
    let finish!: (value: unknown) => void;
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([]);
      if (command === 'custom_integrations_import_public') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', phase: 'collecting_sources', record: null });
      return baseInvoke(command);
    });
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await userEvent.selectOptions(screen.getByLabelText('Documentation URL format'), 'structured');
    fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: primary } });
    const button = screen.getByRole('button', { name: 'Import catalog' });
    expect(button).toBeEnabled();
    await userEvent.click(button);
    expect(invoke).toHaveBeenCalledWith('custom_integrations_import_public', { id: null, jobId: expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i), documents: [{ url: primary }] });
    expect(await screen.findByRole('button', { name: 'Cancel import' })).toBeEnabled();
    expect(screen.getByRole('combobox', { name: 'Saved integrations' })).toBeEnabled();
    expect(screen.getByRole('status')).toHaveTextContent(/Collecting public specifications/i);
    const imported = { ...record, active: null, enabled: false, tested: false, configured: false, builder: { ...record.builder!, job_id: jobId, generation: 2 } };
    await act(async () => finish({ reply: 'Public catalog imported without AI', definition, questions: [], record: imported, job_id: jobId, status: 'completed' }));
    expect(await screen.findByRole('heading', { name: 'Public Source API' })).toBeInTheDocument();
    expect(screen.getByLabelText('Documentation URL')).toHaveValue('');
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_build', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
  it('enables URL-only AI generation with the explicit all-operations default request', async () => {
    invoke.mockImplementation(command => command === 'custom_integrations_list' ? Promise.resolve([]) : baseInvoke(command));
    render(<CustomIntegrationsSettingsTab />);
    await integrationStep('Describe');
    await userEvent.selectOptions(screen.getByLabelText('Documentation URL format'), 'structured');
    fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: primary } });
    expect(screen.getByRole('button', { name: 'Generate draft' })).toBeEnabled();
    await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(args).toEqual({ id: null, jobId: expect.stringMatching(/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i),
      documents: [{ url: primary }], message: 'Create an agent for all documented REST operations in the supplied specifications; ask for missing details.', history: [], current: null });
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_import_public')).toBe(false);
  });
  it('combines every cached/uploaded/pasted primary with an explicit URL and a trusted all-operations AI request', async () => {
    await open();
    const added = '{"openapi":"3.1.0","paths":{}}';
    await userEvent.upload(screen.getByLabelText('Upload API documents'), new File([added], 'added.json', { type: 'application/json' }));
    await screen.findByText('added.json');
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'openapi: 3.1.0\npaths: {}' } });
    const extraUrl = 'https://extra-specs.example.test/api.yaml';
    fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: extraUrl } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const args = invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1];
    expect(args.documents).toEqual([{ url: extraUrl }, cached, { name: 'added.json', text: added }, { name: 'Pasted documentation', text: 'openapi: 3.1.0\npaths: {}' }]);
    expect(args.message).toBe('Create an agent for all documented REST operations in the supplied specifications; ask for missing details.');
    expect(args.current.operations).toEqual(definition.operations);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_import_public')).toBe(false);
  });
  it('cancels public collection through the original native job, preserving input and old active data against late completion', async () => {
    let jobId = '';
    let finish!: (value: unknown) => void;
    const attempted = 'https://new-specs.example.test/spec.json';
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_import_public') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      if (command === 'custom_integrations_builder_status') return Promise.resolve({ job_id: jobId, status: 'running', phase: 'collecting_sources', record: null });
      if (command === 'custom_integrations_builder_cancel') return Promise.resolve({ job_id: jobId, status: 'cancelled', record: { ...record,
        builder: { ...record.builder!, job_id: jobId, generation: 2, status: 'cancelled', documents: [{ name: 'Cancelled specification', text: '', original_url: attempted, source_collection_error: 'Collection cancelled before a response was confirmed', source_provenance: [{ kind: 'primary', original_url: attempted, status: 'requested' }] }] } } });
      return baseInvoke(command);
    });
    await open();
    fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: attempted } });
    await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
    await userEvent.click(screen.getByRole('button', { name: 'Cancel import' }));
    expect(invoke).toHaveBeenCalledWith('custom_integrations_builder_cancel', { jobId });
    expect(await screen.findByText(/Source import cancelled.*no remote rollback/i)).toBeInTheDocument();
    expect(screen.getByLabelText('Documentation URL')).toHaveValue(attempted);
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
    await integrationStep('Describe');
    await act(async () => finish({ reply: 'Late source', definition: { ...definition, name: 'Late replacement' }, questions: [], record: { ...record, draft: { ...definition, name: 'Late replacement' } }, job_id: jobId, status: 'completed' }));
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Public Source API' })).toBeInTheDocument();
    expect(screen.queryByText('Late replacement')).not.toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('list', { name: 'Source collection evidence' })).toHaveTextContent(attempted);
    await integrationStep('Describe');
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_build', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Revise saved metadata without collecting the cancelled URL again' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(invoke.mock.calls.find(([command]) => command === 'custom_integrations_build')![1].documents).toEqual([]);
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_import_public')).toHaveLength(1);
  });
  it('keeps a public import completion in its original background record without replacing the selected record inputs', async () => {
    let persisted = record;
    let jobId = '';
    let finish!: (value: unknown) => void;
    const other = { ...record, id: 'other', draft: { ...definition, name: 'Other Source API' } };
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_list') return Promise.resolve([persisted, other]);
      if (command === 'custom_integrations_import_public') { jobId = args.jobId; return new Promise(resolve => { finish = resolve; }); }
      return baseInvoke(command);
    });
    await open();
    fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: primary } });
    await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
    await userEvent.selectOptions(screen.getByRole('combobox', { name: 'Saved integrations' }), 'other');
    await integrationStep('Connect');
    await userEvent.type(screen.getByLabelText('Password'), 'OTHER-RECORD-PENDING-SECRET');
    persisted = { ...record, draft: { ...definition, name: 'Collected Background API' }, builder: { ...record.builder!, job_id: jobId, generation: 2 } };
    await act(async () => finish({ reply: 'Collected source', definition: persisted.draft, questions: [], record: persisted, job_id: jobId, status: 'completed' }));
    expect(await screen.findByRole('option', { name: 'Collected Background API — active' })).toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Other Source API' })).toBeInTheDocument();
    await integrationStep('Connect');
    expect(screen.getByLabelText('Password')).toHaveValue('OTHER-RECORD-PENDING-SECRET');
    expect(screen.getByRole('combobox', { name: 'Saved integrations' })).toHaveValue('other');
    expect(invoke.mock.calls.filter(([command]) => command === 'custom_integrations_import_public')).toHaveLength(1);
    expect(invoke.mock.calls.some(([command]) => command === 'custom_integrations_build')).toBe(false);
  });
  it('counts an accepted pasted snapshot once after failure, admits the sixteenth source and still rejects a seventeenth', async () => {
    const existing = [cached, ...Array.from({ length: 13 }, (_, index) => ({ name: `existing-${index}.json`, text: '{"openapi":"3.1.0","paths":{}}', opaque_metadata: { index, keep: true } }))];
    current = { ...record, builder: { ...record.builder!, documents: existing } };
    const pasted = `openapi: 3.1.0\ninfo:\n  description: ${'é'.repeat(1000)}\npaths: {}`;
    const acceptedPaste = { name: 'Pasted documentation', text: pasted, hash: 'accepted-paste-hash', opaque_metadata: { keep: [0, false] } };
    const recovered = [...existing, acceptedPaste];
    let turns = 0;
    invoke.mockImplementation((command, args) => {
      if (command === 'custom_integrations_build' && ++turns === 1) return Promise.resolve({ reply: '', definition, questions: [], job_id: args.jobId, status: 'failed', error: 'Metadata provider failed after accepting sources',
        record: { ...current, builder: { ...record.builder!, job_id: args.jobId, generation: 2, status: 'failed', documents: recovered, error: 'Metadata provider failed after accepting sources' } } });
      return baseInvoke(command);
    });
    await open();
    await integrationStep('Describe');
    fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: pasted } });
    fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Generate from all provided specifications' } });
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Metadata provider failed');
    expect(screen.getByLabelText('Paste documentation')).toHaveValue(pasted);
    const sixteenth = '{"openapi":"3.1.0","paths":{"/sixteen":{"get":{}}}}';
    await userEvent.upload(screen.getByLabelText('Upload API documents'), new File([sixteenth], 'sixteenth.json', { type: 'application/json' }));
    expect(await screen.findByText('sixteenth.json')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await userEvent.upload(screen.getByLabelText('Upload API documents'), new File(['{}'], 'seventeenth.json', { type: 'application/json' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(/at most 16/);
    expect(screen.queryByText('seventeenth.json', { selector: '.custom-integration-uploads span' })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
    const documents = invoke.mock.calls.filter(([command]) => command === 'custom_integrations_build').at(-1)![1].documents;
    expect(documents).toEqual([...recovered, { name: 'sixteenth.json', text: sixteenth }]);
    expect(documents).toHaveLength(16);
    const bytes = documents.reduce((total: number, source: { text: string }) => total + new TextEncoder().encode(source.text).byteLength, 0);
    expect(bytes).toBe([...recovered, { name: 'sixteenth.json', text: sixteenth }].reduce((total, source) => total + new TextEncoder().encode(source.text).byteLength, 0));
  });
  it('shows latest failed collection evidence rather than presenting the preserved draft provenance as the failed URL result', async () => {
    const failed = 'https://blocked.example.test/spec.json';
    current = { ...record, builder: { ...record.builder!, status: 'failed', error: 'Public source collection failed; previous draft preserved.', documents: [{ name: 'Blocked public source', text: '', original_url: failed,
      source_collection_error: 'Public source address policy blocked this URL', source_provenance: [{ kind: 'primary', original_url: failed, status: 'blocked', error: 'Address policy blocked before fetch', bytes: 0, redirects: [] }] }] } };
    await open();
    await integrationStep('Review');
    const evidence = screen.getByRole('list', { name: 'Source collection evidence' });
    expect(evidence).toHaveTextContent(failed); expect(evidence).toHaveTextContent('blocked');
    expect(evidence).not.toHaveTextContent(primary);
    expect(screen.getByText(/Latest source collection is incomplete/)).toBeInTheDocument();
    expect(screen.getByText('Public source address policy blocked this URL')).toBeInTheDocument();
    await integrationStep('Review');
    expect(screen.getByRole('heading', { name: 'Public Source API' })).toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Documented operations' })).toHaveTextContent('/admin');
    await integrationStep('Activate');
    expect(screen.getByRole('button', { name: 'Disable integration' })).toBeInTheDocument();
    await integrationStep('Describe');
    expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(command))).toBe(false);
  });
});
