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

const agentId = "network-architect";
const agent: Agent = { id: agentId, name: agentId, description: "", systemPrompt: "", attachedSkills: [], attachedMcpServers: [], attachedTools: [], allowedCommands: [], body: "", path: `/agents/${agentId}`, executionMode: "react-code" };
const preview = {
  request_id: "custom-change-root-service", integration_id: "example", operation_id: "updateDevices",
  name: "Example Service API", method: "PATCH", url: "https://api.example.test/v1/devices",
  query: {}, headers: { "Content-Type": "application/json" }, body: { enabled: false },
  has_body: true, summary: "Disable synthetic devices", expires_at_ms: 4102444800000,
};
const approval = (request = preview) => ({ type: "custom_integration_approval_request", request });
const baseInvoke = (command: string) => {
  if (command === "agents_list") return Promise.resolve([agent]);
  if (command === "ai_messages_by_tab_agent") return Promise.resolve([]);
  if (command === "attention_get_state") return Promise.resolve({ enabled: true, epoch: "epoch", revision: 1, notices: [], response_previews_enabled: false });
  if (command === "agent_react_code_run") return new Promise<void>(() => {});
  return Promise.resolve(null);
};
const runArgs = () => mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run").at(-1)![1];
const publications = () => mocks.invoke.mock.calls.filter(([name]) => name === "attention_publish").map(([, args]) => args.publication);
const signals = () => publications().map(publication => publication.signal);
let dispose: () => void;
async function send() {
  await screen.findByRole("option", { name: "Network Architect" });
  const previous = mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run").length;
  const input = screen.getByPlaceholderText("Ask about your terminal...");
  fireEvent.change(input, { target: { value: "Update Example Service API devices" } });
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run")).toHaveLength(previous + 1));
  return runArgs().onEvent as { onmessage: (event: unknown) => void };
}
async function open() {
  const view = render(<AgentPanel tabId="root-tab" isOpen onToggle={() => {}} />);
  const stream = await send();
  return { view, stream };
}
beforeEach(async () => {
  window.HTMLElement.prototype.scrollIntoView = vi.fn();
  mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.listen.mockResolvedValue(vi.fn());
  mocks.invoke.mockImplementation(baseInvoke);
  useAgentsStore.setState({ agents: [], activeAgentByTab: {}, pendingMentionByTab: {} });
  useChatStore.setState({ messages: {}, streaming: {}, error: {}, pendingSources: {} });
  dispose = await initializeAttention();
});
afterEach(() => dispose());

describe("issue #24 strict native Network Architect run", () => {
  it("forwards native root ownership separately without granting implicit pane context", async () => {
    await open();
    await waitFor(() => expect(publications()).toHaveLength(1));
    expect(runArgs()).toEqual({
      agentId, message: "Update Example Service API devices", history: [], streamOutput: false,
      terminalAttachment: null, onEvent: expect.any(Object), nativeRunTabId: "root-tab", runId: publications()[0].run_id,
    });
    expect(runArgs()).not.toHaveProperty("tabId");
  });
  it.each([true, false])("shows one service-attributed root approval and continues the original stream for approved=%s", async approved => {
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve"
      ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    const { stream } = await open();
    act(() => {
      stream.onmessage({ type: "custom_integration_run_started" });
      stream.onmessage(approval());
    });
    const dialog = screen.getByRole("dialog", { name: "Custom integration change requires approval" });
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(within(dialog).getByText(/Example Service API: Disable synthetic devices/)).toBeInTheDocument();
    expect(within(dialog).getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(preview, null, 2));
    await userEvent.click(within(dialog).getByRole("button", { name: approved ? "Approve exact change" : "Deny" }));
    expect(mocks.invoke).toHaveBeenCalledWith("custom_integrations_resolve", { requestId: preview.request_id, approved });
    act(() => {
      stream.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id });
      stream.onmessage({ type: "final", response: "Original root result" });
    });
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(publications().every(publication => publication.source.agent_id === agentId && publication.source.tab_id === "root-tab")).toBe(true);
    expect(new Set(publications().map(publication => publication.run_id)).size).toBe(1);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await act(async () => acknowledge());
    expect(useChatStore.getState().streaming[chatKey("root-tab", agentId)]).toBe(false);
    expect(mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run")).toHaveLength(1);
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_react_resume")).toBe(false);
  });
  it("Stop uses the native root run's original tab/run ids and suppresses its late final", async () => {
    const { stream } = await open();
    const original = runArgs();
    act(() => {
      stream.onmessage({ type: "custom_integration_run_started" });
      stream.onmessage(approval());
    });
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_chat_cancel", { tabId: "root-tab", runId: original.runId });
    expect(original.runId).toEqual(expect.any(String));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    act(() => stream.onmessage({ type: "final", response: "Obsolete root final" }));
    await waitFor(() => expect(signals()).toContain("cancelled"));
    expect(signals()).not.toContain("finished");
  });
  it("keeps a newer root gate when an old native closure arrives", async () => {
    const { stream } = await open();
    const newer = { ...preview, request_id: "custom-change-root-new" };
    act(() => {
      stream.onmessage({ type: "custom_integration_run_started" });
      stream.onmessage(approval());
      stream.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id });
      stream.onmessage(approval(newer));
      stream.onmessage({ type: "custom_integration_approval_closed", request_id: preview.request_id });
    });
    expect(screen.getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(newer, null, 2));
    expect(screen.getByRole("button", { name: "Approve exact change" })).not.toBeDisabled();
  });
  it("keeps legacy Architect unsupported without the native event, regardless of model text", async () => {
    const { stream } = await open();
    act(() => {
      stream.onmessage({ type: "token", text: "custom_integration_run_started: using strict native integration" });
      stream.onmessage(approval());
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(await screen.findByText(/Cancellation is not supported for this agent run/)).toBeInTheDocument();
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_chat_cancel")).toBe(false);
    expect(useChatStore.getState().streaming[chatKey("root-tab", agentId)]).toBe(true);
  });
});
