import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';
import type { CustomIntegrationRecord, IntegrationNamedDocument } from '../../lib/customIntegrations';
const navigation: IntegrationNamedDocument = { name: 'Discovered documentation 1', kind: 'discovery', evidence_kind: 'navigation_only', source_id: 'discovery-source', source_uri: 'http://docs.example.test:8080/help', original_url: 'http://docs.example.test:8080', hash: 'a'.repeat(64), raw_bytes: 64000, snapshot_kind: 'bounded_navigation_not_exact_replay', visible_text: 'API reference link. <script>not executable</script>', truncated: true, links_truncated: true,
  links: [{ link_id: 'link-1', label: 'API reference', url: 'https://specs.example.test/api.json' }], discovery_decision: { action: 'follow', link_id: 'link-1' } };
const discoveredSpec: IntegrationNamedDocument = { name: 'Complete fetched specification', text: '{"openapi":"3.0.0","paths":{}}', discovered_contract: true, source_uri: 'https://specs.example.test/api.json', hash: 'b'.repeat(64), opaque: { keep: [false, 0] } };
const discoveryRecord = (documents: IntegrationNamedDocument[]): CustomIntegrationRecord => ({ id: 'discovered', draft: { name: 'Discovered API', description: '', instructions: '', servers: ['https://api.example.test'], auth: { type: 'none' }, fields: [], operations: [], test_operation: null, sources: [], warnings: [], endpoint_binding_required: true }, active: null, values: {}, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 1,
  builder: { messages: [], documents, questions: [], job_id: 'saved', status: 'completed', generation: 1 } });
