import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { getAttentionSnapshot, initializeAttention, type AttentionSnapshot } from "./attention";
const mocks = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn(), unlisten: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mocks.invoke(...args) }));
vi.mock("@tauri-apps/api/event", () => ({ listen: (...args: unknown[]) => mocks.listen(...args) }));
import { AttentionPreference } from "./AttentionPreference";
const state = (enabled = false, revision = 1): AttentionSnapshot => ({ enabled, revision, epoch: `epoch-${revision}`, notices: [] });
let update: (event: { payload: AttentionSnapshot }) => void;
const checkbox = () => screen.getByRole("checkbox", { name: "Desktop attention companion" });
beforeEach(() => {
  mocks.invoke.mockReset(); mocks.listen.mockReset(); mocks.unlisten.mockReset();
  mocks.listen.mockImplementation(async (_name, callback) => { update = callback; return mocks.unlisten; });
  mocks.invoke.mockImplementation(async command => command === "attention_get_state" ? state() : state(true, 2));
});
describe("AttentionPreference", () => {
  it("keeps previews off until explicit interaction and retries the preview operation", async () => {
    let failed = false;
    mocks.invoke.mockImplementation(async command => {
      if (command === "attention_get_state") return state(true);
      if (command === "attention_set_response_previews") {
        if (!failed) { failed = true; throw new Error("private backend detail"); }
        return { ...state(true, 2), response_previews_enabled: true };
      }
      throw new Error("Unexpected operation");
    });
    render(<AttentionPreference />);
    const preview = screen.getByRole("checkbox", { name: "Show response previews" });
    expect(preview).not.toBeChecked(); expect(preview).toBeDisabled();
    await waitFor(() => expect(preview).not.toBeDisabled());
    expect(mocks.invoke.mock.calls.map(([command]) => command)).toEqual(["attention_get_state"]);
    expect(screen.getByText(/may show private content/i)).toBeInTheDocument();
    expect(screen.getByText(/CLIs need restarting/i)).toBeInTheDocument();
    await userEvent.click(preview);
    expect(await screen.findByRole("alert")).toHaveTextContent(/unable to save/i);
    expect(preview).not.toBeChecked(); expect(screen.queryByText(/private backend detail/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(preview).toBeChecked());
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "attention_set_response_previews")).toEqual([
      ["attention_set_response_previews", { enabled: true }], ["attention_set_response_previews", { enabled: true }],
    ]);
    expect(mocks.invoke.mock.calls.some(([command]) => command === "attention_set_enabled")).toBe(false);
  });
  it("defaults off and disabled while loading then reads the saved authoritative preference", async () => {
    let resolve!: (value: AttentionSnapshot) => void;
    mocks.invoke.mockImplementation(() => new Promise<AttentionSnapshot>(done => { resolve = done; }));
    render(<AttentionPreference />);
    expect(checkbox()).not.toBeChecked(); expect(checkbox()).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent(/loading/i);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("attention_get_state"));
    await act(async () => { resolve(state(true)); await Promise.resolve(); });
    await waitFor(() => expect(checkbox()).not.toBeDisabled()); expect(checkbox()).toBeChecked();
    expect(screen.getByText(/existing waiting requests are not backfilled/i)).toBeInTheDocument();
  });
  it("serializes pending changes and never checks optimistically", async () => {
    let save!: (value: AttentionSnapshot) => void;
    mocks.invoke.mockImplementation(command => command === "attention_get_state" ? Promise.resolve(state()) : new Promise<AttentionSnapshot>(done => { save = done; }));
    render(<AttentionPreference />); await waitFor(() => expect(checkbox()).not.toBeDisabled());
    await userEvent.click(checkbox());
    expect(checkbox()).toBeDisabled(); expect(checkbox()).not.toBeChecked();
    fireEvent.click(checkbox());
    expect(mocks.invoke.mock.calls.filter(([command]) => command === "attention_set_enabled")).toHaveLength(1);
    await act(async () => { save(state(true, 2)); await Promise.resolve(); });
    await waitFor(() => expect(checkbox()).toBeChecked()); expect(checkbox()).not.toBeDisabled();
    expect(mocks.invoke).toHaveBeenCalledWith("attention_set_enabled", { enabled: true });
    expect(mocks.invoke.mock.calls.every(([command]) => command.startsWith("attention_"))).toBe(true);
  });
  it("a save failure retains authoritative unchecked state and Retry can recover", async () => {
    let failed = false;
    mocks.invoke.mockImplementation(command => {
      if (command === "attention_get_state") return Promise.resolve(state());
      if (!failed) { failed = true; return Promise.reject(new Error("private database detail")); }
      return Promise.resolve(state(true, 2));
    });
    render(<AttentionPreference />); await waitFor(() => expect(checkbox()).not.toBeDisabled()); await userEvent.click(checkbox());
    expect(await screen.findByRole("alert")).toHaveTextContent(/unable to save/i);
    expect(checkbox()).not.toBeChecked(); expect(checkbox()).not.toBeDisabled();
    expect(screen.queryByText(/private database detail/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(checkbox()).toBeChecked()); expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
  it("initialization failure is visible and retryable without enabling the feature", async () => {
    let failed = false;
    mocks.invoke.mockImplementation(() => { if (!failed) { failed = true; return Promise.reject(new Error("offline")); } return Promise.resolve(state()); });
    render(<AttentionPreference />);
    expect(await screen.findByRole("alert")).toHaveTextContent(/unable to load/i);
    expect(checkbox()).toBeDisabled(); expect(checkbox()).not.toBeChecked();
    await userEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(checkbox()).not.toBeDisabled()); expect(checkbox()).not.toBeChecked();
    expect(mocks.invoke.mock.calls.some(([command]) => command === "attention_set_enabled")).toBe(false);
  });
  it("unmount during initialization releases its eventual lease safely", async () => {
    let resolve!: (value: AttentionSnapshot) => void;
    mocks.invoke.mockImplementation(() => new Promise<AttentionSnapshot>(done => { resolve = done; }));
    const view = render(<AttentionPreference />);
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith("attention_get_state")); view.unmount();
    await act(async () => { resolve(state(true)); await Promise.resolve(); });
    await waitFor(() => expect(mocks.unlisten).toHaveBeenCalledTimes(1)); expect(getAttentionSnapshot().enabled).toBe(false);
  });
  it("StrictMode initialization cleanup cannot tear down the replacement effect", async () => {
    const view = render(<StrictMode><AttentionPreference /></StrictMode>);
    await waitFor(() => expect(checkbox()).not.toBeDisabled());
    expect(mocks.listen).toHaveBeenCalledTimes(1); expect(mocks.unlisten).not.toHaveBeenCalled();
    view.unmount(); expect(mocks.unlisten).toHaveBeenCalledTimes(1);
  });
  it("closing Settings leaves another initialization owner subscribed and reopening reads live state", async () => {
    const disposeMain = await initializeAttention();
    const view = render(<AttentionPreference />); await waitFor(() => expect(checkbox()).not.toBeDisabled()); view.unmount();
    expect(mocks.unlisten).not.toHaveBeenCalled();
    act(() => update({ payload: state(true, 2) }));
    const reopened = render(<AttentionPreference />); await waitFor(() => expect(checkbox()).not.toBeDisabled()); expect(checkbox()).toBeChecked();
    reopened.unmount(); expect(mocks.unlisten).not.toHaveBeenCalled(); disposeMain(); expect(mocks.unlisten).toHaveBeenCalledTimes(1);
  });
});
