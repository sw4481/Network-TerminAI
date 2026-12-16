import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useKanbanStore, type KanbanTask, type KanbanTaskDetail, type KanbanTransition } from "../state/kanbanStore";
import "./KanbanTab.css";

const columns: KanbanTask["status"][] = ["ready", "running", "blocked", "review", "done", "cancelled"];
const label = (status: KanbanTask["status"]) => status[0].toUpperCase() + status.slice(1);
const continuing = (status: KanbanTask["status"]) => ["blocked", "review", "done", "cancelled"].includes(status);
const active = (detail: KanbanTaskDetail) => detail.task.status === "running" || detail.runs.some(run => run.status === "running");
const allowed = (status: KanbanTask["status"], target: KanbanTask["status"]) => status === target ||
  (target === "ready" && status !== "ready") || (target === "running" && (status === "ready" || continuing(status))) ||
  target === "cancelled" || (target === "done" && status === "review");
const snapshot = (detail: KanbanTaskDetail, target: KanbanTransition["target"]): KanbanTransition => ({
  id: detail.task.id, target, expectedStatus: detail.task.status, expectedRunId: detail.runs[0]?.id ?? null,
});
type ActionDialog = { detail: KanbanTaskDetail; input: KanbanTransition; kind: "continuation" | "stop" | "delete" };

function KanbanDialog({ labelledBy, onDismiss, children }: { labelledBy: string; onDismiss: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const element = ref.current!;
    const previous = document.activeElement as HTMLElement | null;
    if (typeof element.showModal === "function") element.showModal();
    else element.setAttribute("open", "");
    (element.querySelector<HTMLElement>(":is(textarea,input)") ?? element.querySelector<HTMLElement>("button") ?? element).focus();
    return () => {
      if (typeof element.close === "function" && element.open) element.close();
      if (previous?.isConnected) previous.focus();
      else document.querySelector<HTMLButtonElement>(".kanban-new-task")?.focus();
    };
  }, []);
  return <dialog ref={ref} className="kanban-create-dialog" tabIndex={-1} aria-modal="true" aria-labelledby={labelledBy}
    onCancel={event => { event.preventDefault(); onDismiss(); }}
    onClick={event => { if (event.target === event.currentTarget) { const rect = event.currentTarget.getBoundingClientRect(); if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) onDismiss(); } }}
    onKeyDown={event => {
      event.stopPropagation();
      if (event.key === "Escape") { event.preventDefault(); onDismiss(); }
      if (event.key !== "Tab") return;
      const elements = Array.from(ref.current?.querySelectorAll<HTMLElement>(":is(button,input,textarea,select,[tabindex='0']):not(:disabled)") ?? []);
      const first = elements[0], last = elements[elements.length - 1];
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
      else if (!elements.length) event.preventDefault();
    }}>{children}</dialog>;
}

