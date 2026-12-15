# Agent Builder

Create a runtime-installed REST agent from API documentation in **Settings → Custom Integrations**. Each installed integration has a standalone agent in the normal picker. **Use in Network Architect** is a separate opt-in. New service definitions are data: they do not install generated scripts or require a per-service application rebuild.

## Five-step setup

The wizard shows one task at a time: **Describe → Review → Connect → Test → Activate**. Back, Continue and the numbered step buttons only change the view; they never configure, test or activate a connection. Moving between steps preserves unsent inputs. Reopening a saved integration resumes from its native saved state; an installed version stays separate from draft edits.

1. **Describe.** Paste the documentation URL and optionally describe the agent under **Request or revision**, then choose **Generate draft**. Configure your AI provider/model in Settings first. **Discover documentation (agent)** is the URL default: it follows bounded relevant documentation links to find a complete specification. **Documentation options** exposes strict Structured/Prose modes. **Upload or paste documentation** provides export inputs; **Import without AI → Import catalog** accepts explicitly structured OpenAPI/Swagger only. Malformed structured input is never silently reinterpreted. Keep credentials out of requests and docs.
2. **Review.** Inspect the found operations, coverage and requirements. Unsupported operations stay listed. Expand **Operation details and source evidence** for per-operation authentication/read overrides and full contracts; **Source evidence and diagnostics** contains collection traces, hashes and gaps. Choose **Continue to connection** when ready. A locally imported draft may need an explicit **Save draft** to load native connection choices.
3. **Connect.** Confirm the actual instance separately from the documentation host. Select its documented server group, enter the complete **API base URL** including the documented prefix, and choose **Save API endpoint**. Plain HTTP needs explicit acknowledgement; saving this address sends no test and does not replace the installed endpoint. Credentials appear after endpoint confirmation. Complete **Initial read permission** in this step: select an **Initial safe read** and explicitly check **I reviewed this initial request as non-mutating**. Native connection configuration requires this reviewed operation and its test selection before saving; it is not postponed until Test and sends no request by itself. Choose a documented **Authentication method**—a shared choice applies only to matching operations—select an unlocked vault when needed, enter credentials only in the encrypted connection form, and choose **Save connection**. Fields marked **Required** and the **Required before saving** checklist show what remains. Selecting a vault chooses encrypted storage; it does not create or supply an API key. Compatible stored credential fields may stay blank; changing the vault requires fresh entries. Optional trust overrides are under **Custom server certificates**. Then choose **Continue to test**.
4. **Test.** Choose an eligible **Connection test operation**. Selecting it alone grants nothing: explicitly confirm **I reviewed … as non-mutating**, choose **Save test selection**, then **Test connection**. GET/POST alone is not proof of safety; the request must not require unmanaged arguments, a required body or files. Fixed scalar header/query settings may come from saved configuration. For prose, resolve native blocking gaps, then check **I reviewed the supplied prose inventory and understand that exhaustiveness cannot be proven** under **Prose inventory review**. Save this revision-bound acknowledgement before the fresh test. This review is not a write approval. The **Connection test result** box stays beside the request and shows running, passed or failed status with the native diagnostic message; failures are not hidden above the scrolled panel. Success does not jump away: read the result, then choose **Continue to Activate**. The test command returns verification and a revision-bound receipt, not the endpoint’s raw REST response body. Changing the saved configuration or selection makes an earlier result stale.
5. **Activate.** Choose **Activate** for the exact tested revision. Replacement installs additionally require the native authority comparison and explicit replacement acknowledgement. Changed definition, connection, credentials or receipt invalidate readiness. After activation, select the agent in the normal picker. **Use in Network Architect** remains a separate opt-in; installed enable/disable controls are on this final step.

Generation does not configure the service, test it, activate it, run examples, or execute catalog operations. Documentation collection performs bounded anonymous GETs within the network scope described below. A failed, cancelled or interrupted job remains recoverable through its saved conversation, source snapshots and diagnostics. Cleanup-pending means process termination is not yet confirmed; retry cancellation/status rather than assuming the job stopped.

## Coverage is not execution support

Structured import inventories all documented operations in the explicitly supplied API scope, including callbacks/webhooks and unsupported contracts. Callback/webhook inventory does not authorize outbound execution. Reference documents supply referenced contracts; an external full specification used only as a reference does not automatically add all its unrelated paths.

