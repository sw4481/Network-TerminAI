/** @vitest-environment jsdom */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { KanbanTab } from "./KanbanTab";
import { useKanbanStore, type KanbanTask, type KanbanTaskDetail, type KanbanTransition } from "../state/kanbanStore";

const events = vi.hoisted(() => ({ activity: undefined as undefined | ((event: { payload: { taskId: string } }) => Promise<void>) }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async (_name, callback) => { events.activity = callback; return vi.fn(); }) }));

let sequence = 0;
let detail: KanbanTaskDetail;
let tasks: KanbanTask[];
let perform: (input: KanbanTransition) => Promise<void>;
const calls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === "kanban_transition");
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const choose = async (status: KanbanTask["status"] = "review") => {
  detail.task.status = status;
  detail.runs[0].status = status;
  render(<KanbanTab />);
  const name = status[0].toUpperCase() + status.slice(1);
  fireEvent.click(await screen.findByRole("button", { name: `${name} 1` }));
  fireEvent.click(screen.getByRole("button", { name: detail.task.title }));
  await screen.findByRole("heading", { name: detail.task.title });
};
const drag = () => {
  const dataTransfer = { setData: vi.fn(), effectAllowed: "", dropEffect: "" };
  fireEvent.dragStart(screen.getByRole("button", { name: "Drag card" }), { dataTransfer });
  return dataTransfer;
};
const moveDrop = (status: string) => {
  const transfer = drag();
  const lane = screen.getByRole("region", { name: `${status} tasks` });
  fireEvent.dragOver(lane, { dataTransfer: transfer });
  fireEvent.drop(lane, { dataTransfer: transfer });
};

beforeEach(() => {
  sequence++;
  detail = {
    task: { id: `transition-${sequence}`, title: "Inspect edge routes", details: "Read-only task instructions", paneContext: null,
      completionMode: "human_review", status: "review", assignedAgent: "network", result: "<script>literal report</script>\nRoute report", createdAt: 1, updatedAt: 2 },
    runs: [{ id: `run-${sequence}`, attempt: 1, status: "review", startedAt: 1, finishedAt: 2, error: null }],
    activity: [{ id: "activity", taskId: `transition-${sequence}`, runId: null, kind: "status", message: "Task activity\nsecond line", metadata: {}, createdAt: 1 }],
    history: [
      { id: "feedback", taskId: `transition-${sequence}`, runId: null, kind: "feedback", message: "Check the backup route", metadata: {}, createdAt: 1 },
      { id: "prior", taskId: `transition-${sequence}`, runId: null, kind: "prior_result", message: "<b>Prior report</b>", metadata: {}, createdAt: 1 },
    ],
  };
  tasks = [detail.task];
  perform = async input => {
    if (input.target === "delete") tasks = [];
    else {
      detail.task = { ...detail.task, status: input.target === "running" ? "ready" : input.target };
      tasks = [detail.task];
    }
  };
  useKanbanStore.setState({ tasks: [], selected: null, refreshError: null });
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === "kanban_list") return structuredClone(tasks) as never;
    if (command === "kanban_get") return structuredClone(detail) as never;
    if (command === "kanban_transition") return await perform((args as { input: KanbanTransition }).input) as never;
    return undefined as never;
  });
});
afterEach(cleanup);

