import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type AttentionSource =
  | { kind: "agent_panel"; tab_id: string; agent_id: string }
  | { kind: "terminal"; backend_pty_id: string; pty_generation: string };
export type AttentionSignal = "started" | "needs_input" | "resumed" | "finished" | "failed" | "cancelled";
export type AttentionReason = "approval_required" | "input_required" | "device_password" | "device_confirmation" | "device_pager" | "response_finished" | "run_finished" | "run_failed";
export type AttentionNotice = {
  notice_id: string; source: AttentionSource; run_id: string; incident_id: string | null;
  kind: "needs_input" | "finished" | "failed"; reason: AttentionReason; label: string; confidence: "explicit" | "heuristic"; timestamp: number; preview?: string | null;
};
export type AttentionSnapshot = { enabled: boolean; epoch: string; revision: number; notices: AttentionNotice[]; response_previews_enabled?: boolean };
let snapshot: AttentionSnapshot = { enabled: false, epoch: "", revision: -1, notices: [] };
const subscribers = new Set<() => void>();
type Cursor = { tail: Promise<void>; sequence?: number };
const cursors = new Map<string, Cursor>();
const sourceLifetimes = new Map<string, { closed: boolean }>();
const sourceKey = (source: AttentionSource) => JSON.stringify(source.kind === "agent_panel"
  ? [source.kind, source.tab_id, source.agent_id]
  : [source.kind, source.backend_pty_id, source.pty_generation]);
const diagnostic = () => console.warn("Attention publication unavailable");
export const getAttentionSnapshot = () => snapshot;
export function subscribeAttention(listener: () => void) {
  subscribers.add(listener);
  return () => { subscribers.delete(listener); };
}
function accept(next: AttentionSnapshot) {
  if (next.revision <= snapshot.revision) return;
  if (!next.enabled || next.epoch !== snapshot.epoch) cursors.clear();
  snapshot = next;
  subscribers.forEach(listener => listener());
}
let initialization: Promise<void> | undefined;
let initializationOwners = 0;
let stopListening: UnlistenFn | undefined;
function resetProjection() {
  stopListening?.(); stopListening = undefined; initialization = undefined;
  cursors.clear();
  sourceLifetimes.forEach(lifetime => { lifetime.closed = true; }); sourceLifetimes.clear();
  snapshot = { enabled: false, epoch: "", revision: -1, notices: [] };
  subscribers.forEach(listener => listener());
}
/** Listener precedes hydration; each caller owns one idempotent cleanup lease. */
export function initializeAttention(): Promise<UnlistenFn> {
  initializationOwners += 1;
  initialization ??= (async () => {
    stopListening = await listen<AttentionSnapshot>("attention://updated", event => accept(event.payload));
    accept(await invoke<AttentionSnapshot>("attention_get_state"));
  })().catch(() => { resetProjection(); throw new Error("Attention initialization unavailable"); });
  return initialization.then(() => {
    let disposed = false;
    return () => {
      if (disposed) return;
      disposed = true;
      if (--initializationOwners === 0) resetProjection();
    };
  }, error => { initializationOwners -= 1; throw error; });
}
export function cleanupAttentionSource(source: AttentionSource) {
  const key = sourceKey(source);
  cursors.delete(key);
  const lifetime = sourceLifetimes.get(key);
  if (lifetime) lifetime.closed = true;
  sourceLifetimes.delete(key);
}
export const attentionSetEnabled = (enabled: boolean) => invoke<AttentionSnapshot>("attention_set_enabled", { enabled }).then(value => { accept(value); return value; });
export const attentionSetResponsePreviews = (enabled: boolean) => invoke<AttentionSnapshot>("attention_set_response_previews", { enabled }).then(value => { accept(value); return value; });
export const attentionVisit = (source: AttentionSource, noticeId: string) => invoke("attention_visit", { source, noticeId });
export const attentionDismiss = (noticeId: string) => invoke("attention_dismiss", { noticeId });
export const attentionActivate = (noticeId: string) => invoke("attention_activate", { noticeId });
export const attentionSetExpanded = (expanded: boolean) => invoke("attention_set_expanded", { expanded });

