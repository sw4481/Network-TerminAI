import { agentSessionSet } from '../../lib/tauri';
import * as terminalRegistry from '../../lib/terminalRegistry';
import { useTabs } from '../../state/tabsStore';
import { useAgentsStore } from '../../state/agentsStore';
import { getAllLeafPanes, usePanesStore } from '../../state/panesStore';
import { chatKey } from '../../state/chatStore';
import { attentionVisit, type AttentionSource } from './attention';

export type AttentionActivation = { notice_id: string; source: AttentionSource };
let revision = 0;
const selections = new Map<string, number>();
const bindingWrites = new Map<string, Promise<void>>();
let activation: { source: AttentionSource; controller: AbortController } | undefined;

export const getAttentionSelectionRevision = (tabId: string): number => selections.get(tabId) ?? 0;
/** Mark explicit selection BEFORE starting async binding/hydration work. */
export function beginAttentionSelection(tabId: string): number {
  const next = ++revision;
  selections.set(tabId, next);
  return next;
}
/** Share the per-tab native write order with the chat picker and slash selection. */
export async function persistAgentSelection(tabId: string, agentId: string, owns: () => boolean): Promise<void> {
  const previous = bindingWrites.get(tabId);
  const write = (previous ?? Promise.resolve()).catch(() => {}).then(async () => {
    if (!owns()) return;
    await agentSessionSet(tabId, agentId);
    if (owns()) useAgentsStore.getState().confirmAgentBinding(tabId, agentId, getAttentionSelectionRevision(tabId));
  });
  bindingWrites.set(tabId, write);
  try { await write; } finally { if (bindingWrites.get(tabId) === write) bindingWrites.delete(tabId); }
}
/** Source-close only. Ordinary selection changes must not clean publisher queues. */
export function cleanupAttentionNavigationSource(source: AttentionSource): void {
  if (source.kind === 'agent_panel') selections.delete(source.tab_id);
  if (activation && JSON.stringify(activation.source) === JSON.stringify(source)) activation.controller.abort();
}

export function cancelAttentionNavigation(): void {
  activation?.controller.abort();
  activation = undefined;
}

function begin(source: AttentionSource) {
  cancelAttentionNavigation();
  const current = { source, controller: new AbortController() };
  activation = current;
  return current.controller.signal;
}
function visible(element: HTMLElement): boolean {
  if (!element.isConnected || !document.hasFocus()) return false;
  for (let node: HTMLElement | null = element; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (node.hidden || node.getAttribute('aria-hidden') === 'true' || style.display === 'none' || style.visibility === 'hidden') return false;
  }
  return true;
}
/** DOM mutations, not guessed render delays; every wait is cancellable and bounded. */
function rendered(find: () => HTMLElement | null, signal: AbortSignal): Promise<HTMLElement | null> {
  if (signal.aborted) return Promise.resolve(null);
  const immediate = find();
  if (immediate) return Promise.resolve(immediate);
  return new Promise(resolve => {
    const finish = (element: HTMLElement | null) => {
      observer.disconnect(); clearTimeout(timeout); signal.removeEventListener('abort', cancel);
      window.removeEventListener('focus', check); resolve(element);
    };
    const cancel = () => finish(null);
    const check = () => { const element = find(); if (element) finish(element); };
    const observer = new MutationObserver(check);
    const timeout = setTimeout(cancel, 2000);
    signal.addEventListener('abort', cancel, { once: true });
    window.addEventListener('focus', check);
    observer.observe(document.documentElement, { childList: true, subtree: true, attributes: true });
  });
}
const tabExists = (id: string) => useTabs.getState().tabs.some(tab => tab.id === id);
function terminalOwner(backendId: string) {
  for (const [tabId, layout] of usePanesStore.getState().layoutsByTab) {
    if (!tabExists(tabId)) continue;
    const leaf = getAllLeafPanes(layout).find(pane => terminalRegistry.ptyTabIdFor(pane.terminalId) === backendId);
    if (leaf) return { tabId, leaf };
  }
  return null;
}
const paneElement = (paneId: string) => Array.from(document.querySelectorAll<HTMLElement>('[data-pane-id]')).find(node => node.dataset.paneId === paneId);

/** Read-only manual-visit check: never navigates, focuses, persists, or acknowledges. */
export function isAttentionSourceVisible(source: AttentionSource): boolean {
  if (!document.hasFocus()) return false;
  if (source.kind === 'agent_panel') {
    if (!tabExists(source.tab_id) || useTabs.getState().activeTabId !== source.tab_id ||
      useAgentsStore.getState().getActiveAgent(source.tab_id) !== source.agent_id) return false;
    return Array.from(document.querySelectorAll<HTMLElement>('[data-attention-bucket]'))
      .some(root => root.dataset.attentionBucket === chatKey(source.tab_id, source.agent_id) && visible(root));
  }
  const owner = terminalOwner(source.backend_pty_id);
  if (!owner || useTabs.getState().activeTabId !== owner.tabId || usePanesStore.getState().focusedPaneId !== owner.leaf.id) return false;
  const input = paneElement(owner.leaf.id)?.querySelector<HTMLElement>('.xterm-helper-textarea');
  return !!input && visible(input);
}