describe("Kanban transition controls", () => {
  it("shows the review reason and safe previous output inside the feedback dialog", async () => {
    detail.runs[0].error = "Please verify the missing next hop";
    await choose();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    const dialog = screen.getByRole("dialog", { name: "Continue task" });
    expect(within(dialog).getByRole("status")).toHaveTextContent("Please verify the missing next hop");
    expect(within(dialog).getByText(detail.task.result!, { normalizer: text => text })).toBeVisible();
    expect(dialog.querySelector("script")).toBeNull();
  });

  it("shares Review retry and Ready continuation feedback, preserves stale snapshots and typed feedback on rejection", async () => {
    await choose();
    perform = async () => { throw "Task changed; inspect it again."; };
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    const dialog = screen.getByRole("dialog", { name: "Continue task" });
    const submit = within(dialog).getByRole("button", { name: "Submit feedback & resume" });
    expect(submit).toBeDisabled();
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Feedback for the agent" }), { target: { value: "   " } });
    expect(submit).toBeDisabled();
    fireEvent.change(within(dialog).getByRole("textbox"), { target: { value: "Check backup routes" } });
    act(() => useKanbanStore.setState({ selected: { ...detail, task: { ...detail.task, status: "done" }, runs: [{ ...detail.runs[0], id: "new-run" }] } }));
    fireEvent.click(submit);
    await within(dialog).findByRole("alert");
    expect(calls()).toEqual([["kanban_transition", { input: { id: detail.task.id, target: "running", expectedStatus: "review", expectedRunId: detail.runs[0].id, feedback: "Check backup routes" } }]]);
    expect(within(dialog).getByRole("textbox")).toHaveValue("Check backup routes");
    expect(within(dialog).getByRole("button", { name: "Submit feedback & resume" })).toBeEnabled();
  });

  it("dismisses without action, restores focus, and wraps keyboard focus", async () => {
    await choose();
    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus(); fireEvent.click(retry);
    const dialog = screen.getByRole("dialog");
    const last = within(dialog).getByRole("button", { name: "Resume without feedback" });
    last.focus(); fireEvent.keyDown(last, { key: "Tab" });
    expect(within(dialog).getByRole("button", { name: "Close task action" })).toHaveFocus();
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(retry).toHaveFocus();
    expect(calls()).toHaveLength(0);
  });

  it.each((["review", "blocked", "done", "cancelled"] as const).flatMap(status => (["ready", "running"] as const).map(target => ({ status, target }))))("continues $status to $target with explicit no-feedback confirmation", async ({ status, target }) => {
    await choose(status);
    fireEvent.click(screen.getByRole("button", { name: target === "ready" ? "Move to Ready" : "Retry" }));
    const dialog = screen.getByRole("dialog", { name: "Continue task" });
    expect(within(dialog).getByText(/not a pause/)).toBeVisible();
    fireEvent.click(within(dialog).getByRole("button", { name: "Resume without feedback" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(calls()[0]).toEqual(["kanban_transition", { input: { id: detail.task.id, target, expectedStatus: status, expectedRunId: detail.runs[0].id, resumeWithoutFeedback: true } }]);
  });

  it("blocks same-tick repeated submits while the backend is pending", async () => {
    const pending = deferred<void>();
    perform = () => pending.promise;
    await choose();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    const dialog = screen.getByRole("dialog");
    fireEvent.change(within(dialog).getByRole("textbox"), { target: { value: "Check again" } });
    act(() => {
      fireEvent.submit(dialog.querySelector("form")!);
      fireEvent.submit(dialog.querySelector("form")!);
    });
    expect(calls()).toHaveLength(1);
    expect(within(dialog).getByRole("textbox")).toHaveValue("Check again");
    await act(async () => pending.resolve());
  });

  it("schedules Ready without falsely moving a queued card into Running", async () => {
    await choose("ready");
    detail.runs = [];
    act(() => useKanbanStore.setState({ selected: structuredClone(detail) }));
    fireEvent.click(screen.getByRole("button", { name: "Run now" }));
    await screen.findByText(/Queued in Ready/);
    expect(screen.getByRole("button", { name: "Ready 1" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("button", { name: "Running 0" })).toBeVisible();
    expect(calls()[0]).toEqual(["kanban_transition", { input: { id: detail.task.id, target: "running", expectedStatus: "ready", expectedRunId: null } }]);
  });

  it("approves Review directly but offers no manual Done action for other states", async () => {
    await choose();
    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Done 1" })).toBeVisible());
    expect(calls()[0]).toEqual(["kanban_transition", { input: { id: detail.task.id, target: "done", expectedStatus: "review", expectedRunId: detail.runs[0].id } }]);
    expect(screen.queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
  });

  it.each(["ready", "review", "blocked", "done"] as const)("cancels an inactive %s task with its snapshot", async status => {
    await choose(status);
    fireEvent.click(screen.getByRole("button", { name: "Cancel task" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Cancelled 1" })).toBeVisible());
    expect(calls()[0]).toEqual(["kanban_transition", { input: { id: detail.task.id, target: "cancelled", expectedStatus: status, expectedRunId: detail.runs[0].id } }]);
  });

  it.each(["Stop & requeue", "Cancel task"])("confirms %s, keeps Running until shutdown, and retains the task on error", async action => {
    const pending = deferred<void>();
    perform = () => pending.promise;
    await choose("running");
    fireEvent.click(screen.getByRole("button", { name: action }));
    expect(calls()).toHaveLength(0);
    const dialog = screen.getByRole("dialog");
    if (action === "Stop & requeue") expect(within(dialog).getByText(/not a pause/)).toBeVisible();
    fireEvent.click(within(dialog).getByRole("button", { name: action === "Stop & requeue" ? action : "Stop & cancel" }));
    expect(screen.getByRole("button", { name: "Running 1" })).toBeVisible();
    expect(within(dialog).getByRole("status")).toHaveTextContent("Stopping…");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.getByRole("dialog")).toBeVisible();
    expect(calls()[0]?.[1]).toEqual({ input: { id: detail.task.id, target: action === "Stop & requeue" ? "ready" : "cancelled", expectedStatus: "running", expectedRunId: detail.runs[0].id, confirmStop: true } });
    await act(async () => pending.reject("Shutdown failed"));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Shutdown failed");
    expect(useKanbanStore.getState().selected?.task.id).toBe(detail.task.id);
    expect(screen.getByRole("button", { name: "Running 1" })).toBeVisible();
  });

  it("separates the drag handle from selectable plain-text report and durable history", async () => {
    await choose();
    expect(screen.getByRole("button", { name: "Drag card" })).toHaveAttribute("draggable", "true");
    expect(screen.getByRole("button", { name: detail.task.title })).not.toHaveAttribute("draggable");
    const panel = screen.getByRole("heading", { name: "Provisional result — review required" }).closest("aside")!;
    expect(panel).toHaveClass("kanban-selectable");
    expect(within(panel).getByText(detail.task.result!, { normalizer: text => text })).toHaveClass("kanban-prose");
    expect(panel.querySelector("script")).toBeNull();
    const history = within(panel).getByRole("region", { name: "Feedback and previous results" });
    expect(within(history).getByText("Check the backup route")).toBeVisible();
    expect(within(history).getByText("<b>Prior report</b>")).toBeVisible();
    expect(history.querySelector("b")).toBeNull();
  });
});

describe("Kanban lane drops", () => {
  it("marks valid and invalid collapsed targets and rejects invalid or same-lane drops without IPC", async () => {
    await choose("ready");
    const transfer = drag();
    const blocked = screen.getByRole("region", { name: "Blocked tasks" });
    expect(blocked).toHaveAttribute("data-drop-state", "invalid");
    expect(screen.getByRole("region", { name: "Running tasks" })).toHaveAttribute("data-drop-state", "valid");
    const count = vi.mocked(invoke).mock.calls.length;
    fireEvent.drop(blocked, { dataTransfer: transfer });
    expect(screen.getByRole("alert")).toHaveTextContent("Cannot move Ready to Blocked");
    moveDrop("Ready");
    moveDrop("Done");
    moveDrop("Review");
    expect(vi.mocked(invoke).mock.calls).toHaveLength(count);
  });

  it("inspects a dropped Review card and opens the same feedback dialog without taking action", async () => {
    await choose();
    const previous = vi.mocked(invoke).mock.calls.length;
    moveDrop("Running");
    const dialog = await screen.findByRole("dialog", { name: "Continue task" });
    expect(vi.mocked(invoke).mock.calls.slice(previous)).toEqual([["kanban_get", { id: detail.task.id }]]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Resume without feedback" }));
    await waitFor(() => expect(calls()).toHaveLength(1));
    expect(calls()[0]?.[1]).toEqual({ input: { id: detail.task.id, target: "running", expectedStatus: "review", expectedRunId: detail.runs[0].id, resumeWithoutFeedback: true } });
  });

  it("requires confirmed stop before a Running card can be dropped into collapsed Ready", async () => {
    await choose("running");
    moveDrop("Ready");
    const dialog = await screen.findByRole("dialog", { name: "Stop and requeue?" });
    expect(within(dialog).getByText(/not a pause/)).toBeVisible();
    expect(calls()).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop & requeue" }));
    await waitFor(() => expect(calls()).toHaveLength(1));
    expect(calls()[0]?.[1]).toEqual({ input: { id: detail.task.id, target: "ready", expectedStatus: "running", expectedRunId: detail.runs[0].id, confirmStop: true } });
  });

  it("uses the fresh inspection snapshot rather than the stale dragged status", async () => {
    await choose("ready");
    detail.task.status = "review";
    detail.runs[0].status = "review";
    moveDrop("Running");
    await screen.findByRole("dialog", { name: "Continue task" });
    expect(calls()).toHaveLength(0);
  });
});

describe("Kanban permanent deletion and refresh races", () => {
  it.each(["ready", "running", "blocked", "review", "done", "cancelled"] as const)("can delete %s only after naming the irreversible loss", async status => {
    await choose(status);
    const actionName = status === "running" ? "Stop & delete" : "Delete task";
    fireEvent.click(screen.getByRole("button", { name: actionName }));
    const dialog = screen.getByRole("dialog", { name: "Delete task?" });
    expect(within(dialog).getByText(/Delete “Inspect edge routes” permanently/)).toHaveTextContent("card, history, results, activity, and feedback will be lost");
    expect(calls()).toHaveLength(0);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel", exact: true }));
    expect(calls()).toHaveLength(0);
    fireEvent.click(screen.getByRole("button", { name: actionName }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: actionName, exact: true }));
    await waitFor(() => expect(useKanbanStore.getState().selected).toBeNull());
    expect(calls()[0]?.[1]).toEqual({ input: { id: detail.task.id, target: "delete", expectedStatus: status, expectedRunId: detail.runs[0].id, confirmStop: status === "running" } });
    expect(useKanbanStore.getState().tasks).toEqual([]);
  });

  it("waits for active deletion, suppresses duplicate confirmation and retains the card on failure", async () => {
    const pending = deferred<void>();
    perform = () => pending.promise;
    await choose("running");
    fireEvent.click(screen.getByRole("button", { name: "Stop & delete" }));
    const dialog = screen.getByRole("dialog");
    act(() => { fireEvent.submit(dialog.querySelector("form")!); fireEvent.submit(dialog.querySelector("form")!); });
    expect(calls()).toHaveLength(1);
    expect(useKanbanStore.getState().selected).not.toBeNull();
    expect(screen.getByRole("button", { name: "Running 1" })).toBeVisible();
    expect(within(dialog).getByRole("status")).toHaveTextContent("Stopping…");
    await act(async () => pending.reject("Cannot stop worker"));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Cannot stop worker");
    expect(useKanbanStore.getState().tasks).toHaveLength(1);
    expect(within(dialog).getByRole("button", { name: "Stop & delete" })).toBeEnabled();
  });

  it("does not resurrect deleted selection or cards from late inspect, list, or activity refreshes", async () => {
    await choose("done");
    const delayedDetail = deferred<KanbanTaskDetail>();
    const delayedList = deferred<KanbanTask[]>();
    const stale = structuredClone(detail);
    vi.mocked(invoke).mockImplementationOnce(() => delayedDetail.promise as never);
    const inspection = useKanbanStore.getState().inspect(detail.task.id);
    vi.mocked(invoke).mockImplementationOnce(() => delayedList.promise as never);
    const listing = useKanbanStore.getState().load();
    fireEvent.click(screen.getByRole("button", { name: "Delete task" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete task", exact: true }));
    await waitFor(() => expect(useKanbanStore.getState().selected).toBeNull());
    await act(async () => { delayedDetail.resolve(stale); delayedList.resolve([stale.task]); await Promise.all([inspection, listing]); });
    tasks = [stale.task];
    await act(async () => { await events.activity?.({ payload: { taskId: stale.task.id } }); });
    expect(useKanbanStore.getState().selected).toBeNull();
    expect(useKanbanStore.getState().tasks).toEqual([]);
    expect(screen.queryByRole("heading", { name: detail.task.title })).not.toBeInTheDocument();
  });

  it("rejects duplicate store commands even without a rendered disabled control", async () => {
    const pending = deferred<void>();
    perform = () => pending.promise;
    const input: KanbanTransition = { id: detail.task.id, target: "done", expectedStatus: "review", expectedRunId: detail.runs[0].id };
    const first = useKanbanStore.getState().transition(input);
    await expect(useKanbanStore.getState().transition(input)).rejects.toThrow("already pending");
    expect(calls()).toHaveLength(1);
    pending.resolve(); await first;
  });

  it("shows refresh errors without making a successful deletion appear retryable", async () => {
    await choose("done");
    const mock = vi.mocked(invoke);
    mock.mockImplementation(async command => {
      if (command === "kanban_transition") return undefined as never;
      throw "Database unavailable";
    });
    fireEvent.click(screen.getByRole("button", { name: "Delete task" }));
    fireEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Delete task", exact: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("alert")).toHaveTextContent("Could not refresh board: Database unavailable");
    expect(useKanbanStore.getState().selected).toBeNull();
    expect(useKanbanStore.getState().tasks).toEqual([]);
  });
});
