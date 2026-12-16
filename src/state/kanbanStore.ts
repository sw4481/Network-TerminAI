import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type KanbanTask = {
  id: string;
  title: string;
  details: string;
  paneContext: string | null;
  completionMode: "autonomous" | "human_review";
  status: "ready" | "running" | "blocked" | "review" | "done" | "cancelled";
  assignedAgent: string | null;
  result: string | null;
  createdAt: number;
  updatedAt: number;
};

export type KanbanActivity = {
  id: string;
  taskId: string;
  runId: string | null;
  kind: string;
  message: string;
  metadata: Record<string, unknown>;
  createdAt: number;
};

export type KanbanTaskDetail = {
  task: KanbanTask;
  runs: { id: string; attempt: number; status: string; startedAt: number; finishedAt: number | null; error: string | null }[];
  activity: KanbanActivity[];
  history?: KanbanActivity[];
};

export type KanbanTransition = {
  id: string;
  target: "ready" | "running" | "cancelled" | "done" | "delete";
  expectedStatus: KanbanTask["status"];
  expectedRunId: string | null;
  feedback?: string;
  resumeWithoutFeedback?: boolean;
  confirmStop?: boolean;
};

type Store = {
  tasks: KanbanTask[];
  selected: KanbanTaskDetail | null;
  refreshError: string | null;
  load: () => Promise<void>;
  inspect: (id: string) => Promise<KanbanTaskDetail | null>;
  create: (title: string, details: string, completionMode: KanbanTask["completionMode"], paneContext?: string) => Promise<void>;
  transition: (input: KanbanTransition) => Promise<void>;
  subscribe: () => Promise<() => void>;
};

export const useKanbanStore = create<Store>((set, get) => {
  let listRequest = 0;
  let detailRequest = 0;
  const deleted = new Set<string>();
  const pending = new Set<string>();
  return {
    tasks: [],
    selected: null,
    refreshError: null,
    load: async () => {
      const request = ++listRequest;
      try {
        const tasks = await invoke<KanbanTask[]>("kanban_list");
        if (request === listRequest) set({ tasks: tasks.filter(task => !deleted.has(task.id)), refreshError: null });
      } catch (error) {
        if (request === listRequest) set({ refreshError: `Could not refresh board: ${String(error)}` });
        throw error;
      }
    },
    inspect: async (id) => {
      if (deleted.has(id)) return null;
      const request = ++detailRequest;
      try {
        const detail = await invoke<KanbanTaskDetail>("kanban_get", { id });
        if (deleted.has(id) || request !== detailRequest) return null;
        set({ selected: detail, refreshError: null });
        return detail;
      } catch (error) {
        if (!deleted.has(id) && request === detailRequest) set({ refreshError: `Could not refresh task: ${String(error)}` });
        throw error;
      }
    },
    create: async (title, details, completionMode, paneContext) => {
      await invoke("kanban_create", { input: { title, details, completionMode, paneContext: paneContext || null } });
      // A successful mutation must not become a retryable failure when refresh fails.
      await get().load().catch(() => {});
    },
    transition: async (input) => {
      if (pending.has(input.id)) throw new Error("An action is already pending for this task.");
      if (deleted.has(input.id)) throw new Error("This task has been deleted.");
      pending.add(input.id);
      try {
        await invoke("kanban_transition", { input });
        if (input.target === "delete") {
          deleted.add(input.id);
          ++listRequest;
          set(state => ({ tasks: state.tasks.filter(task => task.id !== input.id), selected: state.selected?.task.id === input.id ? null : state.selected }));
        }
        try {
          await get().load();
          if (input.target !== "delete" && get().selected?.task.id === input.id) await get().inspect(input.id);
        } catch { /* Refresh errors stay visible without retrying a successful mutation. */ }
      } finally {
        pending.delete(input.id);
      }
    },
    subscribe: async () => listen("kanban://task_activity", async (event: { payload: { taskId?: string } }) => {
      try {
        await get().load();
        if (event.payload.taskId && get().selected?.task.id === event.payload.taskId) await get().inspect(event.payload.taskId);
      } catch { /* load/inspect expose refresh errors in the board. */ }
    }),
  };
});
