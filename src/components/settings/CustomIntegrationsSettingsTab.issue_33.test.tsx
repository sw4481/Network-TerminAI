import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it, vi } from 'vitest';
import type { CustomIntegrationDefinition } from '../../lib/customIntegrations';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => invoke(...args) }));
import CustomIntegrationsSettingsTab from './CustomIntegrationsSettingsTab';
import { integrationStep } from './customIntegrationTestNavigation';

it('issue #33 distinguishes draft connection saves from revocation of the installed connection (mounted IPC seam)', async () => {
  const active: CustomIntegrationDefinition = {
    name: 'Connection Copy API', description: 'Installed connection A', instructions: '', servers: ['https://a.example.test'],
    auth: { type: 'basic' }, fields: [], operations: [{ id: 'health', method: 'GET', path: '/health', read_only: true }],
    test_operation: 'health', sources: ['api.json'], warnings: [],
    coverage: { complete: true, source_count: 1, known_operations: 1, unsupported_operations: 0 },
  };
  const record = {
    id: 'copy', active, draft: { ...active, description: 'Separate candidate connection B', servers: ['https://b.example.test'] },
    active_revision: 1, revision: 2, has_pending_replacement: true, enabled: true, architect_enabled: false,
    configured: true, tested: false, test_receipt: null, active_tested: true,
    values: { reviewed_reads: ['health'] }, active_values: { reviewed_reads: ['health'] },
  };
  invoke.mockReset();
  invoke.mockImplementation(async (command: string) => command === 'custom_integrations_list' ? [record] : []);
  render(<CustomIntegrationsSettingsTab />);
  await screen.findByRole('option', { name: 'Connection Copy API — active' });
  await userEvent.selectOptions(screen.getByLabelText('Saved integrations'), 'copy');
  await integrationStep('Connect');
  const connection = within(screen.getByRole('region', { name: 'Draft connection settings' }));
  expect(connection.getByText(/Saving draft connection\/security changes does not replace the installed connection/)).toHaveTextContent(/Test the draft and explicitly activate it/);
  expect(connection.getByText(/Clearing credentials, vault locking, rotation, or disabling can still revoke execution/)).toBeInTheDocument();
  expect(connection.queryByText(/Saving connection\/security changes disables execution until tested and activated again/)).not.toBeInTheDocument();
  expect(invoke.mock.calls.some(([command]) => ['custom_integrations_configure', 'custom_integrations_test', 'custom_integrations_activate', 'custom_integrations_set_enabled'].includes(command))).toBe(false);
});
