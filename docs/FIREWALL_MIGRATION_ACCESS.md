# Firewall migration caller policy

Status: API frozen for main-owner review. Pure helper only; NOT wired and NOT a security boundary until native integration enforces it. No existing command behavior changes in this patch.

## Frozen API

`src-tauri/src/firewall_migration/access.rs` exports:

```rust
pub enum AssetOrigin { Tauri, Http, Https }
pub struct CallerPolicy { /* private configuration; no serde */ }
pub struct CallerDenied;

impl CallerPolicy {
    pub const fn production(asset: AssetOrigin) -> Self;
    pub const fn native_development(asset: AssetOrigin) -> Self;
    pub fn check(
        &self,
        command: &str,
        native_label: &str,
        caller_url: Option<&str>,
    ) -> Result<(), CallerDenied>;
}
```

All command names starting with `firewall_migration_`, including unknown future names and the bare prefix, require native-managed label `main` AND the selected internal origin. Every other command returns `Ok(())` without inspecting caller data: this means this policy is not applicable, not that another guard may be bypassed. Preserve the attention guard and all existing guards.

Browser, attention and other labels fail even with an internal URL. Main with an external/navigated-away, missing or malformed URL fails. Errors contain no URLs, paths, labels, command names or underlying parser messages. There is no authorization token or private-grant/serde workaround.

## Verified origin semantics (offline source inspection)

Checked-in `src-tauri/tauri.conf.json` omits the main window label; cached `tauri-utils-2.10.2/src/config.rs::default_window_label` returns `main`. Its build devUrl is exactly `http://localhost:1420`; frontendDist is a local directory. No `useHttpsScheme` override was found in the Windows overlay.

Cached, root-locked `tauri-2.11.6/src/manager/mod.rs::tauri_protocol_url` selects:

| Native platform/configuration | Select | Allowed origin |
| --- | --- | --- |
| macOS / Linux (other than Windows/Android branch) | `Tauri` | `tauri://localhost` (no port) |
| Windows/Android, default HTTP custom-protocol mapping | `Http` | `http://tauri.localhost` (effective port 80) |
| Windows/Android, native HTTPS scheme enabled | `Https` | `https://tauri.localhost` (effective port 443) |

Select ONE actual native platform/configuration, not all three. HTTP(S) explicit default ports are accepted; nondefault ports are denied. HTTP(S) ASCII case normalization is accepted. The custom-scheme host is compared literally after URL parsing (conservative: uppercase `LOCALHOST` is not promised accepted). Routes, query and fragment do not change origin. Percent encoding in paths is allowed; percent-encoded authority aliases are denied. Userinfo (including empty `@`), near-match hosts, trailing host dots, empty ports, zero-padded port spellings, parser-repaired whitespace/control/backslash input and encoded authorities fail. No contains/suffix matching.

`production` never accepts ordinary localhost, numeric loopback or IPv6 loopback. `native_development` adds ONLY `http://localhost:1420` in a debug-assertions build. It adds nothing in release. Native integration must select it only when actually running the native dev configuration; debug assertions alone do not establish that dev configuration is active. There is no caller-supplied dev URL. If native devUrl changes, update and review this constant policy and tests together. Debug-built packaged apps must use `production`.

## Trusted computing base and callsite obligations

Label and URL MUST come from trustworthy Tauri/native invocation, request or webview metadata, NEVER frontend JSON, caller headers/options, a configured frontend URL, a saved tuple or a previously successful check. Config selection is native-only. The tuple accepted by `check` is an observation, NOT transferable authorization, approval or a capability token. Recheck each invocation before dispatch/side effects; reject metadata lookup errors. Label registration and navigation lifecycle enforcement remain native responsibilities.

The existing `src-tauri/src/lib.rs` invoke guard uses `invoke.message.webview_ref().label()` and command; that webview also exposes `url()`, which observes the current TOP-LEVEL webview URL. Cached Tauri `ipc/mod.rs::InvokeMessage` exposes webview, command, body and headers, but does NOT retain/expose the actual initiating frame URL. `webview/mod.rs::InvokeRequest` does have a frame `url`; Tauri consumes it for locality/ACL before constructing `InvokeMessage` and does not carry it into that message. Headers are not a universal workaround: the postMessage fallback in `ipc/protocol.rs` obtains them from frontend request options.

Therefore a main-label/top-level-URL check does NOT prove the initiating frame origin, does NOT resolve navigation races, and does NOT isolate untrusted code running within the trusted main origin. Before wiring protected IPC, the main owner must either provide trustworthy per-request/frame metadata with platform transport provenance verified, or explicitly establish/enforce the frame/IPC capability assumption: untrusted frames cannot invoke these commands through the trusted main webview, and navigation/dispatch cannot race into a privileged operation. Existing CSP `frame-src 'self'` is supporting evidence, not proof of that assumption; review all platforms/transports and navigation behavior. Browser panes normally withholding IPC is defense in depth, not this policy's basis. This patch neither claims nor tests runtime frame isolation.

Main owner later wires the module, every protected command binding and the central guard (prefix-based, before dispatch), and native OS chooser issuance. Preserve independent capability, vault and source-approval checks. This policy grants no file paths, vault access, target execution, chooser issuance or source approval, and no arbitrary frontend paths may become trusted because caller checking succeeded.

## Verification and limits

New integration-test seam: `src-tauri/tests/firewall_migration_access_test.rs` imports the pure helper directly by path, so it can run without module/lib wiring. Tests use synthetic metadata only.

Executed an allow-all implementation: the first behavioral test compiled and FAILED on `browser-1` (RED), then passed after label enforcement (GREEN). Executed the next origin test against the label-only implementation: it FAILED on a wrong origin (RED), then passed after exact-origin enforcement (GREEN). Final suite: 6/6 in debug and 6/6 in release, including release dev denial, prefix coverage, unrelated-command pass-through, exact origins/ports, aliases and source-free error formatting.

Verification uses an owned temporary Cargo harness with existing `url = "=2.5.8"`, seeded from `src-tauri/Cargo.lock`, offline only; after pruning the copied lock, every one of its 35 dependency identities and checksums was verified to match the root lock. Subsequent runs use `--offline --locked`. The root Cargo workspace/build was not run or modified. Temporary harness/target are removed after checks. This is pure-policy evidence, not app, chooser, frame-origin or actual IPC verification. No network, device, profile, secret, keychain or real application database access.
