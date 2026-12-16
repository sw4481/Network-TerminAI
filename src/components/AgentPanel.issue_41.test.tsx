import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Agent } from "../lib/tauri";
import { useAgentsStore } from "../state/agentsStore";
import { useChatStore } from "../state/chatStore";
import { useTabs } from "../state/tabsStore";
import { focusAttentionSource } from "../features/attention/navigation";
import { Settings } from "../windows/Settings";
import { useState } from "react";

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
  ipc.mockReset();
  ipc.mockImplementation(async (command: string) => {
    if (command === "agents_list") return [agent("network-architect"), agent("general"), { ...agent("custom-agent"), executionMode: "react-code" }];
    if (command === "ai_messages_by_tab_agent" || command === "ai_conversations_list") return [];
    return null;
  });
});

async function openChat(canvasMode = false) {
  const user = userEvent.setup();
  render(<AgentPanel tabId="slash-tab" isOpen canvasMode={canvasMode} onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Agent" });
  return { user, input: screen.getByRole("textbox") };
}

it("discovers descriptions, completes with Tab without sending, and opens help only on explicit submission", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/hel");
  const menu = screen.getByRole("listbox", { name: "Chat commands" });
  expect(within(menu).getByRole("option", { name: /\/help.*Native.*descriptions/i })).toBeInTheDocument();
  await user.keyboard("{Tab}");
  expect(input).toHaveValue("/help ");
  expect(input).toHaveFocus();
  expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  expect(runs()).toHaveLength(0);
  await user.keyboard("{Enter}");
  expect(screen.getByRole("region", { name: "Command help" })).toHaveTextContent("/terminal <request>");
  expect(screen.getByRole("region", { name: "Command help" })).toHaveTextContent("/agent Network Architect");
  expect(screen.getByRole("region", { name: "Command help" })).toHaveTextContent("Not available yet");
  expect(runs()).toHaveLength(0);
});

it("preserves arguments on Enter completion, navigates arrows, and switches through the normal tab binding only on later Send", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/ag custom-agent");
  await user.keyboard("{Enter}");
  expect(input).toHaveValue("/agent custom-agent");
  expect(runs()).toHaveLength(0);
  expect(screen.getByRole("combobox")).toHaveValue("network-architect");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByRole("combobox")).toHaveValue("custom-agent");
  expect(ipc).toHaveBeenCalledWith("agent_session_set", { tabId: "slash-tab", agentId: "custom-agent" });
  expect(runs()).toHaveLength(0);
  await user.clear(input);
  await user.type(input, "ordinary request");
  await user.keyboard("{Enter}");
  expect(runs()).toHaveLength(1);
  expect(runs()[0][1]).toMatchObject({ agentId: "custom-agent", message: "ordinary request" });
});

it.each(["/histroy", "/clear", "/stop", "/model", "/terminal"])("does not send invalid, unavailable or incomplete %s; retains the draft and offers literal text", async text => {
  const { user, input } = await openChat();
  await user.type(input, text);
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(input).toHaveValue(text);
  expect(screen.getByRole("alert")).toHaveTextContent(/Unknown command|Not available yet|requires a request/i);
  expect(runs()).toHaveLength(0);
  expect(screen.getByRole("button", { name: "Send as text" })).toBeInTheDocument();
});

it("opens the normal picker and read-only history without model calls, and reports unknown names and Canvas locks", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/agent");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByLabelText("Active agent for this tab")).toHaveFocus();
  await user.clear(input);
  await user.type(input, "/agent absent");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Unknown agent");
  expect(screen.getByLabelText("Active agent for this tab")).toHaveValue("network-architect");
  await user.clear(input);
  await user.type(input, "/history");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByText("Chat History")).toBeInTheDocument();
  expect(runs()).toHaveLength(0);
});

