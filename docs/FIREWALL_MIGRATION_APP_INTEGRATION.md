# Firewall Migration app integration

## Guided frontend and scrolling

The page now uses four stages: **File → Context → Scope → Review**. File explains encrypted storage and offers native import or explicit saved-source resume. Context requires an explicit discovered choice and, for an unwrapped export, explicit binding consent. Scope presents the eight categories in human-readable language. Review starts with actual category/question/blocker counts, keeps source findings visible, and places category adjustments, assessed-scope details and repeated limitations in disclosures.

The tab owns a bounded, `min-height: 0` flex layout with one focusable inner scroll region; the action footer is outside that region. This fixes content clipping inside the App's existing `overflow: hidden` host. Step navigation resets scroll, focuses the current region, and announces the step. Mobile progress labels remain intact. Back without edits preserves the mounted review and draft answers; editing initial choices invalidates old review authority until explicit reanalysis. Refreshing the same binding preserves both visible drafts and matching proposal payloads; changed bindings/source/job/vault lock reset them.

Main verified **160 feature tests across 21 files**, production TypeScript, and a fresh production bundle (**12.84 seconds**, 2,948 modules). Independent React and code reviews found no remaining blocker. Browser layout QA passed twice at **1200×800, 800×500, 375×667 and 800×420**, using real mouse-wheel input and immediate last-row/footer measurements, not corrective `scrollIntoView`. The footer stayed above the status bar and the document had no horizontal overflow. Synthetic screenshots were visually inspected; evidence is retained under `/tmp/fwm-layout-qa-20261204/`. This is actual-component browser layout proof with synthetic native responses, not a new end-to-end native source-processing acceptance run.

The normal App was quit gracefully before the redesign, leaving saved encrypted imports intact. Temporary production-bundle output and test caches were cleaned. Since no Rust/backend/protocol changed, the existing native binary was reused for relaunch with a fresh dedicated Vite cache; running-app assets are retained rather than deleted while in use. The native wizard/step-content regions were observed after relaunch without capturing normal-profile contents. An extra native wheel-injection check was safely aborted because another window was foremost; it is not claimed as native-wheel proof. The App is left running for the user's own native test.

## Entry and persistence

- Native **Audit → Firewall Migration…** creates or reopens one fixed metadata-only `tabs` row, then emits `menu:firewall_migration` with its native tab ID.
- The tab title is `Firewall Migration`; `tab_type` is `firewall-migration`; shell and working directory are empty. Reopening focuses the existing tab. No source identity or configuration is encoded into these fields.
- Native session snapshots now carry the existing `tab_type` discriminator. Older frontend snapshots without it retain terminal restoration semantics. The explicit Firewall Migration restore branch never registers a terminal, PTY, replay buffer, or pane layout.
- The mounted feature opens the existing Vault tab through `onOpenVaultSettings`. Project/snapshot/job selection remains feature memory; actual saved project/source state is native-backed and explicitly selected from the feature's project list. No new browser persistence or migration was added.
- Opening, mounting, and restoring the UI do not choose a source or start analysis. The feature's capabilities/list requests and explicit source/review actions use the protected sealed native broker.

## Native boundary

The original generated main-window configuration is cloned; only its automatic `create` flag is disabled in the generated context. At the beginning of setup, that exact original configuration is used with `on_navigation` installed before building the window. An intentionally disabled/missing main window stays disabled/missing; other configured windows are unchanged. The modified context is passed to the final app build.

Navigation and the command's caller policy share the same exact origin predicate. Native asset origin follows Tauri's platform scheme and the original main configuration's HTTPS setting. Development localhost admission requires a debug build and the checked native `http://localhost:1420/` dev URL, not a renderer setting or arbitrary loopback. Blank/external main navigations are denied. The existing attention-window invoke guard remains unchanged; no remote ACL or capability was added. Command authorization is still the backend adapter's native caller check, not possession of a reply key or a cached frontend URL.

Managed firewall state is registered before the main window can load. Its core is lazy and receives the existing shared app database and vault lock through the backend adapter; central integration creates neither another database nor another vault cache.

## Development worker provenance

Supported native worker selection is currently **Unix development builds only**, subject to metadata checks:

1. The repository root is the canonical parent of compile-time `CARGO_MANIFEST_DIR`.
2. If native `CCIE_REPO_ROOT` is set, it must canonicalize to that same root.
3. The selected interpreter must exactly equal the existing native sidecar resolver's expected `<root>/sidecar/.venv/bin/python` launcher. Its logical venv path is preserved rather than replaced by the resolved executable target.
4. The interpreter is a regular executable file; the source package's `__init__.py`, `analysis_worker.py`, and `review_worker.py` are regular files.
5. Logical venv and package paths and their ancestors must be owned by root or the native effective user, without group/world-write permissions. Symlinks have owner checks; their meaningless permission bits are ignored while containing directories and physical targets remain checked. In macOS debug builds only, the *resolved physical interpreter chain* may include root-owned, group-writable components when their group is `wheel` (gid 0) or `admin` (gid 80), and only if the canonical target has the exact `/Library/Frameworks/Python.framework/Versions/3.<digits>/bin/python3.<digits>` interpreter layout (matching version). World-write, non-root group-write, other owners/groups, logical venv paths, and package source paths remain denied.

