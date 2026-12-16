import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Agent } from "../lib/tauri";
import { focusAttentionSource } from "../features/attention/navigation";
import { useAgentsStore } from "../state/agentsStore";
import { useChatStore } from "../state/chatStore";
import { useTabs } from "../state/tabsStore";

const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => ipc(...args),
  Channel: class { onmessage?: (event: unknown) => void; },
}));
import { AgentPanel } from "./AgentPanel";

const agent = (id: string): Agent => ({
  id, name: id, description: "", systemPrompt: "", attachedSkills: [], attachedTools: [],
  attachedMcpServers: [], allowedCommands: [], body: "", path: "",
});
const runs = () => ipc.mock.calls.filter(([name]) => ["agent_chat_stream", "agent_react_run", "agent_react_code_run", "agent_code_exec_run"].includes(name));

beforeEach(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
  useAgentsStore.setState({ agents: [], activeAgentByTab: {}, pendingMentionByTab: {} });
  useChatStore.setState({ messages: {}, streaming: {}, error: {}, pendingSources: {} });
  useTabs.setState({ tabs: [{ id: "review-tab" } as never], activeTabId: "review-tab" });
  ipc.mockReset();
  ipc.mockImplementation(async (command: string) => {
    if (command === "agents_list") return [agent("network-architect"), agent("general"), agent("custom-agent")];
    if (command === "ai_messages_by_tab_agent" || command === "ai_conversations_list") return [];
    return null;
  });
});

async function openChat() {
  const user = userEvent.setup();
  render(<AgentPanel tabId="review-tab" isOpen onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Agent" });
  return { user, input: screen.getByRole("textbox", { name: "Agent message" }) };
}

it.each([
  ["ccie:prefill-agent-input", { tabId: "review-tab", agentId: "custom-agent", message: "New editor draft" }, "New editor draft"],
  ["ccie:invoke-agent", { agentId: "custom-agent", message: "New terminal draft", autoSend: false }, "New terminal draft"],
  ["ccie:ask-ai-about-selection", { selection: "New selected output" }, "Explain this terminal output:\n\n```\nNew selected output\n```"],
])("cancels a queued send when %s replaces the same conversation's draft", async (eventName, detail, expected) => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  let writes = 0;
  ipc.mockImplementation((command, args) => command === "agent_session_set" && ++writes === 1
    ? new Promise<void>(resolve => { finish = resolve; }) : fallback(command, args));
  const { input } = await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Earlier queued request", autoSend: true,
  } })));
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  act(() => window.dispatchEvent(new CustomEvent(eventName as string, { detail })));
  expect(input).toHaveValue(expected);
  await act(async () => finish());
  expect(runs()).toHaveLength(0);
  expect(input).toHaveValue(expected);
});

it("waits for the non-Canvas target history before auto-sending with its saved context", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finishBinding!: () => void;
  let finishHistory!: (rows: unknown[]) => void;
  ipc.mockImplementation((command, args) => {
    if (command === "agents_list") return Promise.resolve([agent("network-architect"), { ...agent("custom-agent"), executionMode: "react-code" }]);
    if (command === "agent_session_set") return new Promise<void>(resolve => { finishBinding = resolve; });
    if (command === "ai_messages_by_tab_agent" && args.agentId === "custom-agent") return new Promise<unknown[]>(resolve => { finishHistory = resolve; });
    return fallback(command, args);
  });
  const { input } = await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Continue from the saved evidence", autoSend: true,
  } })));
  await waitFor(() => expect(finishHistory).toBeTypeOf("function"));
  await act(async () => finishBinding());
  expect(runs()).toHaveLength(0);
  await act(async () => finishHistory([{ id: "earlier", role: "user", content: "Saved evidence", timestamp: 1 }]));
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(runs()[0][1]).toMatchObject({ message: "Continue from the saved evidence", history: [{ role: "user", content: "Saved evidence" }] });
  expect(screen.getByText("Continue from the saved evidence")).toBeInTheDocument();
  expect(screen.getByText("Saved evidence")).toBeInTheDocument();
  expect(input).toHaveValue("");
});

it("does not let an earlier hydration restore messages cleared through the UI", async () => {
  useChatStore.setState({ messages: { "review-tab::network-architect": [{ id: "visible", role: "user", content: "Evidence to clear", timestamp: 1 }] } });
  const fallback = ipc.getMockImplementation()!;
  let finishHistory!: (rows: unknown[]) => void;
  ipc.mockImplementation((command, args) => command === "ai_messages_by_tab_agent"
    ? new Promise<unknown[]>(resolve => { finishHistory = resolve; }) : fallback(command, args));
  const confirm = vi.spyOn(window, "confirm").mockReturnValue(true);
  try {
    const { user } = await openChat();
    await user.click(screen.getByRole("button", { name: /Clear/ }));
    expect(screen.queryByText("Evidence to clear")).not.toBeInTheDocument();
    await act(async () => finishHistory([{ id: "stale", role: "user", content: "Old saved evidence", timestamp: 1 }]));
    expect(screen.queryByText("Old saved evidence")).not.toBeInTheDocument();
    expect(runs()).toHaveLength(0);
  } finally { confirm.mockRestore(); }
});

it.each([
  ["/CoNtExT retained argument", "{Tab}", "/context retained argument"],
  ["/Hi retained argument", "{Enter}", "/history retained argument"],
])("prioritizes a command-name match for %s without executing or losing arguments", async (draft, key, expected) => {
  const { user, input } = await openChat();
  await user.type(input, draft);
  await user.keyboard(key);
  expect(input).toHaveValue(expected);
  expect(runs()).toHaveLength(0);
  expect(input).toHaveFocus();
  if (expected.startsWith("/context")) {
    await user.keyboard("{Enter}");
    expect(screen.getByRole("alert")).toHaveTextContent("Not available yet");
    expect(input).toHaveValue(expected);
    expect(runs()).toHaveLength(0);
  }
});

it("allows sending after attention confirms the same agent as a superseded pending picker selection", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  let writes = 0;
  ipc.mockImplementation((command, args) => command === "agent_session_set" && ++writes === 1
    ? new Promise<void>(resolve => { finish = resolve; }) : fallback(command, args));
  const focused = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  try {
    const { user, input } = await openChat();
    await user.selectOptions(screen.getByRole("combobox"), "custom-agent");
    await waitFor(() => expect(finish).toBeTypeOf("function"));
    let navigation!: Promise<boolean>;
    act(() => { navigation = focusAttentionSource({ notice_id: "same-agent", source: {
      kind: "agent_panel", tab_id: "review-tab", agent_id: "custom-agent",
    } }, () => {}); });
    await act(async () => { finish(); await navigation; });
    expect(screen.getByRole("combobox")).toHaveValue("custom-agent");
    await user.type(input, "Request after confirmed selection");
    await user.keyboard("{Enter}");
    expect(runs()).toHaveLength(1);
    expect(runs()[0][1]).toMatchObject({ message: "Request after confirmed selection" });
  } finally { focused.mockRestore(); }
});
