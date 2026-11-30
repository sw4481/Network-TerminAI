import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
import { createAttentionRun, initializeAttention, cleanupAttentionSource, getAttentionSnapshot, attentionVisit } from "./attention";
import type { AttentionSnapshot } from "./attention";
let update: (event: { payload: AttentionSnapshot }) => void;
let dispose: (() => void) | undefined;
const state = (enabled = true, epoch = "epoch-1", revision = 1): AttentionSnapshot => ({ enabled, epoch, revision, notices: [] });
const owner = { tabId: "tab-a", agentId: "agent-a" };
const publications = () => mocks.invoke.mock.calls.filter(([command]) => command === "attention_publish").map(([, args]) => args.publication);
const flush = async () => { for (let i = 0; i < 35; i++) await Promise.resolve(); };
async function boot() { dispose = await initializeAttention(); }
beforeEach(() => {
  mocks.invoke.mockReset(); mocks.listen.mockReset();
  mocks.listen.mockImplementation(async (_name, callback) => { update = callback; return vi.fn(); });
  mocks.invoke.mockImplementation(async command => command === "attention_get_state" ? state() : command === "attention_source_sequence" ? 40 : undefined);
});
afterEach(() => { dispose?.(); dispose = undefined; vi.restoreAllMocks(); });
describe("attention producer public seam", () => {
  it("never forwards response bodies without an explicit preview opt-in", async () => {
    await boot(); createAttentionRun(owner).finished("PRIVATE synthetic response"); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "finished"]);
    expect(JSON.stringify(mocks.invoke.mock.calls)).not.toContain("PRIVATE");
    update({ payload: { ...state(true, "epoch-1", 2), response_previews_enabled: false } });
    createAttentionRun(owner).finished("PRIVATE explicit opt-out"); await flush();
    expect(JSON.stringify(mocks.invoke.mock.calls)).not.toContain("PRIVATE");
  });
  it("sends only a bounded Unicode final excerpt in the top-level optional IPC field", async () => {
    await boot(); update({ payload: { ...state(true, "epoch-1", 2), response_previews_enabled: true } });
    const run = createAttentionRun(owner); run.started(); run.needsInput(); run.progress(); run.finished("😀".repeat(5000)); await flush();
    const calls = mocks.invoke.mock.calls.filter(([command]) => command === "attention_publish");
    expect(calls.filter(([, args]) => args.responsePreview !== undefined)).toHaveLength(1);
    const args = calls[calls.length - 1][1];
    expect(args.publication.signal).toBe("finished");
    expect(args.publication).not.toHaveProperty("responsePreview");
    expect(Array.from(args.responsePreview)).toHaveLength(4000);
    expect(new TextEncoder().encode(args.responsePreview)).toHaveLength(16000);
  });
  it("rechecks opt-out after queued sequence hydration and never forwards queued response text", async () => {
    let hydrate!: (value: number) => void;
    mocks.invoke.mockImplementation(command => command === "attention_get_state" ? Promise.resolve({ ...state(), response_previews_enabled: true })
      : command === "attention_source_sequence" ? new Promise<number>(resolve => { hydrate = resolve; }) : Promise.resolve());
    await boot(); createAttentionRun(owner).finished("PRIVATE queued response"); await flush();
    update({ payload: { ...state(true, "epoch-1", 2), response_previews_enabled: false } });
    hydrate(0); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "finished"]);
    expect(JSON.stringify(mocks.invoke.mock.calls)).not.toContain("PRIVATE");
  });
  it("preserves final excerpts across failed cancellation but not successful cancellation", async () => {
    await boot(); update({ payload: { ...state(true, "epoch-1", 2), response_previews_enabled: true } });
    const released = createAttentionRun(owner); released.beginCancellation(); released.finished("Synthetic completed response"); released.cancellationFailed();
    const cancelled = createAttentionRun(owner); cancelled.beginCancellation(); cancelled.finished("PRIVATE cancelled response"); cancelled.cancelled(); await flush();
    const calls = mocks.invoke.mock.calls.filter(([command]) => command === "attention_publish");
    expect(calls.filter(([, args]) => args.responsePreview !== undefined).map(([, args]) => args.responsePreview)).toEqual(["Synthetic completed response"]);
    expect(JSON.stringify(calls)).not.toContain("PRIVATE");
  });
  it("acknowledges only the exact visited notice and source", async () => {
    const source = { kind: "agent_panel" as const, tab_id: "tab-a", agent_id: "agent-a" };
    await attentionVisit(source, "visited-notice");
    expect(mocks.invoke).toHaveBeenCalledWith("attention_visit", { source, noticeId: "visited-notice" });
  });
  it("is off before bootstrap and disabled events do not invoke IPC", async () => {
    const run = createAttentionRun(owner, "run-a"); run.started(); run.needsInput(); run.progress(); run.finished(); await flush();
    expect(mocks.invoke).not.toHaveBeenCalled();
    await boot(); update({ payload: state(false, "off", 2) }); mocks.invoke.mockClear();
    const disabled = createAttentionRun(owner); disabled.started(); disabled.needsInput(); disabled.progress(); disabled.failed(); await flush();
    expect(mocks.invoke).not.toHaveBeenCalled();
  });
  it("listens first and ignores a stale hydration response", async () => {
    mocks.invoke.mockImplementation(async command => { if (command === "attention_get_state") { update({ payload: state(false, "new", 3) }); return state(); } return null; });
    await boot(); expect(getAttentionSnapshot().epoch).toBe("new");
    expect(mocks.listen).toHaveBeenCalledWith("attention://updated", expect.any(Function));
  });
  it("hydrates once and increments source sequence across runs", async () => {
    await boot(); const a = createAttentionRun(owner, "run-a"); a.started(); a.finished();
    const b = createAttentionRun(owner, "run-b"); b.started(); b.failed(); await flush();
    expect(publications().map(p => p.sequence)).toEqual([41, 42, 43, 44]);
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "attention_source_sequence")).toHaveLength(1);
  });
  it("resumes the matching incident before final and coalesces duplicate final", async () => {
    await boot(); const run = createAttentionRun(owner, "stable-run"); run.started(); run.needsInput("approval_required", "incident"); run.finished(); run.failed(); run.progress(); run.finished(); run.finished(); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "needs_input", "resumed", "finished"]);
    expect(publications()[2].incident_id).toBe("incident");
    expect(publications().every(p => p.run_id === "stable-run" && p.source.tab_id === "tab-a" && p.source.agent_id === "agent-a")).toBe(true);
  });
  it("does not retag queued events across an enabled interval", async () => {
    let hydrate!: (value: number) => void;
    mocks.invoke.mockImplementation(command => command === "attention_get_state" ? Promise.resolve(state()) : command === "attention_source_sequence" ? new Promise<number>(resolve => { hydrate = resolve; }) : Promise.resolve());
    await boot(); const run = createAttentionRun(owner); run.started(); run.needsInput(); await flush();
    update({ payload: state(false, "off", 2) }); update({ payload: state(true, "epoch-2", 3) }); hydrate(9); await flush();
    expect(publications()).toEqual([]);
    // A future real progression can begin observing the existing run, not replay its old request.
    run.progress(); await flush(); hydrate(0); await flush(); run.finished(); await flush();
    expect(publications().map(p => [p.signal, p.epoch])).toEqual([["started", "epoch-2"], ["finished", "epoch-2"]]);
  });
  it("enabling does not backfill waiting, but a future new request can begin observing the same run", async () => {
    await boot(); update({ payload: state(false, "off", 2) });
    const run = createAttentionRun(owner, "existing"); run.started(); run.needsInput("approval_required", "past");
    update({ payload: state(true, "new", 3) }); await flush(); expect(publications()).toEqual([]);
    run.needsInput("input_required", "future"); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "needs_input"]);
    expect(publications()[1]).toMatchObject({ epoch: "new", run_id: "existing", incident_id: "future" });
  });
  it("bootstrap callers have independent idempotent cleanup leases", async () => {
    const unlisten = vi.fn(); mocks.listen.mockResolvedValue(unlisten);
    const first = await initializeAttention(); dispose = await initializeAttention();
    first(); first();
    expect(unlisten).not.toHaveBeenCalled();
    createAttentionRun(owner).started(); await flush(); expect(publications()).toHaveLength(1);
    dispose(); dispose = undefined; expect(unlisten).toHaveBeenCalledTimes(1);
    expect(getAttentionSnapshot().enabled).toBe(false);
  });
  it("recovers a failed first start before a later needs-input publication", async () => {
    await boot(); vi.spyOn(console, "warn").mockImplementation(() => {});
    let rejectStart = true;
    mocks.invoke.mockImplementation(command => {
      if (command === "attention_source_sequence") return Promise.resolve(4);
      if (command === "attention_publish" && rejectStart) { rejectStart = false; return Promise.reject(new Error("not accepted")); }
      return Promise.resolve();
    });
    const run = createAttentionRun(owner); run.started(); await flush(); run.needsInput("input_required", "request"); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "started", "needs_input"]);
    expect(mocks.invoke.mock.calls.filter(([name]) => name === "attention_source_sequence")).toHaveLength(2);
  });
  it("replaces a distinct input incident while coalescing the same incident", async () => {
    await boot(); const run = createAttentionRun(owner); run.started(); run.needsInput("input_required", "a"); run.needsInput("input_required", "a"); run.needsInput("input_required", "b"); run.progress(); await flush();
    expect(publications().map(p => [p.signal, p.incident_id])).toEqual([["started", undefined], ["needs_input", "a"], ["needs_input", "b"], ["resumed", "b"]]);
  });
  it("rechecks source ownership after awaiting implicit started", async () => {
    await boot(); let release!: () => void;
    mocks.invoke.mockImplementation((command, args) => command === "attention_source_sequence" ? Promise.resolve(null) : command === "attention_publish" && args.publication.signal === "started" ? new Promise<void>(resolve => { release = resolve; }) : Promise.resolve());
    const run = createAttentionRun(owner); run.needsInput("input_required", "request"); await flush();
    cleanupAttentionSource({ kind: "agent_panel", tab_id: owner.tabId, agent_id: owner.agentId }); release(); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started"]);
  });
  it("publication failure cannot throw through the primary run", async () => {
    await boot(); vi.spyOn(console, "warn").mockImplementation(() => {});
    mocks.invoke.mockRejectedValue(new Error("private backend detail"));
    const run = createAttentionRun(owner); expect(() => { run.started(); run.needsInput(); run.progress(); run.finished(); }).not.toThrow(); await flush();
    expect(console.warn).toHaveBeenCalledWith("Attention publication unavailable");
    expect(JSON.stringify(mocks.invoke.mock.calls)).not.toContain("private backend detail");
  });
  it("holds an outcome during cancel then reports cancellation, never success", async () => {
    await boot(); const run = createAttentionRun(owner); run.started(); run.beginCancellation(); run.finished(); run.cancelled(); run.finished(); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "cancelled"]);
  });
  it("failed cancellation retains an actionable incident", async () => {
    await boot(); const run = createAttentionRun(owner); run.started(); run.needsInput("input_required", "waiting"); run.beginCancellation(); run.cancellationFailed(); run.finished(); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "needs_input"]);
    run.cancelled(); await flush(); expect(publications()[2]).toMatchObject({ signal: "cancelled", incident_id: "waiting" });
  });
  it("failed cancellation releases a genuine outcome received during cancellation", async () => {
    await boot(); const run = createAttentionRun(owner); run.started(); run.beginCancellation(); run.failed(); run.cancellationFailed(); await flush();
    expect(publications().map(p => p.signal)).toEqual(["started", "failed"]);
  });
  it("source close drops queued events and rehydrates a replacement cursor", async () => {
    await boot(); const run = createAttentionRun(owner); run.started();
    cleanupAttentionSource({ agent_id: owner.agentId, tab_id: owner.tabId, kind: "agent_panel" }); await flush();
    run.needsInput(); run.progress(); run.finished(); await flush(); expect(publications()).toEqual([]);
    createAttentionRun(owner).started(); await flush(); expect(publications()[0].sequence).toBe(41);
  });
});