/** Pop-in updates the main stores asynchronously after the targeted activation event. */
function sourceOwnerReady(source: AttentionSource, signal: AbortSignal): Promise<boolean> {
  const ready = () => source.kind === 'agent_panel' ? tabExists(source.tab_id) : terminalOwner(source.backend_pty_id) !== null;
  if (signal.aborted) return Promise.resolve(false);
  if (ready()) return Promise.resolve(true);
  return new Promise(resolve => {
    const finish = (found: boolean) => {
      stopTabs(); stopPanes(); observer?.disconnect(); clearTimeout(timeout);
      signal.removeEventListener('abort', cancel); resolve(found);
    };
    const cancel = () => finish(false);
    const check = () => { if (ready()) finish(true); };
    const stopTabs = useTabs.subscribe(check);
    const stopPanes = usePanesStore.subscribe(check);
    // Registry attachment can become ready during the terminal's DOM commit.
    const observer = source.kind === 'terminal' ? new MutationObserver(check) : null;
    observer?.observe(document.documentElement, { childList: true, subtree: true, attributes: true });
    const timeout = setTimeout(cancel, 2000);
    signal.addEventListener('abort', cancel, { once: true });
  });
}

/** Called only for the backend-validated, targeted owner-window activation event. */
export async function focusAttentionSource(payload: AttentionActivation, openAgentPanel: () => void): Promise<boolean> {
  const source = payload.source;
  const signal = begin(source);
  try {
    if (source.kind === 'agent_panel') {
      const agentExists = () => source.agent_id === 'general' || useAgentsStore.getState().agents.some(agent => agent.id === source.agent_id);
      if (!agentExists()) return false;
      const selection = beginAttentionSelection(source.tab_id);
      const owns = () => !signal.aborted && tabExists(source.tab_id) && agentExists() && getAttentionSelectionRevision(source.tab_id) === selection;
      const ready = await sourceOwnerReady(source, signal);
      if (!ready || !owns()) {
        if (!tabExists(source.tab_id) && getAttentionSelectionRevision(source.tab_id) === selection) selections.delete(source.tab_id);
        return false;
      }
      await persistAgentSelection(source.tab_id, source.agent_id, owns);
      if (!owns()) return false;
      useAgentsStore.getState().setActiveAgent(source.tab_id, source.agent_id);
      useTabs.getState().setActive(source.tab_id);
      openAgentPanel();
      const selected = () => owns() && useTabs.getState().activeTabId === source.tab_id && useAgentsStore.getState().getActiveAgent(source.tab_id) === source.agent_id;
      const find = () => selected() ? Array.from(document.querySelectorAll<HTMLElement>('[data-attention-bucket]'))
        .find(root => root.dataset.attentionBucket === chatKey(source.tab_id, source.agent_id) && visible(root)) ?? null : null;
      const root = await rendered(find, signal);
      if (!selected() || !root || find() !== root) return false;
      root.focus();
      if (!selected() || !visible(root) || !root.contains(document.activeElement)) return false;
      await attentionVisit(source, payload.notice_id);
      return selected();
    }
    if (!await sourceOwnerReady(source, signal) || signal.aborted) return false;
    const owner = terminalOwner(source.backend_pty_id);
    if (!owner) return false;
    useTabs.getState().setActive(owner.tabId);
    usePanesStore.getState().setFocusedPane(owner.leaf.id);
    const selected = () => !signal.aborted && useTabs.getState().activeTabId === owner.tabId &&
      usePanesStore.getState().focusedPaneId === owner.leaf.id &&
      terminalOwner(source.backend_pty_id)?.leaf.id === owner.leaf.id;
    const find = () => {
      const input = paneElement(owner.leaf.id)?.querySelector<HTMLElement>('.xterm-helper-textarea');
      return selected() && input && visible(input) ? input : null;
    };
    const input = await rendered(find, signal);
    if (!selected() || !input || find() !== input || !terminalRegistry.focus(owner.leaf.terminalId)) return false;
    if (!selected() || document.activeElement !== input || !visible(input)) return false;
    await attentionVisit(source, payload.notice_id);
    return selected();
  } catch {
    console.warn('Attention navigation unavailable');
    return false;
  }
}

/** Detached windows own one existing Terminal; never select main tabs or pop it in. */
export async function focusDetachedAttentionSource(payload: AttentionActivation, terminalId: string): Promise<boolean> {
  const source = payload.source;
  const signal = begin(source);
  if (source.kind !== 'terminal') return false;
  const matches = () => !signal.aborted && terminalRegistry.ptyTabIdFor(terminalId) === source.backend_pty_id;
  const currentPtyId = terminalRegistry.ptyTabIdFor(terminalId);
  if (currentPtyId !== null && currentPtyId !== source.backend_pty_id) return false;
  try {
    const find = () => {
      const root = Array.from(document.querySelectorAll<HTMLElement>('[data-attention-pty]'))
        .find(node => node.dataset.attentionPty === source.backend_pty_id);
      const input = root?.querySelector<HTMLElement>('.xterm-helper-textarea');
      return matches() && input && visible(input) ? input : null;
    };
    const input = await rendered(find, signal);
    if (!matches() || !input || find() !== input || !terminalRegistry.focus(terminalId)) return false;
    if (!matches() || document.activeElement !== input || !visible(input)) return false;
    await attentionVisit(source, payload.notice_id);
    return matches();
  } catch {
    console.warn('Attention navigation unavailable');
    return false;
  }
}
