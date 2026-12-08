import { webcrypto } from "node:crypto";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import fixture from "../../../docs/fixtures/firewall_migration_ipc_response_v1.json";
import { sealedInvoke } from "./sealedInvoke";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

beforeEach(() => {
  vi.stubGlobal("crypto", {
    subtle: webcrypto.subtle,
    getRandomValues: (bytes: Uint8Array) => {
      bytes.forEach((_, i) => { bytes[i] = i; });
      return bytes;
    },
  });
  vi.mocked(invoke).mockReset();
});
afterEach(() => vi.unstubAllGlobals());

const header = { version: 1, operation: "review", requestId: fixture.requestId };
async function reply(body: unknown) {
  const key = await webcrypto.subtle.importKey("raw", Uint8Array.from({ length: 32 }, (_, i) => i), "AES-GCM", false, ["encrypt"]);
  const ciphertext = await webcrypto.subtle.encrypt({
    name: "AES-GCM",
    iv: Uint8Array.from({ length: 12 }, (_, i) => i + 16),
    additionalData: Uint8Array.from(fixture.aadHex.match(/../g)!, hex => parseInt(hex, 16)),
  }, key, new TextEncoder().encode(JSON.stringify(body)));
  vi.mocked(invoke).mockResolvedValue({ version: 1, requestId: fixture.requestId, nonce: fixture.nonceBase64, ciphertext: Buffer.from(ciphertext).toString("base64") });
}

it("rejects authenticated success without its own data key", async () => {
  await reply({ ...header, ok: true });
  await expect(sealedInvoke("review", null)).rejects.toMatchObject({ code: "FW_MIGRATION_INVALID_RESPONSE" });
});

it("accepts explicit null for successful operations without a result", async () => {
  await reply({ ...header, ok: true, data: null });
  await expect(sealedInvoke("review", null)).resolves.toBeNull();
});

it.each([
  { ok: true, error: { code: "FW_MIGRATION_BUSY" } },
  { ok: true, data: null, error: { code: "FW_MIGRATION_BUSY" } },
  { ok: false, data: null },
  { ok: false, data: null, error: { code: "FW_MIGRATION_BUSY" } },
  { ok: false },
  { ok: false, error: null },
  { ok: false, error: { code: "FW_MIGRATION_BUSY", message: "PRIVATE_CANARY" } },
  { ok: false, error: { code: "PRIVATE_CANARY" } },
])("rejects malformed authenticated reply combinations %#", async shape => {
  await reply({ ...header, ...shape });
  const error = await sealedInvoke("review", null).catch(error => error);
  expect(error).toMatchObject({ code: "FW_MIGRATION_INVALID_RESPONSE", message: "Firewall migration request failed." });
  expect(error.cause).toBeUndefined();
  expect(String(error) + JSON.stringify(error)).not.toContain("PRIVATE_CANARY");
});
