import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent } from "../lib/tauri";
import { chatKey, useChatStore } from "../state/chatStore";
import { useAgentsStore } from "../state/agentsStore";
import { initializeAttention } from "../features/attention/attention";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ Channel: class { onmessage?: (event: unknown) => void; }, invoke: (...args: unknown[]) => mocks.invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => mocks.listen(...args) }));
import { AgentPanel } from "./AgentPanel";

const agentId = "custom-integration-example";
const agent = (id: string): Agent => ({ id, name: id, description: "", systemPrompt: "", attachedSkills: [], attachedMcpServers: [], attachedTools: [], allowedCommands: [], body: "", path: `/agents/${id}` });
const preview = {
  request_id: "custom-change-opaque-a", integration_id: "example", operation_id: "updateDevices",
  name: "Example API", method: "PATCH", url: "https://api.example.test/v1/devices",
  query: {}, headers: { "Content-Type": "application/json" },
  body: { enabled: false, nested: { labels: ["alpha", null], complete: "z".repeat(5000) } },
  has_body: true, summary: "Disable synthetic devices", expires_at_ms: 4102444800000,
};
const event = (request = preview) => ({ type: "custom_integration_approval_request", request });
const baseInvoke = (command: string) => {
  if (command === "agents_list") return Promise.resolve([agent(agentId), agent("other")]);
  if (command === "ai_messages_by_tab_agent") return Promise.resolve([]);
  if (command === "attention_get_state") return Promise.resolve({ enabled: true, epoch: "epoch", revision: 1, notices: [], response_previews_enabled: false });
  if (command === "agent_react_code_run") return new Promise<void>(() => {});
  return Promise.resolve(null);
};
const channel = () => mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run").at(-1)![1].onEvent as { onmessage: (event: unknown) => void };
const signals = () => mocks.invoke.mock.calls.filter(([name]) => name === "attention_publish").map(([, args]) => args.publication.signal);
let dispose: () => void;
async function send() {
  await screen.findByRole("option", { name: "Custom Integration Example" });
  const count = mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run").length;
  const input = screen.getByPlaceholderText("Ask about your terminal...");
  fireEvent.change(input, { target: { value: "Update synthetic devices" } });
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run")).toHaveLength(count + 1));
  return channel();
}
async function open() {
  const view = render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
  const stream = await send();
  act(() => stream.onmessage(event()));
  return { view, stream };
}
beforeEach(async () => {
  window.HTMLElement.prototype.scrollIntoView = vi.fn();
  mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.listen.mockResolvedValue(vi.fn());
  mocks.invoke.mockImplementation(baseInvoke);
  useAgentsStore.setState({ agents: [], activeAgentByTab: { a: agentId, b: agentId }, pendingMentionByTab: {} });
  useChatStore.setState({ messages: {}, streaming: {}, error: {}, pendingSources: {} });
  dispose = await initializeAttention();
});
afterEach(() => dispose());