These checks inspect metadata only. They do not run Python, import source packages, inspect source configuration, read credentials, or open a vault. The compiled development build and its repository are trusted native code/provenance; this is not a general trust assertion for arbitrary programs at absolute paths. Compromise by the trusted user/administrator or edits to trusted project code remain outside this boundary. No renderer, imported source, or app preference chooses this code path.

Failed attestation leaves the feature unsupported for worker/source operations. Production bundles and Windows development remain fail-closed until their installed package ownership/provenance policy is implemented and verified. Permissions are never automatically relaxed.

## Application exit

Actual `RunEvent::Exit` invokes the existing managed migration state's `shutdown()` after courses shutdown and before existing process-service cleanup. Existing cleanup ordering is preserved. This requests cooperative cancellation only; it holds no database mutex, does not initialize the lazy core, and is not called on tab close or a cancelable exit request. It does not establish that all worker descendants have exited or been reaped.

A new source-wiring regression demonstrated the previously missing call and now verifies the actual exit branch, ordering, single call, and unchanged lazy-state behavior. Synthetic native tests cover shutdown blocking subsequent core admission without starting a worker and repeated shutdown of unused managed state; both passed in the actual root-crate feature unit run described below.

## Verification and remaining gate

- New singleton test reproduced duplicate tabs before the store change; new restore test reproduced dropping the empty-shell migration tab before the restore change.
- Runtime-stub App integration verifies restored controls mount, repeated native menu events focus one tab, Vault opens through the existing UI, and no PTY/terminal pane is created. A separate deferred-restore regression reproduced a menu-opened migration tab A being duplicated by a later restored migration tab B; the restore-without-focus branch now deduplicates by migration type as well as ID, preserving active A and one mounted instance. Existing terminal restore/replay tests remain unchanged. The bounded feature/integration suite passes 146 tests.
- Isolated offline Rust origin checks cover exact native origins, debug localhost, blank/external rejection, native main-label authorization, and unchanged unrelated-command behavior. Existing access tests remain unchanged.
- Actual root-crate verification passed: **11 feature unit tests**, including window-configuration preservation, disabled/missing main handling, worker-metadata/permission checks, test-hook `Send + Sync`, and shutdown behavior; **one snapshot integration test** passed separately. The unit command filtered out 1,062 unrelated tests, so this is not a full Rust-suite result. A test-only Intake observer initially prevented the managed-state chain from being `Send + Sync`; adding those bounds to the existing test hook and a separate compile-time regression fixed the actual root-test compilation failure without changing production behavior.
- Production TypeScript verification uses `bunx tsc --noEmit --project tsconfig.build.json`. The broad development tsconfig also includes unrelated pre-existing test/type failures and is not the production build gate.

## Actual native verification — 2026-12-04

The coordinator removed inspected inactive previous Rust build outputs under the user's explicit cleanup authorization, recovering **6.69 GiB** without removing installed dependencies, source, settings, or vault data. The actual offline, locked Tauri `TerminAI` binary build passed. After the approved Python compatibility fix and test-only observer fix, the actual root tests above and a second native binary build passed; that verification sequence took 613.22 seconds, reached a 6,053,961,008-byte owned target, and maintained at least 14,312,431,616 bytes free. The actual built Tauri feature fingerprint did not enable SDK `tracing`.

The production frontend bundle also built successfully using Vite's real application configuration with `envDir: false` and an isolated output directory. Its generated output was removed immediately afterward. Existing mixed-import/chunk-size warnings were retained.

The actual native App was then launched, not a browser substitute, with a fresh owned `HOME`, `CODEX_HOME`, `TMPDIR`, and `ZDOTDIR`, a cleared environment, and a neutral working directory. A supported compile-time configuration override preserved the original window configuration while making only the test main window incognito, avoiding normal WKWebView website data. The real application Vite server used `envDir: false` and an owned cache. Open-file inspection verified the app database/logs were under the disposable profile; the actual **Audit → Firewall Migration…** menu existed and was activated. Local sidecar health ping succeeded; no provider request, real vault, real configuration, or target was used.

**Initial locked-desktop attempt (superseded by the successful interactive test below):** the Mac desktop was locked throughout that attempt. The native window existed, but accessibility exposed no usable window and its captured image was white. A direct OS session-state query confirmed the lock. Those captures are not passing GUI evidence and do not establish an application-rendering defect. No unlock or security-setting change was attempted. The normal-unlock wait expired after ten minutes; the owned app supervisor stopped its test app at its twenty-minute deadline. No synthetic vault/source import, assessment, or reassessment was performed through the actual GUI.

