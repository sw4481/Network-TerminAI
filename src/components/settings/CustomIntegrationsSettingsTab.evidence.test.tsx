import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';
const referenceId = 'a'.repeat(64);
const primary = { source: 'primary-api.json', pointer: '/paths/~1health/get', hash: 'legacy-primary-hash', source_role: 'primary' as const, version: null, opaque_primary: { keep: [false, 0] } };
const reference = { source: 'https://schemas.example.test/shared.json', pointer: '/components/schemas/Health', hash: 'b'.repeat(64), source_role: 'reference' as const, version: { revision: 7 }, opaque_reference: { keep: ['all', false, 0] } };
const definition: CustomIntegrationDefinition = {
  name: 'Evidence API', description: '', instructions: '', servers: ['https://api.example.test'], auth: { type: 'basic' }, fields: [],
  operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true, source_evidence: [primary, { reference_id: referenceId, source_role: 'reference' }] }],
  test_operation: 'health', sources: ['primary-api.json'], warnings: [], reference_evidence: { [referenceId]: reference },
};
let current: CustomIntegrationRecord;
beforeEach(() => {
  current = { id: 'evidence', draft: structuredClone(definition), active: null, values: { reviewed_reads: ['health'] }, configured: false, tested: false, enabled: false, architect_enabled: false, revision: 1 };
  invoke.mockReset(); invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_save' ? current : []);
});
async function details() {
  render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Evidence API — inactive' });
  await userEvent.selectOptions(screen.getByLabelText('Saved integrations'), 'evidence');
  await integrationStep('Review');
  await userEvent.click(within(screen.getByRole('list', { name: 'Documented operations' })).getByText('Operation details and source evidence'));
  return screen.getByLabelText('Operation contract and evidence');
}
it.each(['missing registry', 'primary masquerading as reference', 'missing full metadata'])('reports %s explicitly without dropping or promoting a reference slot', async malformed => {
  if (malformed === 'missing registry') delete current.draft.reference_evidence;
  else if (malformed === 'primary masquerading as reference') current.draft.reference_evidence![referenceId].source_role = 'primary';
  else delete current.draft.reference_evidence![referenceId].version;
  const preview = await details();
  expect(screen.getByRole('alert')).toHaveTextContent(/Native reference citation is missing or malformed/);
  const expanded = JSON.parse(preview.textContent!).source_evidence;
  expect(expanded).toHaveLength(2); expect(expanded[0]).toEqual(primary);
  expect(expanded[1].reference_id).toBe(referenceId); expect(expanded[1].source_role).toBe('reference');
  expect(expanded[1].citation_error).toMatch(/not primary evidence/);
});
it('keeps legacy all-inline evidence byte-for-byte in the operation view without requiring a registry', async () => {
  current.draft.operations[0].source_evidence = [primary, reference];
  delete current.draft.reference_evidence;
  const preview = await details();
  expect(JSON.parse(preview.textContent!).source_evidence).toEqual([primary, reference]);
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});
it('resolves full native indexed references in operation evidence while preserving inline primary metadata and the canonical save payload', async () => {
  const preview = await details();
  expect(preview).toHaveTextContent(reference.source);
  const expanded = JSON.parse(preview.textContent!);
  expect(expanded.source_evidence[0]).toEqual(primary);
  expect(expanded.source_evidence[1]).toMatchObject(reference);
  expect(expanded.source_evidence[1].source_role).toBe('reference');
  expect(expanded.source_evidence[1].reference_id).toBe(referenceId);
  await userEvent.click(screen.getByRole('button', { name: 'Save draft' }));
  const saved = invoke.mock.calls.find(([name]) => name === 'custom_integrations_save')![1].definition;
  expect(saved.operations[0].source_evidence).toEqual(definition.operations[0].source_evidence);
  expect(saved.reference_evidence).toEqual(definition.reference_evidence);
});
