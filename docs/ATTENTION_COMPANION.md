# Desktop attention companion

The companion is an optional desktop surface for activity **inside TerminAI**. Enable it in **Settings → General → Desktop attention companion** or **View → Desktop Attention Companion**. It is off by default.

- **macOS:** native AppKit panel on the primary display, positioned below the camera/menu-bar region; non-notch displays use the same top-center fallback.
- **Windows:** transparent Tauri island on the primary display.
- The app must remain running. Minimizing the main window does not disable the companion; quitting does. No separate background service is installed.

## Using the panel

The compact surface shows the number of sources with updates. Hover to expand. **View → Show Attention Panel** intentionally opens the keyboard-operable presentation; Escape collapses it. Automatic appearance and updates do not steal focus or play sounds.

Open selects the exact terminal pane or `(tab, agent)` conversation. A terminal already in a detached window stays there. Opening an Agent Panel conversation whose terminal was detached returns its tab through the existing pop-in path, because detached terminal windows do not contain the Agent Panel.

The panel does **not** accept terminal input, passwords, tool approvals or configuration changes. Those stay in the owning app UI. Dismiss hides the current notice, not the underlying task or approval.

| Status | Meaning | Clearing |
|---|---|---|
| Input/approval needed | Explicit supported-agent pause | Confirmed continuation, response completion after the pause ends, dismissal, or source closure |
| Possible input needed | Narrow IOS-XE prompt heuristic | Successful relevant input followed by observed progress, observed interrupt return to a normal CLI prompt, dismissal, or invalidated/closed source |
| Response finished / Finished | Explicit response or run completion | Visit the exact source or dismiss |
| Failed | Explicit terminal run failure, not an intermediate recoverable tool error | Visit the exact source or dismiss |

Visiting a waiting source does not approve anything or clear its input request. Visiting the source may acknowledge an older completion hidden behind that source’s higher-priority input notice. Stale notice IDs cannot acknowledge a later run’s outcome.

Notices are memory-only and coalesced per source, not a history database. The enabled preference is saved. Disabling clears companion notices/decoder state, **not** actual agent runs or pending approvals. Existing waits are not backfilled when re-enabled; subsequent qualifying activity can be observed.

## Supported signals

### Coding CLIs

**Claude Code:** app-managed lifecycle hooks distinguish permission requests, progress and main-response completion. `PostToolUse` and `PostToolUseFailure` confirm continuation after permission; a failed tool is not automatically a failed agent run. A main-response Stop is not a claim that background tasks or scheduled work have ended. Idle/authentication-success notifications do not create new input requests.

**Codex:** the supported notify adapter reports turn completion only; it does not claim approval/input coverage. An exact app-managed notify asset can be refreshed without overwriting the user’s configuration key. An unrelated user-owned notify configuration is preserved and cannot silently be replaced for companion coverage. With explicit user approval on macOS/Unix, notification chaining can retain every original command argument and the unchanged Codex event while adding a bounded, best-effort companion callback. A callback failure does not suppress the original notification. Restart an already-running Codex CLI to load its updated notify configuration; no terminal or app restart is required for the current enabled interval.

Hook callbacks are tied to a live PTY generation and an enabled interval. Running coding CLIs may need restarting after enabling/toggling, because live settings reload is not assumed. Hooks do not provide a universal cross-turn ordering guarantee; delayed same-session upstream events cannot always be distinguished without an upstream turn identifier. Other coding CLIs and external terminal/IDE applications are not implicitly supported.

### Agent Panel

The bridge uses explicit approval, continuation, progress, final, error and cancellation paths. Ownership is captured at dispatch, so switching tabs or personas cannot reassign an earlier run or approval. Dialogs appear only for their owning conversation.

An RPC/transport rejection is not proof that a paused checkpoint has ended. Actionable requests remain available when resumption is unconfirmed; confirmed terminal engine failures are handled separately.

**Stop safety:** ordinary chat uses exact-run cancellation flags and cooperatively stops local forwarding/next steps. An in-flight provider request may still finish remotely. Live ReACT/Architect graph cancellation is not implemented by the old ordinary-chat flag: the UI reports that limitation and retains the actual run/approval instead of falsely claiming cancellation. Revoking a terminal lease alone is not graph cancellation. A not-yet-dispatched local request can still be stopped locally.