Afterward the owned App and Vite processes were observed exited, no open handles were observed under the disposable profile, and the owned native target, profile, Vite cache, and Swift cache were removed. Cleanup recovered **4.82 GiB**, leaving **18.34 GiB free** at measurement; a separate directory listing verified only small logs/results and the public synthetic fixture remained. This does not certify termination of every possible descendant. Evidence is retained under `/tmp/terminai-app-final.APPHKw/`, including `verification-result-2.json`, `native-smoke-result.json`, and `cleanup-result.json`.

### Successful actual native App acceptance — 2026-12-04

After the user unlocked the Mac, the coordinator rebuilt the actual debug binary offline/locked in an owned target: **502.18 seconds**, 4,595,272,326-byte peak target, at least 15,254,286,336 bytes free. The normal application code was served with `envDir: false`, not a browser surrogate or mocked native bridge. A static test-only HTML watermark identified the owned server because a separate `course-builder` worktree had an IPv4 listener on the same port; that other worktree and its server were left untouched.

The following passed through the actual native window using macOS accessibility, native menus and the real OS chooser:

1. **Audit → Firewall Migration…** opened the mounted source-assessment controls.
2. Existing Vault UI created and explicitly unlocked a disposable synthetic envelope. Migration selected that named envelope through the real shared vault state.
3. The native chooser imported the public **247-byte** FortiOS fixture. Its encrypted artifact's recorded source digest and length were compared locally to the fixture, without decrypting the stored artifact, before further assessment.
4. Real native discovery finished; the operator explicitly selected `VDOM: synthetic-smoke`; analysis of the eight initial categories finished and the minimized read-only review rendered in the native window.
5. A draft service-category exclusion and **Propose reassessment** left the fixture at two finished jobs. Only **Run reassessment** created the third finished job and a second immutable analysis-input artifact.
6. Locking the test envelope through existing Vault UI cleared the still-mounted migration review and showed the lock message.
7. After a native process restart, explicit unlock and selection of the known saved fixture project restored the finished assessment, including `service_objects` exclusion, without starting another analysis. The job count remained three and immutable-input count remained two.
8. The stale “Fixture-backed” label was changed to “Source-backed” with a new runtime RED→GREEN regression. **145 migration tests**, production TypeScript, and the final production frontend bundle passed; the label also rendered in the actual restored native review. Independent React review confirmed the one-line display-only change.
9. The restarted App exited normally through **Quit TerminAI**, exit code **0**. No claim of complete descendant-process cleanup is implied.

The first automated chooser attempt selected a different UTF-8 file. A digest/length mismatch was detected before analysis; that attempt was not counted as the synthetic scenario. The assistant did not decrypt or display its contents, and the original file was not modified. Retrying with a verified native path-entry field and explicit **Open** selected the exact fixture. All test-profile copies, including the mismatched encrypted import, were removed at cleanup. This is a driver-selection caveat, not a substituted assessment result.

Owned-window screenshots were captured and visually inspected. `restored-native-review.png` shows the current seven-category scope, explicit service exclusion, source-backed label, and unverified target/deployment/enforcement dimensions. A deterministic scan found neither the public fixture object-name canary nor the disposable passphrase in the ordinary test database/logs. It did not inspect normal-profile secrets or decrypt protected artifacts.

The first interactive process reached its configured 30-minute supervisor deadline during an optional follow-up; it was not counted as a product crash. The restarted process completed readback and normal Quit successfully. Final evidence is `unlocked-gui-result.json`, `unlocked-proposal-evidence.json`, `unlocked-build-result.json`, `restart-app-exit.json`, and `unlocked-cleanup-result.json` under `/tmp/terminai-app-final.APPHKw/`.

All owned native/frontend build output, disposable profile, Vite cache and Swift cache were removed; separate existence checks verified absence. The owned App/server were observed exited and no profile handles were observed before removal. Final cleanup recovered **3.34 GiB**, leaving **15.60 GiB free** at measurement. Only small verification evidence and the public fixture remain; other worktrees, installed dependencies, normal profile/settings and system permissions were not changed.

### Trying the source-assessment feature

Start the development App with `bun run tauri dev`, then open **Audit → Firewall Migration…**. Create/unlock an envelope through existing Vault UI, refresh/select it, choose the FortiOS file through the native chooser, discover and explicitly choose the actual source context, then analyze the selected categories. Do not infer the context from the filename. Source bytes and paths stay out of the migration JavaScript view and are not sent to an LLM by this workflow.

This verifies **local source assessment in the macOS development App**, not a completed converter/deployer. Target configuration generation, manager/device/AD validation, deployment, Ansible export, release-runtime provenance and all-OS support remain separate unfinished gates. The real user-supplied FortiGate running configuration has not been analyzed in this acceptance scenario. An existing server from another worktree can conflict with the fixed development port; stop it deliberately before a normal dev launch if necessary.