export function KanbanTab() {
  const { tasks, selected, refreshError, load, inspect, create, transition, subscribe } = useKanbanStore();
  const [title, setTitle] = useState("");
  const [details, setDetails] = useState("");
  const [paneContext, setPaneContext] = useState("");
  const [completionMode, setCompletionMode] = useState<KanbanTask["completionMode"]>("autonomous");
  const [expanded, setExpanded] = useState<KanbanTask["status"]>("ready");
  const [filter, setFilter] = useState("");
  const [createOpen, setCreateOpen] = useState(false);
  const [showGuidance, setShowGuidance] = useState(true);
  const [busy, setBusy] = useState(false);
  const [pendingLabel, setPendingLabel] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [dialog, setDialog] = useState<ActionDialog | null>(null);
  const [feedback, setFeedback] = useState("");
  const [dragged, setDragged] = useState<KanbanTask | null>(null);
  const dragRef = useRef<KanbanTask | null>(null);
  const actionLock = useRef(false);
  const detailRef = useRef<HTMLElement>(null);
  const revealTaskId = useRef<string | null>(null);

  useLayoutEffect(() => {
    if (!selected || selected.task.id !== revealTaskId.current) return;
    revealTaskId.current = null;
    detailRef.current?.focus({ preventScroll: true });
    detailRef.current?.scrollIntoView?.({ block: "start" });
  }, [selected]);

  const openCard = (id: string) => {
    revealTaskId.current = id;
    void inspect(id).catch(() => { if (revealTaskId.current === id) revealTaskId.current = null; });
  };

  useEffect(() => {
    void load().catch(() => {});
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void subscribe().then(fn => { if (disposed) fn(); else unlisten = fn; }).catch(e => setError(String(e)));
    return () => { disposed = true; unlisten?.(); };
  }, [load, subscribe]);

  const visibleTasks = useMemo(() => {
    const query = filter.trim().toLowerCase();
    return tasks.filter(task => task.status === expanded && (!query ||
      `${task.title} ${task.details} ${task.assignedAgent ?? ""}`.toLowerCase().includes(query)));
  }, [tasks, expanded, filter]);

  const submit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (actionLock.current || !title.trim()) return;
    actionLock.current = true;
    setBusy(true); setError("");
    try {
      await create(title, details, completionMode, paneContext);
      setTitle(""); setDetails(""); setPaneContext(""); setCompletionMode("autonomous");
      setExpanded("ready"); setFilter(""); setCreateOpen(false);
    } catch (e) { setError(String(e)); }
    finally { actionLock.current = false; setBusy(false); }
  };

  const execute = async (input: KanbanTransition) => {
    if (actionLock.current) return;
    actionLock.current = true;
    setBusy(true); setError(""); setNotice("");
    setPendingLabel(input.confirmStop ? "Stopping…" : input.target === "running" ? "Scheduling…" : "Saving…");
    try {
      await transition(input);
      setDialog(null); setFeedback("");
      const task = useKanbanStore.getState().tasks.find(item => item.id === input.id);
      if (task) setExpanded(task.status);
      if (input.target === "running" && task?.status === "ready") setNotice("Queued in Ready. The task will start automatically when an agent is available.");
    } catch (e) { setError(String(e)); }
    finally { actionLock.current = false; setBusy(false); setPendingLabel(""); }
  };

  const move = (detail: KanbanTaskDetail, target: KanbanTransition["target"]) => {
    if (actionLock.current) return;
    if (target === detail.task.status) return;
    if (target !== "delete" && !allowed(detail.task.status, target)) { setError(`Cannot move ${label(detail.task.status)} to ${label(target)}.`); return; }
    const input = snapshot(detail, target);
    setError(""); setNotice("");
    if (target === "delete") setDialog({ detail, input, kind: "delete" });
    else if ((target === "ready" || target === "running") && continuing(detail.task.status)) {
      setFeedback(""); setDialog({ detail, input, kind: "continuation" });
    } else if (active(detail) && (target === "ready" || target === "cancelled")) setDialog({ detail, input, kind: "stop" });
    else void execute(input);
  };

  const drop = async (status: KanbanTask["status"]) => {
    const task = dragRef.current;
    dragRef.current = null; setDragged(null);
    if (!task || actionLock.current || dialog || createOpen || task.status === status) return;
    if (status === "blocked" || status === "review" || !allowed(task.status, status)) { setError(`Cannot move ${label(task.status)} to ${label(status)}.`); return; }
    actionLock.current = true; setBusy(true); setError("");
    let detail: KanbanTaskDetail | null = null;
    try { detail = await inspect(task.id); }
    catch (e) { setError(String(e)); }
    finally { actionLock.current = false; setBusy(false); }
    if (detail) move(detail, status);
  };
  const dismiss = () => { if (!actionLock.current) { setDialog(null); setCreateOpen(false); } };
  const isContinuation = dialog?.kind === "continuation";
  const dialogTitle = isContinuation ? "Continue task" : dialog?.kind === "delete" ? "Delete task?" : dialog?.input.target === "ready" ? "Stop and requeue?" : "Stop and cancel?";
  const confirmLabel = dialog?.kind === "delete" ? active(dialog.detail) ? "Stop & delete" : "Delete task" : dialog?.input.target === "ready" ? "Stop & requeue" : "Stop & cancel";

  return <div className="kanban-tab">
    <header className="kanban-toolbar">
      <div className="kanban-title"><h1>Kanban</h1><span>{tasks.length}</span></div>
      <label className="kanban-filter"><span className="kanban-search-icon" aria-hidden="true">⌕</span>
        <input value={filter} onChange={event => setFilter(event.target.value)} placeholder="Filter cards…" aria-label="Filter cards" />
      </label>
      <button className="kanban-new-task" disabled={busy} onClick={() => { setError(""); setCreateOpen(true); }}>＋ New task</button>
    </header>

    {showGuidance && <aside className="kanban-guidance">
      <p>Add work to Ready. Tasks start automatically when an agent is available. Drag a card by its handle, or select it to move, continue, approve, cancel, or delete it. Ready is a queue, not a pause.</p>
      <button onClick={() => setShowGuidance(false)} aria-label="Dismiss Kanban guidance">Got it</button>
    </aside>}

    {!dialog && !createOpen && error && <p className="kanban-error" role="alert">{error}</p>}
    {refreshError && <p className="kanban-error" role="alert">{refreshError} <button disabled={busy} onClick={() => void load().catch(() => {})}>Refresh board</button></p>}
    {notice && <p role="status">{notice}</p>}

    <div className="kanban-board" aria-label="Kanban board">
      {columns.map(status => {
        const statusTasks = tasks.filter(task => task.status === status);
        const isExpanded = expanded === status;
        const dropState = dragged ? allowed(dragged.status, status) ? "valid" : "invalid" : undefined;
        return <section role="region" className={`kanban-column kanban-column-${status}${isExpanded ? " is-expanded" : ""}`} key={status} aria-label={`${label(status)} tasks`}
          data-drop-state={dropState}
          onDragOver={event => { if (dragRef.current && allowed(dragRef.current.status, status) && !busy) { event.preventDefault(); event.dataTransfer.dropEffect = "move"; } }}
          onDrop={event => { event.preventDefault(); void drop(status); }}>
          <button className="kanban-lane-toggle" aria-label={`${label(status)} ${statusTasks.length}`} aria-expanded={isExpanded} onClick={() => setExpanded(status)}>
            <span className="kanban-status-dot" aria-hidden="true" />
            <span className="kanban-lane-label">{label(status)}</span>
            <span className="kanban-lane-count">{statusTasks.length}</span>
          </button>
          {isExpanded && <div className="kanban-lane-content">
            {visibleTasks.map(task => <article className={`kanban-card${selected?.task.id === task.id ? " selected" : ""}`} key={task.id}
              onClick={event => {
                if (busy || (event.target as Element).closest("button") || window.getSelection()?.isCollapsed === false) return;
                openCard(task.id);
              }}>
              <button className="kanban-drag-handle" aria-label="Drag card" title={`Drag ${task.title} to another lane; select the card for keyboard actions`} disabled={busy} draggable={!busy}
                onDragStart={event => { dragRef.current = task; setDragged(task); event.dataTransfer.effectAllowed = "move"; event.dataTransfer.setData("application/x-terminai-kanban-task", task.id); event.dataTransfer.setData("text/plain", task.id); }}
                onDragEnd={() => { dragRef.current = null; setDragged(null); }}><svg width="12" height="18" viewBox="0 0 12 18" aria-hidden="true" fill="currentColor">{[4, 9, 14].flatMap(y => [3, 9].map(x => <circle key={`${x}-${y}`} cx={x} cy={y} r="1.2" />))}</svg></button>
              <button className="kanban-card-open" disabled={busy} onClick={() => openCard(task.id)}><strong>{task.title}</strong></button>
              {task.result && <p className="kanban-selectable">{task.result}</p>}
              <small>{task.assignedAgent || "Unassigned"}</small>
            </article>)}
            {visibleTasks.length === 0 && <p className="kanban-empty">{filter ? "No matching cards" : status === "ready" ? "Add a task to get started" : "No cards"}</p>}
          </div>}
        </section>;
      })}
    </div>

    {selected && <aside ref={detailRef} tabIndex={-1} className="kanban-detail kanban-selectable" aria-label="Task details" aria-busy={busy}>
      <header><div><h2>{selected.task.title}</h2><span>{label(selected.task.status)} · {selected.task.assignedAgent || "Unassigned"}</span></div>
        <div className="kanban-actions" role="group" aria-label="Task actions">
          {selected.task.status !== "ready" && <button disabled={busy} onClick={() => move(selected, "ready")}>{selected.task.status === "running" ? "Stop & requeue" : "Move to Ready"}</button>}
          {(selected.task.status === "ready" || continuing(selected.task.status)) && <button disabled={busy} onClick={() => move(selected, "running")}>{selected.task.status === "ready" ? "Run now" : "Retry"}</button>}
          {selected.task.status === "review" && <button disabled={busy} onClick={() => move(selected, "done")}>Approve</button>}
          {selected.task.status !== "cancelled" && <button disabled={busy} onClick={() => move(selected, "cancelled")}>Cancel task</button>}
          <button disabled={busy} onClick={() => move(selected, "delete")}>{active(selected) ? "Stop & delete" : "Delete task"}</button>
        </div>
      </header>
      {busy && pendingLabel && <p role="status">{pendingLabel}</p>}
      {selected.task.details && <p className="kanban-prose">{selected.task.details}</p>}
      {selected.task.paneContext && <><h3>Pasted terminal context</h3><p className="kanban-prose">{selected.task.paneContext}</p></>}
      {selected.task.status === "review" && selected.runs[0]?.error && <p role="status">{selected.runs[0].error}</p>}
      {selected.task.result && <>
        <h3>{selected.task.status === "review" ? "Provisional result — review required" : "Result"}</h3>
        <p className="kanban-prose">{selected.task.result}</p>
      </>}
      {(selected.history ?? []).length > 0 && <section aria-label="Feedback and previous results"><h3>Feedback and previous results</h3>
        <ol>{(selected.history ?? []).map(item => <li key={item.id}><strong>{item.kind === "feedback" ? "Feedback" : "Previous result"}</strong><p className="kanban-prose">{item.message}</p><time>{new Date(item.createdAt * 1000).toLocaleString()}</time></li>)}</ol>
      </section>}
      <h3>Activity</h3>
      <ol>{[...selected.activity].reverse().map(item => <li key={item.id}><span className="kanban-prose">{item.message}</span><time>{new Date(item.createdAt * 1000).toLocaleString()}</time></li>)}</ol>
      {selected.runs.length > 0 && <details><summary>Run history ({selected.runs.length})</summary><ol>{selected.runs.map(run => <li key={run.id}>Attempt {run.attempt}: {run.status}{run.error ? ` — ${run.error}` : ""}</li>)}</ol></details>}
    </aside>}

    {dialog && <KanbanDialog labelledBy="kanban-action-heading" onDismiss={dismiss}>
      <header><div><h2 id="kanban-action-heading">{dialogTitle}</h2><p>{dialog.detail.task.title}</p></div>
        <button type="button" disabled={busy} className="kanban-dialog-close" aria-label="Close task action" onClick={dismiss}>×</button>
      </header>
      <form className="kanban-create" onSubmit={event => {
        event.preventDefault();
        if (isContinuation && !feedback.trim()) return;
        void execute({ ...dialog.input, ...(isContinuation ? { feedback: feedback.trim() } : { confirmStop: active(dialog.detail) }) });
      }}>
        {isContinuation ? <>
          <p>Continue in {label(dialog.input.target as KanbanTask["status"])}. Ready tasks can restart automatically; this is not a pause. Previous results and feedback stay in the task history.</p>
          {dialog.detail.runs[0]?.error && <p className="kanban-prose kanban-selectable" role="status">{dialog.detail.runs[0].error}</p>}
          {dialog.detail.task.result && <details open className="kanban-selectable"><summary>Previous output</summary><p className="kanban-prose">{dialog.detail.task.result}</p></details>}
          <label>Feedback for the agent<textarea value={feedback} disabled={busy} onChange={event => setFeedback(event.target.value)} /></label>
        </> : dialog.kind === "delete" ? <p>Delete “{dialog.detail.task.title}” permanently? This is irreversible. The card, history, results, activity, and feedback will be lost.{active(dialog.detail) ? " The active run will be stopped before deletion. Wait for shutdown to finish." : ""}</p>
          : <p>{dialog.input.target === "ready" ? "Stop the active run and return this task to Ready? It can restart automatically as soon as an agent is available. This is not a pause." : "Stop the active run and cancel this task? It will remain Running until shutdown is confirmed."}</p>}
        {error && <p className="kanban-error" role="alert">{error}</p>}
        {busy && <p role="status">{pendingLabel}</p>}
        <footer><button type="button" className="kanban-cancel" disabled={busy} onClick={dismiss}>Cancel</button>
          {isContinuation && <button type="button" className="kanban-cancel" disabled={busy} onClick={() => void execute({ ...dialog.input, resumeWithoutFeedback: true })}>Resume without feedback</button>}
          <button type="submit" className="kanban-new-task" disabled={busy || (isContinuation && !feedback.trim())}>{isContinuation ? "Submit feedback & resume" : confirmLabel}</button>
        </footer>
      </form>
    </KanbanDialog>}

    {createOpen && <KanbanDialog labelledBy="kanban-create-heading" onDismiss={dismiss}>
      <header><div><h2 id="kanban-create-heading">New task</h2><p>Create a card for a configured agent to work on.</p></div>
        <button type="button" disabled={busy} className="kanban-dialog-close" aria-label="Close new task" onClick={dismiss}>×</button>
      </header>
      <form className="kanban-create" onSubmit={submit}>
        <label>Task title<input value={title} onChange={e => setTitle(e.target.value)} placeholder="e.g. Check branch connectivity" maxLength={240} required /></label>
        <label>What should the agent do?<textarea value={details} onChange={e => setDetails(e.target.value)} placeholder="Describe the expected result and any constraints" /></label>
        <label>Optional terminal pane context<input value={paneContext} onChange={e => setPaneContext(e.target.value)} placeholder="Paste relevant terminal context" /></label>
        <label>Completion<select value={completionMode} onChange={e => setCompletionMode(e.target.value as KanbanTask["completionMode"])}>
          <option value="autonomous">Finish automatically</option><option value="human_review">Require human review</option>
        </select></label>
        {error && <p className="kanban-error" role="alert">{error}</p>}
        <footer><button type="button" className="kanban-cancel" disabled={busy} onClick={dismiss}>Cancel</button><button type="submit" className="kanban-new-task" disabled={busy || !title.trim()}>Add task</button></footer>
      </form>
    </KanbanDialog>}
  </div>;
}
