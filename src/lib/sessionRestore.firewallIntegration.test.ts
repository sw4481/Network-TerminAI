import { expect, it } from 'vitest';
import { planRestore } from './sessionRestore';
import type { SessionSnapshot } from './tauri';

it('restores a metadata-only migration tab without treating it as terminal replay', () => {
  const snapshot = { id: 'saved', name: 'saved', created_at: 1, active_tab_id: 'migration', tabs: [
    { id: 'migration', title: 'Untrusted label', shell_cmd: '', cwd: '', created_at: 1, tab_type: 'firewall-migration', scrollback: [1, 2], ai_messages: [] },
    { id: 'player', title: 'Recording', shell_cmd: '', cwd: '', created_at: 1, tab_type: 'recording-player', scrollback: [], ai_messages: [] },
  ] } as SessionSnapshot;
  expect(planRestore(snapshot)).toEqual({ activeTabId: 'migration', tabs: [
    { id: 'migration', title: 'Firewall Migration', shell_cmd: '', cwd: '', created_at: 1, tab_type: 'firewall-migration', replayBytes: [], managed: false },
  ] });
});

it('keeps legacy terminal restore and replay unchanged when discriminator is absent', () => {
  const snapshot: SessionSnapshot = { id: 's', name: 's', created_at: 1, active_tab_id: 'terminal', tabs: [
    { id: 'terminal', title: 'Shell', shell_cmd: '/bin/sh', cwd: '/tmp/synthetic', created_at: 1, scrollback: [65], ai_messages: [] },
  ] };
  expect(planRestore(snapshot)).toEqual({ activeTabId: 'terminal', tabs: [
    { id: 'terminal', title: 'Shell', shell_cmd: '/bin/sh', cwd: '/tmp/synthetic', created_at: 1, replayBytes: [65], managed: false },
  ] });
});
