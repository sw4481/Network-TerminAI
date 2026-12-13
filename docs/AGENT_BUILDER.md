# Agent Builder

Create a runtime-installed REST agent from API documentation in **Settings → Custom Integrations**. Each installed integration has a standalone agent in the normal picker. **Use in Network Architect** is a separate opt-in. New service definitions are data: they do not install generated scripts or require a per-service application rebuild.

## Create, review, test, activate

1. Configure your AI provider/model in Settings before using **Generate draft**. **Import catalog** can inventory structured specifications without an AI turn.
2. Describe the service and desired presentation under **Request or revision**. Do not put credentials in chat or documentation.
3. Supply OpenAPI/Swagger JSON or YAML, exported documentation, or explicit public documentation URLs. Choose **Prose** in the URL/paste format selector for text, Markdown or HTML; malformed structured input is not silently reinterpreted.
4. Choose **Generate draft** for prose, mixed sources or conversational guidance. Use **Import catalog** for structured sources only. Answer nonsecret clarification questions, then inspect the saved draft, sources and diagnostics.
5. Review the entire operation inventory, destinations, authentication and generated settings. Unsupported operations stay visible; they are not silently removed to make the catalog look complete.
6. Configure the connection and credentials separately. Mark an operation as non-mutating only when its documented behavior is genuinely read-only. GET is not automatically safe; a POST search may be read-only, while a GET reset is not.
7. For an initial prose inventory, resolve all native blocking diagnostics, then explicitly check **I reviewed the supplied prose inventory and understand that exhaustiveness cannot be proven** under **Prose inventory review**. Save this acknowledgement before a fresh connection test. This review is not a write approval.
8. Select a reviewed safe **Connection test operation**, choose **Save draft**, then **Test connection**. The test cannot require unmanaged per-call arguments or files; fixed scalar header/query settings may come from saved configuration.
9. Choose **Activate** for the exact tested initial revision. Activation is refused if the definition, connection generation, credentials or test receipt changed. Select the new standalone agent from the normal picker.

Generation does not configure the service, test it, activate it, run examples, or call the product API. A failed, cancelled or interrupted job remains recoverable through its saved conversation, source snapshots and diagnostics. Cleanup-pending means process termination is not yet confirmed; retry cancellation/status rather than assuming the job stopped.

## Coverage is not execution support

Structured import inventories all documented operations in the explicitly supplied API scope, including callbacks/webhooks and unsupported contracts. Callback/webhook inventory does not authorize outbound execution. Reference documents supply referenced contracts; an external full specification used only as a reference does not automatically add all its unrelated paths.

Prose extraction can identify grounded operations across supplied sources, but **exhaustiveness cannot be proven**. Review the known operations, source hashes, unvisited links, gaps and processing limits. The prose-inventory acknowledgement applies only to the reviewed saved revision; it is not a write approval. Failed requested sources, conflicts, missing required contracts and incomplete structured coverage cannot be cleared merely by checking the acknowledgement.

A successful connection test verifies only the selected operation—not every API in the inventory, all permissions, or whole-site completeness. Unsupported operations may coexist with a completely enumerated structured catalog. Do not confuse a healthy endpoint with full API support.

Only explicitly supplied public documentation URLs are fetched. Navigation links are evidence, not permission to crawl a site. Public collection uses credential-free, query-free HTTPS with public-address, redirect and reference checks. Service credentials, service CA bundles and browser logins are not reused for documentation collection. Export private, signed-query or login-protected documentation and upload/paste it instead.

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

Reopen the saved integration and use **Request or revision** plus **Revise draft**. The conversation, documentation, questions and draft are persistent; credentials are not restored into chat or displayed secret inputs. Cached source snapshots are reused until you explicitly replace/refetch sources.

Draft edits, generation failures/cancellation and candidate connection changes do not replace the working active definition, settings or compatible credential snapshot. The standalone agent and opted-in Architect continue to use that active snapshot. Incompatible candidate requirements are flagged rather than silently reusing credentials for a different realm.

Before **Activate replacement**:

1. Inspect **Review replacement**, including newly exposed authority and the full native comparison of operations, destinations, authentication, settings and side effects.
2. Save the candidate configuration and any required fresh credential entries. For prose, deliberately acknowledge the exact supplied inventory again when its revision changes.
3. Run a fresh safe test for that exact candidate.
4. Acknowledge the replacement and explicitly activate its exact revision/test receipt. Concurrent edits or a newer failed test invalidate obsolete readiness.

Replacement is atomic for native listing/execution and invalidates earlier pending actions. Availability and Architect preferences remain explicit. Restart restores installed/draft/configuration state, not executable approvals, model checkpoints or file handles. Unlock the required vault again before using protected connections. An interrupted proposal must become a new request and decision, not a replayed approval.

## Limits and unsupported contracts

- **Primary documentation:** 16 documents; 2 MiB UTF-8 text each; 8 MiB combined including bounded reference snapshots.
- **Prose model context:** 192 KiB source text; 256 KiB serialized request; 64 KiB serialized response. Over-limit extraction is rejected rather than silently truncated.
- **Prose formats:** UTF-8 text, Markdown and HTML. PDF/binary sources need a text export; no OCR or automatic login.
- **Native request:** 256 KiB total serialized body, including multipart framing.
- **Native response:** 1 MiB; bounded JSON, literal text/XML, or native binary metadata/handle.
- **Selected files:** five-minute handles; eight files per integration, 64 globally. File bytes must also fit the request bound.
- **Binary replies:** eight bounded retained responses. Agent panel shows metadata and does not automatically save or execute bytes; no general binary export UI.
- **Initial safe test:** a reviewed non-file read with no unmanaged arguments. File-only/no-safe-read services cannot bootstrap activation; binary-response connection tests are unsupported.
- **Authentication:** no interactive OAuth login, mTLS/private-key upload or custom signing. Unsupported AND/unknown contracts remain explicit.
- **Contract subsets:** unsupported request media, parameter styles, server templates and schema constraints remain inventoried but non-executable.

Read the operation-specific native diagnostic rather than assuming every OpenAPI feature or prose assertion is executable. Missing details require better source evidence or clarification, not an invented request, anonymous fallback, generated executable helper or skipped approval.
