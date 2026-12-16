import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import type { CustomIntegrationDefinition, CustomIntegrationRecord } from "../lib/customIntegrations";
import { vault, type EnvelopeDto } from "../lib/vault";

const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => ipc(...args) }));
import { Settings } from "./Settings";

const definition: CustomIntegrationDefinition = {
  name: "Fixture API", description: "Local test fixture", instructions: "", servers: ["https://example.test"],
  auth: { type: "basic" }, fields: [], operations: [{ id: "health", method: "GET", path: "/health", read_only: true }],
  test_operation: "health", sources: [], warnings: [],
};
const record: CustomIntegrationRecord = {
  id: "fixture-api", draft: definition, active: null, values: {}, configured: false, tested: false,
  enabled: false, architect_enabled: false, revision: 1,
};
let envelopes: EnvelopeDto[];

beforeEach(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
  envelopes = [];
  ipc.mockReset();
  ipc.mockImplementation(async (command: string, args) => {
    if (command === "custom_integrations_list") return [record];
    if (command === "vault_list_envelopes") return envelopes;
    if (command === "vault_create_envelope") {
      const created = { id: "new-envelope", name: args.name, createdAt: 1, updatedAt: 1, autoUnlock: false };
      envelopes = [created];
      return created;
    }
    return null;
  });
});

function Harness() {
  const [open, setOpen] = useState(true);
  return <><button onClick={() => setOpen(true)}>Open settings</button>
    <Settings isOpen={open} onOpen={() => setOpen(true)} onClose={() => setOpen(false)} /></>;
}

it.each([
  ["vault_list_envelopes", /Could not load vault envelopes/],
  ["custom_integrations_list", /Could not load integrations/],
] as const)("recovers %s on visibility changes without resetting unsaved inputs", async (listCommand, error) => {
  const fallback = ipc.getMockImplementation()!;
  let fail = true;
  ipc.mockImplementation((command, args) => command === listCommand && fail
    ? Promise.reject(new Error("Synthetic list failure")) : fallback(command, args));
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole("button", { name: "Custom Integrations" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(error);
  await user.type(screen.getByLabelText("Request or revision"), "Retain unsaved work after list failure");
  await user.click(screen.getByRole("button", { name: "General" }));
  fail = false;
  await user.click(screen.getByRole("button", { name: "Custom Integrations" }));
  await waitFor(() => expect(screen.queryByText(error)).not.toBeInTheDocument());
  expect(await screen.findByRole("option", { name: "Fixture API — inactive" })).toBeInTheDocument();
  expect(screen.getByLabelText("Request or revision")).toHaveValue("Retain unsaved work after list failure");
  expect(ipc.mock.calls.filter(([name]) => name === listCommand)).toHaveLength(2);
});

it("refreshes Vault choices when reopening the preserved builder without discarding its draft", async () => {
  const user = userEvent.setup();
  render(<Harness />);
  await user.click(screen.getByRole("button", { name: "Custom Integrations" }));
  await screen.findByRole("option", { name: "Fixture API — inactive" });
  await user.selectOptions(screen.getByRole("combobox", { name: "Saved integrations" }), "fixture-api");
  await user.type(screen.getByLabelText("Request or revision"), "Keep this unsaved request");
  await user.click(screen.getByRole("button", { name: "Step 3: Connect" }));
  expect(within(screen.getByRole("combobox", { name: "Vault envelope" })).queryByRole("option", { name: "Created outside Settings" })).not.toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Close settings" }));
  await act(async () => { await vault.createEnvelope("Created outside Settings", null, "synthetic-test-passphrase"); });
  await user.click(screen.getByRole("button", { name: "Open settings" }));
  expect(await within(screen.getByRole("combobox", { name: "Vault envelope" })).findByRole("option", { name: "Created outside Settings" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Step 1: Describe" }));
  expect(screen.getByLabelText("Request or revision")).toHaveValue("Keep this unsaved request");
  expect(ipc.mock.calls.filter(([name]) => /custom_integrations_(build|save|configure|test|activate)/.test(name))).toHaveLength(0);
});
