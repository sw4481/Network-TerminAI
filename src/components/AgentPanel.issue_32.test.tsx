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

// Native Record.id and Agent.id are the same complete identity, including this prefix.
const agentId = "custom-integration-example";
const nativeRecords = [{ id: agentId }, { id: "custom-integration-second" }];
const agent = (id: string): Agent => ({ id, name: id, description: "", systemPrompt: "", attachedSkills: [], attachedMcpServers: [], attachedTools: [], allowedCommands: [], body: "", path: `/agents/${id}` });
const file = { id: "opaque-file-a", filename: "devices.xml", size: 42, sha256: "abc123".repeat(10) + "abcd", expires_at_ms: 4102444800000 };
const serialized = '<request><script>alert("not executed")</script></request>';
const preview = {
  request_id: "custom-change-files", integration_id: agentId, operation_id: "upload", name: "Example API",
  method: "POST", url: "https://api.example.test/files?tag=a%20b", query: { tag: "a b" }, headers: { "Content-Type": "multipart/form-data; boundary=native-boundary" },
  body: { file: { file_handle: file.id } }, has_body: true, summary: "Upload selected file", expires_at_ms: 4102444800000,
  content_type: "multipart/form-data; boundary=native-boundary", serialized_body: serialized, body_sha256: "body-exact-sha256", files: [file],
};
const baseInvoke = (command: string, args?: { integrationId?: string }) => {
  if (["custom_integrations_list_files", "custom_integrations_select_file", "custom_integrations_remove_file", "custom_integrations_response_content"].includes(command)
    && !nativeRecords.some(record => record.id === args?.integrationId)) return Promise.reject(new Error("Unknown native integration identity"));
  if (command === "agents_list") return Promise.resolve([...nativeRecords.map(record => agent(record.id)), agent("network-architect")]);
  if (command === "ai_messages_by_tab_agent" || command === "custom_integrations_list_files") return Promise.resolve([]);
  if (command === "attention_get_state") return Promise.resolve({ enabled: true, epoch: "epoch", revision: 1, notices: [], response_previews_enabled: false });
  if (command === "agent_react_code_run") return new Promise<void>(() => {});
  return Promise.resolve(null);
};
const calls = (name: string) => mocks.invoke.mock.calls.filter(([command]) => command === name);
const channel = () => calls("agent_react_code_run").at(-1)![1].onEvent as { onmessage: (event: unknown) => void };
let dispose: () => void;
beforeEach(async () => {
  window.HTMLElement.prototype.scrollIntoView = vi.fn();
  mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.listen.mockResolvedValue(vi.fn()); mocks.invoke.mockImplementation(baseInvoke);
  useAgentsStore.setState({ agents: [], activeAgentByTab: { a: agentId, b: "custom-integration-second" }, pendingMentionByTab: {} });
  useChatStore.setState({ messages: {}, streaming: {}, error: {}, pendingSources: {} });
  dispose = await initializeAttention();
});
afterEach(() => dispose());
async function mount() {
  const view = render(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
  await screen.findByRole("option", { name: "Custom Integration Example" });
  return view;
}
async function send() {
  const input = screen.getByPlaceholderText("Ask about your terminal...");
  fireEvent.change(input, { target: { value: "Upload the attached file" } });
  fireEvent.submit(input.closest("form")!);
  await waitFor(() => expect(calls("agent_react_code_run")).toHaveLength(1));
  return channel();
}

describe("issue #32 real mounted UI / mocked native IPC seam (not OS picker proof)", () => {
  it("opens only the native picker contract and treats cancellation as no attachment", async () => {
    await mount();
    await userEvent.click(screen.getByRole("button", { name: "Attach file" }));
    expect(mocks.invoke).toHaveBeenCalledWith("custom_integrations_select_file", { integrationId: agentId });
    expect(screen.queryByLabelText("Staged files")).not.toBeInTheDocument();
    expect(document.querySelector('input[type="file"]')).toBeNull();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
  it("shows native filename/size/hash metadata, removes by handle, and never injects attachments into chat/model arguments", async () => {
    mocks.invoke.mockImplementation((command, args) => command === "custom_integrations_select_file" ? Promise.resolve(file) : baseInvoke(command, args));
    await mount();
    await userEvent.click(screen.getByRole("button", { name: "Attach file" }));
    const files = await screen.findByLabelText("Staged files");
    expect(files).toHaveTextContent(file.filename); expect(files).toHaveTextContent("42 bytes"); expect(files).toHaveTextContent(file.sha256);
    await userEvent.click(within(files).getByRole("button", { name: "Remove devices.xml" }));
    expect(mocks.invoke).toHaveBeenCalledWith("custom_integrations_remove_file", { integrationId: agentId, handleId: file.id });
    expect(screen.queryByLabelText("Staged files")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Attach file" }));
    await screen.findByLabelText("Staged files");
    await send();
    const run = calls("agent_react_code_run")[0][1];
    expect(run.message).toBe("Upload the attached file");
    expect(JSON.stringify(run)).not.toContain(file.id);
    expect(JSON.stringify(useChatStore.getState().messages)).not.toContain(file.id);
    expect(calls("custom_integrations_select_file").every(([, args]) => Object.keys(args).join() === "integrationId")).toBe(true);
    expect(screen.getByRole("button", { name: "Attach file" })).toBeDisabled();
  });
  it("does not carry a late picker result or late list from one integration into another tab", async () => {
    let selected!: (value: typeof file) => void;
    let listed!: (value: typeof file[]) => void;
    mocks.invoke.mockImplementation((command, args) => command === "custom_integrations_select_file" ? new Promise(resolve => { selected = resolve; }) : command === "custom_integrations_list_files" && args.integrationId === agentId ? new Promise(resolve => { listed = resolve; }) : baseInvoke(command, args));
    const view = await mount();
    expect(screen.getByRole("button", { name: "Attach file" })).toBeDisabled();
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    await act(async () => listed([file]));
    expect(screen.queryByText(file.filename)).not.toBeInTheDocument();
    view.rerender(<AgentPanel tabId="a" isOpen onToggle={() => {}} />);
    await act(async () => listed([]));
    await userEvent.click(screen.getByRole("button", { name: "Attach file" }));
    const input = screen.getByPlaceholderText("Ask about your terminal...");
    fireEvent.change(input, { target: { value: "Upload the attached file" } });
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    fireEvent.submit(input.closest("form")!);
    expect(calls("agent_react_code_run")).toHaveLength(0);
    view.rerender(<AgentPanel tabId="b" isOpen onToggle={() => {}} />);
    await act(async () => { selected(file); listed([file]); });
    expect(screen.queryByText(file.filename)).not.toBeInTheDocument();
    expect(mocks.invoke).toHaveBeenCalledWith("custom_integrations_list_files", { integrationId: "custom-integration-second" });
  });
  it("keeps native stale/remove errors actionable without resuming or inventing removal", async () => {
    mocks.invoke.mockImplementation((command, args) => command === "custom_integrations_list_files" ? Promise.resolve([file]) : command === "custom_integrations_remove_file" ? Promise.reject(new Error("File handle expired; select the file again")) : baseInvoke(command, args));
    await mount();
    await userEvent.click(await screen.findByRole("button", { name: "Remove devices.xml" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("File handle expired; select the file again");
    expect(screen.getByRole("button", { name: "Attach file" })).not.toBeDisabled();
    expect(calls("agent_react_code_run")).toHaveLength(0); expect(calls("agent_react_resume")).toHaveLength(0);
  });
  it("provides Architect a working standalone attachment route without choosing an integration implicitly", async () => {
    await mount();
    act(() => useAgentsStore.getState().setActiveAgent("a", "network-architect"));
    expect(screen.getByText(/select.*standalone agent.*attach.*return/i)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Attach file" })).not.toBeInTheDocument();
    expect(calls("custom_integrations_select_file")).toHaveLength(0);
  });
  it.each([true, false])("shows exact serialized nonsecret preview safely and resolves approved=%s once on the original stream", async approved => {
    await mount(); const stream = await send();
    act(() => stream.onmessage({ type: "custom_integration_approval_request", request: preview }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByLabelText("Exact request preview").textContent).toBe(JSON.stringify(preview, null, 2));
    expect(within(dialog).getByLabelText("Serialized request body").textContent).toBe(serialized);
    expect(within(dialog).getByLabelText("Request body SHA-256")).toHaveTextContent(preview.body_sha256);
    expect(within(dialog).getByLabelText("Request content type")).toHaveTextContent(preview.content_type);
    expect(dialog.querySelector("script")).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Deny" })).toHaveFocus();
    const decision = within(dialog).getByRole("button", { name: approved ? "Approve exact change" : "Deny" });
    act(() => { fireEvent.click(decision); fireEvent.click(decision); });
    await waitFor(() => expect(calls("custom_integrations_resolve")).toHaveLength(1));
    expect(calls("custom_integrations_resolve")[0][1]).toEqual({ requestId: preview.request_id, approved });
    act(() => stream.onmessage({ type: "error", message: "Selected file changed; request not executed" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(calls("agent_react_code_run")).toHaveLength(1); expect(calls("agent_react_resume")).toHaveLength(0);
  });
  it("renders native XML/text/binary result metadata as plain text, never HTML or an inferred binary download", async () => {
    await mount(); const stream = await send();
    act(() => {
      stream.onmessage({ type: "custom_integration_run_started" });
      stream.onmessage({ type: "tool_result", success: true, result: serialized });
      stream.onmessage({ type: "tool_result", success: true, result: JSON.stringify({ type: "binary", handle_id: "untrusted-json-is-not-a-capability", size: 42, sha256: file.sha256 }) });
    });
    expect(screen.getByText(serialized)).toHaveClass("tool-result-body");
    expect(screen.getByText(/untrusted-json-is-not-a-capability/)).toHaveClass("tool-result-body");
    expect(document.querySelector(".tool-result-body script")).toBeNull();
    expect(calls("custom_integrations_response_content")).toHaveLength(0);
    expect(document.querySelector("a[download]")).toBeNull();
    expect(useChatStore.getState().messages[chatKey("a", agentId)].filter(message => message.role === "tool_result")).toHaveLength(2);
  });
});
