import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { StrictMode } from "react";
import { readFileSync } from "node:fs";
import type { AttentionNotice, AttentionSnapshot } from "./attention";
import capability from "../../../src-tauri/capabilities/attention.json";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), channels: [] as { onmessage: (message: unknown) => void; id: number }[] }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (...args: unknown[]) => mocks.invoke(...args),
  Channel: class {
    id = mocks.channels.length;
    onmessage: (message: unknown) => void = () => {};
    constructor() { mocks.channels.push(this); }
    toJSON() { return `__CHANNEL__:${this.id}`; }
  },
}));
vi.mock("@tauri-apps/api/event", () => { throw new Error("Attention must not import the unscoped event plugin"); });
import { AttentionWindow } from "./AttentionWindow";
const channel = () => mocks.channels[mocks.channels.length - 1];
const notice = (id: string, kind: AttentionNotice["kind"] = "needs_input"): AttentionNotice => ({
  notice_id: id, source: { kind: "agent_panel", tab_id: `tab-${id}`, agent_id: `agent-${id}` },
  run_id: "run", incident_id: null, kind, reason: kind === "finished" ? "response_finished" : kind === "failed" ? "run_failed" : "approval_required",
  label: kind === "finished" ? "Response finished" : kind === "failed" ? "Run failed" : "Needs input",
  confidence: "explicit", timestamp: 1,
});
const state = (revision = 1, notices: AttentionNotice[] = []): AttentionSnapshot => ({ enabled: true, epoch: "epoch", revision, notices });
async function hydrated() { await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("attention_set_expanded", { expanded: false, keyboard: false })); }
function update(snapshot: AttentionSnapshot) { act(() => channel().onmessage(JSON.parse(JSON.stringify({ type: "state", state: snapshot })))); }
function keyboard() { act(() => channel().onmessage(JSON.parse('{"type":"keyboard"}'))); }
beforeEach(() => {
  mocks.channels.length = 0; mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(async command => command === "attention_get_state" ? state() : undefined);
});
afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe("attention island", () => {
  it("renders bounded plain-text previews, source context, status and epoch-millisecond time", async () => {
    render(<AttentionWindow />); await hydrated();
    const timestamp = Date.UTC(2026, 10, 30, 12, 34);
    update({ ...state(2, [{ ...notice("preview", "finished"), timestamp,
      preview: '<img src=x onerror="alert(1)"> **Synthetic response** '.repeat(20) }]),
      response_previews_enabled: true, source_labels: { preview: "Network Architect · /bin/zsh" } } as AttentionSnapshot);
    keyboard();
    const row = screen.getByRole("listitem");
    expect(within(row).getByText("Network Architect")).toBeInTheDocument();
    expect(within(row).getByText("/bin/zsh")).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Open Network Architect · /bin/zsh" })).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Dismiss Network Architect · /bin/zsh" })).toBeInTheDocument();
    expect(within(row).getByText("Response finished")).toBeInTheDocument();
    expect(row.querySelector(".attention-preview")?.textContent).toHaveLength(280);
    expect(row.querySelector(".attention-preview")?.textContent).toContain('<img src=x onerror="alert(1)">');
    expect(row.querySelector("img, b, script")).toBeNull();
    expect(row.querySelector("time")).toHaveAttribute("datetime", new Date(timestamp).toISOString());
    update({ ...state(3, [{ ...notice("preview"), preview: "Private synthetic preview" }]), response_previews_enabled: false } as AttentionSnapshot);
    expect(screen.queryByText("Private synthetic preview")).not.toBeInTheDocument();
    expect(screen.getByRole("listitem").querySelector(".attention-preview")).toBeNull();
    update(state(4, [{ ...notice("fallback"), preview: "Hidden without explicit opt-in" }]));
    expect(screen.getByRole("listitem").querySelector(".attention-preview")).toBeNull();
  });
  it("shows relative notice ages without a background timer", async () => {
    const now = Date.UTC(2026, 10, 30, 12, 34);
    vi.spyOn(Date, "now").mockReturnValue(now);
    render(<AttentionWindow />); await hydrated(); keyboard();
    for (const [index, [offset, age]] of ([[0, "Just now"], [5 * 60_000, "5m ago"], [2 * 3600_000, "2h ago"], [3 * 86400_000, "3d ago"]] as const).entries()) {
      update(state(index + 2, [{ ...notice("age"), timestamp: now - offset }]));
      expect(screen.getByRole("listitem").querySelector("time")).toHaveTextContent(age);
    }
  });
  it("caps multirow geometry to the viewport with scroll access and two preview lines", () => {
    const css = readFileSync("src/features/attention/AttentionWindow.css", "utf8");
    expect(css).toContain("max-height: min(520px, 100dvh)");
    expect(css).toMatch(/\.attention-rows\s*\{[^}]*min-height: 0;[^}]*overflow-y: auto;/);
    expect(css).toMatch(/\.attention-preview\s*\{[^}]*-webkit-line-clamp: 2;[^}]*max-height: 38px;/);
    expect(css).toContain("background: transparent");
  });
  it("grants no plugin permissions, including legacy unscoped event listening", () => {
    expect(capability.windows).toEqual(["attention"]);
    expect(capability.permissions).toEqual([]);
  });
  it("assigns the channel handler before invoking the initial snapshot command", async () => {
    mocks.invoke.mockImplementation(async (command, args) => {
      if (command === "attention_get_state" && args.onUpdate) {
        args.onUpdate.onmessage(JSON.parse(JSON.stringify({ type: "state", state: state(3, [notice("new")]) })));
        return state(1);
      }
    });
    render(<AttentionWindow />); await hydrated();
    expect(screen.getByRole("button", { name: "1 update" })).toBeInTheDocument();
  });
  it("StrictMode cleanup and late old hydration cannot unsubscribe the replacement channel", async () => {
    let active: { subscriptionId: string; onUpdate: { onmessage: (message: unknown) => void } } | undefined;
    const pending = new Map<string, (snapshot: AttentionSnapshot) => void>();
    mocks.invoke.mockImplementation((command, args) => {
      if (command === "attention_get_state" && args.onUpdate) {
        active = args;
        return new Promise<AttentionSnapshot>(resolve => pending.set(args.subscriptionId, resolve));
      }
      if (command === "attention_get_state" && args.unsubscribeId) {
        if (active?.subscriptionId === args.unsubscribeId) active = undefined;
        return Promise.resolve(state());
      }
      return Promise.resolve();
    });
    const view = render(<StrictMode><AttentionWindow /></StrictMode>);
    const registrations = mocks.invoke.mock.calls.filter(([command, args]) => command === "attention_get_state" && args.onUpdate);
    expect(registrations).toHaveLength(2);
    const first = registrations[0][1]; const second = registrations[1][1];
    expect(first.subscriptionId).not.toBe(second.subscriptionId);
    expect(active?.subscriptionId).toBe(second.subscriptionId);
    await act(async () => pending.get(first.subscriptionId)!(state(100, [notice("obsolete")])));
    expect(active?.subscriptionId).toBe(second.subscriptionId);
    expect(mocks.invoke.mock.calls.some(([command]) => command === "attention_set_expanded")).toBe(false);
    await act(async () => pending.get(second.subscriptionId)!(state(2, [notice("current")])));
    await hydrated();
    act(() => first.onUpdate.onmessage({ type: "keyboard" }));
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "false");
    act(() => active?.onUpdate.onmessage({ type: "keyboard" }));
    expect(screen.getByRole("button", { name: "Open agent current" })).toHaveFocus();
    view.unmount();
    expect(active).toBeUndefined();
    expect(mocks.invoke).toHaveBeenLastCalledWith("attention_get_state", { unsubscribeId: second.subscriptionId });
  });
  it("is quiet without stealing focus and creates its private channel before hydration/show", async () => {
    render(<AttentionWindow />); await hydrated();
    expect(screen.getByRole("button", { name: "All quiet" })).toHaveAttribute("aria-expanded", "false");
    expect(document.activeElement).toBe(document.body);
    expect(mocks.channels).toHaveLength(1);
    expect(mocks.invoke).toHaveBeenCalledWith("attention_get_state", { onUpdate: channel(), subscriptionId: expect.any(String) });
    expect(JSON.parse(JSON.stringify(mocks.invoke.mock.calls[0][1]))).toEqual({ onUpdate: "__CHANNEL__:0", subscriptionId: expect.any(String) });
    expect(mocks.invoke.mock.calls.map(([command]) => command)).toEqual(["attention_get_state", "attention_set_expanded"]);
  });
  it("ignores a late old snapshot and older/equal events without resurrecting disabled notices", async () => {
    let resolve!: (snapshot: AttentionSnapshot) => void;
    mocks.invoke.mockImplementation(command => command === "attention_get_state" ? new Promise<AttentionSnapshot>(done => { resolve = done; }) : Promise.resolve());
    render(<AttentionWindow />);
    await waitFor(() => expect(resolve).toBeDefined());
    update(state(4, [notice("new")]));
    await act(async () => resolve(state(1)));
    expect(screen.getByRole("button", { name: "1 update" })).toBeInTheDocument();
    update(state(3)); update(state(4));
    expect(screen.getByRole("button", { name: "1 update" })).toBeInTheDocument();
    update({ ...state(5), enabled: false }); update(state(2, [notice("stale")]));
    expect(screen.getByRole("button", { name: "All quiet" })).toBeInTheDocument();
  });
  it("preserves core source order/count and uses safe captions and readable fallbacks", async () => {
    render(<AttentionWindow />); await hydrated();
    update({ ...state(2, [notice("input"), notice("error", "failed"), {
      ...notice("done", "finished"), source: { kind: "terminal", backend_pty_id: "12345678-rest", pty_generation: "generation" },
    }]), source_labels: { input: "Network architect" } } as AttentionSnapshot);
    fireEvent.mouseEnter(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "3 updates" })).toBeInTheDocument();
    const rows = screen.getAllByRole("listitem");
    expect(within(rows[0]).getByText("Network architect")).toBeInTheDocument();
    expect(within(rows[1]).getByText("agent error")).toBeInTheDocument();
    expect(within(rows[2]).getByText("Terminal 12345678")).toBeInTheDocument();
    expect(screen.getByText("Needs input")).toBeInTheDocument();
    expect(screen.getByText("Failed")).toBeInTheDocument();
    expect(screen.getByText("Response finished")).toBeInTheDocument();
    expect(document.activeElement).toBe(document.body);
  });
  it("sends only notice identifiers for separate open and dismiss controls", async () => {
    const user = userEvent.setup({ skipHover: true }); render(<AttentionWindow />); await hydrated();
    update(state(2, [notice("one")])); fireEvent.mouseEnter(screen.getByRole("main"));
    await user.click(screen.getByRole("button", { name: "Open agent one" }));
    await user.click(screen.getByRole("button", { name: "Dismiss agent one" }));
    expect(mocks.invoke).toHaveBeenCalledWith("attention_activate", { noticeId: "one" });
    expect(mocks.invoke).toHaveBeenCalledWith("attention_dismiss", { noticeId: "one" });
    expect(screen.getByRole("button", { name: "1 update" })).toBeInTheDocument(); // No optimistic second queue.
    expect(mocks.invoke.mock.calls.every(([command]) => ["attention_get_state", "attention_set_expanded", "attention_activate", "attention_dismiss"].includes(command))).toBe(true);
  });
  it("locks keyboard expansion across hover exit, focuses the first action, and Escape resets it", async () => {
    render(<AttentionWindow />); await hydrated(); update(state(2, [notice("one")]));
    keyboard();
    expect(screen.getByRole("button", { name: "Open agent one" })).toHaveFocus();
    fireEvent.mouseLeave(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "true");
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "false");
    expect(mocks.invoke).toHaveBeenLastCalledWith("attention_set_expanded", { expanded: false, keyboard: true });
    fireEvent.mouseEnter(screen.getByRole("main")); fireEvent.mouseLeave(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "false");
  });
  it("Escape unlocks keyboard mode even after the focused source row disappears", async () => {
    render(<AttentionWindow />); await hydrated(); update(state(2, [notice("one")])); keyboard();
    expect(screen.getByRole("button", { name: "Open agent one" })).toHaveFocus();
    update(state(3));
    expect(document.activeElement).toBe(document.body);
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(screen.getByRole("button", { name: "All quiet" })).toHaveAttribute("aria-expanded", "false");
    expect(mocks.invoke).toHaveBeenLastCalledWith("attention_set_expanded", { expanded: false, keyboard: true });
  });
  it("a click on the hover-expanded summary intentionally locks it open instead of collapsing", async () => {
    const user = userEvent.setup({ skipHover: true });
    render(<AttentionWindow />); await hydrated(); update(state(2, [notice("one")]));
    fireEvent.mouseEnter(screen.getByRole("main"));
    await user.click(screen.getByRole("button", { name: "1 update" }));
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("button", { name: "Open agent one" })).toHaveFocus();
    fireEvent.mouseLeave(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "Open agent one" })).toBeInTheDocument();
    expect(mocks.invoke).toHaveBeenLastCalledWith("attention_set_expanded", { expanded: true, keyboard: true });
  });
  it("handles queued keyboard intent sent privately by the hydration handshake", async () => {
    mocks.invoke.mockImplementation(async (command, args) => {
      if (command === "attention_get_state") return state(1, [notice("one")]);
      if (command === "attention_set_expanded" && !args.expanded && !args.keyboard) {
        expect(channel().onmessage).toEqual(expect.any(Function));
        channel().onmessage({ type: "keyboard" });
      }
    });
    render(<AttentionWindow />);
    await waitFor(() => expect(screen.getByRole("button", { name: "Open agent one" })).toHaveFocus());
    fireEvent.mouseLeave(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "1 update" })).toHaveAttribute("aria-expanded", "true");
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "attention_set_expanded")).toEqual([
      ["attention_set_expanded", { expanded: false, keyboard: false }],
      ["attention_set_expanded", { expanded: true, keyboard: true }],
    ]);
  });
  it("exposes a focusable overflow region for many long rows and heuristic wording", async () => {
    render(<AttentionWindow />); await hydrated();
    update(state(2, Array.from({ length: 80 }, (_, index) => ({ ...notice(String(index)), confidence: "heuristic" as const,
      source: { kind: "agent_panel" as const, tab_id: String(index), agent_id: "very-long-agent-name".repeat(20) } }))));
    fireEvent.mouseEnter(screen.getByRole("main"));
    expect(screen.getByRole("button", { name: "80 updates" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Source updates" })).toHaveAttribute("tabindex", "0");
    expect(screen.getAllByRole("listitem")).toHaveLength(80);
    expect(screen.getAllByText("Possible input needed")).toHaveLength(80);
  });
  it("unsubscribes its matching channel and reports action errors without raw backend details", async () => {
    const view = render(<AttentionWindow />); await hydrated(); update(state(2, [notice("one")]));
    fireEvent.mouseEnter(screen.getByRole("main"));
    mocks.invoke.mockRejectedValueOnce(new Error("PRIVATE backend details"));
    fireEvent.click(screen.getByRole("button", { name: "Dismiss agent one" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not dismiss update");
    expect(screen.queryByText(/PRIVATE/)).not.toBeInTheDocument();
    const subscriptionId = mocks.invoke.mock.calls[0][1].subscriptionId;
    const oldChannel = channel();
    view.unmount();
    expect(mocks.invoke).toHaveBeenLastCalledWith("attention_get_state", { unsubscribeId: subscriptionId });
    const calls = mocks.invoke.mock.calls.length;
    act(() => oldChannel.onmessage({ type: "keyboard" }));
    expect(mocks.invoke.mock.calls).toHaveLength(calls);
  });
});
