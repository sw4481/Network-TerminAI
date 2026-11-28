import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { useTabs } from '../../state/tabsStore';
import { usePanesStore } from '../../state/panesStore';
import { useAgentsStore } from '../../state/agentsStore';
import { useChatStore } from '../../state/chatStore';
import {
  attentionVisit, cleanupAttentionSource, getAttentionSnapshot,
  initializeAttention, subscribeAttention, type AttentionSource,
} from './attention';
import {
  cancelAttentionNavigation, cleanupAttentionNavigationSource, focusAttentionSource,
  isAttentionSourceVisible, type AttentionActivation,
} from './navigation';

let mainUsers = 0;

/** Main-window lifetime only. The separate attention view never imports this module. */
export async function installMainAttention(
  openAgentPanel: () => void,
  reportError: (message: string) => void,
  signal?: AbortSignal,
): Promise<UnlistenFn> {
  ++mainUsers;
  let disposed = false;
  let frame: number | undefined;
  const stops: UnlistenFn[] = [];
  const pendingVisits = new Set<string>();
  const keep = (stop: UnlistenFn) => { if (disposed) stop(); else stops.push(stop); };
  const stop = () => {
    if (disposed) return;
    disposed = true;
    if (frame !== undefined) cancelAnimationFrame(frame);
    for (const unbind of stops.splice(0).reverse()) unbind();
    if (--mainUsers === 0) cancelAttentionNavigation();
  };
  if (signal?.aborted) { stop(); return stop; }
  signal?.addEventListener('abort', stop, { once: true });
  keep(() => signal?.removeEventListener('abort', stop));
  const scheduleVisits = () => {
    if (disposed || frame !== undefined) return;
    frame = requestAnimationFrame(() => {
      frame = undefined;
      if (disposed) return;
      for (const notice of getAttentionSnapshot()?.notices ?? []) {
        if (notice.kind === 'needs_input' || pendingVisits.has(notice.notice_id)
          || !isAttentionSourceVisible(notice.source)) continue;
        pendingVisits.add(notice.notice_id);
        void attentionVisit(notice.source, notice.notice_id)
          .catch(() => console.warn('Attention acknowledgement unavailable'))
          .finally(() => pendingVisits.delete(notice.notice_id));
      }
    });
  };

  try {
    keep(await listen<AttentionActivation>('attention://activate', ({ payload }) => {
      if (disposed) return;
      void focusAttentionSource(payload, openAgentPanel).then(visited => {
        if (!disposed && !visited) reportError('That attention source is not available. You can dismiss its notice.');
      }).catch(() => { if (!disposed) reportError('Unable to open the attention source.'); });
    }));
    keep(await listen<string>('attention://error', ({ payload }) => {
      if (!disposed) reportError(typeof payload === 'string' ? payload : 'Attention companion unavailable.');
    }));
    keep(await initializeAttention());
    if (disposed) return stop;
    keep(subscribeAttention(scheduleVisits));
    keep(usePanesStore.subscribe(scheduleVisits));
    keep(useAgentsStore.subscribe(scheduleVisits));
    window.addEventListener('focus', scheduleVisits);
    window.addEventListener('click', scheduleVisits);
    keep(() => { window.removeEventListener('focus', scheduleVisits); window.removeEventListener('click', scheduleVisits); });
    keep(useTabs.subscribe((state, previous) => {
      scheduleVisits();
      for (const tab of previous.tabs) {
        if (state.tabs.some(current => current.id === tab.id)) continue;
        const prefix = `${tab.id}::`;
        const chat = useChatStore.getState();
        const agents = new Set(['general']);
        for (const key of [...Object.keys(chat.messages), ...Object.keys(chat.streaming)]) {
          if (key.startsWith(prefix)) agents.add(key.slice(prefix.length) || 'general');
        }
        for (const notice of getAttentionSnapshot()?.notices ?? []) {
          if (notice.source.kind === 'agent_panel' && notice.source.tab_id === tab.id) agents.add(notice.source.agent_id);
        }
        // Detachment removes a main tab but is not source closure. Backend checks the owner.
        void invoke<boolean>('attention_forget_tab', { tabId: tab.id }).then(forgotten => {
          if (disposed || !forgotten || useTabs.getState().tabs.some(current => current.id === tab.id)) return;
          for (const agentId of agents) {
            const source: AttentionSource = { kind: 'agent_panel', tab_id: tab.id, agent_id: agentId };
            cleanupAttentionSource(source);
            cleanupAttentionNavigationSource(source);
          }
        }).catch(() => console.warn('Attention source cleanup unavailable'));
      }
    }));
    scheduleVisits();
    return stop;
  } catch (error) {
    stop();
    throw error;
  }
}