it("opens the real Custom Integrations form, retains chat and unsaved builder work across closing and reopening, and never generates", async () => {
  ipc.mockImplementation(async (command: string) => {
    if (command === "agents_list") return [agent("network-architect"), agent("custom-agent")];
    if (["custom_integrations_list", "vault_list_envelopes", "ai_messages_by_tab_agent"].includes(command)) return [];
    return null;
  });
  function Harness() {
    const [open, setOpen] = useState(false);
    return <><AgentPanel tabId="slash-tab" isOpen onToggle={() => {}} />
      <Settings isOpen={open} onOpen={() => setOpen(true)} onClose={() => setOpen(false)} /></>;
  }
  const user = userEvent.setup();
  render(<Harness />);
  await screen.findByRole("option", { name: "Custom Agent" });
  const input = screen.getByRole("textbox", { name: "Agent message" });
  await user.type(input, "/builder");
  await user.click(screen.getByRole("button", { name: "Send" }));
  const documentation = await screen.findByLabelText("Paste documentation");
  await user.type(documentation, "UNSAVED BUILDER INPUT");
  expect(input).toHaveValue("/builder");
  await user.click(screen.getByRole("button", { name: "Close settings" }));
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByLabelText("Paste documentation")).toHaveValue("UNSAVED BUILDER INPUT");
  expect(runs()).toHaveLength(0);
  expect(ipc.mock.calls.filter(([name]) => /custom_integrations_(build|builder_start|save|configure|test|activate|execute)/.test(name))).toHaveLength(0);
});

it("interprets programmatic submissions once with the newly selected agent, never reinterpreting attached slash text", async () => {
  await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Explain this", selection: "/builder", autoSend: true,
  } })));
  await waitFor(() => expect(runs()).toHaveLength(1));
  expect(await screen.findByText(/Explain this/)).toBeInTheDocument();
  expect(runs()[0][1]).toMatchObject({ agentId: "custom-agent", message: "Explain this\n\nContext:\n```\n/builder\n```" });
});

it("keeps completion dismissed while adding arguments so the next Enter executes once", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/ag");
  await user.keyboard("{Tab}");
  await user.type(input, "custom-agent");
  expect(screen.queryByRole("listbox", { name: "Chat commands" })).not.toBeInTheDocument();
  await user.keyboard("{Enter}");
  expect(screen.getByRole("combobox")).toHaveValue("custom-agent");
  expect(runs()).toHaveLength(0);
});

it("waits for the normal native tab binding before an auto-send can dispatch", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  ipc.mockImplementation((command, args) => command === "agent_session_set" ? new Promise<void>(resolve => { finish = resolve; }) : fallback(command, args));
  await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Wait for binding", autoSend: true,
  } })));
  expect(screen.getByRole("combobox")).toHaveValue("custom-agent");
  expect(runs()).toHaveLength(0);
  await waitFor(() => expect(ipc).toHaveBeenCalledWith("agent_session_set", { tabId: "slash-tab", agentId: "custom-agent" }));
  await act(async () => finish());
  expect(runs()).toHaveLength(1);
});

it("supports arrows, Escape, description filtering and mouse completion without losing text", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/");
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowUp}");
  expect(input).toHaveAttribute("aria-activedescendant", expect.stringContaining("-agent"));
  await user.keyboard("{Escape}");
  expect(input).toHaveValue("/");
  expect(screen.queryByRole("listbox", { name: "Chat commands" })).not.toBeInTheDocument();
  await user.clear(input);
  await user.type(input, "/saved keep this text");
  await user.click(screen.getByRole("option", { name: /\/history/ }));
  expect(input).toHaveValue("/history keep this text");
  expect(input).toHaveFocus();
  expect(runs()).toHaveLength(0);
});

it("preserves IME composition and normal Shift+Enter before a single ordinary send", async () => {
  const { user, input } = await openChat();
  await user.type(input, "normal message");
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  fireEvent.keyDown(input, { key: "Enter", keyCode: 229 });
  expect(runs()).toHaveLength(0);
  await user.keyboard("{Shift>}{Enter}{/Shift}second line");
  expect(input).toHaveValue("normal message\nsecond line");
  expect(runs()).toHaveLength(0);
  await user.keyboard("{Enter}");
  expect(runs()).toHaveLength(1);
  expect(runs()[0][1]).toMatchObject({ message: "normal message\nsecond line" });
});

it.each(["/Users/example/config.txt", "/api/v1/devices", "/terminal/status", "Explain /history"])("sends literal technical text %s normally", async text => {
  const { user, input } = await openChat();
  await user.type(input, text);
  expect(screen.queryByRole("listbox", { name: "Chat commands" })).not.toBeInTheDocument();
  await user.keyboard("{Enter}");
  expect(runs()).toHaveLength(1);
  expect(runs()[0][1]).toMatchObject({ message: text });
});

it("sends ambiguous /terminal literally only with Send as text, without attaching a terminal", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/terminal");
  await user.click(screen.getByRole("button", { name: "Send" }));
  await user.click(screen.getByRole("button", { name: "Send as text" }));
  expect(runs()).toHaveLength(1);
  expect(runs()[0][1]).toMatchObject({ message: "/terminal" });
});

