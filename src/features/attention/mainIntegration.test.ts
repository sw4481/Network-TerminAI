import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AttentionNotice, AttentionSnapshot, AttentionSource } from "./attention";

type TabState = { tabs: Array<{ id: string }> };
const mocks = vi.hoisted(() => ({
  invoke: vi.fn(), listen: vi.fn(), initialize: vi.fn(), visit: vi.fn(),
  sourceCleanup: vi.fn(), navigationCleanup: vi.fn(), cancelNavigation: vi.fn(),
  focus: vi.fn(), visible: vi.fn(),
  snapshot: { enabled: true, epoch: "epoch", revision: 1, notices: [] } as AttentionSnapshot,
  tabs: { tabs: [] } as TabState,
  chat: { messages: {}, streaming: {} } as { messages: Record<string, unknown[]>; streaming: Record<string, boolean> },
  events: new Map<string, Set<(event: { payload: unknown }) => void>>(),
  attentionSubscriptions: new Set<() => void>(), paneSubscriptions: new Set<() => void>(), agentSubscriptions: new Set<() => void>(),
  tabSubscriptions: new Set<(state: TabState, previous: TabState) => void>(),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mocks.invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => mocks.listen(...args) }));
vi.mock("../../state/tabsStore", () => ({ useTabs: {
  getState: () => mocks.tabs,
  subscribe: (callback: (state: TabState, previous: TabState) => void) => { mocks.tabSubscriptions.add(callback); return () => { mocks.tabSubscriptions.delete(callback); }; },
} }));
vi.mock("../../state/chatStore", () => ({ useChatStore: { getState: () => mocks.chat } }));
vi.mock("../../state/panesStore", () => ({ usePanesStore: { subscribe: (callback: () => void) => { mocks.paneSubscriptions.add(callback); return () => { mocks.paneSubscriptions.delete(callback); }; } } }));
vi.mock("../../state/agentsStore", () => ({ useAgentsStore: { subscribe: (callback: () => void) => { mocks.agentSubscriptions.add(callback); return () => { mocks.agentSubscriptions.delete(callback); }; } } }));
vi.mock("./attention", () => ({
  initializeAttention: () => mocks.initialize(), getAttentionSnapshot: () => mocks.snapshot,
  subscribeAttention: (callback: () => void) => { mocks.attentionSubscriptions.add(callback); return () => { mocks.attentionSubscriptions.delete(callback); }; },
  attentionVisit: (...args: unknown[]) => mocks.visit(...args), cleanupAttentionSource: (...args: unknown[]) => mocks.sourceCleanup(...args),
}));
vi.mock("./navigation", () => ({
  focusAttentionSource: (...args: unknown[]) => mocks.focus(...args),
  isAttentionSourceVisible: (source: AttentionSource) => mocks.visible(source),
  cleanupAttentionNavigationSource: (...args: unknown[]) => mocks.navigationCleanup(...args),
  cancelAttentionNavigation: () => mocks.cancelNavigation(),
}));
import { installMainAttention } from "./mainIntegration";

let disposers: Array<() => void>;
let frames: Map<number, FrameRequestCallback>;
const agentSource = (tab = "visible", agent = "general"): AttentionSource => ({ kind: "agent_panel", tab_id: tab, agent_id: agent });
const notice = (id: string, kind: AttentionNotice["kind"], source = agentSource()): AttentionNotice => ({ notice_id: id, source, run_id: `run-${id}`, incident_id: kind === "needs_input" ? `incident-${id}` : null, kind, reason: kind === "needs_input" ? "input_required" : kind === "failed" ? "run_failed" : "response_finished", label: "Static status", confidence: "explicit", timestamp: 1 });
const flush = async () => { for (let i = 0; i < 12; i++) await Promise.resolve(); };
const renderFrames = () => { const pending = [...frames.values()]; frames.clear(); pending.forEach(callback => callback(0)); };
const emit = (name: string, payload: unknown) => { mocks.events.get(name)?.forEach(callback => callback({ payload })); };
const install = async (open = vi.fn(), error = vi.fn(), signal?: AbortSignal) => { const dispose = await installMainAttention(open, error, signal); disposers.push(dispose); return dispose; };
beforeEach(() => {
  vi.clearAllMocks(); disposers = []; frames = new Map(); let frameId = 0;
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { frames.set(++frameId, callback); return frameId; });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => { frames.delete(id); });
  mocks.events.clear(); mocks.attentionSubscriptions.clear(); mocks.paneSubscriptions.clear(); mocks.agentSubscriptions.clear(); mocks.tabSubscriptions.clear();
  mocks.snapshot = { enabled: true, epoch: "epoch", revision: 1, notices: [] };
  mocks.tabs = { tabs: [] }; mocks.chat = { messages: {}, streaming: {} };
  mocks.invoke.mockResolvedValue(true); mocks.visit.mockResolvedValue(undefined); mocks.focus.mockResolvedValue(true); mocks.visible.mockReturnValue(false);
  mocks.initialize.mockImplementation(async () => vi.fn());
  mocks.listen.mockImplementation(async (name: string, callback: (event: { payload: unknown }) => void) => {
    const callbacks = mocks.events.get(name) ?? new Set(); callbacks.add(callback); mocks.events.set(name, callbacks);
    return vi.fn(() => { callbacks.delete(callback); });
  });
});
afterEach(() => { disposers.forEach(dispose => dispose()); vi.unstubAllGlobals(); });

