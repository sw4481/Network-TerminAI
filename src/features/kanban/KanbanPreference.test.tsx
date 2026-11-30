import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { KanbanPreference } from "./KanbanPreference";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => mocks.invoke(...args) }));
const input = () => screen.getByRole("spinbutton", { name: "Kanban run timeout (minutes)" });
const button = () => screen.getByRole("button", { name: "Save Kanban timeout" });
const saves = () => mocks.invoke.mock.calls.filter(([command]) => command === "kanban_set_timeout");
const ready = async () => { render(<KanbanPreference />); await waitFor(() => expect(input()).not.toBeDisabled()); };

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.invoke.mockImplementation(async command => command === "kanban_get_timeout" ? 30 : undefined);
});

describe("KanbanPreference", () => {
  it("loads the backend default without saving on mount", async () => {
    await ready();
    expect(input()).toHaveValue(30);
    expect(mocks.invoke).toHaveBeenCalledWith("kanban_get_timeout");
    expect(saves()).toHaveLength(0);
    expect(screen.getByText(/current runs keep their starting timeout/i)).toBeInTheDocument();
  });

  it("saves 60 exactly once and disables editing while pending", async () => {
    let finish!: () => void;
    await ready();
    mocks.invoke.mockImplementation(() => new Promise<void>(resolve => { finish = resolve; }));
    fireEvent.change(input(), { target: { value: "60" } });
    fireEvent.click(button());
    expect(input()).toBeDisabled(); expect(button()).toBeDisabled();
    fireEvent.click(button());
    expect(saves()).toEqual([["kanban_set_timeout", { minutes: 60 }]]);
    expect(screen.getByRole("status")).toHaveTextContent(/saving/i);
    await act(async () => { finish(); });
    expect(await screen.findByText("Kanban timeout saved.")).toBeInTheDocument();
    expect(input()).not.toBeDisabled();
  });

  it.each(["", "NaN", "1.5", "0", "241", "-2"])("rejects invalid value %s without dispatch", async value => {
    await ready();
    fireEvent.change(input(), { target: { value } });
    expect(button()).toBeDisabled();
    fireEvent.click(button());
    expect(saves()).toHaveLength(0);
    expect(screen.getByRole("alert")).toHaveTextContent(/whole number from 1 to 240/i);
  });

  it("does not claim success after save failure and retries the draft", async () => {
    await ready();
    mocks.invoke.mockRejectedValueOnce(new Error("offline"));
    fireEvent.change(input(), { target: { value: "60" } });
    fireEvent.click(button());
    expect(await screen.findByRole("alert")).toHaveTextContent(/unable to save/i);
    expect(screen.queryByText("Kanban timeout saved.")).not.toBeInTheDocument();
    expect(input()).toHaveValue(60);
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Kanban timeout saved.")).toBeInTheDocument();
    expect(saves()).toEqual(Array(2).fill(["kanban_set_timeout", { minutes: 60 }]));
  });

  it("keeps failed loads disabled and retry reads the saved value without overwriting", async () => {
    mocks.invoke.mockRejectedValueOnce(new Error("offline"));
    render(<KanbanPreference />);
    expect(input()).toBeDisabled(); expect(button()).toBeDisabled();
    expect(await screen.findByRole("alert")).toHaveTextContent(/unable to load/i);
    fireEvent.click(button()); expect(saves()).toHaveLength(0);
    mocks.invoke.mockResolvedValueOnce(75);
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(input()).toHaveValue(75));
    expect(input()).not.toBeDisabled(); expect(saves()).toHaveLength(0);
  });
});
