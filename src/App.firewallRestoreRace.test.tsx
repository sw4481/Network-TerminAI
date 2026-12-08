import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { useTabs } from './state/tabsStore';
import App from './App';

const h = vi.hoisted(() => ({ invoke: vi.fn(), getOrCreate: vi.fn(), listeners: new Map<string, (event: { payload: unknown }) => void>() }));
vi.mock('@tauri-apps/api/core', () => ({ invoke: h.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn(async (name, handler) => { h.listeners.set(name, handler); return () => h.listeners.delete(name); }), emit: vi.fn(async () => {}) }));
vi.mock('./lib/terminalRegistry', () => ({ getOrCreate: h.getOrCreate, dispose: vi.fn(), ptyTabIdFor: () => null }));
vi.mock('./hooks/useSessionSave', () => ({ useSessionSave: () => {} }));
vi.mock('./hooks/usePaneSplit', () => ({ usePaneSplit: () => ({}) }));
vi.mock('./features/firewallMigration/FirewallMigrationTab', () => ({ FirewallMigrationTab: () => <div data-testid="migration-instance">Synthetic migration controls</div> }));
vi.mock('./components/TabBar', () => ({ TabBar: () => null }));
vi.mock('./components/CommandBlock', () => ({ CommandBlock: () => null }));
vi.mock('./components/AgentPanel', () => ({ AgentPanel: () => null }));
vi.mock('./components/canvas/CanvasWorkspace', () => ({ CanvasWorkspace: () => null }));
vi.mock('./components/SearchBar', () => ({ SearchBar: () => null }));
vi.mock('./windows/Settings', () => ({ Settings: () => null }));
vi.mock('./components/CommandPalette', () => ({ CommandPalette: () => null }));
vi.mock('./components/WorkflowRunner', () => ({ WorkflowRunner: () => null }));
vi.mock('./components/GlobalCommandBar', () => ({ GlobalCommandBar: () => null }));
vi.mock('./components/notebooks/NotebookLibrary', () => ({ NotebookLibrary: () => null }));
vi.mock('./components/notebooks/NotebookPanel', () => ({ NotebookPanel: () => null }));
vi.mock('./components/StatusFooter', () => ({ StatusFooter: () => null }));
vi.mock('./components/UpdateNotification', () => ({ UpdateNotification: () => null }));
vi.mock('./components/api/ApiTab', () => ({ ApiTab: () => null }));
vi.mock('./components/netconf/NetconfTab', () => ({ NetconfTab: () => null }));
vi.mock('./components/PaneContainer', () => ({ PaneContainer: () => <div data-testid="registry-pane" /> }));
vi.mock('./components/Terminal', () => ({ Terminal: () => <div data-testid="legacy-terminal" /> }));
vi.mock('./components/SavedSSHConnectionsModal', () => ({ SavedSSHConnectionsModal: () => null }));
vi.mock('./components/SerialConsolePanel', () => ({ SerialConsolePanel: () => null }));
vi.mock('./components/SftpPanel', () => ({ SftpPanel: () => null }));
vi.mock('./components/RecentlyClosedModal', () => ({ RecentlyClosedModal: () => null }));
vi.mock('./components/ChangeWindowPanel', () => ({ ChangeWindowPanel: () => null }));
vi.mock('./components/FanoutPanel', () => ({ FanoutPanel: () => null }));
vi.mock('./components/FanoutGroupsPanel', () => ({ FanoutGroupsPanel: () => null }));
vi.mock('./components/BrowserUrlModal', () => ({ default: () => null }));
vi.mock('./components/DriftSidebar', () => ({ DriftSidebar: () => null }));
vi.mock('./components/BlastRadius/BlastRadiusHost', () => ({ BlastRadiusHost: () => null }));
vi.mock('./components/BlastRadius/RuleEditor', () => ({ RuleEditor: () => null }));
vi.mock('./components/BlastRadius/DecisionLogView', () => ({ DecisionLogView: () => null }));
vi.mock('./components/IntentEditor', () => ({ IntentEditor: () => null }));
vi.mock('./components/PcapPanel', () => ({ PcapPanel: () => null }));
vi.mock('./components/DiagramPanel', () => ({ DiagramPanel: () => null }));
vi.mock('./components/help/HelpModal', () => ({ HelpModal: () => null }));
vi.mock('./components/StateDrawer', () => ({ StateDrawer: () => null }));
vi.mock('./components/MetadataCard', () => ({ default: () => null }));
vi.mock('./components/RichInputModal', () => ({ default: () => null }));
vi.mock('./components/HeartbeatTab', () => ({ HeartbeatTab: () => null }));
vi.mock('./components/KanbanTab', () => ({ KanbanTab: () => null }));

beforeEach(() => {
  vi.clearAllMocks(); h.listeners.clear();
  vi.spyOn(window, 'alert').mockImplementation(() => {});
  useTabs.setState({ tabs: [], activeTabId: null, blocks: {} });
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

it('keeps the menu-opened singleton and focus when delayed restore returns a different migration tab ID', async () => {
  let resolveRestore!: (snapshot: unknown) => void;
  const restore = new Promise(resolve => { resolveRestore = resolve; });
  h.invoke.mockImplementation(async (command: string) => command === 'restore_last_session' ? restore : null);
  render(<App />);
  await waitFor(() => expect(h.invoke).toHaveBeenCalledWith('restore_last_session'));
  await waitFor(() => expect(h.listeners.has('menu:firewall_migration')).toBe(true));
  act(() => h.listeners.get('menu:firewall_migration')!({ payload: 'native-menu-A' }));
  expect(screen.getAllByTestId('migration-instance')).toHaveLength(1);
  await act(async () => {
    resolveRestore({ id: 's', name: 's', created_at: 1, active_tab_id: 'saved-B', tabs: [
      { id: 'saved-B', title: 'Firewall Migration', shell_cmd: '', cwd: '', created_at: 1, tab_type: 'firewall-migration', scrollback: [], ai_messages: [] },
    ] });
    await restore;
  });
  expect(useTabs.getState().tabs.filter(tab => tab.tab_type === 'firewall-migration').map(tab => tab.id)).toEqual(['native-menu-A']);
  expect(useTabs.getState().activeTabId).toBe('native-menu-A');
  expect(screen.getAllByTestId('migration-instance')).toHaveLength(1);
  expect(h.getOrCreate).not.toHaveBeenCalled();
});
