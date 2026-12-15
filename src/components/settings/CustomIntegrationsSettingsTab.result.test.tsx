import { act, render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CustomIntegrationRecord } from '../../lib/customIntegrations';
const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';

function ready(): CustomIntegrationRecord {
  return { id: 'result-api', draft: { name: 'Result API', description: '', instructions: '', servers: ['https://api.example.test'], auth: { type: 'none' }, fields: [],
    operations: [{ id: 'discover', method: 'GET', path: '/discover', read_only: true, connection_test_without_arguments: true }], test_operation: 'discover', sources: ['api.json'], warnings: [] },
    active: null, revision: 2, values: { reviewed_reads: ['discover'], auth: { selections: { discover: 0 }, oauth: {} } }, configured: true, tested: false, enabled: false, architect_enabled: false,
    authentication: { schemes: [], operations: [{ id: 'discover', selection: 0, alternatives: [{ index: 0, scheme_ids: [], scopes: {}, supported: true, reason: null }] }], api_origins: ['https://api.example.test'], ca_origins: [], configured: true, vault_unlocked: true, requires_reentry: false, reentry_reason: null, tls: [] } };
}
let current: CustomIntegrationRecord;
beforeEach(() => {
  current = ready(); invoke.mockReset();
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_test' ? Promise.reject(new Error('API returned HTTP 404 Not Found')) : []);
});
async function openTest() {
  const user = userEvent.setup(); render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Result API — inactive' });
  await user.selectOptions(screen.getByLabelText('Saved integrations'), current.id);
  return user;
}
it('shows a failed native test beside the request instead of only in an off-screen global banner', async () => {
  const user = await openTest();
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  const result = await screen.findByRole('region', { name: 'Connection test result' });
  expect(result).toBeVisible();
  expect(result).toHaveTextContent('GET /discover');
  expect(result).toHaveTextContent('API returned HTTP 404 Not Found');
  expect(within(result).getByRole('heading', { name: 'Connection test failed' })).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Step 4: Test' })).toHaveAttribute('aria-current', 'step');
  expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_activate')).toBe(false);
});

it('replaces a previous failure when the user explicitly retries and never replays the request automatically', async () => {
  const user = await openTest();
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  expect(await screen.findByRole('heading', { name: 'Connection test failed' })).toBeVisible();
  let finish!: (value: unknown) => void;
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_test' ? new Promise(resolve => { finish = resolve; }) : []);
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  const result = screen.getByRole('region', { name: 'Connection test result' });
  expect(result).toHaveTextContent('Testing connection…');
  expect(result).not.toHaveTextContent('404');
  current = { ...current, tested: true, test_receipt: 'retry-receipt' };
  await act(async () => finish({ ok: true, message: 'Retry passed', revision: 2, test_receipt: 'retry-receipt' }));
  expect(await within(result).findByRole('heading', { name: 'Connection test passed' })).toBeVisible();
  expect(result).toHaveTextContent('Retry passed');
  expect(invoke.mock.calls.filter(([name]) => name === 'custom_integrations_test')).toHaveLength(2);
});

it('marks a passing result as outdated when the operation selection changes and blocks continuation', async () => {
  invoke.mockImplementation(async command => {
    if (command === 'custom_integrations_list') return [current];
    if (command === 'custom_integrations_test') { current = { ...current, tested: true, test_receipt: 'saved-receipt' }; return { ok: true, message: 'Passed', revision: 2, test_receipt: 'saved-receipt' }; }
    return [];
  });
  const user = await openTest();
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  expect(await screen.findByRole('heading', { name: 'Connection test passed' })).toBeVisible();
  await user.selectOptions(screen.getByRole('combobox', { name: 'Connection test operation' }), '');
  expect(screen.getByRole('region', { name: 'Connection test result' })).toHaveTextContent('earlier saved configuration or selection');
  expect(screen.getByRole('button', { name: 'Continue to Activate' })).toBeDisabled();
  expect(invoke.mock.calls.filter(([name]) => name === 'custom_integrations_test')).toHaveLength(1);
});

it('shows progress and a passing result without jumping away before the user can read it', async () => {
  let finish!: (result: unknown) => void;
  invoke.mockImplementation(async command => command === 'custom_integrations_list' ? [current] : command === 'custom_integrations_test' ? new Promise(resolve => { finish = resolve; }) : []);
  const user = await openTest();
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  const result = await screen.findByRole('region', { name: 'Connection test result' });
  expect(within(result).getByRole('heading', { name: 'Testing connection…' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  current = { ...current, tested: true, test_receipt: 'verified-receipt' };
  await act(async () => finish({ ok: true, message: 'Reviewed request completed successfully', revision: 2, test_receipt: 'verified-receipt' }));
  expect(await within(result).findByRole('heading', { name: 'Connection test passed' })).toBeVisible();
  expect(result).toHaveTextContent('Reviewed request completed successfully');
  expect(result).toHaveTextContent('GET /discover');
  expect(screen.getByRole('button', { name: 'Step 4: Test' })).toHaveAttribute('aria-current', 'step');
  expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_activate')).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Continue to Activate' }));
  expect(screen.getByRole('button', { name: 'Step 5: Activate' })).toHaveAttribute('aria-current', 'step');
  expect(invoke.mock.calls.some(([name]) => name === 'custom_integrations_activate')).toBe(false);
});
