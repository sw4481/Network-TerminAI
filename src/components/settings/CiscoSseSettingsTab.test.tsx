import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import CiscoSseSettingsTab from './CiscoSseSettingsTab';
import * as tauri from '../../lib/tauri';
import { SETTINGS_TABS } from '../../windows/settingsTabs';
import { Settings } from '../../windows/Settings';
import { invoke } from '@tauri-apps/api/core';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: vi.fn() }));
vi.mock('../../features/attention/AttentionPreference', () => ({ AttentionPreference: () => null }));
vi.mock('../../features/kanban/KanbanPreference', () => ({ KanbanPreference: () => null }));
vi.mock('../../lib/tauri', async importOriginal => ({
  ...await importOriginal<typeof import('../../lib/tauri')>(),
  aiGetConfig: vi.fn(),
  contextGraphGetEnabled: vi.fn(),
  contextGraphGetStaleness: vi.fn(),
  agentCatalogUpdateStart: vi.fn(),
  agentCatalogUpdateStatus: vi.fn(),
  ciscoSseGetConfig: vi.fn(),
  ciscoSseSaveConfig: vi.fn(),
  ciscoSseTestConnection: vi.fn(),
}));

const config: tauri.CiscoSseConfig = { apiKey: 'example-key', apiSecret: 'example-secret', deployment: 'global', childOrgId: '' };
const catalogStatus: tauri.ApiCatalogUpdateResult = { agent_id: 'cisco-sse', catalog_id: 'cisco_sse', job_id: null, state: 'idle', phase: null, added: 0, already_known: 0, skipped: 0, warnings: [], source_urls: [], checked_at: null, error: null };

async function fill() {
  const user = userEvent.setup();
  await user.type(screen.getByLabelText('API Key'), config.apiKey);
  await user.type(screen.getByLabelText('API Secret'), config.apiSecret);
  return user;
}

