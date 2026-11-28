// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest';
const mocks = vi.hoisted(() => ({ persist: vi.fn(), visit: vi.fn(), focus: vi.fn(), pty: vi.fn() }));
vi.mock('../../lib/tauri', () => ({ agentSessionSet: mocks.persist }));
vi.mock('./attention', () => ({ attentionVisit: mocks.visit }));
vi.mock('../../lib/terminalRegistry', () => ({ focus: mocks.focus, ptyTabIdFor: mocks.pty }));
import { useTabs } from '../../state/tabsStore';
import { useAgentsStore } from '../../state/agentsStore';
import { usePanesStore } from '../../state/panesStore';
import { beginAttentionSelection, cancelAttentionNavigation, cleanupAttentionNavigationSource, focusAttentionSource, focusDetachedAttentionSource, getAttentionSelectionRevision, isAttentionSourceVisible } from './navigation';
import type { AttentionSource } from './attention';
const agent = (id: string) => ({ notice_id: id, source: { kind: 'agent_panel', tab_id: 'tab', agent_id: id } as AttentionSource });
const terminal = { notice_id: 'terminal', source: { kind: 'terminal', backend_pty_id: 'backend-2', pty_generation: 'gen' } as AttentionSource };
function bucket(id: string) {
  const root = document.createElement('section'); root.dataset.attentionBucket = `tab::${id}`; root.tabIndex = -1;
  document.body.replaceChildren(root); return root;
}
const tick = async () => { for (let i = 0; i < 8; i++) await Promise.resolve(); };
beforeEach(() => {
  vi.clearAllMocks(); document.body.replaceChildren();
  vi.spyOn(document, 'hasFocus').mockReturnValue(true);
  mocks.persist.mockResolvedValue(undefined); mocks.visit.mockResolvedValue(undefined); mocks.focus.mockReturnValue(true);
  mocks.pty.mockImplementation(id => id === 'leaf-2' ? 'backend-2' : 'backend-1');
  useTabs.setState({ tabs: [{ id: 'tab' } as never], activeTabId: 'other' });
  useAgentsStore.setState({ agents: [{ id: 'a' }, { id: 'b' }] as never, activeAgentByTab: {} });
  usePanesStore.setState({ layoutsByTab: new Map(), focusedPaneId: null });
});
describe('read-only exact-source visibility', () => {
  it('recognizes only the active agent and open visible bucket without side effects', () => {
    useTabs.getState().setActive('tab'); useAgentsStore.getState().setActiveAgent('tab', 'a');
    const root = bucket('a');
    expect(isAttentionSourceVisible(agent('a').source)).toBe(true);
    expect(isAttentionSourceVisible(agent('b').source)).toBe(false);
    root.hidden = true; expect(isAttentionSourceVisible(agent('a').source)).toBe(false);
    root.hidden = false; useTabs.getState().setActive('other');
    expect(isAttentionSourceVisible(agent('a').source)).toBe(false);
    expect(mocks.focus).not.toHaveBeenCalled(); expect(mocks.persist).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
    expect(document.activeElement).not.toBe(root);
  });
  it('rejects background documents despite matching active agent and bucket', () => {
    useTabs.getState().setActive('tab'); useAgentsStore.getState().setActiveAgent('tab', 'a'); bucket('a');
    vi.mocked(document.hasFocus).mockReturnValue(false);
    expect(isAttentionSourceVisible(agent('a').source)).toBe(false);
  });
  it('recognizes only the focused exact terminal split with visible input and live PTY mapping', () => {
    usePanesStore.setState({ layoutsByTab: new Map([['tab', { type: 'split', id: 'split', size: 100, direction: 'horizontal', children: [
      { type: 'leaf', id: 'pane-1', terminalId: 'leaf-1', size: 50 }, { type: 'leaf', id: 'pane-2', terminalId: 'leaf-2', size: 50 },
    ] }]]), focusedPaneId: 'pane-2' });
    useTabs.getState().setActive('tab');
    document.body.innerHTML = '<div data-pane-id="pane-2"><textarea class="xterm-helper-textarea"></textarea></div>';
    expect(isAttentionSourceVisible(terminal.source)).toBe(true);
    usePanesStore.getState().setFocusedPane('pane-1'); expect(isAttentionSourceVisible(terminal.source)).toBe(false);
    usePanesStore.getState().setFocusedPane('pane-2'); vi.mocked(document.hasFocus).mockReturnValue(false);
    expect(isAttentionSourceVisible(terminal.source)).toBe(false);
    vi.mocked(document.hasFocus).mockReturnValue(true); mocks.pty.mockReturnValue(null);
    expect(isAttentionSourceVisible(terminal.source)).toBe(false);
    expect(mocks.focus).not.toHaveBeenCalled(); expect(mocks.persist).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
    expect(usePanesStore.getState().focusedPaneId).toBe('pane-2'); expect(useTabs.getState().activeTabId).toBe('tab');
  });
});
describe('exact-source attention navigation', () => {
  it('persists then selects the exact agent bucket and acknowledges only after DOM readiness', async () => {
    const open = vi.fn(); const pending = focusAttentionSource(agent('b'), open);
    await tick(); expect(mocks.persist).toHaveBeenCalledWith('tab', 'b');
    expect(useAgentsStore.getState().getActiveAgent('tab')).toBe('b'); expect(open).toHaveBeenCalled();
    expect(mocks.visit).not.toHaveBeenCalled();
    const root = bucket('b'); expect(await pending).toBe(true);
    expect(document.activeElement).toBe(root); expect(mocks.visit).toHaveBeenCalledWith(agent('b').source, 'b');
  });
  it('selects A then B on the same tab without unrelated fallback', async () => {
    bucket('a'); expect(await focusAttentionSource(agent('a'), vi.fn())).toBe(true);
    bucket('b'); expect(await focusAttentionSource(agent('b'), vi.fn())).toBe(true);
    expect(useTabs.getState().activeTabId).toBe('tab'); expect(useAgentsStore.getState().getActiveAgent('tab')).toBe('b');
  });
  it('superseded asynchronous A cannot steal focus from B', async () => {
    let resolve!: () => void;
    mocks.persist.mockImplementationOnce(() => new Promise<void>(done => { resolve = done; }));
    const a = focusAttentionSource(agent('a'), vi.fn()); await tick();
    const b = focusAttentionSource(agent('b'), vi.fn()); bucket('b'); resolve();
    expect(await a).toBe(false); expect(await b).toBe(true);
    expect(mocks.persist.mock.calls.map(call => call[1])).toEqual(['a', 'b']);
    expect(mocks.visit).toHaveBeenCalledTimes(1); expect(mocks.visit).toHaveBeenCalledWith(agent('b').source, 'b');
  });
  it('supersedes A while it waits for a DOM bucket', async () => {
    const a = focusAttentionSource(agent('a'), vi.fn()); await tick();
    bucket('b'); const b = focusAttentionSource(agent('b'), vi.fn());
    expect(await a).toBe(false); expect(await b).toBe(true);
    expect(mocks.visit).toHaveBeenCalledTimes(1);
  });
  it('does not invalidate another tab hydration when selecting or closing a source', () => {
    const captured = getAttentionSelectionRevision('unselected-tab');
    beginAttentionSelection('tab'); expect(getAttentionSelectionRevision('unselected-tab')).toBe(captured);
    cleanupAttentionNavigationSource(agent('a').source);
    expect(getAttentionSelectionRevision('unselected-tab')).toBe(captured);
  });
  it('invalidates hydration revisions and cleans versions on source close, not selection', () => {
    const before = getAttentionSelectionRevision('tab'); beginAttentionSelection('tab');
    const selected = getAttentionSelectionRevision('tab'); expect(selected).not.toBe(before);
    cleanupAttentionNavigationSource(agent('a').source);
    expect(getAttentionSelectionRevision('tab')).not.toBe(selected);
  });
  it('waits for a detached conversation tab to return before binding or activating', async () => {
    useTabs.setState({ tabs: [] });
    const open = vi.fn(); const pending = focusAttentionSource(agent('a'), open); await tick();
    expect(mocks.persist).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
    useTabs.getState().addTab({ id: 'tab' } as never); bucket('a');
    expect(await pending).toBe(true); expect(mocks.persist).toHaveBeenCalledWith('tab', 'a');
    expect(open).toHaveBeenCalledOnce(); expect(document.activeElement).toBe(document.querySelector('[data-attention-bucket]'));
    expect(mocks.visit).toHaveBeenCalledWith(agent('a').source, 'a');
  });
  it('supersedes tab-return wait A before tab and B become ready', async () => {
    useTabs.setState({ tabs: [] });
    const a = focusAttentionSource(agent('a'), vi.fn()); await tick();
    const b = focusAttentionSource(agent('b'), vi.fn()); await tick();
    useTabs.getState().addTab({ id: 'tab' } as never); bucket('b');
    expect(await a).toBe(false); expect(await b).toBe(true);
    expect(mocks.persist).toHaveBeenCalledTimes(1); expect(mocks.persist).toHaveBeenCalledWith('tab', 'b');
    expect(mocks.visit).toHaveBeenCalledTimes(1); expect(mocks.visit).toHaveBeenCalledWith(agent('b').source, 'b');
  });
  it('closed or missing targets time out without acknowledgement', async () => {
    vi.useFakeTimers();
    try {
      useTabs.setState({ tabs: [] }); bucket('a');
      const pending = focusAttentionSource(agent('a'), vi.fn()); await tick();
      await vi.advanceTimersByTimeAsync(2000);
      expect(await pending).toBe(false);
      useTabs.getState().addTab({ id: 'tab' } as never); await tick();
      expect(mocks.persist).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); }
  });
  it('close during persistence cannot activate or acknowledge', async () => {
    let resolve!: () => void; mocks.persist.mockImplementationOnce(() => new Promise<void>(done => { resolve = done; }));
    const pending = focusAttentionSource(agent('a'), vi.fn()); await tick();
    useTabs.setState({ tabs: [] }); resolve(); bucket('a');
    expect(await pending).toBe(false); expect(mocks.visit).not.toHaveBeenCalled();
  });
  it('focuses the nonfirst split resolved through backend PTY mapping', async () => {
    usePanesStore.setState({ layoutsByTab: new Map([['tab', { type: 'split', id: 'split', size: 100, direction: 'horizontal', children: [
      { type: 'leaf', id: 'pane-1', terminalId: 'leaf-1', size: 50 }, { type: 'leaf', id: 'pane-2', terminalId: 'leaf-2', size: 50 },
    ] }]]) });
    document.body.innerHTML = '<div data-pane-id="pane-2"><textarea class="xterm-helper-textarea"></textarea></div>';
    mocks.focus.mockImplementation(() => { (document.querySelector('textarea') as HTMLElement).focus(); return true; });
    expect(await focusAttentionSource(terminal, vi.fn())).toBe(true);
    expect(usePanesStore.getState().focusedPaneId).toBe('pane-2'); expect(mocks.focus).toHaveBeenCalledWith('leaf-2');
    expect(mocks.visit).toHaveBeenCalledWith(terminal.source, terminal.notice_id);
  });
  it('waits for the exact terminal owner layout instead of choosing an active pane', async () => {
    const pending = focusAttentionSource(terminal, vi.fn()); await tick();
    expect(mocks.focus).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
    usePanesStore.setState({ layoutsByTab: new Map([['tab', { type: 'leaf', id: 'restored-pane', terminalId: 'leaf-2', size: 100 }]]) });
    document.body.innerHTML = '<div data-pane-id="restored-pane"><textarea class="xterm-helper-textarea"></textarea></div>';
    mocks.focus.mockImplementation(() => { (document.querySelector('textarea') as HTMLElement).focus(); return true; });
    expect(await pending).toBe(true); expect(mocks.focus).toHaveBeenCalledWith('leaf-2');
    expect(usePanesStore.getState().focusedPaneId).toBe('restored-pane');
  });
  it('waits for native owner-window focus before acknowledging a rendered bucket', async () => {
    vi.mocked(document.hasFocus).mockReturnValue(false); bucket('a');
    const pending = focusAttentionSource(agent('a'), vi.fn()); await tick();
    expect(mocks.visit).not.toHaveBeenCalled();
    vi.mocked(document.hasFocus).mockReturnValue(true); window.dispatchEvent(new Event('focus'));
    expect(await pending).toBe(true);
  });
  it('hidden buckets time out without acknowledgement', async () => {
    vi.useFakeTimers();
    try {
      bucket('a').hidden = true; const pending = focusAttentionSource(agent('a'), vi.fn()); await tick();
      await vi.advanceTimersByTimeAsync(2000);
      expect(await pending).toBe(false); expect(mocks.visit).not.toHaveBeenCalled();
    } finally { vi.useRealTimers(); }
  });
  it('closing the exact pending source cancels DOM readiness without visiting', async () => {
    const pending = focusAttentionSource(agent('a'), vi.fn()); await tick();
    cleanupAttentionNavigationSource(agent('a').source); bucket('a');
    expect(await pending).toBe(false); expect(mocks.visit).not.toHaveBeenCalled();
  });
  it('unknown agents and optional persistence failures do not navigate or throw', async () => {
    expect(await focusAttentionSource(agent('missing'), vi.fn())).toBe(false);
    mocks.persist.mockRejectedValueOnce(new Error('unavailable'));
    const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
    try {
      expect(await focusAttentionSource(agent('a'), vi.fn())).toBe(false);
      expect(mocks.visit).not.toHaveBeenCalled();
    } finally { warning.mockRestore(); }
  });
  it('detached readiness waits for the actual backend mapping and rendered ready marker', async () => {
    mocks.pty.mockReturnValue(null);
    const pending = focusDetachedAttentionSource(terminal, 'leaf-2'); await tick();
    expect(mocks.visit).not.toHaveBeenCalled(); mocks.pty.mockReturnValue('backend-2');
    document.body.innerHTML = '<main data-attention-pty="backend-2"><textarea class="xterm-helper-textarea"></textarea></main>';
    mocks.focus.mockImplementation(() => { (document.querySelector('textarea') as HTMLElement).focus(); return true; });
    expect(await pending).toBe(true);
  });
  it('detached pop-in/close cancellation never acknowledges a late ready DOM', async () => {
    const pending = focusDetachedAttentionSource(terminal, 'leaf-2'); await tick();
    cancelAttentionNavigation();
    document.body.innerHTML = '<main data-attention-pty="backend-2"><textarea class="xterm-helper-textarea"></textarea></main>';
    expect(await pending).toBe(false); expect(mocks.visit).not.toHaveBeenCalled();
  });
  it('detached backend-id mismatch never focuses or acknowledges', async () => {
    document.body.innerHTML = '<main data-attention-pty="backend-2"><textarea class="xterm-helper-textarea"></textarea></main>';
    expect(await focusDetachedAttentionSource(terminal, 'leaf-1')).toBe(false);
    expect(mocks.focus).not.toHaveBeenCalled(); expect(mocks.visit).not.toHaveBeenCalled();
  });
  it('detached matching terminal waits for its input, then focuses without main selection', async () => {
    const pending = focusDetachedAttentionSource(terminal, 'leaf-2'); await tick(); expect(mocks.visit).not.toHaveBeenCalled();
    document.body.innerHTML = '<main data-attention-pty="backend-2"><textarea class="xterm-helper-textarea"></textarea></main>';
    mocks.focus.mockImplementation(() => { (document.querySelector('textarea') as HTMLElement).focus(); return true; });
    expect(await pending).toBe(true); expect(useTabs.getState().activeTabId).toBe('other');
    expect(mocks.visit).toHaveBeenCalledWith(terminal.source, terminal.notice_id);
  });
});