it("explains Canvas's locked Architect and retains the requested agent draft", async () => {
  const { user, input } = await openChat(true);
  await user.type(input, "/agent custom-agent");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Canvas is locked to Network Architect");
  expect(screen.getByRole("combobox")).toHaveValue("network-architect");
  expect(input).toHaveValue("/agent custom-agent");
  expect(runs()).toHaveLength(0);
});

it("keeps case-insensitive terminal attachment validation and rejects it for other agents", async () => {
  const { user, input } = await openChat();
  await user.type(input, "/TeRmInAl check status");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByText(/Attach Terminal requires a focused terminal pane/)).toBeInTheDocument();
  expect(runs()).toHaveLength(0);
  await user.selectOptions(screen.getByRole("combobox"), "custom-agent");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Terminal attachment is available only to Network Architect");
  expect(runs()).toHaveLength(0);
});

it("does not release another tab's auto-send when an older binding completes", async () => {
  const fallback = ipc.getMockImplementation()!;
  const finish: (() => void)[] = [];
  ipc.mockImplementation((command, args) => command === "agent_session_set" ? new Promise<void>(resolve => { finish.push(resolve); }) : fallback(command, args));
  const view = render(<AgentPanel tabId="tab-a" isOpen onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Agent" });
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "First tab", autoSend: true,
  } })));
  await waitFor(() => expect(finish).toHaveLength(1));
  view.rerender(<AgentPanel tabId="tab-b" isOpen onToggle={() => {}} />);
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Second tab", autoSend: true,
  } })));
  await act(async () => finish[0]());
  await waitFor(() => expect(finish).toHaveLength(2));
  expect(runs()).toHaveLength(0);
  await act(async () => finish[1]());
  expect(runs()).toHaveLength(1);
  expect(runs()[0][1]).toMatchObject({ message: "Second tab", agentId: "custom-agent" });
});

it("keeps native dispatch aligned with attention selection after a delayed picker binding", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  let nativeAgent = "network-architect";
  const dispatched: string[] = [];
  ipc.mockImplementation(async (command, args) => {
    if (command === "agent_session_set") {
      if (args.agentId === "custom-agent") await new Promise<void>(resolve => { finish = resolve; });
      nativeAgent = args.agentId;
      return;
    }
    if (command === "agent_chat_stream") dispatched.push(nativeAgent);
    return fallback(command, args);
  });
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  useTabs.setState({ tabs: [{ id: "slash-tab" } as never], activeTabId: "slash-tab" });
  try {
    const { user, input } = await openChat();
    await user.type(input, "/agent custom-agent");
    await user.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(finish).toBeTypeOf("function"));
    let navigation!: Promise<boolean>;
    await act(async () => {
      navigation = focusAttentionSource({ notice_id: "slash-notice", source: {
        kind: "agent_panel", tab_id: "slash-tab", agent_id: "general",
      } }, () => {});
      // Release the earlier native write after the later selection has begun.
      await Promise.resolve(); await Promise.resolve(); await Promise.resolve();
    });
    await act(async () => { finish(); });
    await act(async () => { await navigation; });
    expect(screen.getByRole("combobox")).toHaveValue("general");
    await user.clear(input);
    await user.type(input, "ordinary request after attention");
    await user.keyboard("{Enter}");
    expect(dispatched).toEqual(["general"]);
  } finally { focus.mockRestore(); }
});

it("preserves a newer draft by cancelling an auto-send whose binding is still pending", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  ipc.mockImplementation((command, args) => command === "agent_session_set" ? new Promise<void>(resolve => { finish = resolve; }) : fallback(command, args));
  const { user, input } = await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Earlier queued request", autoSend: true,
  } })));
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  await user.clear(input);
  await user.type(input, "My newer draft");
  await act(async () => finish());
  expect(input).toHaveValue("My newer draft");
  expect(runs()).toHaveLength(0);
});

it("reports cancellation and keeps the queued draft when switching tabs before binding finishes", async () => {
  const fallback = ipc.getMockImplementation()!;
  let finish!: () => void;
  ipc.mockImplementation((command, args) => command === "agent_session_set" ? new Promise<void>(resolve => { finish = resolve; }) : fallback(command, args));
  const view = render(<AgentPanel tabId="tab-a" isOpen onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Agent" });
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "Unsent originating draft", autoSend: true,
  } })));
  await waitFor(() => expect(finish).toBeTypeOf("function"));
  view.rerender(<AgentPanel tabId="tab-b" isOpen onToggle={() => {}} />);
  await act(async () => finish());
  expect(screen.getByRole("alert")).toHaveTextContent(/cancelled.*conversation changed.*nothing sent/i);
  expect(screen.getByRole("textbox", { name: "Agent message" })).toHaveValue("Unsent originating draft");
  expect(runs()).toHaveLength(0);
});