describe("issue #23 native custom integration approval", () => {
  it("renders the complete native request, focuses Deny, and explains the approval boundary without edit UI", async () => {
    await open();
    const dialog = screen.getByRole("dialog", { name: "Custom integration change requires approval" });
    expect(within(dialog).getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(preview, null, 2));
    expect(within(dialog).getByRole("button", { name: "Deny" })).toHaveFocus();
    expect(within(dialog).getByText(/deny.*new proposal/i)).toBeInTheDocument();
    expect(within(dialog).getByText(/not.*remote.*success/i)).toBeInTheDocument();
    expect(within(dialog).queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.getByText(/Awaiting approval or continuation/)).toBeInTheDocument();
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input"]));
  });
  it.each([true, false])("resolves approved=%s on the native original invocation, never a resume RPC", async approved => {
    const { stream } = await open();
    await userEvent.click(screen.getByRole("button", { name: approved ? "Approve exact change" : "Deny" }));
    expect(mocks.invoke).toHaveBeenCalledWith("custom_integrations_resolve", { requestId: preview.request_id, approved });
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_react_resume")).toBe(false);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(useChatStore.getState().streaming[chatKey("a", agentId)]).toBe(true);
    expect(signals()).not.toContain("finished");
    act(() => stream.onmessage({ type: "final", response: "Original RPC completed" }));
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run")).toHaveLength(1);
  });
  it.each(["tool_result", "final"])("accepts immediate original-stream %s before the resolve acknowledgement", async firstEvent => {
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve" ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    const { stream } = await open();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    act(() => {
      if (firstEvent === "tool_result") stream.onmessage({ type: "tool_result", success: true, result: "remote result" });
      stream.onmessage({ type: "final", response: "Immediate original final" });
    });
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await act(async () => acknowledge());
    expect(useChatStore.getState().streaming[chatKey("a", agentId)]).toBe(false);
  });
  it("retains an actionable request after a stale resolve error without inventing success", async () => {
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve" ? Promise.reject(new Error("Request stale or expired")) : baseInvoke(command));
    await open();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Request stale or expired/);
    expect(screen.getByRole("alert")).toHaveTextContent(/retry|new proposal/i);
    expect(screen.getByRole("button", { name: "Deny" })).not.toBeDisabled();
    expect(signals()).toEqual(["started", "needs_input"]);
  });
  it.each(["error", "final"])("clears the owned dialog on definitive original-stream %s", async type => {
    const { stream } = await open();
    act(() => stream.onmessage(type === "error" ? { type, message: "Native request expired" } : { type, response: "Request ended" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(useChatStore.getState().streaming[chatKey("a", agentId)]).toBe(false);
  });
  it("Stop cancels the exact original run and removes its approval", async () => {
    const { stream } = await open();
    const runId = mocks.invoke.mock.calls.find(([name]) => name === "agent_react_code_run")![1].runId;
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_chat_cancel", { tabId: "a", runId });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    act(() => stream.onmessage({ type: "final", response: "late final" }));
    await waitFor(() => expect(signals()).toContain("cancelled"));
    expect(signals()).not.toContain("finished");
  });
  it("isolates tab and agent buckets when resolution acknowledges after selection changes", async () => {
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve" ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    const { view, stream: a } = await open();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    const b = await send();
    const second = { ...preview, request_id: "custom-change-b", name: "Other request" };
    act(() => b.onmessage(event(second)));
    await act(async () => acknowledge());
    expect(screen.getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(second, null, 2));
    act(() => a.onmessage({ type: "error", message: "A ended" }));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    act(() => useAgentsStore.getState().setActiveAgent("b", "other"));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    act(() => useAgentsStore.getState().setActiveAgent("b", agentId));
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
  it("closes an expired native gate before the delayed final without an actionable grant", async () => {
    const { stream } = await open();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    act(() => stream.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByText(/Awaiting approval or continuation/)).not.toBeInTheDocument();
    expect(mocks.invoke.mock.calls.some(([name]) => name === "custom_integrations_resolve")).toBe(false);
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed"]));
    expect(useChatStore.getState().streaming[chatKey("a", agentId)]).toBe(true);
    act(() => stream.onmessage({ type: "final", response: "Expired proposal was not executed" }));
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
  });
  it("native gate closure targets its original bucket and ignores a late close for an older request", async () => {
    const { view, stream: a } = await open();
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    const b = await send();
    const second = { ...preview, request_id: "custom-change-b" };
    act(() => b.onmessage(event(second)));
    act(() => a.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id }));
    expect(screen.getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(second, null, 2));
    view.rerender(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    const third = { ...preview, request_id: "custom-change-a-new" };
    act(() => a.onmessage(event(third)));
    act(() => a.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id }));
    expect(screen.getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(third, null, 2));
    expect(screen.getByRole("button", { name: "Approve exact change" })).not.toBeDisabled();
    expect(screen.getByText(/Awaiting approval or continuation/)).toBeInTheDocument();
  });
  it("native closure during resolve cannot be resurrected by its late stale rejection", async () => {
    let reject!: (cause: Error) => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve" ? new Promise<void>((_resolve, fail) => { reject = fail; }) : baseInvoke(command));
    const { stream } = await open();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    act(() => stream.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await act(async () => reject(new Error("Expired request")));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed"]));
  });
  it("does not clear a newer request emitted during the first resolve", async () => {
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve" ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    const { stream } = await open();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    const second = { ...preview, request_id: "custom-change-second" };
    act(() => stream.onmessage(event(second)));
    await act(async () => acknowledge());
    expect(screen.getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(second, null, 2));
    expect(screen.getByRole("button", { name: "Approve exact change" })).not.toBeDisabled();
  });
});