Prose extraction can identify grounded operations across supplied sources, but **exhaustiveness cannot be proven**. Review the known operations, source hashes, unvisited links, gaps and processing limits. The prose-inventory acknowledgement applies only to the reviewed saved revision; it is not a write approval. Failed requested sources, conflicts, missing required contracts and incomplete structured coverage cannot be cleared merely by checking the acknowledgement.

A successful connection test verifies only the selected operation—not every API in the inventory, all permissions, or whole-site completeness. Unsupported operations may coexist with a completely enumerated structured catalog. Do not confuse a healthy endpoint with full API support.

**Discover** mode authorizes bounded, agent-guided following of relevant ordinary documentation links. The model chooses native-issued link IDs; it cannot replace the target with an arbitrary URL. Native collection remains credential-free, query-free public HTTPS with pinned public-address and redirect checks. The actual instance address is separate connection data, not a documentation-discovery target or a field in the discovery model input. Service credentials, service CA bundles and browser logins are never reused for documentation collection. Export private, signed-query or login-protected documentation and upload/paste it instead. Explicit **Structured** and **Prose** modes still fetch only the supplied URLs and required structured references; malformed structured input never silently becomes prose.

Automatic navigation stays within the supplied documentation namespace. A directory URL permits its subtree; a document file permits its parent documentation directory; an extensionless URL permits that exact path and its descendants. Cross-origin automatic links are limited to passive JSON/YAML specification artifacts; another HTML documentation site needs an explicit source URL. The same checks apply to redirects and referenced contracts. Known custom-integration product and OAuth-recipient origins—including candidate endpoint bindings—are excluded and rechecked after model waits. URL scope is a network restriction, not proof that an arbitrary server implements GET without side effects.

Navigation views are bounded excerpts marked **navigation only**, not complete contract evidence. Their URLs, raw-content hashes, byte counts and decisions explain the journey; a large HTML page is not silently cropped into an API contract. A discovered structured specification is imported in full by native code, including unsupported operations. Completeness applies to that selected specification scope—not the whole website. If no sufficient specification is found within the discovery bounds, the Builder must ask for missing information or report incomplete scope rather than invent APIs.

## Credentials and server trust

Supported native authentication includes explicit public/None, HTTP Basic, API keys in a documented header/query carrier, bearer tokens, and OAuth2 client credentials. If the contract offers alternative authentication schemes, choose an explicit supported alternative; an unsupported combination is not treated as anonymous access.

- Enter service credentials only in the separate connection form, using an unlocked vault envelope where required. They are not Builder instructions or generated catalog values.
- Leave an individual stored credential field blank to preserve it only when the native form confirms compatibility. Enter a nonblank value to replace that field. Destination, authentication or vault changes may require deliberate re-entry.
- For OAuth2 client credentials, review the documented token URL, origin, scopes and client-authentication method. Interactive authorization-code/device-login flows are not supported by this integration engine.
- For a private service using a nonstandard trust chain, select a public server certificate/CA bundle for the exact native-listed origin. A separate token origin needs its own explicit trust selection. Do not upload private keys; this is server trust, not mTLS client authentication or an operating-system trust change.
- **Clear stored credentials…** disables standalone/Architect use and revokes pending actions for active and draft credentials. It does not undo remote operations.

A post-commit ciphertext-cleanup error can leave a replacement installed or authority already revoked. The UI refreshes native state and retains the error. Reopen and follow the native recovery message; do not assume that an error rolled back installation or restored an earlier grant.

## Exact changes and uncertain outcomes

Only enabled, explicitly reviewed non-mutating GET/POST operations run without repeated change approval. Other supported operations use **propose → native preview → explicit decision**, including direct and delegated Network Architect calls.

Inspect the exact integration, operation, method, destination, query, nonsecret headers, content type and complete nonsecret payload. Credentials are masked. Serialized-body and file hashes identify the private frozen bytes; choosing Approve does not permit the model to substitute another request. Deny/Escape sends no product request for that proposal. Approval IDs are single-use and scoped to the pending run, revision and connection state.

Files require native user selection, not model-supplied filesystem paths. Select the standalone integration in the Agent panel, choose **Attach file**, and inspect its metadata. To use the same integration through Network Architect, attach while that standalone integration is selected, then return to Architect. The native catalog supplies available handles; file contents and native paths do not enter model prompts. Uploads require exact approval even if an operation was otherwise reviewed as a read. Changed, removed, expired or revoked selections require a new valid selection/decision.

A timeout, cancellation, disconnect, oversized response or decode error **after dispatch** may mean the remote action already happened. There is no automatic mutation replay, rollback, or exactly-once remote-execution guarantee. Inspect the actual service state before asking for another request. Reverting a change is a separate action with its own exact approval.

