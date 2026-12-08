import { invoke } from "@tauri-apps/api/core";

export type MigrationOperation = "capabilities" | "vaults" | "create_vault" | "unlock" | "choose_import" | "list_projects" | "start" | "status" | "cancel" | "review" | "reassess" | "source_rows" | "recommend_issues" | "source_excerpt";
const COMMAND = "firewall_migration_call";
const OPERATIONS: readonly string[] = ["capabilities", "vaults", "create_vault", "unlock", "choose_import", "list_projects", "start", "status", "cancel", "review", "reassess", "source_rows", "recommend_issues", "source_excerpt"];
const MAX_PLAINTEXT = 4 * 1024 * 1024;
const INVALID = "FW_MIGRATION_INVALID_RESPONSE";

export class MigrationTransportError extends Error {
  constructor(readonly code: string) {
    super("Firewall migration request failed.");
    this.name = "MigrationTransportError";
  }
}

function invalid(): never { throw new MigrationTransportError(INVALID); }
function record(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) invalid();
  return value as Record<string, unknown>;
}
function keys(value: Record<string, unknown>, expected: string[]) {
  if (Object.keys(value).length !== expected.length || expected.some(key => !Object.prototype.hasOwnProperty.call(value, key))) invalid();
}
function decode(value: unknown, max: number): Uint8Array<ArrayBuffer> {
  if (typeof value !== "string" || value.length > 4 * Math.ceil(max / 3) || value.length % 4 !== 0) invalid();
  // Check size before decoding; re-encoding also rejects nonzero padding bits.
  if (/[^A-Za-z0-9+/=]/.test(value) || !/^[^=]*={0,2}$/.test(value)) invalid();
  const length = value.length / 4 * 3 - (value.endsWith("==") ? 2 : value.endsWith("=") ? 1 : 0);
  if (length > max) invalid();
  const binary = atob(value);
  if (btoa(binary) !== value) invalid();
  return Uint8Array.from(binary, c => c.charCodeAt(0));
}

/** Reply sealing is not authorization: SDK origin checks, CallerPolicy and native
 * veto remain independent. This uses an ephemeral channel key, never a vault key.
 * No broker may be registered until the native facade/security review is complete.
 */
export async function sealedInvoke<T>(operation: MigrationOperation, payload: unknown): Promise<T> {
  let raw: Uint8Array<ArrayBuffer> | undefined;
  let replyKey: number[] | undefined;
  try {
    const crypto = globalThis.crypto;
    if (!crypto?.subtle || typeof crypto.getRandomValues !== "function") {
      throw new MigrationTransportError("FW_MIGRATION_CRYPTO_UNAVAILABLE");
    }
    if (typeof operation !== "string" || !/^[a-z_]{1,48}$/.test(operation) || !OPERATIONS.includes(operation)) {
      throw new MigrationTransportError("FW_MIGRATION_INVALID_OPERATION");
    }
    raw = new Uint8Array(32);
    crypto.getRandomValues(raw);
    const id = new Uint8Array(16);
    crypto.getRandomValues(id);
    const requestId = Array.from(id, byte => byte.toString(16).padStart(2, "0")).join("");
    const key = await crypto.subtle.importKey("raw", raw, "AES-GCM", false, ["decrypt"]);
    replyKey = Array.from(raw);
    const reply = record(await invoke<unknown>(COMMAND, { version: 1, requestId, replyKey, operation, payload }).catch(() => invalid()));
    keys(reply, ["version", "requestId", "nonce", "ciphertext"]);
    if (reply.version !== 1 || reply.requestId !== requestId) invalid();
    const nonce = decode(reply.nonce, 12);
    const ciphertext = decode(reply.ciphertext, MAX_PLAINTEXT + 16);
    if (nonce.length !== 12 || ciphertext.length < 16) invalid();
    const encoder = new TextEncoder();
    const aad = new Uint8Array([
      ...encoder.encode("TFWMIPC\0"), 1,
      0, COMMAND.length, ...encoder.encode(COMMAND),
      0, operation.length, ...encoder.encode(operation), ...id,
    ]);
    const plaintext = await crypto.subtle.decrypt({ name: "AES-GCM", iv: nonce, additionalData: aad, tagLength: 128 }, key, ciphertext);
    const body = record(JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(plaintext)));
    if (body.version !== 1 || body.operation !== operation || body.requestId !== requestId || typeof body.ok !== "boolean") invalid();
    if (body.ok) {
      keys(body, ["version", "operation", "requestId", "ok", "data"]);
      return body.data as T;
    }
    keys(body, ["version", "operation", "requestId", "ok", "error"]);
    const error = record(body.error);
    keys(error, ["code"]);
    if (typeof error.code !== "string" || !/^FW_MIGRATION_[A-Z][A-Z0-9_]{0,47}$/.test(error.code)) invalid();
    throw new MigrationTransportError(error.code);
  } catch (error) {
    if (error instanceof MigrationTransportError) throw error;
    throw new MigrationTransportError(INVALID);
  } finally {
    // Owned arrays only, after invoke settles. IPC strings/library/heap copies
    // cannot be securely erased by JavaScript and are not claimed to be erased.
    raw?.fill(0);
    replyKey?.fill(0);
  }
}