### IOS-XE terminals

Detection requires a live saved SSH binding with stored vendor `cisco` and platform `iosxe`, plus current generation/foreground identity verification. Generic/manual/unclassified SSH is not assumed eligible. Pre-authentication prompts without a trustworthy binding are not reliable coverage.

The passive decoder recognizes a small current-line set: password/passphrase suffixes, explicit confirmation suffixes, and `--More--`. Ordinary `Router#`, configuration prompts, silence and matching text earlier in output do not trigger an input notice. Streaming state is bounded; this is not a general terminal emulator or an AI classifier.

The detector never writes. Paging already owned by terminal-agent command capture remains under that capture’s existing control; the companion does not compete with it or auto-advance pages.

## Privacy and SDK boundary

By default, only bounded source labels and typed status/identity metadata reach the desktop presentation. **Show response previews** in Settings → General is a separate opt-in, off by default. When enabled, the expanded card may show up to 320 characters of plain-text final-response content. Known credential patterns, suspicious control text and oversized inputs are omitted; filtering is not a guarantee that private information is absent. Leave previews off on shared displays. Turning previews off immediately clears retained excerpts without dismissing the underlying notices; if saving fails, they remain off for that session and saving must be retried.

AI Chat uses the actual final response, without another model call. Supported coding CLIs use only their direct completion-message fields; unavailable fields fall back to status-only notices. The companion does not scrape terminal buffers, open transcript files, collect tool arguments or render response HTML/Markdown. Excerpts remain memory-only. Existing coding CLI sessions may need restarting after toggling previews so their app-managed callbacks pick up the change.

Both platforms use a compact 300×44 pill and an expanded, display-clamped card with source/context, status, time, optional excerpt and Open/Dismiss actions. macOS uses native AppKit; Windows uses its isolated WebView2 entry. Resizing, hover and keyboard actions do not change source ownership or approval state.

The Windows attention view has no plugin permissions. Four custom presentation operations are allowed; legacy terminal, filesystem, vault and approval commands are not exposed. Updates use a typed channel bound to the invoking attention webview, not arbitrary global event subscriptions.

**Tauri core 2.11.6 or newer is required** for the channel-fetch isolation fix described by [GHSA-w28w-mhc8-qvjv](https://github.com/advisories/GHSA-w28w-mhc8-qvjv). This branch’s lockfile keeps compatible `tauri-runtime` 2.11.3, `tauri-runtime-wry` 2.11.4 and `tauri-macros` 2.6.3; build with the committed lockfile. Updating those components independently can introduce API incompatibilities.

## Developer verification

```bash
bun run test --exclude '**/.worktrees/**' --exclude '**/.superpowers/**' --maxWorkers=2
bun run build:relaxed
CARGO_INCREMENTAL=0 cargo test --manifest-path src-tauri/Cargo.toml --locked --lib -- --test-threads=2
CARGO_INCREMENTAL=0 cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
```

The excluded directories are ignored local archives, not repository tests. Resource-constrained machines can disable Cargo incremental compilation during these checks; do not delete user profiles or bundled resources to recover space.

Developer-only native checks:

```bash
cargo run --manifest-path src-tauri/Cargo.toml --locked --example attention_preview -- --verify-hover
# Only after the current debug app binary has been built:
python3 -I src-tauri/examples/attention_app_check.py --binary-ready
```

The actual-app driver uses a fresh temporary HOME and a credential-free environment, disables repository dotenv loading, refuses an occupied dev port, and operates only its own verified debug process. Its sources are synthetic: it does not call a paid model or a device. Retained profile/log paths identify test artifacts, not production data. AX/window-readiness failures stop the check; a stopped check must not be reported as passed.

Before release, obtain real Windows WebView2/DPI/foreground/keyboard/Narrator acceptance, macOS VoiceOver and available display/Spaces coverage, and safe authorized live CLI/IOS-XE acceptance. Synthetic tests must not be reported as those operator checks.
