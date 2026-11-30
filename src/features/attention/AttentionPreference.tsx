import { useEffect, useId, useRef, useState, useSyncExternalStore } from "react";
import { attentionSetEnabled, attentionSetResponsePreviews, getAttentionSnapshot, initializeAttention, subscribeAttention } from "./attention";

export function AttentionPreference() {
  const snapshot = useSyncExternalStore(subscribeAttention, getAttentionSnapshot, getAttentionSnapshot);
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<"load" | "save" | null>(null);
  const [attempt, setAttempt] = useState(0);
  const pending = useRef(false);
  const requested = useRef({ enabled: false, previews: false });
  const mounted = useRef(false);
  const id = useId();

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    let active = true;
    let dispose: (() => void) | undefined;
    setReady(false);
    initializeAttention().then(cleanup => {
      if (!active) { cleanup(); return; }
      dispose = cleanup;
      setReady(true);
    }).catch(() => { if (active) setError("load"); });
    return () => { active = false; dispose?.(); };
  }, [attempt]);

  const save = async (enabled: boolean, previews = false) => {
    if (!ready || pending.current) return;
    pending.current = true;
    requested.current = { enabled, previews };
    setBusy(true);
    setError(null);
    try { await (previews ? attentionSetResponsePreviews(enabled) : attentionSetEnabled(enabled)); }
    catch { if (mounted.current) setError("save"); }
    finally {
      pending.current = false;
      if (mounted.current) setBusy(false);
    }
  };

  return (
    <div className="form-group">
      <label htmlFor={id}>Desktop attention companion</label>
      <label className="toggle-switch">
        <input
          id={id}
          type="checkbox"
          checked={snapshot.enabled}
          disabled={!ready || busy}
          aria-describedby={`${id}-help`}
          onChange={event => { void save(event.target.checked); }}
        />
        <span className="slider" />
      </label>
      <small className="hint" id={`${id}-help`}>
        Only watches activity inside TerminAI. Shows a quiet panel on the primary display.
        Login and device-prompt detection is best-effort. Existing waiting requests are not backfilled
        when enabled. Running coding CLIs may need restarting after enabling.
      </small>
      <label htmlFor={`${id}-previews`}>Show response previews</label>
      <label className="toggle-switch">
        <input id={`${id}-previews`} type="checkbox" checked={snapshot.response_previews_enabled === true}
          disabled={!ready || busy} aria-describedby={`${id}-previews-help`}
          onChange={event => { void save(event.target.checked, true); }} />
        <span className="slider" />
      </label>
      <small className="hint" id={`${id}-previews-help`}>
        Off by default. Final response excerpts may show private content on your desktop.
        Running coding CLIs need restarting after changing this preference.
      </small>
      {!ready && !error && <p className="hint" role="status">Loading attention preference…</p>}
      {busy && <p className="hint" role="status">Saving attention preference…</p>}
      {error && <div className="error-message" role="alert">
        <p>{error === "load" ? "Unable to load desktop attention preference." : "Unable to save desktop attention preference."}</p>
        <button type="button" className="secondary" disabled={busy} onClick={() => {
          if (error === "save") void save(requested.current.enabled, requested.current.previews);
          else { setError(null); setAttempt(value => value + 1); }
        }}>Retry</button>
      </div>}
    </div>
  );
}