describe("main attention installer public lifecycle", () => {
  it("explicit activation delegates the exact payload and panel-opening callback", async () => {
    const open = vi.fn(); const error = vi.fn(); await install(open, error);
    const payload = { notice_id: "clicked", source: agentSource("owning-tab", "owning-agent") };
    emit("attention://activate", payload); await flush();
    expect(mocks.focus).toHaveBeenCalledWith(payload, open);
    mocks.focus.mock.calls[0][1](); expect(open).toHaveBeenCalledTimes(1);
    expect(mocks.visit).not.toHaveBeenCalled(); expect(error).not.toHaveBeenCalled();
  });
  it("passive updates acknowledge only visible outcomes with exact notice IDs, never waiting or focus", async () => {
    mocks.snapshot.notices = [notice("finished-a", "finished"), notice("failed-b", "failed"), notice("waiting-c", "needs_input"), notice("hidden-d", "finished", agentSource("hidden"))];
    mocks.visible.mockImplementation((source: AttentionSource) => source.kind === "agent_panel" && source.tab_id === "visible");
    await install(); renderFrames(); await flush();
    expect(mocks.visit.mock.calls).toEqual([[agentSource(), "finished-a"], [agentSource(), "failed-b"]]);
    mocks.visit.mockClear(); mocks.snapshot.notices = [notice("next-run", "finished"), notice("waiting-c", "needs_input")];
    mocks.attentionSubscriptions.forEach(callback => callback()); renderFrames(); await flush();
    expect(mocks.visit).toHaveBeenCalledWith(agentSource(), "next-run");
    expect(mocks.focus).not.toHaveBeenCalled();
    expect(mocks.visit.mock.calls.some(([, id]) => id === "waiting-c")).toBe(false);
  });
  it.each([true, false])("tab removal forget=%s cleans known buckets only for true source closure", async forgotten => {
    mocks.invoke.mockResolvedValue(forgotten);
    mocks.tabs = { tabs: [{ id: "closing" }] };
    mocks.chat = { messages: { "closing::history-agent": [], "unrelated::foreign": [] }, streaming: { "closing::running-agent": true } };
    mocks.snapshot.notices = [notice("known-only-from-notice", "needs_input", agentSource("closing", "notice-agent"))];
    await install(); const previous = mocks.tabs; mocks.tabs = { tabs: [] };
    mocks.tabSubscriptions.forEach(callback => callback(mocks.tabs, previous)); await flush();
    expect(mocks.invoke).toHaveBeenCalledWith("attention_forget_tab", { tabId: "closing" });
    if (!forgotten) { expect(mocks.sourceCleanup).not.toHaveBeenCalled(); expect(mocks.navigationCleanup).not.toHaveBeenCalled(); return; }
    const expected = ["general", "history-agent", "running-agent", "notice-agent"].map(agent => agentSource("closing", agent));
    expect(mocks.sourceCleanup.mock.calls.map(([source]) => source)).toEqual(expected);
    expect(mocks.navigationCleanup.mock.calls.map(([source]) => source)).toEqual(expected);
  });
  it("abort during asynchronous listener or initialization setup releases eventual leases and ignores late callbacks", async () => {
    for (const stage of ["listen", "initialize"] as const) {
      const controller = new AbortController(); const open = vi.fn(); const error = vi.fn(); const leases: Array<ReturnType<typeof vi.fn>> = [];
      let release!: () => void;
      let lateActivation: ((event: { payload: unknown }) => void) | undefined;
      mocks.listen.mockImplementation(async (name: string, callback: (event: { payload: unknown }) => void) => {
        if (name === "attention://activate") {
          lateActivation = callback;
          if (stage === "listen") await new Promise<void>(resolve => { release = resolve; });
        }
        const lease = vi.fn(); leases.push(lease); return lease;
      });
      mocks.initialize.mockImplementation(async () => {
        if (stage === "initialize") await new Promise<void>(resolve => { release = resolve; });
        const lease = vi.fn(); leases.push(lease); return lease;
      });
      const installing = installMainAttention(open, error, controller.signal); await flush(); controller.abort(); release();
      const dispose = await installing; dispose();
      lateActivation?.({ payload: { notice_id: "late", source: agentSource() } }); await flush(); renderFrames();
      expect(mocks.focus).not.toHaveBeenCalled(); expect(open).not.toHaveBeenCalled(); expect(error).not.toHaveBeenCalled();
      expect(leases.length).toBeGreaterThan(0); leases.forEach(lease => expect(lease).toHaveBeenCalledTimes(1));
      expect(mocks.attentionSubscriptions.size).toBe(0); expect(mocks.tabSubscriptions.size).toBe(0);
    }
  });
  it("only the last installer cleanup cancels global navigation and each cleanup is idempotent", async () => {
    const first = await install(); const second = await install();
    first(); first(); expect(mocks.cancelNavigation).not.toHaveBeenCalled();
    emit("attention://activate", { notice_id: "remaining-owner", source: agentSource() }); await flush(); expect(mocks.focus).toHaveBeenCalledTimes(1);
    second(); second(); expect(mocks.cancelNavigation).toHaveBeenCalledTimes(1);
    expect(mocks.attentionSubscriptions.size).toBe(0); expect(mocks.paneSubscriptions.size).toBe(0); expect(mocks.agentSubscriptions.size).toBe(0); expect(mocks.tabSubscriptions.size).toBe(0);
  });
});
