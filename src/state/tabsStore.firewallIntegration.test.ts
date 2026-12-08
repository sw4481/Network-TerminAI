import { beforeEach, expect, it } from 'vitest';
import { useTabs } from './tabsStore';

beforeEach(() => useTabs.setState({ tabs: [], activeTabId: null, blocks: {} }));
it('opens one metadata-only Firewall Migration tab and focuses it again', () => {
  const open = () => useTabs.getState().addTab({ id: crypto.randomUUID(), title: 'Firewall Migration', tab_type: 'firewall-migration', shell_cmd: '', cwd: '', created_at: 1 });
  expect(open).not.toThrow();
  const first = useTabs.getState().tabs[0];
  expect(first).toMatchObject({ title: 'Firewall Migration', tab_type: 'firewall-migration', shell_cmd: '', cwd: '' });
  useTabs.getState().setActive(null);
  open();
  expect(useTabs.getState().tabs).toHaveLength(1);
  expect(useTabs.getState().activeTabId).toBe(first.id);
});
