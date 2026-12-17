import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Agent } from "../lib/tauri";
import { useAgentsStore } from "../state/agentsStore";
import { useChatStore } from "../state/chatStore";

const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => ipc(...args),
  Channel: class { onmessage?: (event: unknown) => void; },
}));
import { AgentPanel } from "./AgentPanel";

const originalRect = HTMLElement.prototype.getBoundingClientRect;
const originalScroll = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
const agent = (id: string): Agent => ({
  id, name: id, description: "", systemPrompt: "", attachedSkills: [], attachedTools: [],
  attachedMcpServers: [], allowedCommands: [], body: "", path: "",
});

beforeEach(() => {
  useAgentsStore.setState(useAgentsStore.getInitialState(), true);
  useChatStore.setState(useChatStore.getInitialState(), true);
  ipc.mockReset();
  ipc.mockImplementation(async (command: string) => {
    if (command === "agents_list") return [agent("network-architect"), agent("custom-agent")];
    if (command === "ai_messages_by_tab_agent") return [];
    return null;
  });

  // JSDOM has no layout; emulate only the browser's scrollable list viewport.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this.getAttribute("role") === "listbox") return new DOMRect(0, 100, 300, 240);
    const list = this.closest<HTMLElement>('[role="listbox"]');
    if (list && this.getAttribute("role") === "option") {
      const index = Array.from(list.children).indexOf(this);
      return new DOMRect(0, 100 + index * 64 - list.scrollTop, 300, 64);
    }
    return originalRect.call(this);
  });
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
    configurable: true,
    writable: true,
    value: function (this: HTMLElement) {
      const list = this.closest<HTMLElement>('[role="listbox"]');
      if (!list || this.getAttribute("role") !== "option") return;
      const row = this.getBoundingClientRect();
      const viewport = list.getBoundingClientRect();
      if (row.top < viewport.top) list.scrollTop += row.top - viewport.top;
      else if (row.bottom > viewport.bottom) list.scrollTop += row.bottom - viewport.bottom;
    },
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  if (originalScroll) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", originalScroll);
  else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
});

it("keeps the highlighted command visible while navigating and wrapping without moving composer focus", async () => {
  const user = userEvent.setup();
  render(<AgentPanel tabId="scroll-tab" isOpen onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Agent" });
  const input = screen.getByRole("textbox", { name: "Agent message" });
  await user.type(input, "/");
  const list = screen.getByRole("listbox", { name: "Chat commands" });
  const options = within(list).getAllByRole("option");

  const expectVisibleSelection = () => {
    const selected = document.getElementById(input.getAttribute("aria-activedescendant")!);
    expect(selected).toHaveAttribute("aria-selected", "true");
    expect(selected!.getBoundingClientRect().top).toBeGreaterThanOrEqual(100);
    expect(selected!.getBoundingClientRect().bottom).toBeLessThanOrEqual(340);
    expect(input).toHaveFocus();
  };

  expectVisibleSelection();
  list.scrollTop = 400;
  await user.type(input, "h");
  expectVisibleSelection();
  await user.keyboard("{Backspace}");
  expectVisibleSelection();
  for (let index = 1; index < options.length; index++) {
    await user.keyboard("{ArrowDown}");
    expectVisibleSelection();
  }
  expect(list.scrollTop).toBeGreaterThan(0);
  await user.keyboard("{ArrowDown}");
  expectVisibleSelection();
  expect(list.scrollTop).toBe(0);
  await user.keyboard("{ArrowUp}");
  expectVisibleSelection();
  expect(list.scrollTop).toBeGreaterThan(0);
  expect(input).toHaveValue("/");
  expect(ipc.mock.calls.filter(([name]) => ["agent_chat_stream", "agent_react_run", "agent_react_code_run", "agent_code_exec_run"].includes(name))).toHaveLength(0);
});