it("does not auto-send through an unconfirmed default binding before the agent catalogue loads", async () => {
  const fallback = ipc.getMockImplementation()!;
  let loadAgents!: (value: Agent[]) => void;
  let loadBinding!: (value: null) => void;
  ipc.mockImplementation((command, args) => command === "agents_list"
    ? new Promise<Agent[]>(resolve => { loadAgents = resolve; })
    : command === "agent_session_get" ? new Promise<null>(resolve => { loadBinding = resolve; }) : fallback(command, args));
  render(<AgentPanel tabId="slash-tab" isOpen onToggle={() => {}} />);
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "network-architect", message: "Early default request", autoSend: true,
  } })));
  expect(await screen.findByRole("alert")).toHaveTextContent("Unknown agent");
  expect(runs()).toHaveLength(0);
  await act(async () => { loadAgents([agent("network-architect")]); loadBinding(null); });
  expect(runs()).toHaveLength(0);
  expect(screen.getByRole("textbox", { name: "Agent message" })).toHaveValue("Early default request");
});

it("moves keyboard focus into builder Settings and restores the composer on close", async () => {
  function Harness() {
    const [open, setOpen] = useState(false);
    return <><AgentPanel tabId="slash-tab" isOpen onToggle={() => {}} />
      <Settings isOpen={open} onOpen={() => setOpen(true)} onClose={() => setOpen(false)} /></>;
  }
  const user = userEvent.setup();
  render(<Harness />);
  await screen.findByRole("option", { name: "Custom Agent" });
  const input = screen.getByRole("textbox", { name: "Agent message" });
  await user.type(input, "/builder");
  await user.keyboard("{Escape}{Enter}");
  expect(await screen.findByRole("dialog", { name: "Settings" })).toContainElement(document.activeElement as HTMLElement);
  await user.click(screen.getByRole("button", { name: "Close settings" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Settings" })).not.toBeInTheDocument());
  expect(input).toHaveFocus();
  expect(input).toHaveValue("/builder");
  expect(runs()).toHaveLength(0);
});

it("keeps sends blocked when a queued picker binding is superseded before it writes", async () => {
  const fallback = ipc.getMockImplementation()!;
  const finish: (() => void)[] = [];
  ipc.mockImplementation(async (command, args) => {
    if (command === "agent_session_set") return new Promise<void>(resolve => { finish.push(resolve); });
    return fallback(command, args);
  });
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
  useTabs.setState({ tabs: [{ id: "slash-tab" } as never], activeTabId: "slash-tab" });
  const { user, input } = await openChat();
  const navigate = (agentId: string) => focusAttentionSource({ notice_id: agentId, source: {
    kind: "agent_panel", tab_id: "slash-tab", agent_id: agentId,
  } }, () => {});
  let earlier!: Promise<boolean>;
  let later!: Promise<boolean>;
  try {
    act(() => { earlier = navigate("custom-agent"); });
    await waitFor(() => expect(finish).toHaveLength(1));
    await user.selectOptions(screen.getByRole("combobox"), "general");
    act(() => { later = navigate("network-architect"); });
    await act(async () => finish[0]());
    await waitFor(() => expect(finish).toHaveLength(2));
    expect(screen.getByRole("combobox")).toHaveValue("general");
    await user.type(input, "Do not send under the unbound picker");
    await user.keyboard("{Enter}");
    expect(runs()).toHaveLength(0);
    expect(input).toHaveValue("Do not send under the unbound picker");
    await act(async () => { finish[1](); await later; });
    expect(screen.getByRole("combobox")).toHaveValue("network-architect");
    await user.click(input);
    await user.keyboard("{Enter}");
    expect(runs()).toHaveLength(1);
  } finally {
    await act(async () => { finish[1]?.(); await earlier; await later; });
    focus.mockRestore();
  }
});

it("blocks unknown programmatic commands instead of sending them to the agent", async () => {
  await openChat();
  act(() => window.dispatchEvent(new CustomEvent("ccie:invoke-agent", { detail: {
    agentId: "custom-agent", message: "/histroy", autoSend: true,
  } })));
  expect(await screen.findByRole("alert")).toHaveTextContent("Unknown command");
  expect(screen.getByRole("textbox", { name: "Agent message" })).toHaveValue("/histroy");
  expect(runs()).toHaveLength(0);
});
