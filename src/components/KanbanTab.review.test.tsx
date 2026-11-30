/** @vitest-environment jsdom */
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { KanbanTab } from "./KanbanTab";
import { useKanbanStore, type KanbanTaskDetail } from "../state/kanbanStore";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => vi.fn()) }));
const report = "<script>not HTML</script>\nCandidate report";
const reason = "Review timed out; inspect the provisional report.";
const detail: KanbanTaskDetail = {
  task: { id: "task-1", title: "Check connectivity", details: "Inspect routes", paneContext: null,
    completionMode: "autonomous", status: "review", assignedAgent: "network", result: report,
    createdAt: 1, updatedAt: 2 },
  runs: [
    { id: "run-2", attempt: 2, status: "review", startedAt: 2, finishedAt: 3, error: reason },
    { id: "run-1", attempt: 1, status: "blocked", startedAt: 1, finishedAt: 2, error: "Old failure" },
  ],
  activity: [],
};

beforeEach(() => {
  vi.mocked(invoke).mockReset();
  useKanbanStore.setState({ tasks: [], selected: null });
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === "kanban_list") return [detail.task] as never;
    if (command === "kanban_get") return detail as never;
    return undefined as never;
  });
});

describe("Kanban review detail", () => {
  it("shows the provisional report as plain text and latest reason without taking action", async () => {
    render(<KanbanTab />);
    fireEvent.click(await screen.findByRole("button", { name: "Review 1" }));
    fireEvent.click(screen.getByRole("button", { name: /Check connectivity/ }));
    const heading = await screen.findByRole("heading", { name: "Provisional result — review required" });
    const panel = heading.closest("aside")!;
    expect(within(panel).getByRole("status")).toHaveTextContent(reason);
    expect(within(panel).getByText(report, { normalizer: text => text })).toBeVisible();
    expect(panel.querySelector("script")).toBeNull();
    expect(panel.querySelector("details")).not.toHaveAttribute("open");
    expect(within(panel).getByRole("button", { name: "Approve" })).toBeEnabled();
    expect(within(panel).getByRole("button", { name: "Retry" })).toBeEnabled();
    expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual(["kanban_list", "kanban_get"]);
  });
});
