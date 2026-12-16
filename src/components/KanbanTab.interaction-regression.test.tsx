/** @vitest-environment jsdom */
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { KanbanTab } from "./KanbanTab";
import { useKanbanStore, type KanbanTaskDetail } from "../state/kanbanStore";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => vi.fn()) }));

let detail: KanbanTaskDetail;
let sequence = 0;
beforeEach(() => {
  detail = {
    task: { id: `body-click-${++sequence}`, title: "Inspect acceptance card", details: "Full task instructions", paneContext: "Controlled pasted context",
      completionMode: "human_review", status: "done", assignedAgent: "General", result: "Saved report body", createdAt: 1, updatedAt: 2 },
    runs: [{ id: `run-${sequence}`, attempt: 1, status: "done", startedAt: 1, finishedAt: 2, error: null }],
    activity: [], history: [],
  };
  useKanbanStore.setState({ tasks: [], selected: null, refreshError: null });
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async command => {
    if (command === "kanban_list") return [structuredClone(detail.task)] as never;
    if (command === "kanban_get") return structuredClone(detail) as never;
    throw new Error(`Unexpected IPC: ${command}`);
  });
});
afterEach(cleanup);

it("opens full task instructions when the user clicks the card body rather than just its title", async () => {
  render(<KanbanTab />);
  fireEvent.click(await screen.findByRole("button", { name: "Done 1" }));
  const lane = screen.getByRole("region", { name: "Done tasks" });
  fireEvent.click(within(lane).getByText("Saved report body"));
  expect(await screen.findByText("Full task instructions")).toBeVisible();
});

it("moves focus into the selected task details instead of leaving them below the board", async () => {
  render(<KanbanTab />);
  fireEvent.click(await screen.findByRole("button", { name: "Done 1" }));
  fireEvent.click(screen.getByRole("button", { name: "Inspect acceptance card" }));
  const instructions = await screen.findByText("Full task instructions");
  expect(instructions.closest("aside")).toHaveFocus();
});

it("includes the task's pasted terminal context in its full details", async () => {
  render(<KanbanTab />);
  fireEvent.click(await screen.findByRole("button", { name: "Done 1" }));
  fireEvent.click(screen.getByRole("button", { name: "Inspect acceptance card" }));
  expect(await screen.findByText("Controlled pasted context")).toBeVisible();
});
