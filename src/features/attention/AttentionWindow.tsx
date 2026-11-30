import { useCallback, useEffect, useRef, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import type { AttentionNotice, AttentionSnapshot } from "./attention";
import "./AttentionWindow.css";

type Snapshot = AttentionSnapshot & { source_labels?: Record<string, string> };
type Update = { type: "state"; state: Snapshot } | { type: "keyboard" };
const empty: Snapshot = { enabled: false, epoch: "", revision: -1, notices: [] };
function sourceStatus(notice: AttentionNotice) {
  return notice.kind === "needs_input" ? (notice.confidence === "heuristic" ? "Possible input needed" : "Needs input")
    : notice.kind === "failed" ? "Failed" : notice.label;
}
function sourceName(notice: AttentionNotice, captions?: Record<string, string>) {
  return captions?.[notice.notice_id] || (notice.source.kind === "agent_panel"
    ? notice.source.agent_id.replace(/[-_]+/g, " ")
    : `Terminal ${notice.source.backend_pty_id.slice(0, 8)}`);
}

/** Disposable read projection: this window never publishes or acknowledges source visits. */
export function AttentionWindow() {
  const [snapshot, setSnapshot] = useState<Snapshot>(empty);
  const [expanded, setExpanded] = useState(false);
  const [keyboard, setKeyboard] = useState(false);
  const [error, setError] = useState("");
  const mode = useRef({ expanded: false, keyboard: false });
  const root = useRef<HTMLElement>(null);
  const firstAction = useRef<HTMLButtonElement>(null);

  const resize = useCallback((next: boolean, keys = false) => {
    mode.current = { expanded: next, keyboard: next && keys };
    setExpanded(next); setKeyboard(next && keys);
    void invoke("attention_set_expanded", { expanded: next, keyboard: keys })
      .catch(() => setError("Could not resize attention. Try again."));
  }, []);
  useEffect(() => {
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && mode.current.expanded) {
        event.preventDefault(); resize(false, true);
      }
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [resize]);
  useEffect(() => {
    let disposed = false;
    const subscriptionId = crypto.randomUUID();
    const onUpdate = new Channel<Update>();
    const accept = (next: Snapshot) => {
      if (!disposed) setSnapshot(previous => next.revision > previous.revision ? next : previous);
    };
    // This private channel cannot subscribe to global terminal/chat/command-preview events.
    onUpdate.onmessage = update => {
      if (disposed) return;
      if (update.type === "state") accept(update.state);
      else if (update.type === "keyboard") resize(true, true);
    };
    const unsubscribe = () => {
      void invoke("attention_get_state", { unsubscribeId: subscriptionId })
        .catch(() => console.warn("Attention subscription cleanup unavailable"));
    };
    async function subscribe() {
      const initial = await invoke<Snapshot>("attention_get_state", { onUpdate, subscriptionId });
      if (disposed) { unsubscribe(); return; }
      accept(initial);
      // The native window stays hidden until channel registration + snapshot hydration.
      await invoke("attention_set_expanded", { expanded: false, keyboard: false });
    }
    void subscribe().catch(() => { if (!disposed) setError("Attention unavailable. Reopen it from the app."); });
    return () => {
      disposed = true;
      onUpdate.onmessage = () => {};
      // Dropping this matching Rust channel sends `end`, unregistering its JS callback.
      unsubscribe();
    };
  }, [resize]);
  useEffect(() => {
    if (keyboard && expanded) (firstAction.current ?? root.current)?.focus();
  }, [keyboard, expanded]);

  const rows = snapshot.enabled ? snapshot.notices : [];
  const count = rows.length; // Core supplies one row per source in input / error / completion order.
  const summary = count ? `${count} ${count === 1 ? "update" : "updates"}` : "All quiet";
  async function action(command: "attention_activate" | "attention_dismiss", noticeId: string) {
    setError("");
    try { await invoke(command, { noticeId }); }
    catch { setError(command === "attention_activate" ? "Source unavailable. Try opening it in the app." : "Could not dismiss update. Try again."); }
  }
  return <main ref={root} tabIndex={-1} className={`attention-island${expanded ? " is-expanded" : ""}`}
    aria-label="Attention companion"
    onMouseEnter={() => { if (!mode.current.expanded) resize(true); }}
    onMouseLeave={() => { if (!mode.current.keyboard) resize(false); }}>
    <button className="attention-summary" aria-label={summary} aria-expanded={expanded} aria-controls="attention-rows"
      onClick={() => resize(!mode.current.keyboard, true)}>
      <span aria-hidden="true" className="attention-mark">✦</span>
      <span className="attention-summary-copy"><strong>{count ? sourceName(rows[0], snapshot.source_labels) : "TerminAI"}</strong>
        {!expanded && <span>{count ? sourceStatus(rows[0]) : summary}</span>}</span>
      {count > 0 && <span className="attention-count" aria-hidden="true">{count}</span>}
      <span className="attention-chevron" aria-hidden="true">{expanded ? "⌃" : "⌄"}</span>
    </button>
    {expanded && <div id="attention-rows" className="attention-rows" role="region" aria-label="Source updates" tabIndex={0}>
      {count === 0 ? <p className="attention-quiet">No sources need attention.</p> : <ul>
        {rows.map((notice, index) => {
          const name = sourceName(notice, snapshot.source_labels);
          const [primary, ...context] = name.split(" · ");
          const secondary = context.join(" · ") || (notice.source.kind === "agent_panel" ? "Agent" : "Terminal");
          const status = sourceStatus(notice);
          const preview = snapshot.response_previews_enabled === true ? Array.from(notice.preview?.trim() ?? "").slice(0, 280).join("") : "";
          const date = new Date(notice.timestamp);
          const hasTime = Number.isFinite(date.getTime());
          const minutes = Math.max(0, Math.floor((Date.now() - notice.timestamp) / 60_000));
          const age = minutes < 1 ? "Just now" : minutes < 60 ? `${minutes}m ago`
            : minutes < 1440 ? `${Math.floor(minutes / 60)}h ago` : `${Math.floor(minutes / 1440)}d ago`;
          return <li key={notice.notice_id}>
            <div className="attention-row-heading"><span aria-hidden="true" className="attention-avatar">{notice.source.kind === "agent_panel" ? "✦" : ">_"}</span>
              <div className="attention-source"><strong>{primary}</strong><span>{secondary}</span></div>
              {hasTime && <time dateTime={date.toISOString()} title={date.toLocaleString()}>{age}</time>}
            </div>
            <p className={`attention-status ${notice.kind}`}>{status}</p>
            {preview && <p className="attention-preview">{preview}</p>}
            <div className="attention-actions">
              <button ref={index === 0 ? firstAction : undefined} aria-label={`Open ${name}`} onClick={() => void action("attention_activate", notice.notice_id)}><span aria-hidden="true">↗</span> Open</button>
              <button aria-label={`Dismiss ${name}`} onClick={() => void action("attention_dismiss", notice.notice_id)}><span aria-hidden="true">×</span> Dismiss</button>
            </div>
          </li>;
        })}
      </ul>}
    </div>}
    {error && <p role="alert" className="attention-error">{error}</p>}
  </main>;
}