describe('CiscoSseSettingsTab', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(tauri.aiGetConfig).mockResolvedValue(null);
    vi.mocked(tauri.contextGraphGetEnabled).mockResolvedValue(false);
    vi.mocked(tauri.contextGraphGetStaleness).mockResolvedValue(7200);
    vi.mocked(tauri.agentCatalogUpdateStatus).mockResolvedValue(catalogStatus);
    vi.mocked(tauri.agentCatalogUpdateStart).mockResolvedValue({ ...catalogStatus, state: 'completed' });
    vi.mocked(tauri.ciscoSseGetConfig).mockResolvedValue(null);
    vi.mocked(tauri.ciscoSseSaveConfig).mockResolvedValue(undefined);
    vi.mocked(tauri.ciscoSseTestConnection).mockResolvedValue({ ok: true, message: 'Read probe succeeded.' });
  });

  it('registers under Cisco and renders accessible fixed-host fields and setup help', async () => {
    expect(SETTINGS_TABS).toContainEqual({ id: 'cisco_sse', label: 'Cisco SSE', category: 'Cisco' });
    render(<CiscoSseSettingsTab />);
    await waitFor(() => expect(screen.queryByText('Loading configuration…')).not.toBeInTheDocument());
    expect(screen.getByRole('heading', { name: 'Cisco SSE' })).toBeInTheDocument();
    expect(screen.getByText('Cisco Secure Access')).toBeInTheDocument();
    expect(screen.getByLabelText('API Secret')).toHaveAttribute('type', 'password');
    expect(screen.getAllByRole('option')).toHaveLength(2);
    expect(screen.getByRole('option', { name: /api.au.sse.cisco.com/ })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: /setup guide/i })).toHaveAttribute('href', 'https://developer.cisco.com/docs/cloud-security/secure-access-api-getting-started/');
    expect(screen.queryByRole('checkbox')).not.toBeInTheDocument();
  });

  it('mounts Cisco SSE from navigation and routes API updates only to cisco-sse', async () => {
    render(<Settings isOpen onClose={() => {}} />);
    const user = userEvent.setup();
    await user.click(screen.getByRole('button', { name: 'Cisco SSE' }));
    expect(await screen.findByRole('heading', { name: 'Cisco SSE' })).toBeInTheDocument();
    expect(screen.getByLabelText('API Secret')).toBeInTheDocument();
    const update = screen.getByRole('button', { name: 'Update APIs for Cisco SSE' });
    await waitFor(() => expect(update).toBeEnabled());
    expect(tauri.agentCatalogUpdateStatus).toHaveBeenCalledWith('cisco-sse');
    await user.click(update);
    expect(tauri.agentCatalogUpdateStart).toHaveBeenCalledWith('cisco-sse');
    expect(screen.getAllByRole('button', { name: /Update APIs for/ })).toHaveLength(1);
    await user.click(screen.getByRole('button', { name: 'General' }));
    expect(screen.queryByLabelText('API Secret')).not.toBeInTheDocument();
  });

  it('uses frozen command names and config payloads in the real IPC wrappers', async () => {
    const real = await vi.importActual<typeof tauri>('../../lib/tauri');
    vi.mocked(invoke).mockResolvedValue(null);
    await real.ciscoSseGetConfig();
    expect(invoke).toHaveBeenLastCalledWith('cisco_sse_get_config');
    await real.ciscoSseSaveConfig(config);
    expect(invoke).toHaveBeenLastCalledWith('cisco_sse_save_config', { config });
    await real.ciscoSseTestConnection(config);
    expect(invoke).toHaveBeenLastCalledWith('cisco_sse_test_connection', { config });
  });

  it('loads saved values without overwriting fields edited during loading', async () => {
    let resolve!: (value: typeof config) => void;
    vi.mocked(tauri.ciscoSseGetConfig).mockReturnValue(new Promise(r => { resolve = r; }));
    render(<CiscoSseSettingsTab />);
    const user = userEvent.setup();
    await user.type(screen.getByLabelText('API Key'), 'edited-key');
    await act(async () => resolve({ ...config, childOrgId: '123' }));
    expect(screen.getByLabelText('API Key')).toHaveValue('edited-key');
    expect(screen.getByLabelText('API Secret')).toHaveValue(config.apiSecret);
    expect(screen.getByLabelText(/child organization/i)).toHaveValue('123');
  });

  it('validates required credentials for save and test', async () => {
    render(<CiscoSseSettingsTab />);
    const user = userEvent.setup();
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect(screen.getByRole('alert')).toHaveTextContent(/API key and API secret/i);
    await user.click(screen.getByRole('button', { name: 'Test Connection' }));
    expect(tauri.ciscoSseSaveConfig).not.toHaveBeenCalled();
    expect(tauri.ciscoSseTestConnection).not.toHaveBeenCalled();
  });

  it('tests current unsaved values and preserves authenticated-but-forbidden detail', async () => {
    vi.mocked(tauri.ciscoSseTestConnection).mockResolvedValue({ ok: false, message: 'Authenticated, but read probe forbidden: required scope unavailable.' });
    render(<CiscoSseSettingsTab />);
    const user = await fill();
    await user.selectOptions(screen.getByLabelText('Deployment'), 'australia');
    await user.type(screen.getByLabelText(/child organization/i), '456');
    await user.click(screen.getByRole('button', { name: 'Test Connection' }));
    expect(tauri.ciscoSseTestConnection).toHaveBeenCalledWith({ ...config, deployment: 'australia', childOrgId: '456' });
    expect(tauri.ciscoSseSaveConfig).not.toHaveBeenCalled();
    expect(await screen.findByRole('alert')).toHaveTextContent(/Authenticated, but read probe forbidden/);
  });

  it('saves an absent optional org as the frozen empty-string DTO and shows success', async () => {
    render(<CiscoSseSettingsTab />);
    const user = await fill();
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect(tauri.ciscoSseSaveConfig).toHaveBeenCalledWith(config);
    expect(await screen.findByRole('status')).toHaveTextContent(/configuration saved/i);
    await user.click(screen.getByRole('button', { name: 'Test Connection' }));
    expect(await screen.findByText('Read probe succeeded.')).toBeInTheDocument();
  });

  it('reports initial load errors without replacing edited values', async () => {
    vi.mocked(tauri.ciscoSseGetConfig).mockRejectedValue(new Error('Storage unavailable'));
    render(<CiscoSseSettingsTab />);
    expect(await screen.findByRole('alert')).toHaveTextContent(/load failed.*Storage unavailable/i);
    expect(screen.getByLabelText('API Key')).toHaveValue('');
  });

  it.each(['save', 'test'] as const)('shows %s loading and errors, then allows retry', async action => {
    let reject!: (reason: Error) => void;
    const pending = new Promise<never>((_, r) => { reject = r; });
    if (action === 'save') vi.mocked(tauri.ciscoSseSaveConfig).mockReturnValue(pending);
    else vi.mocked(tauri.ciscoSseTestConnection).mockReturnValue(pending);
    render(<CiscoSseSettingsTab />);
    const user = await fill();
    await user.click(screen.getByRole('button', { name: action === 'save' ? 'Save' : 'Test Connection' }));
    expect(screen.getByRole('button', { name: action === 'save' ? 'Saving…' : 'Testing…' })).toBeDisabled();
    await act(async () => reject(new Error('Request unavailable')));
    expect(await screen.findByRole('alert')).toHaveTextContent(/failed.*Request unavailable/i);
    expect(screen.getByRole('button', { name: action === 'save' ? 'Save' : 'Test Connection' })).toBeEnabled();
  });
});
