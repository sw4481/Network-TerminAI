import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

export function KanbanPreference() {
  const id = useId();
  const [value, setValue] = useState("");
  const [ready, setReady] = useState(false);
  const [busy, setBusy] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [error, setError] = useState<"load" | "save" | null>(null);
  const [saved, setSaved] = useState(false);
  const pending = useRef(false);
  const minutes = Number(value);
  const valid = value.trim() !== "" && Number.isInteger(minutes) && minutes >= 1 && minutes <= 240;

  useEffect(() => {
    let active = true;
    setReady(false);
    setError(null);
    invoke<number>("kanban_get_timeout").then(minutes => {
      if (active) { setValue(String(minutes)); setReady(true); }
    }).catch(() => { if (active) setError("load"); });
    return () => { active = false; };
  }, [attempt]);

  const save = async () => {
    if (!ready || !valid || pending.current) return;
    pending.current = true;
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      await invoke<void>("kanban_set_timeout", { minutes });
      setSaved(true);
    } catch { setError("save"); }
    finally { pending.current = false; setBusy(false); }
  };

  return <div className="form-group">
    <label htmlFor={id}>Kanban run timeout (minutes)</label>
    <input id={id} type="number" min={1} max={240} step={1} value={value}
      disabled={!ready || busy} aria-invalid={ready && !valid}
      aria-describedby={`${id}-help${ready && !valid ? ` ${id}-validation` : ""}`}
      onChange={event => { setValue(event.target.value); setSaved(false); }} />
    <small className="hint" id={`${id}-help`}>
      1–240 minutes; default 30. Applies to new runs across all Kanban work, including review.
      Current runs keep their starting timeout. The 30-second individual Python execution limit is unchanged.
    </small>
    {ready && !valid && <p id={`${id}-validation`} role="alert">Enter a whole number from 1 to 240.</p>}
    <button type="button" className="secondary" disabled={!ready || busy || !valid} onClick={() => { void save(); }}>Save Kanban timeout</button>
    {!ready && !error && <p className="hint" role="status">Loading Kanban timeout…</p>}
    {busy && <p className="hint" role="status">Saving Kanban timeout…</p>}
    {saved && <p className="hint" role="status">Kanban timeout saved.</p>}
    {error && <div className="error-message" role="alert">
      <p>Unable to {error} Kanban timeout.</p>
      <button type="button" className="secondary" disabled={busy || (error === "save" && !valid)} onClick={() => {
        if (error === "load") setAttempt(current => current + 1);
        else void save();
      }}>Retry</button>
    </div>}
  </div>;
}