async function openRecord() {
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  await screen.findByRole('option', { name: 'Discovered API — inactive' });
  await userEvent.selectOptions(screen.getByLabelText('Saved integrations'), 'discovered');
  await integrationStep('Review');
}
const calls = (name: string) => invoke.mock.calls.filter(([command]) => command === name);
beforeEach(() => {
  invoke.mockReset();
  invoke.mockImplementation(async command => command === 'custom_integrations_build' ? new Promise(() => {}) : []);
});
it('reports native discovery progress decisions and limits without claiming complete website coverage', async () => {
  invoke.mockImplementation(async (command, args) => command === 'custom_integrations_build' ? new Promise(() => {}) : command === 'custom_integrations_builder_status' ? { job_id: args.jobId, status: 'running', source_progress: { stage: 'discovering_documents', decisions: 2, primary_documents: 0, decoded_bytes: 8192 } } : []);
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: 'https://docs.example.test/start' } });
  await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
  expect(await screen.findByText(/Native discovery progress: 2 decisions.*0 primary documents.*8192 decoded bytes/)).toHaveTextContent(/not.*website.*complete/i);
});
it('requires explicit original-seed refetch for nav-only failure and never replays bounded text as primary/prose', async () => {
  const stopped = { ...navigation, source_collection_error: 'Native discovery decision limit reached', discovery_decision: { action: 'stop' as const, questions: ['Please supply a complete API specification.'] } };
  const later = { ...stopped, name: 'Discovered documentation 2', source_id: 'later-navigation', original_url: 'https://docs.example.test/later' };
  const current = discoveryRecord([stopped, later]); current.builder!.status = 'failed'; current.builder!.error = 'No complete specification was accepted';
  let startedJob = '';
  invoke.mockImplementation(async (command, args) => {
    if (command === 'custom_integrations_list') return startedJob ? [{ ...current, builder: { ...current.builder!, job_id: startedJob, generation: 2, status: 'running', documents: [{ name: 'Requested discovery', kind: 'discover', text: '', original_url: navigation.original_url }] } }] : [current];
    if (command === 'custom_integrations_build') { startedJob = args.jobId; return new Promise(() => {}); }
    if (command === 'custom_integrations_builder_status') return { job_id: args.jobId, status: 'running', record_id: 'discovered' };
    return [];
  });
  await openRecord();
  expect(calls('custom_integrations_build')).toHaveLength(0);
  await integrationStep('Describe');
  expect(screen.getByRole('button', { name: 'Revise draft' })).toBeDisabled();
  await integrationStep('Review');
  expect(screen.getByText(/bounded navigation.*not.*exact replay.*refetch/i)).toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Refetch discovery source' }));
  expect(calls('custom_integrations_build')).toHaveLength(1);
  const documents = calls('custom_integrations_build')[0][1].documents;
  expect(documents).toEqual([{ url: navigation.original_url, kind: 'discover' }]);
  const previous = screen.getByRole('region', { name: 'Documentation discovery evidence' });
  expect(previous).toHaveTextContent(navigation.source_uri!);
  expect(previous).toHaveTextContent('Previous attempt');
  expect(documents.every((source: Record<string, unknown>) => source.kind !== 'prose')).toBe(true);
  expect(documents.filter((source: Record<string, unknown>) => source.kind === 'discovery').every((source: Record<string, unknown>) => !('text' in source))).toBe(true);
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_import_public', 'custom_integrations_test', 'custom_integrations_activate'].includes(name))).toBe(false);
});
it('shows bounded native navigation decisions separately from full contract snapshots and preserves them without refetch', async () => {
  const current = discoveryRecord([navigation, discoveredSpec]);
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_build' ? new Promise(() => {}) : []);
  await openRecord();
  const trace = screen.getByRole('region', { name: 'Documentation discovery evidence' });
  expect(trace).toHaveTextContent(/navigation only.*not.*API contract/i);
  expect(trace).toHaveTextContent(navigation.source_uri!); expect(trace).toHaveTextContent(navigation.hash!);
  expect(trace).toHaveTextContent('Follow'); expect(trace).toHaveTextContent('API reference');
  expect(trace).toHaveTextContent(/truncated/i); expect(trace).toHaveTextContent(/8.*decisions/); expect(trace).toHaveTextContent(/120.*seconds/);
  expect(trace.querySelector('script')).toBeNull(); expect(trace.querySelector('a')).toBeNull();
  await integrationStep('Describe');
  const snapshots = screen.getByRole('list', { name: 'Uploaded API documents' });
  expect(snapshots).toHaveTextContent(discoveredSpec.name); expect(snapshots).not.toHaveTextContent(navigation.name);
  fireEvent.change(screen.getByLabelText('Request or revision'), { target: { value: 'Improve presentation using the complete saved specification' } });
  await userEvent.click(screen.getByRole('button', { name: 'Revise draft' }));
  expect(calls('custom_integrations_build')[0][1].documents).toEqual([]);
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_import_public', 'custom_integrations_test', 'custom_integrations_activate'].includes(name))).toBe(false);
});
it('allows an explicit Structured choice to import saved full specs without replaying navigation diagnostics or calling discovery', async () => {
  const current = discoveryRecord([navigation, discoveredSpec]);
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_import' ? { definition: current.draft, questions: [], reply: 'Structured saved snapshot imported' } : []);
  await openRecord();
  await integrationStep('Describe');
  await userEvent.selectOptions(screen.getByLabelText('Documentation URL format'), 'structured');
  expect(screen.getByRole('button', { name: 'Import catalog' })).toBeEnabled();
  await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
  expect(calls('custom_integrations_import')[0][1].documents).toEqual([discoveredSpec]);
  expect(calls('custom_integrations_build')).toHaveLength(0);
});
it('keeps explicitly structured URLs strict and never falls back into model discovery on failure', async () => {
  invoke.mockImplementation(async (command, args) => command === 'custom_integrations_import_public' ? { job_id: args.jobId, status: 'failed', error: 'Malformed structured API specification', definition: null, questions: [] } : []);
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  await userEvent.selectOptions(screen.getByLabelText('Documentation URL format'), 'structured');
  fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: 'https://specs.example.test/broken.json' } });
  expect(screen.getByRole('button', { name: 'Import catalog' })).toBeEnabled();
  await userEvent.click(screen.getByRole('button', { name: 'Import catalog' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('Malformed structured API specification');
  expect(calls('custom_integrations_import_public')[0][1].documents).toEqual([{ url: 'https://specs.example.test/broken.json' }]);
  expect(calls('custom_integrations_build')).toHaveLength(0);
  expect(screen.getByLabelText('Documentation URL format')).toHaveValue('structured');
  expect(screen.getByText(/Only explicitly supplied documentation URLs are fetched; navigation links never authorize a site crawl/)).toBeInTheDocument();
});
it('does not reinterpret malformed pasted structured input as prose or discover', async () => {
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  expect(screen.getByLabelText('Pasted documentation format')).toHaveValue('structured');
  fireEvent.change(screen.getByLabelText('Paste documentation'), { target: { value: 'not valid OpenAPI JSON or YAML' } });
  await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
  expect(calls('custom_integrations_build')[0][1].documents).toEqual([{ name: 'Pasted documentation', text: 'not valid OpenAPI JSON or YAML' }]);
});
it('defaults a supplied URL to bounded native discovery, never a deterministic structured import or product action', async () => {
  render(<CustomIntegrationsSettingsTab />);
  await integrationStep('Describe');
  expect(screen.getByLabelText('Documentation URL format')).toHaveValue('discover');
  expect(screen.getByRole('option', { name: 'Discover documentation (agent)' })).toBeInTheDocument();
  expect(screen.getByText(/Discover mode lets the native documentation agent visit.*relevant documentation links/)).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText('Documentation URL'), { target: { value: 'http://appliance.example.test:8080' } });
  expect(screen.getByRole('button', { name: 'Import catalog' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Generate draft' }));
  expect(calls('custom_integrations_build')[0][1].documents).toEqual([{ url: 'http://appliance.example.test:8080', kind: 'discover' }]);
  expect(invoke.mock.calls.some(([name]) => ['custom_integrations_import', 'custom_integrations_import_public', 'custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate'].includes(name))).toBe(false);
});
