import { webcrypto } from "node:crypto";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import fixture from "../../../docs/fixtures/firewall_migration_ipc_response_v1.json";
import { MigrationTransportError, sealedInvoke } from "./sealedInvoke";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
const mockedInvoke = vi.mocked(invoke);
const envelope = () => ({ version: 1, requestId: fixture.requestId, nonce: fixture.nonceBase64, ciphertext: fixture.ciphertextBase64 });

beforeEach(() => {
  vi.stubGlobal("crypto", {
    subtle: webcrypto.subtle,
    getRandomValues: (bytes: Uint8Array) => {
      bytes.forEach((_, i) => { bytes[i] = i; });
      return bytes;
    },
  });
  mockedInvoke.mockReset();
});
afterEach(() => vi.unstubAllGlobals());

async function encrypted(body: unknown) {
  const key = await webcrypto.subtle.importKey("raw", Uint8Array.from({ length: 32 }, (_, i) => i), "AES-GCM", false, ["encrypt"]);
  const ciphertext = await webcrypto.subtle.encrypt({ name: "AES-GCM", iv: Uint8Array.from({ length: 12 }, (_, i) => i + 16), additionalData: Uint8Array.from(fixture.aadHex.match(/../g)!, h => parseInt(h, 16)) }, key, new TextEncoder().encode(JSON.stringify(body)));
  return { ...envelope(), ciphertext: Buffer.from(ciphertext).toString("base64") };
}
const body = () => JSON.parse(fixture.plaintext);

it.each([
  { version: 2 }, { requestId: "f".repeat(32) }, { extra: 1 },
  { nonce: "AA==" }, { nonce: "EBESExQVFhcYGRoc" },
  { ciphertext: "AA==" }, { ciphertext: "!!!!" },
  { ciphertext: "AB==" }, { ciphertext: "AAAA_===" },
  { ciphertext: "A".repeat(4 * Math.ceil((4 * 1024 * 1024 + 16) / 3) + 4) },
  { ciphertext: "A" + fixture.ciphertextBase64.slice(1) },
])("rejects malformed or unauthenticated envelope %#", async patch => {
  mockedInvoke.mockResolvedValue({ ...envelope(), ...patch });
  const decode = vi.spyOn(globalThis, "atob");
  await expect(sealedInvoke("review", null)).rejects.toMatchObject({ code: "FW_MIGRATION_INVALID_RESPONSE" });
  if (typeof patch.ciphertext === "string" && patch.ciphertext.length > 6_000_000) expect(decode).not.toHaveBeenCalledWith(patch.ciphertext);
  decode.mockRestore();
});

it.each([
  { ...body(), version: 2 }, { ...body(), operation: "status" },
  { ...body(), requestId: "f".repeat(32) }, { ...body(), ok: "true" },
  { ...body(), extra: 1 }, { ...body(), error: { code: "FW_MIGRATION_BUSY" } },
  { version: 1, operation: "review", requestId: fixture.requestId, ok: false, error: { code: "secret-canary" } },
  { version: 1, operation: "review", requestId: fixture.requestId, ok: false, error: { code: "FW_MIGRATION_BUSY", message: "secret-canary" } },
])("validates authenticated body before returning data %#", async value => {
  mockedInvoke.mockResolvedValue(await encrypted(value));
  await expect(sealedInvoke("review", null)).rejects.toMatchObject({ code: "FW_MIGRATION_INVALID_RESPONSE" });
});

it("rejects plaintext, wrong operation and wrong key", async () => {
  mockedInvoke.mockResolvedValue(body());
  await expect(sealedInvoke("review", null)).rejects.toBeInstanceOf(MigrationTransportError);
  mockedInvoke.mockResolvedValue(envelope());
  await expect(sealedInvoke("status", null)).rejects.toBeInstanceOf(MigrationTransportError);
  vi.stubGlobal("crypto", { subtle: webcrypto.subtle, getRandomValues: (bytes: Uint8Array) => bytes.fill(99) });
  await expect(sealedInvoke("review", null)).rejects.toBeInstanceOf(MigrationTransportError);
});

it("fails closed without crypto or for operations outside the union", async () => {
  await expect(sealedInvoke("REVIEW" as never, null)).rejects.toBeInstanceOf(MigrationTransportError);
  vi.stubGlobal("crypto", undefined);
  await expect(sealedInvoke("review", null)).rejects.toMatchObject({ code: "FW_MIGRATION_CRYPTO_UNAVAILABLE" });
  expect(mockedInvoke).not.toHaveBeenCalled();
});

