import { useEffect, useId, useRef, type RefObject } from "react";
import type { CustomIntegrationApprovalRequest } from "../lib/customIntegrations";
import "./IaCApprovalModal.css";
import "./CustomIntegrationApprovalModal.css";

export function CustomIntegrationApprovalModal({ request, resolving, error, onDecision, returnFocusRef }: {
  request: CustomIntegrationApprovalRequest;
  resolving: boolean;
  error?: string;
  onDecision: (approved: boolean) => void;
  returnFocusRef: RefObject<HTMLElement | null>;
}) {
  const dialogRef = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useEffect(() => {
    dialogRef.current?.querySelector<HTMLButtonElement>(".iac-approval-cancel")?.focus();
    return () => returnFocusRef.current?.focus();
  }, []);

  return (
    <div ref={dialogRef} className="iac-approval-overlay" role="dialog" aria-modal="true" aria-labelledby={titleId}
      onKeyDown={event => {
        if (event.key === "Escape") {
          event.preventDefault(); event.stopPropagation();
          if (!resolving) onDecision(false);
        }
        if (event.key !== "Tab") return;
        const controls = dialogRef.current?.querySelectorAll<HTMLElement>('button:not(:disabled), [tabindex="0"]');
        if (!controls?.length) return;
        const first = controls[0], last = controls[controls.length - 1];
        if (event.shiftKey && (document.activeElement === first || !dialogRef.current?.contains(document.activeElement))) {
          event.preventDefault(); last.focus();
        } else if (!event.shiftKey && (document.activeElement === last || !dialogRef.current?.contains(document.activeElement))) {
          event.preventDefault(); first.focus();
        }
      }}>
      <div className="iac-approval-modal custom-integration-approval">
        <header className="iac-approval-header"><h2 id={titleId}>Custom integration change requires approval</h2></header>
        <div className="iac-approval-context">
          <p>{request.name}: {request.summary || request.operation_id}</p>
          <p>Review the exact native request below. Native authentication credentials and selected file contents are not included.</p>
          {request.content_type && <p>Content type: <code aria-label="Request content type">{request.content_type}</code></p>}
          {request.body_sha256 && <p>Body SHA-256: <code aria-label="Request body SHA-256">{request.body_sha256}</code></p>}
          {!!request.files?.length && <ul aria-label="Files in exact request">{request.files.map(file => <li key={file.id}>
            <strong>{file.filename}</strong> — {file.size} bytes<br /><code>SHA-256 {file.sha256}</code>
          </li>)}</ul>}
          {request.serialized_body != null && <pre className="custom-integration-approval-preview" aria-label="Serialized request body" tabIndex={0}>{typeof request.serialized_body === "string" ? request.serialized_body : JSON.stringify(request.serialized_body, null, 2)}</pre>}
          <pre className="custom-integration-approval-preview" aria-label="Exact request preview" tabIndex={0}>{JSON.stringify(request, null, 2)}</pre>
          {!!request.files?.length && <p>File hashes identify the selected contents. A changed, expired, or removed file fails closed; deny and select the file again for a new proposal.</p>}
          <p>To edit this request, deny it and ask for a new proposal. Approval allows this request only; it is not confirmation of remote success.</p>
          <p>The native runtime enforces expiry, cancellation, and integration revocation.</p>
          {error && <p role="alert">{error}</p>}
          {resolving && <p role="status">Submitting decision… Waiting for native acknowledgement.</p>}
        </div>
        <footer className="iac-approval-actions">
          <button type="button" className="iac-approval-cancel" disabled={resolving} onClick={() => onDecision(false)}>Deny</button>
          <button type="button" className="iac-approval-proceed" disabled={resolving} onClick={() => onDecision(true)}>Approve exact change</button>
        </footer>
      </div>
    </div>
  );
}