/** Identifiers/enums and opt-in bounded final excerpts cross IPC; failures never affect the run. */
export function createAttentionRun(owner: { tabId: string; agentId: string | null }, runId: string = crypto.randomUUID()) {
  const source: AttentionSource = { kind: "agent_panel", tab_id: owner.tabId, agent_id: owner.agentId || "general" };
  const key = sourceKey(source);
  let lifetime = sourceLifetimes.get(key);
  if (!lifetime) { lifetime = { closed: false }; sourceLifetimes.set(key, lifetime); }
  const ownedLifetime = lifetime;
  let observedEpoch = "";
  let incident: string | undefined;
  let incidentEpoch = "";
  let settled = false;
  let cancelling = false;
  let deferredOutcome: (() => void) | undefined;
  function publish(signal: AttentionSignal, reason?: AttentionReason, incidentId?: string, response?: string) {
    if (!snapshot.enabled || ownedLifetime.closed) return;
    const excerpt = signal === "finished" && snapshot.response_previews_enabled === true && response
      ? Array.from(response.slice(0, 8000)).slice(0, 4000).join("") : undefined;
    const epoch = snapshot.epoch;
    let cursor = cursors.get(key);
    if (!cursor) { cursor = { tail: Promise.resolve() }; cursors.set(key, cursor); }
    const ownedCursor = cursor;
    const eligible = () => !ownedLifetime.closed && cursors.get(key) === ownedCursor && snapshot.enabled && snapshot.epoch === epoch;
    ownedCursor.tail = ownedCursor.tail.then(async () => {
      if (!eligible()) return;
      if (ownedCursor.sequence === undefined) {
        const sequence = await invoke<number | null>("attention_source_sequence", { source });
        if (!eligible()) return;
        ownedCursor.sequence = sequence ?? 0;
      }
      const send = (kind: AttentionSignal, why?: AttentionReason, id?: string) => invoke("attention_publish", {
        publication: { epoch, source, run_id: runId, sequence: ++ownedCursor.sequence!, signal: kind, ...(why ? { reason: why } : {}), ...(id ? { incident_id: id } : {}) },
        ...(kind === "finished" && snapshot.enabled && snapshot.response_previews_enabled === true && excerpt ? { responsePreview: excerpt } : {}),
      });
      if (observedEpoch !== epoch) {
        await send("started");
        if (!eligible()) return;
        observedEpoch = epoch;
      }
      if (signal === "started") return;
      await send(signal, reason, incidentId);
      if (!eligible()) return;
    }).catch(() => { ownedCursor.sequence = undefined; diagnostic(); });
  }
  function outcome(signal: "finished" | "failed", response?: string) {
    if (settled || incident) return;
    if (cancelling) { deferredOutcome = () => outcome(signal, response); return; }
    settled = true;
    publish(signal, signal === "finished" ? "response_finished" : "run_failed", undefined, response);
  }
  return {
    runId,
    started() { if (!settled && observedEpoch !== snapshot.epoch) publish("started"); },
    needsInput(reason: "approval_required" | "input_required" = "approval_required", id: string = crypto.randomUUID()) {
      if (settled || (incident === id && incidentEpoch === snapshot.epoch)) return;
      incident = id; incidentEpoch = snapshot.enabled ? snapshot.epoch : ""; publish("needs_input", reason, id);
    },
    progress() {
      if (settled || !incident) return;
      const id = incident; incident = undefined;
      if (snapshot.enabled && incidentEpoch === snapshot.epoch) publish("resumed", undefined, id);
      else if (snapshot.enabled && observedEpoch !== snapshot.epoch) publish("started");
    },
    finished(response?: string) { outcome("finished", response); },
    failed() { outcome("failed"); },
    beginCancellation() { cancelling = true; },
    cancellationFailed() { cancelling = false; const outcome = deferredOutcome; deferredOutcome = undefined; outcome?.(); },
    cancelled() {
      if (settled) return;
      cancelling = false; deferredOutcome = undefined; settled = true;
      publish("cancelled", undefined, incidentEpoch === snapshot.epoch ? incident : undefined); incident = undefined;
    },
  };
}
export type AttentionRun = ReturnType<typeof createAttentionRun>;