it("owns business errors and never exposes raw native errors or causes", async () => {
  mockedInvoke.mockResolvedValue(await encrypted({ version: 1, operation: "review", requestId: fixture.requestId, ok: false, error: { code: "FW_MIGRATION_BUSY" } }));
  await expect(sealedInvoke("review", null)).rejects.toMatchObject({ code: "FW_MIGRATION_BUSY", message: "Firewall migration request failed." });
  mockedInvoke.mockRejectedValue(new Error("secret-canary"));
  const error = await sealedInvoke("review", null).catch(error => error);
  expect(error).toBeInstanceOf(MigrationTransportError);
  expect(error.cause).toBeUndefined();
  expect(String(error) + JSON.stringify(error)).not.toContain("secret-canary");
});

it("clears owned arrays only after asynchronous invoke consumes them", async () => {
  const owned: Uint8Array[] = [];
  vi.stubGlobal("crypto", { subtle: webcrypto.subtle, getRandomValues: (bytes: Uint8Array) => {
    bytes.forEach((_, i) => { bytes[i] = i; }); owned.push(bytes); return bytes;
  } });
  let sent: number[] = [];
  mockedInvoke.mockImplementation(async (_command, args) => {
    await Promise.resolve();
    sent = (args as { replyKey: number[] }).replyKey;
    expect(sent.some(value => value !== 0)).toBe(true);
    expect(owned[0].some(value => value !== 0)).toBe(true);
    return envelope();
  });
  await sealedInvoke("review", null);
  expect(sent.every(value => value === 0)).toBe(true);
  expect(owned[0].every(value => value === 0)).toBe(true);
});

it("parallel requests use distinct keys/ids and reject transposed responses", async () => {
  vi.stubGlobal("crypto", webcrypto);
  const pending: { args: { requestId: string; replyKey: number[] }; resolve: (value: unknown) => void }[] = [];
  mockedInvoke.mockImplementation((_command, args) => new Promise(resolve => { pending.push({ args: args as typeof pending[number]["args"], resolve }); }));
  const first = sealedInvoke("review", null);
  const second = sealedInvoke("review", null);
  const results = Promise.allSettled([first, second]);
  await vi.waitFor(() => expect(pending).toHaveLength(2));
  expect(pending[0].args.requestId === pending[1].args.requestId).toBe(false);
  expect(pending[0].args.replyKey.every((value, i) => value === pending[1].args.replyKey[i])).toBe(false);
  const replies = await Promise.all(pending.map(async ({ args }) => {
    const key = await webcrypto.subtle.importKey("raw", Uint8Array.from(args.replyKey), "AES-GCM", false, ["encrypt"]);
    const aad = Buffer.from(fixture.aadHex.slice(0, -32) + args.requestId, "hex");
    const ct = await webcrypto.subtle.encrypt({ name: "AES-GCM", iv: new Uint8Array(12), additionalData: aad }, key, new TextEncoder().encode(JSON.stringify({ ...body(), requestId: args.requestId })));
    return { version: 1, requestId: args.requestId, nonce: Buffer.alloc(12).toString("base64"), ciphertext: Buffer.from(ct).toString("base64") };
  }));
  pending[0].resolve({ ...replies[1], requestId: pending[0].args.requestId });
  pending[1].resolve({ ...replies[0], requestId: pending[1].args.requestId });
  expect((await results).every(result => result.status === "rejected")).toBe(true);
});

it("has no storage, DOM/event or console side effects", async () => {
  const spies = [vi.spyOn(Storage.prototype, "setItem"), vi.spyOn(Storage.prototype, "getItem"), vi.spyOn(globalThis, "dispatchEvent"), vi.spyOn(document, "createElement"), ...(["log", "warn", "error", "debug", "info"] as const).map(method => vi.spyOn(console, method))];
  const globals = Object.getOwnPropertyNames(globalThis);
  try {
    mockedInvoke.mockResolvedValue(envelope());
    await sealedInvoke("review", null);
    spies.forEach(spy => expect(spy).not.toHaveBeenCalled());
    expect(Object.getOwnPropertyNames(globalThis)).toEqual(globals);
  } finally { spies.forEach(spy => spy.mockRestore()); }
});

it("decrypts the independent Node AES vector and sends only the fixed root arguments", async () => {
  mockedInvoke.mockImplementation(async (command, args) => {
    expect(command).toBe("firewall_migration_call");
    expect(args).toEqual({ version: 1, requestId: fixture.requestId, replyKey: Array.from({ length: 32 }, (_, i) => i), operation: "review", payload: { project: "synthetic" } });
    return envelope();
  });
  expect(await sealedInvoke("review", { project: "synthetic" })).toEqual({ marker: "SYNTHETIC_PRIVATE_CANARY" });
});
