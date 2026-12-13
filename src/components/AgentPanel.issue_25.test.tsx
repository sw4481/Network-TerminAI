import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, ReactEvent } from "../lib/tauri";
import type { CustomIntegrationApprovalRequest } from "../lib/customIntegrations";
import { chatKey, useChatStore } from "../state/chatStore";
import { useAgentsStore } from "../state/agentsStore";
import { initializeAttention } from "../features/attention/attention";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ Channel: class { onmessage?: (event: unknown) => void; }, invoke: (...args: unknown[]) => mocks.invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => mocks.listen(...args) }));
import { AgentPanel } from "./AgentPanel";

const agentId = "network-architect";
const agent: Agent = { id: agentId, name: agentId, description: "", systemPrompt: "", attachedSkills: [], attachedMcpServers: [], attachedTools: [], allowedCommands: [], body: "", path: `/agents/${agentId}`, executionMode: "react-code" };
const first: CustomIntegrationApprovalRequest = {
  request_id: "custom-change-delegated-alpha", integration_id: "alpha", operation_id: "deleteDevices",
  name: "Alpha Service", method: "DELETE", url: "https://alpha.example.test/devices",
  query: {}, headers: {}, body: null, has_body: false, summary: "Remove synthetic devices", expires_at_ms: 4102444800000,
};
const second: CustomIntegrationApprovalRequest = {
  request_id: "custom-change-delegated-beta", integration_id: "beta", operation_id: "createDevices",
  name: "Beta Service", method: "POST", url: "https://beta.example.test/devices",
  query: {}, headers: { "Content-Type": "application/json" }, body: { labels: ["synthetic", null], enabled: false },
  has_body: true, summary: "Create synthetic devices", expires_at_ms: 4102444801000,
};
type Stream = { onmessage: (event: ReactEvent) => void };
const delegate = (request: CustomIntegrationApprovalRequest): ReactEvent => ({
  type: "tool_call", name: "delegate_custom_api", args: { integration_id: request.integration_id, message: request.summary }, blast_radius: "high",
});
const requestApproval = (request: CustomIntegrationApprovalRequest): ReactEvent => ({ type: "custom_integration_approval_request", request });
const closeApproval = (request: CustomIntegrationApprovalRequest): ReactEvent => ({ type: "custom_integration_approval_closed", request_id: request.request_id });
const baseInvoke = (command: string) => {
  if (command === "agents_list") return Promise.resolve([agent]);
  if (command === "ai_messages_by_tab_agent") return Promise.resolve([]);
  if (command === "attention_get_state") return Promise.resolve({ enabled: true, epoch: "epoch", revision: 1, notices: [], response_previews_enabled: false });
  if (command === "agent_react_code_run") return new Promise<void>(() => {});
  return Promise.resolve(null);
};
const runs = () => mocks.invoke.mock.calls.filter(([name]) => name === "agent_react_code_run").map(([, args]) => args);
const publications = () => mocks.invoke.mock.calls.filter(([name]) => name === "attention_publish").map(([, args]) => args.publication);
const decisions = () => mocks.invoke.mock.calls.filter(([name]) => name === "custom_integrations_resolve").map(([, args]) => args);
let dispose: () => void;
async function send(): Promise<{ stream: Stream; runId: string }> {
  await screen.findByRole("option", { name: "Network Architect" });
  const previous = runs().length;
  const input = screen.getByPlaceholderText("Ask about your terminal...");
  fireEvent.change(input, { target: { value: "Delegate these synthetic service changes" } });
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(runs()).toHaveLength(previous + 1));
  const args = runs().at(-1)!;
  return { stream: args.onEvent as Stream, runId: args.runId };
}
function expectPreview(request: CustomIntegrationApprovalRequest) {
  const dialog = screen.getByRole("dialog", { name: "Custom integration change requires approval" });
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(within(dialog).getByText(`${request.name}: ${request.summary}`)).toBeInTheDocument();
  expect(within(dialog).getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(request, null, 2));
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

describe("issue #25 delegated custom approvals (synthetic IPC)", () => {
  it("denies then approves distinct delegated services on the original root stream without a new invocation or resume", async () => {
    render(<AgentPanel tabId="root" isOpen onToggle={() => {}} />);
    const { stream, runId } = await send();
    expect(runs()[0].nativeRunTabId).toBe("root");
    expect(runs()[0]).not.toHaveProperty("tabId");
    act(() => {
      stream.onmessage({ type: "custom_integration_run_started" });
      stream.onmessage(delegate(first));
      stream.onmessage(requestApproval(first));
    });
    expectPreview(first);
    await userEvent.click(screen.getByRole("button", { name: "Deny" }));
    expect(decisions()).toEqual([{ requestId: first.request_id, approved: false }]);
    act(() => {
      stream.onmessage(closeApproval(first));
      stream.onmessage({ type: "tool_result", success: false, result: "Delegated Alpha request denied" });
      stream.onmessage(delegate(second));
      stream.onmessage(requestApproval(second));
      stream.onmessage(closeApproval(first));
    });
    expectPreview(second);
    expect(useChatStore.getState().streaming[chatKey("root", agentId)]).toBe(true);
    expect(publications().some(publication => publication.signal === "finished")).toBe(false);
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve"
      ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    expect(decisions()).toEqual([
      { requestId: first.request_id, approved: false }, { requestId: second.request_id, approved: true },
    ]);
    act(() => {
      stream.onmessage(closeApproval(second));
      stream.onmessage({ type: "tool_result", success: true, result: "Delegated Beta request completed" });
      stream.onmessage({ type: "final", response: "Root observed both delegated outcomes" });
    });
    await act(async () => acknowledge());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(publications().map(publication => publication.signal)).toEqual([
      "started", "needs_input", "resumed", "needs_input", "resumed", "finished",
    ]));
    expect(publications().every(publication => publication.run_id === runId && publication.source.tab_id === "root" && publication.source.agent_id === agentId)).toBe(true);
    expect(runs()).toHaveLength(1);
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_react_resume")).toBe(false);
    expect(useChatStore.getState().streaming[chatKey("root", agentId)]).toBe(false);
  });
  it("keeps background delegated requests and late decision acknowledgements in their captured root buckets", async () => {
    const view = render(<AgentPanel tabId="root-a" isOpen onToggle={() => {}} />);
    const a = await send();
    act(() => {
      a.stream.onmessage({ type: "custom_integration_run_started" });
      a.stream.onmessage(delegate(first)); a.stream.onmessage(requestApproval(first));
    });
    view.rerender(<AgentPanel tabId="root-b" isOpen onToggle={() => {}} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    const b = await send();
    const background = { ...first, request_id: "custom-change-background-gamma", integration_id: "gamma", name: "Gamma Service" };
    act(() => {
      b.stream.onmessage({ type: "custom_integration_run_started" });
      b.stream.onmessage(delegate(background)); b.stream.onmessage(requestApproval(background));
      a.stream.onmessage(closeApproval(first));
      a.stream.onmessage({ type: "tool_result", success: false, result: "Alpha expired" });
      a.stream.onmessage(delegate(second)); a.stream.onmessage(requestApproval(second));
    });
    expectPreview(background);
    view.rerender(<AgentPanel tabId="root-a" isOpen onToggle={() => {}} />);
    expectPreview(second);
    let acknowledge!: () => void;
    mocks.invoke.mockImplementation(command => command === "custom_integrations_resolve"
      ? new Promise<void>(resolve => { acknowledge = resolve; }) : baseInvoke(command));
    await userEvent.click(screen.getByRole("button", { name: "Deny" }));
    view.rerender(<AgentPanel tabId="root-b" isOpen onToggle={() => {}} />);
    await act(async () => acknowledge());
    act(() => {
      a.stream.onmessage(closeApproval(first));
      a.stream.onmessage(closeApproval(second));
      a.stream.onmessage({ type: "final", response: "Root A completed after child denial" });
    });
    expectPreview(background);
    expect(decisions()).toEqual([{ requestId: second.request_id, approved: false }]);
    await waitFor(() => expect(publications().filter(publication => publication.source.tab_id === "root-a").at(-1)?.signal).toBe("finished"));
    expect(publications().filter(publication => publication.source.tab_id === "root-b").map(publication => publication.signal)).toEqual(["started", "needs_input"]);
    expect(useChatStore.getState().streaming[chatKey("root-b", agentId)]).toBe(true);
    expect(runs()).toHaveLength(2);
    expect(runs().map(args => args.nativeRunTabId)).toEqual(["root-a", "root-b"]);
    expect(runs().every(args => !Object.hasOwn(args, "tabId"))).toBe(true);
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_react_resume")).toBe(false);
  });
});