## Network Architect access

After activation, explicitly enable **Use in Network Architect** if desired. Turning it off leaves the standalone integration enabled but invalidates Architect authority and pending Architect actions for that integration.

Custom-capable Architect runs use the structured native lane: custom catalogs plus vetted built-in inventory reads. General Python, SSH, MCP, browser, shell, proxy and script execution are not fallback capabilities in that lane. Built-in standalone agents and built-in-only Architect behavior remain separate. This integration boundary is not a claim that the entire terminal application is a network sandbox.

**Disable integration** rejects new native requests and obsolete pending actions. **Enable installed version** restores only the installed snapshot; it does not activate an untested draft or silently opt back into Architect. Native legacy-recovery warnings must be resolved before an unreconstructable installed connection can be enabled.

## Revise without replacing the working version

Reopen the saved integration and use **Request or revision** plus **Revise draft**. The conversation, documentation, questions and draft are persistent; credentials are not restored into chat or displayed secret inputs. Complete contract-source snapshots can be reused until you explicitly replace/refetch sources. Navigation-only views are diagnostics, not exact raw-page replay: a failed or cancelled navigation-only attempt needs explicit source refetch. Reconfirm an endpoint if its documented server-group scope changes; no source regeneration may silently redirect an installed connection.

Draft edits, generation failures/cancellation and candidate connection changes do not replace the working active definition, settings or compatible credential snapshot. The standalone agent and opted-in Architect continue to use that active snapshot. Incompatible candidate requirements are flagged rather than silently reusing credentials for a different realm.

Before **Activate replacement**:

1. Inspect **Review replacement**, including newly exposed authority and the full native comparison of operations, destinations, authentication, settings and side effects.
2. Save the candidate configuration and any required fresh credential entries. For prose, deliberately acknowledge the exact supplied inventory again when its revision changes.
3. Run a fresh safe test for that exact candidate.
4. Acknowledge the replacement and explicitly activate its exact revision/test receipt. Concurrent edits or a newer failed test invalidate obsolete readiness.

Replacement is atomic for native listing/execution and invalidates earlier pending actions. Availability and Architect preferences remain explicit. Restart restores installed/draft/configuration state, not executable approvals, model checkpoints or file handles. Unlock the required vault again before using protected connections. An interrupted proposal must become a new request and decision, not a replayed approval.

## Limits and unsupported contracts

- **Primary documentation:** 16 documents; 2 MiB UTF-8 text each; 8 MiB combined including bounded navigation/reference downloads.
- **Discovery:** up to eight model decisions within a 120-second discovery deadline. Navigation model views contain at most 16 KiB of visible text and 64 link candidates; excerpts are explicitly marked, not counted as complete API evidence.
- **Saved definition:** 2 MiB. Repeated reference provenance can be indexed once without dropping primary evidence or operation contracts; genuinely oversized expanded contracts still fail explicitly.
- **Prose model context:** 192 KiB source text; 256 KiB serialized request; 64 KiB serialized response. Over-limit extraction is rejected rather than silently truncated.
- **Prose formats:** UTF-8 text, Markdown and HTML. PDF/binary sources need a text export; no OCR or automatic login.
- **Native request:** 256 KiB total serialized body, including multipart framing.
- **Native response:** 1 MiB; bounded JSON, literal text/XML, or native binary metadata/handle.
- **Selected files:** five-minute handles; eight files per integration, 64 globally. File bytes must also fit the request bound.
- **Binary replies:** eight bounded retained responses. Agent panel shows metadata and does not automatically save or execute bytes; no general binary export UI.
- **Initial safe test:** a reviewed non-file read with no unmanaged arguments. File-only/no-safe-read services cannot bootstrap activation; binary-response connection tests are unsupported.
- **Authentication:** no interactive OAuth login, mTLS/private-key upload or custom signing. Unsupported AND/unknown contracts remain explicit.
- **API destinations:** relative, multiple or templated documented servers can be connected through a separately confirmed concrete API-base binding for one documented server group. This is not general template-variable substitution. Different operation-level server groups are not silently redirected and remain unbound until explicitly addressed.
- **Contract subsets:** unsupported request media, parameter styles and schema constraints remain inventoried but non-executable.

Read the operation-specific native diagnostic rather than assuming every OpenAPI feature or prose assertion is executable. Missing details require better source evidence or clarification, not an invented request, anonymous fallback, generated executable helper or skipped approval.
