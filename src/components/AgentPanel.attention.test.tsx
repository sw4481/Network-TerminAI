import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Agent, ReactEvent } from "../lib/tauri";
import { chatKey, useChatStore } from "../state/chatStore";
import { useAgentsStore } from "../state/agentsStore";
import { initializeAttention } from "../features/attention/attention";
import { beginAttentionSelection } from "../features/attention/navigation";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ Channel: class { onmessage?: (event: unknown) => void; }, invoke: (...args: unknown[]) => mocks.invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => mocks.listen(...args) }));
import { AgentPanel } from "./AgentPanel";
let dispose: () => void;
let previewOptIn = false;
let failResume = false;
let failCancel = false;
let mode: string | undefined = "react-code";
const makeAgent = (id: string) => ({ id, name: id, description: "", systemPrompt: "", attachedSkills: [], attachedMcpServers: [], attachedTools: mode === "react" ? [{ id: "tool", catalog: "catalog", defaultBlastRadiusAllowed: "low", vaultEntry: "" }] : [], allowedCommands: [], body: "", path: `/agents/${id}`, executionMode: mode }) as Agent;
const baseInvoke = (command: string) => {
  if (command === "attention_get_state") return Promise.resolve({ enabled: true, epoch: "epoch", revision: 1, notices: [], response_previews_enabled: previewOptIn });
  if (command === "attention_source_sequence") return Promise.resolve(null);
  if (command === "agents_list") return Promise.resolve([makeAgent("network-architect"), makeAgent("other")]);
  if (command === "ai_messages_by_tab_agent") return Promise.resolve([]);
  if (["agent_react_code_run", "agent_react_run", "agent_code_exec_run", "agent_chat_stream", "agent_react_resume"].includes(command)) {
    if (command === "agent_react_resume" && failResume) return Promise.reject(new Error("Resume unavailable"));
    return new Promise<void>(() => {});
  }
  if (["agent_chat_cancel", "agent_terminal_cancel", "agent_terminal_approve_fix", "agent_approve_tool"].includes(command) && failCancel) return Promise.reject(new Error("Decision unavailable"));
  return Promise.resolve(null);
};
const publications = () => mocks.invoke.mock.calls.filter(([command]) => command === "attention_publish").map(([, args]) => args.publication);
const signals = () => publications().map(p => p.signal);
const channel = (command = "agent_react_code_run") => {
  const calls = mocks.invoke.mock.calls.filter(([name]) => name === command);
  return calls[calls.length - 1][1].onEvent as { onmessage: (event: unknown) => void };
};
async function send(text = "PRIVATE user request") {
  const input = screen.getByPlaceholderText("Ask about your terminal...");
  fireEvent.change(input, { target: { value: text } });
  await waitFor(() => expect(screen.getByRole("button", { name: "Send" })).not.toBeDisabled());
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(mocks.invoke.mock.calls.some(([name]) => name === (mode === "code" ? "agent_code_exec_run" : mode === "react" ? "agent_react_run" : mode ? "agent_react_code_run" : "agent_chat_stream"))).toBe(true));
}
const workflow: ReactEvent = { type: "iac_approval_request", thread_id: "thread", tool: "cisco_workflows_apply", command: "POST /private", working_dir: "PRIVATE path", classification: { tier: "high", target_org_id: "organization", params: { method: "POST", path: "/private" } } };
const zabbix: ReactEvent = { ...workflow, tool: "zabbix", command: "host.update" };
const iac: ReactEvent = { ...workflow, tool: "terraform", command: "terraform apply", classification: { tier: "low" } };
const terminal: ReactEvent = { type: "terminal_fix_approval_request", thread_id: "terminal-thread", preview: {
  lease_id: "lease-a", digest: "digest", summary: "PRIVATE fix", commands: ["description test"], verification_commands: ["show version"], rollback_commands: [], highest_tier: "high", per_command_tiers: [], target: { backendPtyId: "pty-a", terminalId: "terminal-a", source: "saved_ssh", displayName: "Synthetic switch" },
} };
beforeEach(async () => {
  window.HTMLElement.prototype.scrollIntoView = vi.fn();
  mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.listen.mockResolvedValue(vi.fn());
  previewOptIn = false; failResume = false; failCancel = false; mode = "react-code";
  mocks.invoke.mockImplementation(baseInvoke);
  useAgentsStore.setState({ agents: [], activeAgentByTab: {}, pendingMentionByTab: {} });
  useChatStore.setState({ messages: {}, streaming: {}, error: {}, pendingSources: {} });
  dispose = await initializeAttention();
});
afterEach(() => { dispose(); });
describe("AgentPanel attention ownership and explicit transitions", () => {
  it.each(["react-code", "code", "react", undefined])("forwards the actual completed %s answer only after preview opt-in without a second model request", async execution => {
    dispose(); previewOptIn = true; dispose = await initializeAttention(); mode = execution;
    render(<AgentPanel tabId="preview" isOpen onToggle={() => {}} />); await send("Synthetic user request");
    const command = execution === "code" ? "agent_code_exec_run" : execution === "react" ? "agent_react_run" : execution ? "agent_react_code_run" : "agent_chat_stream";
    act(() => {
      if (execution === undefined) {
        channel(command).onmessage({ type: "token", text: "Synthetic accumulated " });
        channel(command).onmessage({ type: "token", text: "final answer" });
        channel(command).onmessage({ type: "done" });
      } else channel(command).onmessage({ type: "final", response: "Synthetic exact final answer" });
    });
    await waitFor(() => expect(signals()).toEqual(["started", "finished"]));
    const publications = mocks.invoke.mock.calls.filter(([name]) => name === "attention_publish");
    expect(publications[1][1].responsePreview).toBe(execution === undefined ? "Synthetic accumulated final answer" : "Synthetic exact final answer");
    expect(publications[0][1]).not.toHaveProperty("responsePreview");
    expect(mocks.invoke.mock.calls.filter(([name]) => name === command)).toHaveLength(1);
  });
  it.each(["manual", "navigation", "invoke", "prefill"])("delayed saved binding cannot overwrite explicit %s agent selection", async selection => {
    let resolveBinding!: (row: { agentId: string }) => void;
    mocks.invoke.mockImplementation(command => command === "agent_session_get" ? new Promise(resolve => { resolveBinding = resolve; }) : baseInvoke(command));
    const view = render(<AgentPanel tabId="selection-tab" isOpen onToggle={() => {}} />);
    await screen.findByRole("option", { name: "Other" });
    if (selection === "manual") await userEvent.selectOptions(screen.getByRole("combobox", { name: "Active agent for this tab" }), "other");
    else if (selection === "navigation") act(() => { beginAttentionSelection("selection-tab"); useAgentsStore.getState().setActiveAgent("selection-tab", "other"); });
    else act(() => window.dispatchEvent(new CustomEvent(selection === "invoke" ? "ccie:invoke-agent" : "ccie:prefill-agent-input", {
      detail: { tabId: "selection-tab", agentId: "other", message: "Explicit source selection", autoSend: false },
    })));
    await act(async () => { resolveBinding({ agentId: "network-architect" }); await Promise.resolve(); });
    expect(useAgentsStore.getState().activeAgentByTab["selection-tab"]).toBe("other");
    expect(screen.getByRole("combobox", { name: "Active agent for this tab" })).toHaveValue("other");
    const target = view.container.querySelector<HTMLElement>('[data-attention-bucket="selection-tab::other"]');
    expect(target).not.toBeNull(); expect(target).toHaveAttribute("tabindex", "-1");
    act(() => target!.focus()); expect(target).toHaveFocus();
    if (selection !== "navigation") expect(mocks.invoke).toHaveBeenCalledWith("agent_session_set", { tabId: "selection-tab", agentId: "other" });
    view.rerender(<AgentPanel tabId="selection-tab" isOpen={false} onToggle={() => {}} />);
    expect(view.container.querySelector("[data-attention-bucket]")).toBeNull();
  });
  it.each([
    ["workflows", workflow, "Approve exact change"], ["zabbix", zabbix, "Approve exact change"],
    ["iac", iac, "Proceed with apply"], ["terminal fix", terminal, "Approve exact batch"],
  ])("publishes %s input then real resume before final while resume IPC is pending", async (_family, event, button) => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    act(() => channel().onmessage(event)); await waitFor(() => expect(signals()).toEqual(["started", "needs_input"]));
    await userEvent.click(screen.getByRole("button", { name: button as string }));
    await waitFor(() => expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_react_resume")).toBe(true));
    expect(signals()).toEqual(["started", "needs_input"]);
    act(() => { channel("agent_react_resume").onmessage({ type: "final", response: "PRIVATE answer" }); channel("agent_react_resume").onmessage({ type: "final", response: "duplicate" }); });
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(publications()[1].incident_id).toBe(publications()[2].incident_id);
    expect(JSON.stringify(publications())).not.toContain("PRIVATE");
    expect(new Set(publications().map(p => p.run_id)).size).toBe(1);
  });
  it.each([["workflows", workflow, "Approve exact change"], ["zabbix", zabbix, "Approve exact change"], ["iac", iac, "Proceed with apply"], ["terminal fix", terminal, "Approve exact batch"]])("failed %s decision retains its modal and actionable input", async (_family, event, button) => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); act(() => channel().onmessage(event));
    failResume = true; await userEvent.click(screen.getByRole("button", { name: button as string }));
    expect(await screen.findByRole("button", { name: button as string })).toBeInTheDocument();
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input"]));
  });
  it("keeps two paused buckets and renders only the selected bucket's modal", async () => {
    const view = render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const a = channel(); act(() => a.onmessage(workflow));
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument(); await send(); const b = channel(); act(() => b.onmessage(zabbix));
    expect(screen.getByText("Zabbix change requires approval")).toBeInTheDocument();
    view.rerender(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
    expect(screen.queryByText("Zabbix change requires approval")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    const resume = channel("agent_react_resume");
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    act(() => { a.onmessage({ type: "error", message: "obsolete invocation" }); resume.onmessage({ type: "final", response: "a finished" }); });
    await waitFor(() => expect(publications().some(p => p.signal === "finished" && p.source.tab_id === "a")).toBe(true));
    expect(screen.getByText("Zabbix change requires approval")).toBeInTheDocument();
    expect(publications().filter(p => p.source.tab_id === "b").map(p => p.signal)).toEqual(["started", "needs_input"]);
  });
  it("retains two requests in the same approval family across tabs", async () => {
    const view = render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    act(() => channel().onmessage({ ...workflow, thread_id: "thread-a" }));
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />); await send();
    act(() => channel().onmessage({ ...workflow, thread_id: "thread-b" }));
    view.rerender(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_react_resume", expect.objectContaining({ threadId: "thread-a" }));
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_react_resume", expect.objectContaining({ threadId: "thread-b" }));
  });
  it("failed optional attention publication does not abort or lose the agent answer", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    mocks.invoke.mockImplementation(command => command === "attention_publish" ? Promise.reject(new Error("private transport detail")) : baseInvoke(command));
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    act(() => channel().onmessage({ type: "final", response: "Primary answer survives" }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("save_ai_message", expect.objectContaining({ content: "Primary answer survives" })));
    expect(useChatStore.getState().error[chatKey("a", "network-architect")]).toBeNull();
    expect(console.warn).toHaveBeenCalledWith("Attention publication unavailable");
    vi.restoreAllMocks();
  });
  it.each([false, true])("explicit terminal engine error consumes a resumed checkpoint; rejection first=%s", async rejectionFirst => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    act(() => { channel().onmessage({ type: "continuation_available", thread_id: "checkpoint", reason: "step_limit" }); channel().onmessage({ type: "error", message: "limit" }); });
    let reject!: (error: Error) => void;
    mocks.invoke.mockImplementation(command => command === "agent_react_resume" ? new Promise<void>((_resolve, fail) => { reject = fail; }) : baseInvoke(command));
    await userEvent.click(screen.getByRole("button", { name: "Continue from last step" }));
    const resumed = channel("agent_react_resume");
    if (rejectionFirst) await act(async () => { reject(new Error("transport")); await Promise.resolve(); });
    act(() => resumed.onmessage({ type: "error", message: "engine terminal failure" }));
    if (!rejectionFirst) await act(async () => { reject(new Error("transport")); await Promise.resolve(); });
    act(() => resumed.onmessage({ type: "final", response: "obsolete" }));
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "failed"]));
    expect(screen.queryByRole("button", { name: "Continue from last step" })).not.toBeInTheDocument();
  });
  it.each([false, true])("typed transport error retains resumable approval; rejection first=%s", async rejectionFirst => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); act(() => channel().onmessage(workflow));
    let reject!: (error: Error) => void;
    mocks.invoke.mockImplementation(command => command === "agent_react_resume" ? new Promise<void>((_resolve, fail) => { reject = fail; }) : baseInvoke(command));
    await userEvent.click(screen.getByRole("button", { name: "Approve exact change" }));
    const resumed = channel("agent_react_resume");
    if (rejectionFirst) await act(async () => { reject(new Error("transport")); await Promise.resolve(); });
    act(() => resumed.onmessage({ type: "transport_error", message: "transport" }));
    if (!rejectionFirst) await act(async () => { reject(new Error("transport")); await Promise.resolve(); });
    expect(await screen.findByRole("button", { name: "Approve exact change" })).toBeInTheDocument();
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input"]));
  });
  it("terminal lease rejection does not claim the graph was cancelled", async () => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); act(() => channel().onmessage(terminal));
    await userEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_terminal_cancel", { leaseId: "lease-a" });
    expect(signals()).toEqual(["started", "needs_input"]);
    act(() => channel("agent_react_resume").onmessage({ type: "final", response: "rejection acknowledged" }));
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(signals()).not.toContain("cancelled");
  });
  it("retains originating agent when selection changes midrun", async () => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const original = channel();
    act(() => useAgentsStore.getState().setActiveAgent("a", "other"));
    act(() => original.onmessage({ type: "final", response: "answer" }));
    await waitFor(() => expect(signals()).toEqual(["started", "finished"]));
    expect(publications().every(p => p.source.agent_id === "network-architect")).toBe(true);
  });
  it("unsupported graph Stop retains both paused buckets and never cancels another lease", async () => {
    const view = render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const a = channel();
    act(() => { a.onmessage({ type: "terminal_control_started", lease_id: "lease-a" }); a.onmessage(workflow); });
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />); await send();
    act(() => { channel().onmessage({ type: "terminal_control_started", lease_id: "lease-b" }); channel().onmessage(zabbix); });
    view.rerender(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(await screen.findByText(/Cancellation is not supported/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve exact change" })).toBeInTheDocument();
    expect(mocks.invoke.mock.calls.some(([name]) => ["agent_chat_cancel", "agent_terminal_cancel"].includes(name))).toBe(false);
    expect(signals()).not.toContain("cancelled");
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    expect(screen.getByText("Zabbix change requires approval")).toBeInTheDocument();
  });
  it.each(["code", "react"])("Stop does not falsely cancel unsupported %s execution", async execution => {
    mode = execution; render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(await screen.findByText(/Cancellation is not supported/)).toBeInTheDocument();
    expect(mocks.invoke.mock.calls.some(([name]) => name === "agent_chat_cancel")).toBe(false);
    expect(signals()).not.toContain("cancelled");
    expect(useChatStore.getState().streaming[chatKey("a", "network-architect")]).toBe(true);
  });
  it.each([false, true])("ordinary Stop targets the captured run across same-tab agent switches; failure=%s", async failed => {
    mode = undefined;
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const a = channel("agent_chat_stream");
    const firstRunId = mocks.invoke.mock.calls.find(([name]) => name === "agent_chat_stream")![1].runId;
    act(() => useAgentsStore.getState().setActiveAgent("a", "other")); await send("second source");
    act(() => useAgentsStore.getState().setActiveAgent("a", "network-architect")); failCancel = failed;
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    expect(mocks.invoke).toHaveBeenCalledWith("agent_chat_cancel", { tabId: "a", runId: firstRunId });
    if (failed) { expect(await screen.findByText(/Cancellation failed/)).toBeInTheDocument(); expect(signals()).not.toContain("cancelled"); }
    else { await waitFor(() => expect(signals()).toContain("cancelled")); act(() => a.onmessage({ type: "done" })); expect(signals()).not.toContain("finished"); }
    expect(publications().filter(p => p.source.agent_id === "other").map(p => p.signal)).toEqual(["started"]);
  });
  it("ordinary cancellation waits for exact acknowledgement and suppresses an intervening done outcome", async () => {
    mode = undefined; render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const ordinary = channel("agent_chat_stream");
    let confirm!: () => void;
    mocks.invoke.mockImplementation(command => command === "agent_chat_cancel" ? new Promise<void>(resolve => { confirm = resolve; }) : baseInvoke(command));
    await userEvent.click(screen.getByRole("button", { name: /Stop/ }));
    act(() => ordinary.onmessage({ type: "done" }));
    expect(signals()).toEqual(["started"]);
    await act(async () => { confirm(); await Promise.resolve(); });
    await waitFor(() => expect(signals()).toEqual(["started", "cancelled"]));
  });
  it("continuation failure retains input, and progress resumes before terminal failure", async () => {
    render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send();
    act(() => { channel().onmessage({ type: "continuation_available", thread_id: "checkpoint", reason: "step_limit" }); channel().onmessage({ type: "error", message: "checkpoint" }); });
    failResume = true; await userEvent.click(screen.getByRole("button", { name: "Continue from last step" }));
    expect(await screen.findByRole("button", { name: "Continue from last step" })).toBeInTheDocument();
    failResume = false; await userEvent.click(screen.getByRole("button", { name: "Continue from last step" }));
    act(() => { channel("agent_react_resume").onmessage({ type: "thought_start", thought: "PRIVATE", step: 2 }); channel("agent_react_resume").onmessage({ type: "error", message: "PRIVATE" }); });
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "failed"]));
  });
  it.each([true, false])("ordinary allowed=%s proposals still await a real backend decision", async allowed => {
    mode = undefined; render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />); await send(); const ordinary = channel("agent_chat_stream");
    act(() => ordinary.onmessage({ type: "tool_proposed", tool_call_id: "tool-1", kind: "shell", payload: { cmd: "echo PRIVATE" }, allowed }));
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input"]));
    // Allowed is warning metadata; both paths use the existing explicit Run button.
    failCancel = true; await userEvent.click(screen.getByRole("button", { name: "Run" }));
    await waitFor(() => expect(useChatStore.getState().messages[chatKey("a", "network-architect")].find(m => m.toolCallId === "tool-1")?.toolStatus).toBe("pending"));
    expect(signals()).toEqual(["started", "needs_input"]);
    failCancel = false; await userEvent.click(screen.getByRole("button", { name: "Run" }));
    act(() => { ordinary.onmessage({ type: "tool_result", tool_call_id: "tool-1", exit_code: 0, output_preview: "PRIVATE" }); ordinary.onmessage({ type: "done" }); });
    await waitFor(() => expect(signals()).toEqual(["started", "needs_input", "resumed", "finished"]));
    expect(JSON.stringify(publications())).not.toContain("PRIVATE");
  });
});
