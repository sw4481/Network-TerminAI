import { useEffect, useRef, useState } from 'react';
import {
  customIntegrationsActivate, customIntegrationsBuild, customIntegrationsConfigure,
  customIntegrationsList, customIntegrationsSave, customIntegrationsSetEnabled,
  customIntegrationsImport, customIntegrationsImportPublic, customIntegrationsBuilderStatus, customIntegrationsBuilderCancel, customIntegrationsClearCredentials,
  customIntegrationsTest, type CustomIntegrationDefinition, type CustomIntegrationRecord,
  type IntegrationDocument, type IntegrationNamedDocument, type IntegrationMessage, type CustomIntegrationScalar, type IntegrationBuilderJob, type IntegrationBuildResult, type IntegrationBuilderStatus, type CustomIntegrationOAuth, type CustomIntegrationCa,
} from '../../lib/customIntegrations';
import { agentsList } from '../../lib/tauri';
import { vault, type EnvelopeDto } from '../../lib/vault';
import { useAgentsStore } from '../../state/agentsStore';
import './IseSettingsTab.css';
import './CustomIntegrationsSettingsTab.css';

const authFields = {
  none: [], unsupported: [], api_key: [['api_key', 'API key']], bearer: [['token', 'Bearer token']],
  basic: [['username', 'Username'], ['password', 'Password']],
  oauth2_client_credentials: [['client_id', 'Client ID'], ['client_secret', 'Client secret']],
} satisfies Record<string, string[][]>;

const MAX_DOCUMENT_BYTES = 2 * 1024 * 1024;
const MAX_TOTAL_DOCUMENT_BYTES = 8 * 1024 * 1024;
const MAX_DOCUMENTS = 16;
const MAX_CA_BYTES = 256 * 1024;
const PAGE_SIZE = 100;
const DEFAULT_BUILD_REQUEST = 'Create an agent for all documented REST operations in the supplied specifications; ask for missing details.';

function proseReviewScope(item: CustomIntegrationRecord | null) {
  return item ? JSON.stringify([item.id, item.revision, item.builder?.prose_grounding?.digest]) : '';
}

function builderPending(status: IntegrationBuilderStatus | undefined) {
  return status === 'running' || status === 'cleanup_pending';
}

function tokenOrigin(url: string) {
  try { return new URL(url).origin; } catch { return 'Unresolved token origin'; }
}

function documentedServerUrls(servers: unknown): string[] {
  if (!Array.isArray(servers)) return [];
  return servers.flatMap((server: unknown) => {
    const url = typeof server === 'string' ? server
      : server && typeof server === 'object' && 'url' in server ? server.url : null;
    return typeof url === 'string' && url.trim() ? [url] : [];
  });
}

function fieldValues(definition: CustomIntegrationDefinition, record?: CustomIntegrationRecord) {
  const settings = record?.values.settings;
  return Object.fromEntries(definition.fields.filter(field => !field.secret).flatMap(field => {
    const key = field.source_id ?? field.key;
    const saved = field.source_id && settings && typeof settings === 'object' && !Array.isArray(settings)
      ? settings[key] : record?.values[key];
    const value = typeof saved === 'string' || typeof saved === 'number' || typeof saved === 'boolean' ? saved : field.default;
    return value === undefined ? [] : [[key, value]];
  })) as Record<string, CustomIntegrationScalar>;
}

// Pending-input identity only; native configuration remains the realm authority.
function credentialRealm(item: CustomIntegrationRecord | null) {
  return JSON.stringify({
    envelope: item?.values.vault_envelope_id, settings: item?.values.settings, choices: item?.values.auth,
    servers: item?.draft.servers, endpoint: item?.draft.endpoint_binding, legacyAuth: item?.draft.auth,
    fields: item?.draft.fields.map(field => ({ ...field, label: undefined })),
    operations: item?.draft.operations.map(operation => ({ id: operation.id, method: operation.method, path: operation.path,
      servers: operation.effective_servers, security: operation.effective_security, schemes: operation.security_schemes })),
    origins: item?.authentication?.api_origins,
    schemes: item?.authentication?.schemes.map(scheme => ({ ...scheme, configured: undefined })),
    alternatives: item?.authentication?.operations,
  });
}

function isContractSource(source: Record<string, unknown>) {
  return source.kind !== 'discovery' && source.kind !== 'discover';
}

function operationEvidencePreview(operation: CustomIntegrationDefinition['operations'][number], registry: CustomIntegrationDefinition['reference_evidence']) {
  let missing = false;
  const evidence = operation.source_evidence?.map(entry => {
    const row = entry && typeof entry === 'object' ? entry as Record<string, unknown> : {};
    if (typeof row.source === 'string' && typeof row.pointer === 'string' && typeof row.hash === 'string') return entry;
    const id = row.reference_id;
    const reference = typeof id === 'string' ? registry?.[id] : undefined;
    if (row.source_role === 'reference' && typeof id === 'string' && /^[a-f0-9]{64}$/i.test(id) && reference?.source_role === 'reference' &&
      typeof reference.source === 'string' && typeof reference.pointer === 'string' && /^[a-f0-9]{64}$/i.test(reference.hash) && Object.prototype.hasOwnProperty.call(reference, 'version')) {
      return { ...reference, reference_id: id };
    }
    missing = true;
    return { reference_id: id ?? null, source_role: 'reference', citation_error: 'Native reference citation is missing or malformed; reopen the draft. This slot is not primary evidence.' };
  });
  return { operation: evidence ? { ...operation, source_evidence: evidence } : operation, missing };
}

type BuilderOwner = {
  jobId: string; recordId: string | null; job: IntegrationBuilderJob; kind?: 'metadata' | 'import';
  cancelRequested?: boolean; polling?: boolean; recordRecovered?: boolean; cancelling?: boolean;
  previousDiscovery?: IntegrationNamedDocument[];
};

type ConnectionTestFeedback = {
  kind: 'connection-test'; attempt: string; phase: 'running' | 'passed' | 'failed';
  recordId: string; operationId: string | null; operation: string; revision: number;
  receipt?: string; message: string;
};

function ConnectionTestOutcome({ result, current, active }: { result: ConnectionTestFeedback; current: boolean; active: boolean }) {
  const element = useRef<HTMLElement>(null);
  useEffect(() => {
    if (!active) return;
    element.current?.scrollIntoView?.({ block: 'center' });
    if (result.phase !== 'running') element.current?.focus({ preventScroll: true });
  }, [result.attempt, result.phase, active]);
  return <section ref={element} tabIndex={-1} className={`ci-test-outcome ci-test-outcome-${result.phase}`} aria-label="Connection test result">
    <h4>{result.phase === 'running' ? 'Testing connection…' : result.phase === 'passed' ? 'Connection test passed' : 'Connection test failed'}</h4>
    <code>{result.operation}</code>
    <p role={result.phase === 'failed' ? 'alert' : 'status'}>{result.message}</p>
    {result.phase === 'passed' && !current && <p role="alert">This result is for an earlier saved configuration or selection. Save and test the current draft before activating.</p>}
    {result.phase !== 'running' && <small>Saved revision {result.revision}. This command returns a verification result, not the endpoint’s raw response body.</small>}
  </section>;
}

export default function CustomIntegrationsSettingsTab({ visible = true }: { visible?: boolean }) {
  const [definition, setDefinition] = useState<CustomIntegrationDefinition | null>(null);
  const [record, setRecord] = useState<CustomIntegrationRecord | null>(null);
  const [records, setRecords] = useState<CustomIntegrationRecord[]>([]);
  const [envelopes, setEnvelopes] = useState<EnvelopeDto[]>([]);
  const [envelopeId, setEnvelopeId] = useState('');
  const [reviewed, setReviewed] = useState<string[]>([]);
  const [message, setMessage] = useState('');
  const [url, setUrl] = useState('');
  const [docs, setDocs] = useState('');
  const [urlFormat, setUrlFormat] = useState<'discover' | 'structured' | 'prose'>('discover');
  const [pasteFormat, setPasteFormat] = useState<'structured' | 'prose'>('structured');
  const latestPaste = useRef({ text: docs, format: pasteFormat });
  useEffect(() => { latestPaste.current = { text: docs, format: pasteFormat }; }, [docs, pasteFormat]);
  const [uploads, setUploads] = useState<IntegrationNamedDocument[]>([]);
  const [sourcesChanged, setSourcesChanged] = useState(false);
  const [pastedAccepted, setPastedAccepted] = useState(false);
  const [collectionDocuments, setCollectionDocuments] = useState<IntegrationNamedDocument[] | null>(null);
  const [previousDiscovery, setPreviousDiscovery] = useState<IntegrationNamedDocument[]>([]);
  const [operationQuery, setOperationQuery] = useState('');
  const [operationPage, setOperationPage] = useState(0);
  const [history, setHistory] = useState<IntegrationMessage[]>([]);
  const [questions, setQuestions] = useState<string[]>([]);
  const [values, setValues] = useState<Record<string, CustomIntegrationScalar>>({});
  const [credentials, setCredentials] = useState<Record<string, string>>({});
  const [credentialNotice, setCredentialNotice] = useState('');
  const [schemeCredentials, setSchemeCredentials] = useState<Record<string, Record<string, string>>>({});
  const [authSelections, setAuthSelections] = useState<Record<string, number>>({});
  const [oauth, setOauth] = useState<Record<string, CustomIntegrationOAuth>>({});
  const [authenticationStale, setAuthenticationStale] = useState(false);
  const [endpoint, setEndpoint] = useState({ scope: '', url: '', httpAcknowledged: false, edited: false });
  const [confirmClear, setConfirmClear] = useState(false);
  const [replacementAcceptedKey, setReplacementAcceptedKey] = useState<string | null>(null);
  const [proseReview, setProseReview] = useState<{ scope: string; checked: boolean; changed: boolean } | null>(null);
  const [caOrigin, setCaOrigin] = useState('');
  const [caChanges, setCaChanges] = useState<Record<string, CustomIntegrationCa & { name?: string; bytes?: number }>>({});
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(true);
  const [builderJob, setBuilderJob] = useState<IntegrationBuilderJob | null>(null);
  const [cancellingJob, setCancellingJob] = useState(false);
  const activeJob = useRef<BuilderOwner | null>(null);
  const jobs = useRef(new Map<string, BuilderOwner>());
  const recordCache = useRef<CustomIntegrationRecord[]>([]);
  const selection = useRef(0);
  const editEpoch = useRef(0);
  const mounted = useRef(true);
  const generating = builderPending(builderJob?.status);
  const publicImporting = generating && activeJob.current?.kind === 'import';
  const builderProgress = builderJob?.status === 'cleanup_pending'
    ? `Native process cleanup is pending${builderJob.phase === 'cancelling' || builderJob.phase === 'finishing' ? ` (${builderJob.phase})` : ''}. Process termination is not confirmed. ${builderJob.cleanup_error || builderJob.error || 'Status will retry; cancellation remains available.'}`
    : builderJob?.phase === 'collecting_sources' ? 'Collecting public specifications and explicitly supplied documentation…'
      : builderJob?.phase || 'Working on the saved builder operation…';
  const [status, setStatus] = useState<string | ConnectionTestFeedback>('');
  const [error, setError] = useState<string | null>(null);
  const [listErrors, setListErrors] = useState<{ integrations?: string; envelopes?: string }>({});
  const [step, setStep] = useState(1);
  const wizard = useRef<HTMLDivElement>(null);
  const steps = ['Describe', 'Review', 'Connect', 'Test', 'Activate'];
  function navigate(next: number) {
    setStep(next);
    const scroller = wizard.current?.closest('.settings-content');
    if (scroller) scroller.scrollTop = 0;
  }
  useEffect(() => {
    wizard.current?.querySelector<HTMLElement>(`[data-step-title="${step}"]`)?.focus({ preventScroll: true });
  }, [step]);
  const hasPendingReplacement = record?.has_pending_replacement ?? Boolean(record?.active && record.active_revision !== record.revision);
  const replacementReviewKey = record ? JSON.stringify([record.id, record.revision, record.active_revision, hasPendingReplacement, record.test_receipt, record.replacement_review]) : null;
  const replacementAccepted = Boolean(record?.replacement_review) && replacementAcceptedKey === replacementReviewKey && !dirty;
  const alreadyInstalled = Boolean(record?.active && !hasPendingReplacement);
  const coverage = definition?.coverage;
  const grounding = record?.builder?.prose_grounding;
  const proseDraft = coverage?.kind === 'prose_unproven' || Boolean(grounding) || Boolean(definition?.operations.some(operation => operation.prose_grounded));
  const proseReady = proseDraft && coverage?.kind === 'prose_unproven' && coverage.complete === false &&
    coverage.extraction_complete === true && coverage.structured_complete === true && Array.isArray(coverage.blocking_gaps) && coverage.blocking_gaps.length === 0 &&
    Boolean(definition?.operations.length) && grounding?.matches_draft === true && /^[a-f0-9]{64}$/i.test(grounding.digest) &&
    grounding.extraction_complete === true && grounding.structured_complete === true && Array.isArray(grounding.blocking_gaps) && grounding.blocking_gaps.length === 0;
  const proseScope = proseReviewScope(record);
  const proseAcknowledged = proseReview?.scope === proseScope && proseReview.checked;
  const proseAckChanged = proseReview?.scope === proseScope && proseReview.changed;
  const savedProseAcknowledgement = record?.values.prose_inventory_ack === true && record.values.prose_inventory_revision === record.revision;
  const coverageAllowsActivation = proseDraft ? proseReady && proseAcknowledged && savedProseAcknowledgement && !proseAckChanged : coverage?.complete !== false;
  const authentication = authenticationStale ? undefined : record?.authentication;
  const endpointOptions = authentication?.endpoint_options ?? [];
  const endpointOption = endpointOptions.find(option => option.scope === endpoint.scope);
  const showEndpoint = Boolean(endpointOptions.length || definition?.endpoint_binding_required || definition?.endpoint_binding || record?.active?.endpoint_binding || authentication?.endpoint_binding_required);
  const endpointUnavailable = Boolean(authentication?.endpoint_binding_error || ((authentication?.endpoint_binding_required || definition?.endpoint_binding_required) && !definition?.endpoint_binding));
  const endpointNeedsConfirmation = Boolean(showEndpoint && record && !authenticationStale && (endpointUnavailable || endpoint.edited || !authentication?.api_origins.length));
  let parsedEndpoint: URL | null = null;
  try { parsedEndpoint = new URL(endpoint.url.trim()); } catch { /* Native validation remains authoritative. */ }
  const endpointIsHttp = parsedEndpoint?.protocol === 'http:';
  const endpointValid = Boolean(parsedEndpoint && ['http:', 'https:'].includes(parsedEndpoint.protocol) && !parsedEndpoint.username && !parsedEndpoint.password && !parsedEndpoint.search && !parsedEndpoint.hash);
  const boundCandidateEndpoint = Boolean(definition?.endpoint_binding && !endpointUnavailable && authentication?.api_origins.length);
  const authenticationMethods = new Map<string, { label: string; selections: Record<string, number> }>();
  for (const operation of authentication?.operations ?? []) {
    for (const alternative of operation.alternatives.filter(choice => choice.supported)) {
      const key = JSON.stringify([[...alternative.scheme_ids].sort(), Object.entries(alternative.scopes ?? {}).sort(([a], [b]) => a.localeCompare(b)).map(([id, scopes]) => [id, [...scopes].sort()])]);
      const label = alternative.scheme_ids.map(id => {
        const scheme = authentication?.schemes.find(item => item.id === id);
        const name = scheme ? { basic: 'Basic', api_key: 'API key', bearer: 'Bearer token', oauth2: 'OAuth 2.0', unsupported: 'Unsupported' }[scheme.type] : id;
        return scheme?.name ? `${name} (${scheme.name})` : name;
      }).join(' + ') || 'Public / no credentials';
      const method = authenticationMethods.get(key) ?? { label, selections: {} };
      method.selections[operation.id] = alternative.index;
      authenticationMethods.set(key, method);
    }
  }
  const operationsNeedingAuthentication = authentication?.operations.filter(operation => operation.alternatives.some(choice => choice.supported)) ?? [];
  const missingAuthentication = operationsNeedingAuthentication.filter(operation => !operation.alternatives.some(choice => choice.supported && choice.index === authSelections[operation.id])).length;
  const commonAuthentication = [...authenticationMethods].find(([, method]) => Object.keys(method.selections).length === operationsNeedingAuthentication.length && Object.entries(method.selections).every(([id, index]) => authSelections[id] === index))?.[0] ?? '';
  const selectedSchemeIds = new Set(authentication?.operations.flatMap(operation =>
    operation.alternatives.find(alternative => alternative.index === authSelections[operation.id] && alternative.supported)?.scheme_ids ?? []) ?? []);
  const selectedSchemes = authentication?.schemes.filter(scheme => selectedSchemeIds.has(scheme.id)) ?? [];
  const selectedPublicAuthentication = selectedSchemes.length === 0 && authentication?.operations.some(operation =>
    operation.alternatives.some(alternative => alternative.supported && alternative.scheme_ids.length === 0 && alternative.index === authSelections[operation.id]));
  const authenticationUnavailable = authentication
    ? !authentication.configured || authentication.requires_reentry || (selectedSchemes.length > 0 && !authentication.vault_unlocked)
    : definition?.auth.type === 'unsupported';
  const baseDestinations = documentedServerUrls(definition?.servers);
  const destinations = [...new Set([...baseDestinations, ...(definition?.operations.flatMap(operation => documentedServerUrls(operation.effective_servers)) ?? [])])];
  const testCandidates = definition?.operations.filter(operation =>
    ['GET', 'POST'].includes(operation.method) && !operation.unsupported_reason &&
    ((operation.effective_servers === undefined ? baseDestinations.length > 0 : documentedServerUrls(operation.effective_servers).length > 0) || boundCandidateEndpoint) &&
    (operation.connection_test_without_arguments ?? !operation.parameters?.length) && !(operation.request_body && typeof operation.request_body === 'object' &&
      'required' in operation.request_body && operation.request_body.required === true)) ?? [];
  const testOperations = testCandidates.filter(operation => reviewed.includes(operation.id));
  const testCandidate = testCandidates.find(operation => operation.id === definition?.test_operation);
  const testOperation = testOperations.find(operation => operation.id === definition?.test_operation)?.id ?? null;
  const testFeedback = typeof status === 'object' && status.recordId === record?.id ? status : null;
  const testFeedbackCurrent = Boolean(testFeedback?.phase === 'passed' && record?.tested && record.test_receipt && record.test_receipt === testFeedback.receipt && record.revision === testFeedback.revision && definition?.test_operation === testFeedback.operationId && !dirty);
  function credentialEntryRequired(configured: boolean) {
    return !configured || envelopeId !== (record?.values.vault_envelope_id ?? '');
  }
  const vaultRequired = authentication ? selectedSchemes.length > 0 : Boolean(definition && !['none', 'unsupported'].includes(definition.auth.type));
  const connectionRequirements: string[] = [];
  if (!testCandidate) connectionRequirements.push('Choose an initial safe read operation.');
  else if (!testOperation) connectionRequirements.push(`Review ${testCandidate.method} ${testCandidate.path} as non-mutating.`);
  if (vaultRequired && !envelopeId) connectionRequirements.push('Select an unlocked vault envelope.');
  if (missingAuthentication) connectionRequirements.push(`Choose a documented authentication method for ${missingAuthentication} operations.`);
  for (const field of definition?.fields ?? []) {
    if (field.required && !field.secret && values[field.source_id ?? field.key] === undefined) connectionRequirements.push(`Set ${field.label}.`);
  }
  for (const scheme of selectedSchemes) {
    if (credentialEntryRequired(scheme.configured)) {
      for (const field of scheme.fields) {
        if (!schemeCredentials[scheme.id]?.[field.name]?.length) connectionRequirements.push(`Enter ${field.label}.`);
      }
    }
  }
  const testBlockReason = busy ? 'Wait for the current action to finish.' : generating ? 'Wait for generation or cancellation to finish.'
    : endpoint.edited || endpointUnavailable ? 'Save a confirmed API endpoint in Connect before testing.'
      : !record?.configured ? 'Save the connection in Connect before testing; selecting a vault alone does not configure it.'
        : !testOperation ? 'Choose and explicitly review an initial safe read before testing.'
          : authenticationUnavailable ? authentication?.requires_reentry ? 'Save the required credential changes in Connect before testing.'
            : selectedSchemes.length && !authentication?.vault_unlocked ? 'Unlock the selected vault, then save the connection in Connect to refresh its status.'
              : 'Save the required authentication settings in Connect before testing.'
            : dirty ? 'Save the changed connection settings or test selection before testing.' : null;
  const search = operationQuery.trim().toLowerCase();
  const matchingOperations = definition?.operations.filter(operation =>
    [operation.id, operation.method, operation.path, operation.summary, operation.unsupported_reason]
      .some(value => value?.toLowerCase().includes(search))) ?? [];
  const page = Math.min(operationPage, Math.max(0, Math.ceil(matchingOperations.length / PAGE_SIZE) - 1));
  const visibleOperations = matchingOperations.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE);
  const previewDefinition = definition && { ...definition, fields: definition.fields.map(field => field.secret
    ? { ...field, default: undefined, enum: undefined, schema: undefined } : field) };
  const primaryInputs = uploads.filter(isContractSource);
  const sourceInputCount = primaryInputs.length + Number(Boolean(docs.trim()) && !pastedAccepted) + Number(Boolean(url.trim()));
  const emptySourceReplacement = sourcesChanged && Boolean(record?.builder?.documents.length) && sourceInputCount === 0;
  const hasProseSources = uploads.some(source => source.kind === 'prose') || Boolean(docs.trim() && !pastedAccepted && pasteFormat === 'prose') || Boolean(url.trim() && urlFormat === 'prose') || (!sourcesChanged && Boolean(record?.builder?.documents.some(source => source.kind === 'prose')));
  const hasDiscoverySources = urlFormat === 'discover' && (Boolean(url.trim()) || uploads.some(source => source.kind === 'discover' || source.kind === 'discovery') || (!sourcesChanged && Boolean(record?.builder?.documents.some(source => source.kind === 'discover' || source.kind === 'discovery'))));
  const evidenceDocuments = collectionDocuments ?? uploads;
  const currentDiscoveryEvidence = evidenceDocuments.filter(source => source.kind === 'discovery');
  const showingPreviousDiscovery = generating && previousDiscovery.length > 0;
  const discoveryEvidence = showingPreviousDiscovery ? previousDiscovery : currentDiscoveryEvidence;
  const savedDiscoveryRequests = evidenceDocuments.filter(source => source.kind === 'discover');
  const discoverySeed = discoveryEvidence[0]?.original_url ?? discoveryEvidence[0]?.source_uri ?? savedDiscoveryRequests[0]?.original_url;
  const discoveryNeedsRefetch = Boolean(discoveryEvidence.length || savedDiscoveryRequests.length) && !uploads.some(source => source.kind !== 'discovery' && source.kind !== 'discover' && source.text?.trim() && !source.source_collection_error) && !sourcesChanged && !(docs.trim() && !pastedAccepted);
  const documentEvidence = evidenceDocuments.filter(isContractSource).flatMap(source => source.source_provenance ?? []);
  const sourceErrors = evidenceDocuments.filter(source => source.source_collection_error);
  const hasLatestSourceEvidence = collectionDocuments !== null;
  const sourceEvidence = hasLatestSourceEvidence ? documentEvidence : definition?.source_provenance ?? [];
  const incompleteSourceCollection = sourceErrors.length > 0 || sourceEvidence.some(item => ['failed', 'blocked', 'limit'].includes(item.status));
  const unvisitedLinks = [...new Map([...(coverage?.unvisited_links ?? []), ...evidenceDocuments.flatMap(source => source.unvisited_links ?? [])].map(link => [`${link.url}:${link.status}`, link])).values()];
  const linkLimitReached = coverage?.discovered_link_limit_reached || evidenceDocuments.some(source => source.discovered_link_limit_reached);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; activeJob.current = null; jobs.current.clear(); };
  }, []);

  useEffect(() => {
    if (!visible) return;
    let active = true;
    customIntegrationsList().then(items => {
      if (!active) return;
      cacheRecords(items);
      setListErrors(current => ({ ...current, integrations: undefined }));
    }).catch(() => { if (active) setListErrors(current => ({ ...current, integrations: 'Could not load integrations. Reopen this page to retry.' })); });
    vault.listEnvelopes().then(items => {
      if (!active) return;
      setEnvelopes(items);
      setListErrors(current => ({ ...current, envelopes: undefined }));
    }).catch(() => { if (active) setListErrors(current => ({ ...current, envelopes: 'Could not load vault envelopes. Open the Vault view and reopen this page to retry.' })); });
    return () => { active = false; };
  }, [visible]);

  useEffect(() => {
    const timer = window.setInterval(() => jobs.current.forEach(owner => void pollBuilderJob(owner)), 1000);
    return () => window.clearInterval(timer);
  }, []);

  async function pollBuilderJob(owner: BuilderOwner) {
    if (owner.polling || !builderPending(owner.job.status) || jobs.current.get(owner.jobId) !== owner) return;
    owner.polling = true;
    try {
      let result = await customIntegrationsBuilderStatus(owner.jobId);
      if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status) || !result || result.job_id !== owner.jobId) return;
      if (result.record_id && !owner.recordRecovered) {
        owner.recordId = result.record_id;
        const items = await refreshRecords();
        if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status)) return;
        const persisted = items.find(item => item.id === owner.recordId);
        owner.recordRecovered = Boolean(persisted);
        if (persisted?.builder?.job_id === owner.jobId && !builderPending(persisted.builder.status)) {
          applyBuilderJob({ job_id: owner.jobId, status: persisted.builder.status, error: persisted.builder.error, record: persisted }, owner);
          return;
        }
        if (persisted && activeJob.current === owner) applyBuilderRecord(persisted, true);
      }
      if ((result.status === 'running' || (result.status === 'cleanup_pending' && result.phase !== 'cancelling')) && owner.cancelRequested && !owner.cancelling) {
        result = await customIntegrationsBuilderCancel(owner.jobId);
        if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status) || result.job_id !== owner.jobId) return;
      }
      applyBuilderJob(result, owner);
    } catch {
      if (mounted.current && jobs.current.get(owner.jobId) === owner && builderPending(owner.job.status)) {
        owner.job = { ...owner.job, phase: owner.cancelRequested
          ? 'Cancellation requested; acknowledgement unavailable. Generation may still be running; status and cancellation will retry.'
          : 'Progress unavailable; generation may still be running. Status will retry.' };
        if (activeJob.current === owner) setBuilderJob(owner.job);
      }
    } finally { owner.polling = false; }
  }

  function cacheRecords(items: CustomIntegrationRecord[]) {
    const merged = new Map(recordCache.current.map(item => [item.id, item]));
    for (let item of items) {
      const knownJob = item.builder && jobs.current.get(item.builder.job_id)?.job;
      if (item.builder && builderPending(item.builder.status) && knownJob && !builderPending(knownJob.status) && knownJob.status !== 'unknown') {
        item = { ...item, builder: { ...item.builder, status: knownJob.status, error: knownJob.error } };
      }
      const previous = merged.get(item.id);
      if (previous && (previous.revision > item.revision || (previous.builder && item.builder && (
        previous.builder.generation > item.builder.generation ||
        (previous.builder.job_id === item.builder.job_id && (
          (!builderPending(previous.builder.status) && builderPending(item.builder.status)) ||
          (previous.builder.status === 'cleanup_pending' && item.builder.status === 'running')
        ))
      )))) continue;
      merged.set(item.id, item);
    }
    recordCache.current = [...merged.values()];
    setRecords(recordCache.current);
    for (const item of recordCache.current) {
      if (!item.builder || !builderPending(item.builder.status)) continue;
      const existing = jobs.current.get(item.builder.job_id);
      if (existing) existing.recordId = item.id;
      else jobs.current.set(item.builder.job_id, { jobId: item.builder.job_id, recordId: item.id,
        job: { job_id: item.builder.job_id, status: item.builder.status, phase: item.builder.phase, cleanup_error: item.builder.cleanup_error, error: item.builder.error } });
    }
    return recordCache.current;
  }
  async function refreshRecords(stillRelevant = () => true) {
    const items = await customIntegrationsList();
    return mounted.current && stillRelevant() ? cacheRecords(items) : recordCache.current;
  }
  function restoreAuthentication(item: CustomIntegrationRecord | null) {
    setAuthSelections(Object.fromEntries(item?.authentication?.operations.filter(operation => operation.selection !== null).map(operation => [operation.id, operation.selection!]) ?? []));
    setOauth(Object.fromEntries(item?.authentication?.schemes.filter(scheme => scheme.oauth).map(scheme => {
      const documented = scheme.oauth!;
      const saved = item?.values.auth?.oauth?.[scheme.id];
      const compatible = saved && documented.token_urls.includes(saved.token_url) && documented.client_auth.includes(saved.client_auth) && saved.scopes.every(scope => documented.scopes.includes(scope));
      return [scheme.id, compatible ? { ...saved, scopes: [...saved.scopes] }
        : { token_url: documented.token_url, client_auth: documented.client_auth[0] ?? 'basic', scopes: [], reviewed: false }];
    }) ?? []));
    setSchemeCredentials({}); setAuthenticationStale(false); setConfirmClear(false);
    setCaOrigin(item?.authentication?.ca_origins[0] ?? ''); setCaChanges({});
  }
  function updateRecord(item: CustomIntegrationRecord) {
    const accepted = cacheRecords([item]).find(saved => saved.id === item.id) ?? item;
    setRecord(accepted);
    return accepted;
  }
  function restoreSourceSnapshots(documents: IntegrationDocument[] | undefined, preserveInputs = false) {
    const named = (documents ?? []).filter((source): source is IntegrationNamedDocument => 'name' in source);
    setUploads(named); setCollectionDocuments(documents ? named : null);
    setSourcesChanged(current => preserveInputs && !documents?.length ? current : false);
    if (preserveInputs) setPastedAccepted(named.some(source => source.name === 'Pasted documentation' && source.text === latestPaste.current.text && (source.kind === 'prose' ? 'prose' : 'structured') === latestPaste.current.format));
    else {
      setDocs(''); setUrl(''); setPastedAccepted(false);
      const publicSource = documents?.find(source => typeof source.original_url === 'string' || typeof source.url === 'string');
      setUrlFormat(!publicSource || publicSource.kind === 'discover' || publicSource.kind === 'discovery' || publicSource.discovered_contract === true ? 'discover' : publicSource.kind === 'prose' ? 'prose' : 'structured');
      setPasteFormat(named.find(source => source.name === 'Pasted documentation')?.kind === 'prose' ? 'prose' : 'structured');
    }
  }
  function restoreProseReview(item: CustomIntegrationRecord | null) {
    setProseReview({ scope: proseReviewScope(item), checked: Boolean(item?.builder?.prose_grounding?.matches_draft && item.values.prose_inventory_ack === true && item.values.prose_inventory_revision === item.revision), changed: false });
  }
  function restoreEndpoint(item: CustomIntegrationRecord | null) {
    const binding = item?.draft.endpoint_binding;
    const options = item?.authentication?.endpoint_options ?? [];
    setEndpoint({ scope: binding?.server_scope ?? (options.length === 1 ? options[0].scope : ''), url: binding?.api_base_url ?? '', httpAcknowledged: binding?.insecure_http_acknowledged === true, edited: false });
  }
  function showRecord(item: CustomIntegrationRecord | null, resumeStep = true) {
    setReplacementAcceptedKey(null); restoreProseReview(item); restoreEndpoint(item);
    setRecord(item); setDefinition(item?.draft ?? null); restoreAuthentication(item);
    setEnvelopeId(typeof item?.values.vault_envelope_id === 'string' ? item.values.vault_envelope_id : '');
    setReviewed(Array.isArray(item?.values.reviewed_reads) ? item.values.reviewed_reads : []);
    setValues(item ? fieldValues(item.draft, item) : {}); setCredentials({}); setCredentialNotice('');
    setHistory(item?.builder?.messages ?? []); setQuestions(item?.builder?.questions ?? []);
    setMessage(''); restoreSourceSnapshots(item?.builder?.documents);
    setOperationQuery(''); setOperationPage(0);
    setError(item?.builder?.error ?? (item?.builder?.status === 'interrupted' ? 'Generation was interrupted. Review the saved conversation and retry.' : null));
    setStatus(''); setDirty(false); setCancellingJob(false);
    if (resumeStep) setStep(!item?.draft.operations.length ? 1 : item.active && !(item.has_pending_replacement ?? item.active_revision !== item.revision) ? 5 : item.tested && item.test_receipt ? 5 : item.configured && !item.authentication?.requires_reentry ? 4 : 2);
    const owner = [...jobs.current.values()].reverse().find(candidate => candidate.recordId === (item?.id ?? null) && builderPending(candidate.job.status));
    activeJob.current = owner ?? null; setPreviousDiscovery(owner?.previousDiscovery ?? []);
    setCancellingJob(Boolean(owner?.cancelling));
    setBuilderJob(owner?.job ?? (item?.builder ? { job_id: item.builder.job_id, status: item.builder.status, phase: item.builder.phase, cleanup_error: item.builder.cleanup_error, error: item.builder.error } : null));
  }
  function openRecord(id: string) {
    const version = ++selection.current;
    const cached = recordCache.current.find(item => item.id === id) ?? null;
    showRecord(cached);
    const edits = editEpoch.current;
    void refreshRecords(() => selection.current === version).then(items => {
      if (!mounted.current || selection.current !== version) return;
      const fresh = items.find(item => item.id === id);
      const owner = activeJob.current;
      if (fresh?.builder && owner?.recordId === id && fresh.builder.job_id === owner.jobId && !builderPending(fresh.builder.status)) {
        applyBuilderJob({ job_id: owner.jobId, status: fresh.builder.status, error: fresh.builder.error, record: fresh }, owner);
      } else if (fresh && (owner?.recordId === id || builderPending(fresh.builder?.status))) showRecord(fresh, false);
      else if (fresh) {
        if (editEpoch.current === edits) showRecord(fresh, false);
        else {
          setRecord(fresh);
          if (credentialRealm(cached) !== credentialRealm(fresh) || (fresh.authentication?.requires_reentry && !cached?.authentication?.requires_reentry)) {
            clearPendingCredentials(); setAuthenticationStale(true); setDirty(true);
            setCredentialNotice('The credential realm changed externally; pending credentials were cleared. Reopen this integration to review native destinations/authentication, or save your draft for a new native review.');
          }
        }
      }
    }).catch(() => {
      if (mounted.current && selection.current === version) setError(activeJob.current
        ? 'Could not refresh the running draft. Its job is still tracked; retry reopening it or check status.'
        : 'Could not refresh native authentication status. Pending inputs are unchanged; retry selecting this integration.');
    });
  }
  async function perform(work: () => Promise<void>) {
    setBusy(true); setError(null); setStatus('');
    try { await work(); } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  }
  function validateSources(sources: { name: string; size: number }[], includeUrl = Boolean(url.trim())) {
    if (sources.length + Number(includeUrl) > MAX_DOCUMENTS) throw new Error('Use at most 16 documents per import. Remove a source and retry; the current draft is unchanged.');
    if (sources.some(source => source.size > MAX_DOCUMENT_BYTES)) throw new Error('Each document is limited to 2 MiB of UTF-8 text. Remove or reduce the source and retry; the current draft is unchanged.');
    if (sources.reduce((total, source) => total + source.size, 0) > MAX_TOTAL_DOCUMENT_BYTES) throw new Error('Documents are limited to 8 MiB combined. Remove a source and retry; the current draft is unchanged.');
  }
  async function uploadFiles(files: File[]) {
    if (!files.length) return;
    await perform(async () => {
      if (files.some(file => !/\.(json|ya?ml|txt|md|markdown|html?)$/i.test(file.name))) throw new Error('Choose OpenAPI/Swagger JSON/YAML or UTF-8 text, Markdown or HTML. PDF/binary needs a text export; no OCR or document execution is used.');
      const existing = [...uploads, ...(docs.trim() && !pastedAccepted ? [{ name: 'Pasted documentation', text: docs }] : [])];
      validateSources([...existing.filter(isContractSource).map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })), ...files]);
      const documents = await Promise.all(files.map(file => new Promise<IntegrationNamedDocument>((resolve, reject) => {
        const prose = /\.(txt|md|markdown|html?)$/i.test(file.name);
        const reader = new FileReader();
        reader.onload = () => {
          try {
            const text = prose ? new TextDecoder('utf-8', { fatal: true }).decode(reader.result as ArrayBuffer) : String(reader.result ?? '');
            if (prose && (text.includes('\0') || text.startsWith('%PDF-'))) throw new Error('Binary documentation');
            resolve({ name: file.name, text, ...(prose ? { kind: 'prose' } : {}) });
          } catch { reject(new Error(`Could not read ${file.name} as UTF-8 text. Export PDF/binary to text, Markdown or HTML; the existing sources are unchanged.`)); }
        };
        reader.onerror = () => reject(new Error(`Could not read ${file.name}. Reselect the file and retry.`));
        reader.onabort = () => reject(new Error(`Reading ${file.name} was cancelled. Reselect the file and retry.`));
        if (prose) reader.readAsArrayBuffer(file); else reader.readAsText(file);
      })));
      validateSources([...existing, ...documents].filter(isContractSource).map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })));
      setUploads(current => [...current, ...documents]); setSourcesChanged(true);
    });
  }
  async function uploadPublicCa(file: File | undefined) {
    if (!file || !authentication) return;
    const version = selection.current;
    const origin = caOrigin;
    await perform(async () => {
      if (!authentication.ca_origins.includes(origin)) throw new Error('Choose a native-known API or token origin before selecting a public CA.');
      if (file.size > MAX_CA_BYTES) throw new Error('Server certificate files are limited to 256 KiB. Select a smaller certificate-only PEM file.');
      const pem = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result ?? ''));
        reader.onerror = () => reject(new Error('Could not read the public CA file. Reselect it and retry.'));
        reader.onabort = () => reject(new Error('Public CA reading was cancelled. Reselect the file and retry.'));
        reader.readAsText(file);
      });
      const bytes = new TextEncoder().encode(pem).byteLength;
      if (bytes > MAX_CA_BYTES) throw new Error('Server certificate files are limited to 256 KiB of UTF-8 PEM text.');
      const blocks = pem.match(/-----BEGIN [^-\r\n]+-----/g) ?? [];
      if (blocks.length > 8) throw new Error('Use at most 8 public server certificates per origin.');
      if (!blocks.length || blocks.some(block => block !== '-----BEGIN CERTIFICATE-----') || pem.replace(/-----BEGIN CERTIFICATE-----[\s\S]*?-----END CERTIFICATE-----/g, '').trim()) {
        throw new Error('Select public server certificates or a CA bundle only. Private keys, client-identity material and non-certificate PEM data are not accepted.');
      }
      if (!mounted.current || selection.current !== version) return;
      setCaChanges(current => ({ ...current, [origin]: { origin, ca_pem: pem, name: file.name, bytes } })); setDirty(true);
    });
  }
  function builderDocuments(metadataRevision = false): IntegrationDocument[] {
    if (emptySourceReplacement) throw new Error('Add at least one replacement source or discard source edits and reuse saved sources. Empty documents means reuse, not deletion.');
    const pendingPaste = Boolean(docs.trim() && !pastedAccepted);
    if (metadataRevision && record?.id && !sourcesChanged && !pendingPaste) return [];
    const sources = [...uploads, ...(pendingPaste ? [{ name: 'Pasted documentation', text: docs, ...(pasteFormat === 'prose' ? { kind: 'prose' as const } : {}) }] : [])];
    const includeUrl = Boolean(url.trim() && (!metadataRevision || sourcesChanged));
    validateSources(sources.filter(isContractSource).map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })), includeUrl);
    return [...(includeUrl ? [{ url: url.trim(), ...(urlFormat !== 'structured' ? { kind: urlFormat } : {}) }] : []), ...sources.filter(isContractSource)];
  }
  function clearPendingCredentials() {
    setCredentials({}); setSchemeCredentials({});
    setCredentialNotice('Re-enter any unsaved credentials before configuring this replaced draft. Stored active credentials remain in the vault; they were not copied.');
  }
  function invalidatePendingRealmCredentials() {
    clearPendingCredentials();
    setCredentialNotice('The credential realm changed. Re-enter unsaved credentials for the selected envelope and fixed settings; stored values are not refilled.');
    setDirty(true);
  }
  function changeAuthentication(patch: Record<string, number | undefined>) {
    setAuthSelections(current => {
      const next = { ...current };
      for (const [id, index] of Object.entries(patch)) {
        if (index === undefined) delete next[id]; else next[id] = index;
      }
      return next;
    });
    clearPendingCredentials();
    setOauth(current => Object.fromEntries(Object.entries(current).map(([id, config]) => [id, { ...config, reviewed: false }])));
    setDirty(true);
  }
  function changeOAuth(id: string, patch: Partial<CustomIntegrationOAuth>) {
    setOauth(current => ({ ...current, [id]: { ...current[id], ...patch, reviewed: false } }));
    clearPendingCredentials(); setDirty(true);
  }
  function applyBuilderRecord(item: CustomIntegrationRecord, preserveSourceInputs = false) {
    item = cacheRecords([item]).find(saved => saved.id === item.id) ?? item;
    setRecord(item); setDefinition(item.draft); restoreAuthentication(item); restoreEndpoint(item); clearPendingCredentials();
    if (activeJob.current) activeJob.current.recordId = item.id;
    setValues(current => ({ ...fieldValues(item.draft, item), ...current }));
    setReviewed(Array.isArray(item.values.reviewed_reads) ? item.values.reviewed_reads : []);
    if (item.builder) {
      setHistory(item.builder.messages); setQuestions(item.builder.questions);
      restoreSourceSnapshots(item.builder.documents, preserveSourceInputs);
    }
    setOperationQuery(''); setOperationPage(0);
  }
  function applyBuilderJob(job: IntegrationBuilderJob, owner = jobs.current.get(job.job_id)) {
    if (!mounted.current || !owner || jobs.current.get(job.job_id) !== owner || !builderPending(owner.job.status)) return;
    const visible = activeJob.current === owner;
    if (owner.job.status === 'cleanup_pending' && job.status === 'running') return;
    if (job.status === 'unknown') {
      owner.job = { ...owner.job, phase: owner.cancelRequested
        ? 'Cancellation requested; native acknowledgement is pending. Generation may still be running; cancellation will retry.'
        : 'Job status is unknown; generation may still be running. Status will retry; you may retry cancellation.' };
      if (visible) setBuilderJob(owner.job);
      return;
    }
    owner.job = job.status === 'cleanup_pending'
      ? { ...job, record: null }
      : job.status === 'running' ? owner.cancelRequested ? { ...job, phase: 'Cancellation requested; waiting for native acknowledgement.' } : job
        : { job_id: job.job_id, status: job.status, error: job.error };
    if (builderPending(job.status)) owner.recordId = job.record_id ?? job.record?.id ?? owner.recordId;
    if (visible) setBuilderJob(owner.job);
    if (builderPending(job.status)) return;
    owner.previousDiscovery = undefined;
    if (visible) setPreviousDiscovery([]);
    const resultRecord = job.record && (!job.record.builder || job.record.builder.job_id === job.job_id) ? job.record : null;
    if (resultRecord) { owner.recordId = resultRecord.id; cacheRecords([resultRecord]); }
    else cacheRecords(recordCache.current);
    if (!visible) { void refreshRecords().catch(() => {}); return; }
    activeJob.current = null; setCancellingJob(false);
    if (resultRecord) applyBuilderRecord(resultRecord, job.status !== 'completed');
    if (job.status === 'completed') {
      setProseReview(resultRecord ? { scope: proseReviewScope(resultRecord), checked: false, changed: true } : null);
      setStatus(resultRecord?.draft.operations.length
        ? owner.kind === 'import' ? 'Catalog imported. Review the APIs that were found.' : 'Draft built. Review the API catalog next.'
        : 'Documentation processed. Answer any questions in Describe to continue.');
      if (owner.kind !== 'import') setMessage(''); setDirty(true);
      if (resultRecord?.draft.operations.length) navigate(2);
    } else if (job.status === 'cancelled') setStatus(`${owner.kind === 'import' ? 'Source import' : 'Generation'} cancelled; no remote rollback was performed. The installed integration is unchanged.`);
    else setError(job.error ?? job.record?.builder?.error ?? `${owner.kind === 'import' ? 'Source import' : 'Generation'} ${job.status}. Review the saved draft and retry.`);
  }
  function applyImportedDefinition(result: IntegrationBuildResult) {
    setQuestions(result.questions); setCollectionDocuments(null);
    if (result.definition) {
      setProseReview(null); restoreEndpoint(null);
      setDefinition(result.definition); setValues(fieldValues(result.definition)); clearPendingCredentials(); setAuthenticationStale(true); setCaChanges({}); setCaOrigin('');
      setReviewed([]); setDirty(true); setOperationQuery(''); setOperationPage(0);
      if (result.definition.operations.length) navigate(2);
    }
  }
  async function importCatalog() {
    if (activeJob.current || busy || hasProseSources || hasDiscoverySources) return;
    let documents: IntegrationDocument[];
    try { documents = builderDocuments(); } catch (cause) { setError(String(cause)); return; }
    if (documents.some(source => !('name' in source) && 'url' in source)) { await build('import', documents); return; }
    await perform(async () => {
      const result = await customIntegrationsImport(documents);
      applyImportedDefinition(result);
      setStatus(result.reply || 'Catalog imported. Review coverage before configuring or activating.');
    });
  }
  async function refetchDiscovery() {
    if (!discoverySeed || busy || generating) return;
    const independent = uploads.filter(source => isContractSource(source) && !source.discovered_contract);
    const pendingPaste = docs.trim() && !pastedAccepted ? [{ name: 'Pasted documentation', text: docs, ...(pasteFormat === 'prose' ? { kind: 'prose' as const } : {}) }] : [];
    try { validateSources([...independent, ...pendingPaste].map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })), true); }
    catch (cause) { setError(String(cause)); return; }
    await build('metadata', [{ url: discoverySeed, kind: 'discover' }, ...independent, ...pendingPaste]);
  }
  async function build(kind: 'metadata' | 'import' = 'metadata', suppliedDocuments?: IntegrationDocument[]) {
    if (activeJob.current || busy) return;
    if (kind === 'metadata' && discoveryNeedsRefetch && !suppliedDocuments) { setError('Bounded navigation is not an exact replay source. Explicitly refetch discovery or supply a complete specification.'); return; }
    let documents: IntegrationDocument[];
    try { documents = suppliedDocuments ?? builderDocuments(kind === 'metadata'); } catch (cause) { setError(String(cause)); return; }
    if (kind === 'metadata' && !message.trim() && !documents.length && !record?.builder?.documents.length) return;
    if (kind === 'import' && !documents.length) { setError('Add a public structured specification URL or document before importing.'); return; }
    const jobId = crypto.randomUUID();
    const owner: BuilderOwner = { jobId, recordId: record?.id ?? null, kind, previousDiscovery: discoveryEvidence,
      job: { job_id: jobId, status: 'running', phase: kind === 'import' ? 'Collecting public specifications and explicitly supplied documentation…' : 'Generating metadata with the configured AI provider…' } };
    jobs.current.set(jobId, owner);
    activeJob.current = owner;
    setBuilderJob(owner.job); setPreviousDiscovery(owner.previousDiscovery ?? []);
    setError(null); setStatus(''); setCancellingJob(false);
    const requestMessage = message.trim() || DEFAULT_BUILD_REQUEST;
    if (kind === 'metadata') setHistory(items => [...items, { role: 'user', content: requestMessage }]);
    try {
      const builderCurrent = previewDefinition ? { ...previewDefinition } : null;
      if (builderCurrent) delete builderCurrent.endpoint_binding;
      const pending = kind === 'import' ? customIntegrationsImportPublic({ id: record?.id ?? null, jobId: owner.jobId, documents })
        : customIntegrationsBuild({ id: record?.id ?? null, jobId: owner.jobId, message: requestMessage, documents, history, current: builderCurrent });
      void pollBuilderJob(owner);
      const result = await pending;
      if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status) || (result.job_id && result.job_id !== owner.jobId)) return;
      if (result.record || result.status) {
        applyBuilderJob({ job_id: owner.jobId, status: result.status ?? 'completed', record: result.record, error: result.error, phase: result.phase, cleanup_error: result.cleanup_error, source_progress: result.source_progress }, owner);
      } else {
        owner.job = { job_id: owner.jobId, status: 'completed' };
        if (activeJob.current !== owner) {
          const saved = recordCache.current.find(item => item.id === owner.recordId);
          if (saved && result.definition) cacheRecords([{ ...saved, draft: result.definition }]);
          void refreshRecords().catch(() => {});
          return;
        }
        activeJob.current = null; setBuilderJob(owner.job);
        applyImportedDefinition(result);
        if (kind === 'metadata') { setHistory(items => [...items, { role: 'assistant', content: result.reply }]); setMessage(''); }
        else setStatus(result.reply || 'Catalog imported without AI generation. Review coverage before continuing.');
      }
    } catch (cause) {
      if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status)) return;
      owner.job = { ...owner.job, phase: `${kind === 'import' ? 'Source import' : 'Generation'} request failed; native work may still be running. Status will retry; you may cancel.` };
      if (activeJob.current === owner) {
        setBuilderJob(owner.job);
        setError(`${kind === 'import' ? 'Source import' : 'Generation'} request failed: ${String(cause)}. Native work may still be running; check status or cancel. The installed integration is unchanged.`);
      }
    }
  }
  async function cancelGeneration() {
    const owner = activeJob.current;
    if (!owner || cancellingJob) return;
    owner.cancelRequested = true; owner.cancelling = true;
    owner.job = { ...owner.job, phase: 'Cancellation requested; waiting for native acknowledgement.' };
    setBuilderJob(owner.job); setCancellingJob(true);
    try {
      const result = await customIntegrationsBuilderCancel(owner.jobId);
      if (jobs.current.get(owner.jobId) === owner && result.job_id === owner.jobId) applyBuilderJob(result, owner);
    } catch (cause) {
      if (activeJob.current === owner) setError(`Cancellation was not acknowledged: ${String(cause)}. Generation may still be running; retry cancellation or check status.`);
    } finally { owner.cancelling = false; if (activeJob.current === owner) setCancellingJob(false); }
  }
  async function saveEndpoint() {
    if (!definition || !endpointOption || !endpointValid || (endpointIsHttp && !endpoint.httpAcknowledged) || generating || busy) return;
    const owner = selection.current;
    await perform(async () => {
      let saved: CustomIntegrationRecord;
      try {
        saved = await customIntegrationsSave(record?.id ?? null, { ...definition, endpoint_binding: {
          server_scope: endpoint.scope, api_base_url: endpoint.url.trim(), insecure_http_acknowledged: endpointIsHttp && endpoint.httpAcknowledged,
        } });
      } catch (cause) { if (record) return failedNativeAction(cause, record.id, owner); throw cause; }
      if (!mounted.current) return;
      if (selection.current !== owner) { cacheRecords([saved]); return; }
      saved = updateRecord(saved); setDefinition(saved.draft); restoreAuthentication(saved); restoreEndpoint(saved); clearPendingCredentials();
      // Pending documentation/uploads and the unsent conversation remain local.
      setDirty(true); setReplacementAcceptedKey(null);
      useAgentsStore.getState().setAgents(await agentsList());
      setStatus('Draft endpoint saved. Add connection settings next. The installed connection is unchanged.');
    });
  }
  async function save() {
    await perform(async () => {
      if (!definition) return;
      if (authentication?.operations.some(operation => operation.alternatives.some(alternative => alternative.supported) &&
        !operation.alternatives.some(alternative => alternative.supported && alternative.index === authSelections[operation.id]))) {
        throw new Error('Choose a supported documented authentication alternative for each applicable operation before configuring.');
      }
      if (selectedSchemes.some(scheme => scheme.type === 'oauth2' && (!oauth[scheme.id]?.reviewed || !scheme.oauth?.token_urls.includes(oauth[scheme.id].token_url)))) {
        throw new Error('Review the documented OAuth token URL, origin, scopes and client authentication before saving credentials.');
      }
      const reviewedDefinition = { ...definition, test_operation: testOperation, operations: definition.operations.map(operation => ({
        ...operation, read_only: reviewed.includes(operation.id),
      })) };
      let saved = await customIntegrationsSave(record?.id ?? null, reviewedDefinition);
      saved = updateRecord(saved);
      if (authenticationStale && saved.authentication) {
        restoreAuthentication(saved); setDefinition(saved.draft); clearPendingCredentials(); setDirty(true);
        setStatus('Draft saved. Review the native authentication choices and re-enter credentials before saving connection settings.');
        return;
      }
      if (envelopeId || selectedPublicAuthentication) {
        const canonical = definition.fields.filter(field => !field.secret && field.source_id);
        const settings = Object.fromEntries(canonical.filter(field => Object.prototype.hasOwnProperty.call(values, field.source_id!)).map(field => [field.source_id!, values[field.source_id!]]));
        const legacyValues = Object.fromEntries(definition.fields.filter(field => !field.secret && !field.source_id && Object.prototype.hasOwnProperty.call(values, field.key)).map(field => [field.key, values[field.key]]));
        const auth = authentication ? { selections: authSelections, oauth: Object.fromEntries(selectedSchemes.filter(scheme => scheme.type === 'oauth2').map(scheme => [scheme.id, oauth[scheme.id]])) } : undefined;
        const privateFields = authentication ? { schemes: Object.fromEntries(selectedSchemes.flatMap(scheme => {
          const fields = Object.fromEntries(Object.entries(schemeCredentials[scheme.id] ?? {}).filter(([, value]) => value !== ''));
          return Object.keys(fields).length ? [[scheme.id, fields]] : [];
        })) } : credentials;
        const tls = Object.values(caChanges).map(change => change.clear ? { origin: change.origin, clear: true } : { origin: change.origin, ca_pem: change.ca_pem });
        saved = await customIntegrationsConfigure(saved.id, {
          ...legacyValues, ...(envelopeId ? { vault_envelope_id: envelopeId } : {}), reviewed_reads: reviewed,
          ...(canonical.length ? { settings } : {}), ...(auth ? { auth } : {}), ...(tls.length ? { tls } : {}),
          ...(proseDraft && proseAckChanged ? { prose_inventory_ack: Boolean(proseAcknowledged) } : {}),
        }, privateFields);
        saved = updateRecord(saved); restoreProseReview(saved); setCredentials({}); setSchemeCredentials({});
        if (saved.authentication) { restoreAuthentication(saved); setDefinition(saved.draft); }
      }
      setDirty(false); setCredentialNotice('');
      setStatus(saved.configured ? 'Draft and encrypted connection settings saved. Run the connection test next.' : 'Inactive draft saved. Configure an unlocked vault and reviewed read before testing.');
    });
  }
  async function failedNativeAction(cause: unknown, id: string, version: number): Promise<never> {
    let refreshError = '';
    try {
      const fresh = (await customIntegrationsList()).find(item => item.id === id);
      if (fresh && mounted.current && selection.current === version) {
        updateRecord(fresh);
        if (record && (JSON.stringify(fresh.draft) !== JSON.stringify(record.draft) || credentialRealm(fresh) !== credentialRealm(record))) {
          clearPendingCredentials(); setAuthenticationStale(true); setDirty(true);
        }
      }
      useAgentsStore.getState().setAgents(await agentsList());
    } catch {
      const cached = recordCache.current.find(item => item.id === id);
      if (cached && mounted.current && selection.current === version) updateRecord({ ...cached, tested: false, test_receipt: null });
      refreshError = ' Native state refresh failed; reopen this integration before assuming its revision, availability or credential state.';
    }
    throw new Error(`${String(cause)}${refreshError}`);
  }
  async function clearStoredCredentials() {
    if (!record || generating) return;
    await perform(async () => {
      const version = selection.current;
      let cleared: CustomIntegrationRecord;
      try { cleared = await customIntegrationsClearCredentials(record.id); }
      catch (cause) { return failedNativeAction(cause, record.id, version); }
      const saved = updateRecord(cleared);
      restoreAuthentication(saved); setAuthenticationStale(authenticationStale); setCredentials({}); setSchemeCredentials({}); setDirty(true);
      setStatus('Stored credentials cleared; this integration and Network Architect are disabled. No remote rollback was performed.');
    });
  }
  async function test() {
    if (!record) return;
    const version = selection.current;
    const operation = record.draft.operations.find(item => item.id === record.draft.test_operation);
    const feedback: ConnectionTestFeedback = { kind: 'connection-test', attempt: crypto.randomUUID(), phase: 'running', recordId: record.id,
      operationId: record.draft.test_operation, operation: operation ? `${operation.method} ${operation.path}` : 'Saved connection test', revision: record.revision,
      message: 'Sending the reviewed request. Waiting for the native result…' };
    const relevant = () => mounted.current && selection.current === version;
    const publish = (next: ConnectionTestFeedback) => {
      if (relevant()) setStatus(current => typeof current === 'object' && current.attempt === feedback.attempt ? next : current);
    };
    await perform(async () => {
      setStatus(feedback);
      try {
        let result: Awaited<ReturnType<typeof customIntegrationsTest>>;
        try { result = await customIntegrationsTest(record.id); }
        catch (cause) {
          setReplacementAcceptedKey(null);
          return await failedNativeAction(cause, record.id, version);
        }
        if (!relevant()) return;
        const updated = (await customIntegrationsList()).find(item => item.id === record.id);
        if (!relevant()) return;
        if (!updated) throw new Error('Integration no longer exists. Reopen it before continuing.');
        updateRecord(updated);
        publish({ ...feedback, phase: result.ok ? 'passed' : 'failed', message: result.message, revision: result.revision ?? feedback.revision, receipt: result.test_receipt ?? updated.test_receipt ?? undefined });
      } catch (cause) {
        publish({ ...feedback, phase: 'failed', message: cause instanceof Error ? cause.message : String(cause) });
        throw cause;
      }
    });
  }
  async function activate() {
    await perform(async () => {
      if (!record) return;
      if (endpoint.edited || endpointUnavailable) throw new Error('Save a valid native API endpoint for the candidate before activation.');
      if (!coverageAllowsActivation) throw new Error('Resolve supplied-source coverage and save an explicit review of this exact prose inventory before activation.');
      if (!record.test_receipt || dirty) throw new Error('Run a fresh connection test for this saved revision before activation.');
      if (record.active && !replacementAccepted) throw new Error('Review this exact replacement and acknowledge its newly exposed authority before activation.');
      setReplacementAcceptedKey(null);
      const version = selection.current;
      let installed: CustomIntegrationRecord;
      try { installed = await customIntegrationsActivate(record.id, record.revision, record.test_receipt); }
      catch (cause) { return failedNativeAction(cause, record.id, version); }
      updateRecord(installed);
      useAgentsStore.getState().setAgents(await agentsList());
      setStatus(record.active ? 'Tested replacement activated. Earlier pending actions are obsolete; no remote rollback was performed.' : 'Integration activated. Select its agent in the normal agent picker.');
    });
  }
  async function setArchitectEnabled(architectEnabled: boolean) {
    if (!record?.enabled || !record.active) return;
    await perform(async () => {
      const updated = await customIntegrationsSetEnabled(record.id, record.enabled, architectEnabled);
      updateRecord(updated);
      setStatus(updated.architect_enabled ? 'Integration is available to Network Architect.' : 'Integration is not available to Network Architect.');
    });
  }
  async function setInstalledEnabled(enabled: boolean) {
    await perform(async () => {
      if (!record) return;
      if (enabled && record.active_recovery) throw new Error(record.active_recovery);
      updateRecord(await customIntegrationsSetEnabled(record.id, enabled, false));
      useAgentsStore.getState().setAgents(await agentsList());
      setStatus(enabled ? 'Installed version enabled; the separate draft was not activated. Network Architect access remains off until you opt in.' : 'Integration disabled. New requests and stale runs are rejected.');
    });
  }

  return (
    <div ref={wizard} className="ise-tab custom-integrations-tab" onChangeCapture={() => { editEpoch.current++; }} onClickCapture={event => {
      if ((event.target as Element).closest?.('button') && !(event.target as Element).closest?.('[data-wizard-navigation]')) editEpoch.current++;
    }}>
      <header className="ise-header">
        <h2>Custom Integrations</h2>
        <p hidden={step !== 1} className="ise-subtitle">Build an agent from API docs, one step at a time.</p>
      </header>
      <details className="ci-reference"><summary>Supported APIs and safety limits</summary>
      <p>Combine OpenAPI/Swagger JSON/YAML with public prose URLs, uploaded UTF-8 text/Markdown/HTML, or pasted documentation. Choose prose explicitly; malformed structured input is never silently reinterpreted. Native collection can resolve public structured references, but prose exhaustiveness cannot be proven.</p>
      <p>Native execution supports documented public/None, Basic, API-key header/query, bearer, and OAuth2 client-credentials authentication, plus static GET, POST, PUT, PATCH, DELETE routes and supported parameterized paths, query/header encodings, JSON and URL-encoded forms, multipart uploads, and bounded JSON/text/XML/binary responses. Only explicitly reviewed non-mutating GET/POST operations can run without approval; other supported operations require approval of the exact native request. Unsupported contracts remain visible and non-executable.</p>
      <p>Network Architect supports direct calls and delegated specialists through the same native approval boundary. Documented scalar header/query settings are bound from your configuration, never model-supplied values. Files require user-selected native handles and exact approval, not model-supplied filesystem paths. {urlFormat === 'discover' || hasDiscoverySources ? 'Discover mode may follow bounded relevant documentation links under native scope; it never proves a complete website inventory.' : 'Only explicitly supplied documentation URLs are fetched; navigation links never authorize a site crawl.'} General server-variable expansion, interactive OAuth, mTLS, and custom signing remain unsupported; use Connect to confirm a concrete API base.</p>
      <p>Activation requires a reviewed non-file connection test with no unmanaged arguments. File-only services without such a safe read cannot activate; binary connection tests remain unsupported. Requests, including multipart framing, are limited to 256 KiB and responses to 1 MiB. Native file handles expire after five minutes.</p>
      </details>
      {Object.entries(listErrors).map(([source, message]) => message && <p key={source} className="ci-feedback ci-feedback-error" role="alert">{message}</p>)}
      {error && !(step === 4 && testFeedback?.phase === 'failed') && <p className="ci-feedback ci-feedback-error" role="alert">{error}</p>}
      {typeof status === 'string' && status && <p className="ci-feedback" role="status">{status}</p>}
      {record?.active_recovery && <p className="ci-feedback ci-feedback-error" role="alert">{record.active_recovery}</p>}
      {record?.active && <div className="ci-installed"><strong>{record.enabled ? 'Installed version is running' : 'Installed version is disabled'}</strong><span>Draft changes stay separate until you activate them.</span><button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(5)}>Manage installed version</button></div>}
      <label className="custom-integration-picker">Saved integrations
        <select aria-label="Saved integrations" value={record?.id ?? ''} disabled={busy} onChange={event => openRecord(event.target.value)}>
          <option value="">New integration</option>
          {records.map(item => <option key={item.id} value={item.id}>{item.draft.name}{item.enabled ? ' — active' : ' — inactive'}</option>)}
        </select>
      </label>
      <nav className="ci-stepper" aria-label="Integration setup steps" data-wizard-navigation>
        <ol>{steps.map((label, index) => <li key={label}><button type="button" aria-label={`Step ${index + 1}: ${label}`} aria-current={step === index + 1 ? 'step' : undefined} disabled={index > 0 && !definition && !(index === 4 && record?.active)} onClick={() => navigate(index + 1)}><span className="ci-step-number" aria-hidden="true">{index + 1}</span><span>{label}</span></button></li>)}</ol>
      </nav>
      {generating && step !== 1 && <div className="ci-feedback" role="status"><span>{builderProgress}</span><button type="button" className="ise-btn-secondary" disabled={cancellingJob} onClick={() => void cancelGeneration()}>{cancellingJob ? 'Cancelling…' : publicImporting ? 'Cancel import' : 'Cancel generation'}</button></div>}
      <section hidden={step !== 1} className="ise-section ci-step-panel" aria-label="Integration builder">
        <h3 data-step-title="1" tabIndex={-1}>Describe your integration</h3>
        <p className="ci-step-intro">Start with the API docs. Add an optional request to guide your agent.</p>
        {history.length > 0 && <details className="ci-disclosure"><summary>Conversation history</summary><ol className="custom-integration-history" aria-label="Conversation" aria-live="polite">
          {history.map((item, index) => <li key={index}><strong>{item.role === 'user' ? 'You' : 'Importer'}</strong><p>{item.content}</p></li>)}
        </ol></details>}
        {questions.length > 0 && <ul aria-label="Questions">{questions.map((question, index) => <li key={index}>{question}</li>)}</ul>}
        <fieldset disabled={busy || generating} className="custom-integration-fields">
          <label>Documentation URL<input type="url" placeholder="https://docs.example.com/api" value={url} onChange={event => { setUrl(event.target.value); setSourcesChanged(true); }} aria-describedby="custom-url-limit" /></label>
          <small id="custom-url-limit">We’ll look for the API reference and specification. Keep credentials out of this step.</small>
          <label>Request or revision<textarea value={message} rows={2} placeholder="Optional: an agent to manage workflows and executions" onChange={event => setMessage(event.target.value)} /></label>
          <details className="ci-disclosure"><summary>Documentation options</summary>
          <label>Documentation URL format<select value={urlFormat} onChange={event => { setUrlFormat(event.target.value as 'discover' | 'structured' | 'prose'); if (url.trim()) setSourcesChanged(true); }}>
            <option value="discover">Discover documentation (agent)</option>
            <option value="structured">Structured: OpenAPI / Swagger</option><option value="prose">Prose (UTF-8 text, Markdown or HTML)</option>
          </select></label>
          <small>{urlFormat === 'discover' ? 'Discover mode lets the native documentation agent visit the supplied URL and bounded relevant documentation links to find complete specifications. Native scope, redirect and size limits control access; the browser does not fetch pages. No browser login or product credentials are supplied to discovery.' : 'Query-free public HTTPS URLs only; explicitly choose structured OpenAPI/Swagger or prose text/Markdown/HTML. Native validation controls public-address, redirect and reference policy; the browser does not fetch these URLs. Authenticated, signed-query, private or login-gated documentation must be exported and uploaded. Product credentials and server trust do not authorize documentation collection; no browser login is used.'}</small>
          <small>{urlFormat === 'discover' ? 'Complete saved specifications can be reused without a fetch. Bounded navigation views are not exact document snapshots; nav-only attempts need explicit Refetch discovery source or a complete exported specification. Discovery decisions and limits are shown separately from API contracts.' : 'Revisions reuse saved snapshots and their source formats without refetching. Edit source inputs or explicitly queue a URL again for fresh collection; unsupplied prose links remain unvisited and outside the provided scope.'}</small>
          {url.trim() && !sourcesChanged && <button type="button" className="ise-btn-secondary" onClick={() => setSourcesChanged(true)}>Queue URL for fresh collection</button>}
          </details>
          <details className="ci-disclosure"><summary>Upload or paste documentation</summary>
          <label>Upload API documents<input type="file" multiple accept=".json,.yaml,.yml,.txt,.md,.markdown,.html,.htm,application/json,application/yaml,text/yaml,text/plain,text/markdown,text/html" aria-describedby="custom-upload-limits" onChange={event => {
            const files = Array.from(event.currentTarget.files ?? []); event.currentTarget.value = ''; void uploadFiles(files);
          }} /></label>
          <small id="custom-upload-limits">Up to 16 documents; 2 MiB UTF-8 text per document, 8 MiB combined. JSON/YAML stays structured; .txt/.md/.markdown/.html/.htm is prose. PDF/binary requires a text export; no OCR or document execution.</small>
          <small>Prose extraction additionally allows 192 KiB of source text, a 256 KiB model request and a 64 KiB response. Limits reject work without silent truncation; saved sources remain available for correction. Supply nonsecret clarification when authentication or required contracts are missing.</small>
          <label>Pasted documentation format<select value={pasteFormat} onChange={event => { setPasteFormat(event.target.value as 'structured' | 'prose'); if (docs.trim()) { setPastedAccepted(false); setSourcesChanged(true); } }}>
            <option value="structured">Structured: OpenAPI / Swagger</option><option value="prose">Prose (UTF-8 text, Markdown or HTML)</option>
          </select></label>
          <label>Paste documentation<textarea value={docs} rows={6} onChange={event => {
            const text = event.target.value;
            if (new TextEncoder().encode(text).byteLength > MAX_DOCUMENT_BYTES) {
              setError('Pasted documentation is limited to 2 MiB of UTF-8 text; the previous source is unchanged. Reduce the document and retry.');
              return;
            }
            setDocs(text); setPastedAccepted(false); setSourcesChanged(true);
          }} /></label>
          </details>
        </fieldset>
        {primaryInputs.length > 0 && <ul className="custom-integration-uploads" aria-label="Uploaded API documents">
          {uploads.map((source, index) => source.kind === 'discovery' || source.kind === 'discover' ? null : <li key={`${source.name}:${index}`}><span>{source.name}</span>{source.kind === 'prose' && <small>Prose · unproven exhaustiveness</small>}
            <button type="button" className="ise-btn-secondary" disabled={busy || generating} aria-label={`Remove ${source.name}`} onClick={() => { setUploads(current => current.filter((_, position) => position !== index)); setSourcesChanged(true); }}>Remove</button>
          </li>)}
        </ul>}
        {emptySourceReplacement && <p>Add at least one replacement source or discard source edits and reuse saved sources. Empty documents means reuse, not deletion; the saved sources are unchanged.</p>}
        {sourcesChanged && Boolean(record?.builder?.documents.length) && <button type="button" className="ise-btn-secondary" disabled={busy || generating} onClick={() => restoreSourceSnapshots(record?.builder?.documents)}>Reuse saved sources</button>}
        {(hasProseSources || hasDiscoverySources) && <p className="ci-hint">Generation creates an inactive draft. Connection and activation come later.</p>}
        <div className="custom-integration-pages ci-step-actions ci-build-actions">
          <details className="ci-import"><summary>Import without AI</summary><p>For an OpenAPI / Swagger export, choose Structured in Documentation options or upload the file.</p><button type="button" className="ise-btn-secondary" disabled={busy || generating || emptySourceReplacement || sourceInputCount === 0 || hasProseSources || hasDiscoverySources} onClick={() => void importCatalog()}>{publicImporting ? 'Importing…' : 'Import catalog'}</button></details>
          <button className="ise-btn-primary" disabled={busy || generating || emptySourceReplacement || discoveryNeedsRefetch || (!message.trim() && sourceInputCount === 0 && !record?.builder?.documents.length)} onClick={() => void build()}>
            {builderJob?.status === 'cleanup_pending' ? 'Cleanup pending…' : generating ? publicImporting ? 'Working…' : 'Generating…' : busy ? 'Working…' : definition ? 'Revise draft' : 'Generate draft'}
          </button>
          {generating && <button type="button" className="ise-btn-secondary" disabled={cancellingJob} onClick={() => void cancelGeneration()}>{cancellingJob ? 'Cancelling…' : publicImporting ? 'Cancel import' : 'Cancel generation'}</button>}
        </div>
        {generating && <p role="status"><span>{builderProgress}</span> You can select another saved integration while this job runs.</p>}
        {generating && builderJob?.source_progress?.stage === 'discovering_documents' && <p role="status">Native discovery progress: {builderJob.source_progress.decisions ?? 'unreported'} decisions; {builderJob.source_progress.primary_documents ?? 'unreported'} primary documents; {builderJob.source_progress.decoded_bytes ?? 'unreported'} decoded bytes. Native limits are 8 decisions and 120 seconds, not a promise that website coverage is complete.</p>}
      </section>
      <section hidden={step !== 2} className="ise-section ci-step-panel" aria-label="Draft preview">
      <h3 data-step-title="2" tabIndex={-1}>Review the API catalog</h3>
      <p className="ci-step-intro">Check what was found. All documented operations stay listed, including those that cannot run yet.</p>
      <details className="ci-disclosure"><summary>Source evidence and diagnostics</summary>
      {(discoveryEvidence.length > 0 || savedDiscoveryRequests.length > 0) && <section className="ise-section" aria-label="Documentation discovery evidence">
        <h3>Documentation discovery evidence</h3>
        {showingPreviousDiscovery && <p>Previous attempt: this saved navigation trace remains visible until the current run returns a result.</p>}
        {discoveryNeedsRefetch && <p>Bounded navigation is not an exact replay source. Refetch discovery explicitly or supply a complete specification before revising.</p>}
        <button type="button" className="ise-btn-secondary" disabled={busy || generating || !discoverySeed} onClick={() => void refetchDiscovery()}>Refetch discovery source</button>
        <p>Visited pages are navigation only, not an API contract or prose extraction. Only complete discovered specifications form primary contracts. These decisions do not prove a complete website inventory.</p>
        <p>Native discovery is bounded to 8 model decisions and 120 seconds; at most 16 primary documents, 2 MiB per document and 8 MiB total plus bounded references. Navigation views are at most 16 KiB with 64 offered links; limits and failures are explicit, not hidden completeness.</p>
        <ul className="custom-integration-source-evidence" aria-label="Visited documentation pages">{discoveryEvidence.map((source, index) => <li key={`${source.source_id ?? source.source_uri}:${index}`}>
          <h4>{source.name}</h4><p>Visited source: <code>{source.source_uri}</code></p>
          {source.original_url && <p>Original discovery URL: <code>{source.original_url}</code></p>}
          <p>Fetched source hash: <code>{source.hash}</code>{source.raw_bytes !== undefined ? ` — ${source.raw_bytes} raw bytes` : ''}. The bounded navigation view is not an exact replay snapshot.</p>
          {source.truncated && <p>Navigation text was truncated to its native view limit; it is not a complete document or API contract.</p>}
          {source.links_truncated && <p>Offered links were truncated to the native link limit; this is not all-linked-site coverage.</p>}
          <details><summary>Native bounded navigation view</summary><pre>{source.visible_text}</pre></details>
          {source.links?.length ? <ul aria-label={`Offered links for ${source.name}`}>{source.links.map(link => <li key={link.link_id}>{link.label} — <code>{link.url}</code> — {link.link_id}</li>)}</ul> : null}
          {source.discovery_decision?.action === 'follow' ? <p>Follow decision: {source.discovery_decision.link_id}</p>
            : source.discovery_decision?.action === 'stop' ? <><p>Stop decision: supply the requested documentation before continuing.</p><ul aria-label={`Discovery questions for ${source.name}`}>{source.discovery_decision.questions.map((question, questionIndex) => <li key={questionIndex}>{question}</li>)}</ul></> : <p>Discovery decision not reported.</p>}
          {source.source_collection_error && <p>Native discovery limit/failure: {source.source_collection_error}</p>}
        </li>)}</ul>
      </section>}
      {(sourceEvidence.length > 0 || sourceErrors.length > 0) && <section className="ise-section" aria-label="Native source evidence">
        <h3>Source collection evidence</h3>
        <p>{hasLatestSourceEvidence ? 'Latest persisted source snapshots, not uncollected pending inputs.' : 'Evidence for the current canonical draft.'} References contribute schemas/contracts only; their unrelated root paths are not promoted into primary APIs.</p>
        {incompleteSourceCollection && <p>Latest source collection is incomplete. The displayed draft and active version may be from an earlier successful import; a failed collection does not imply replacement.</p>}
        {sourceErrors.map((source, index) => <p key={`${source.name}:${index}`}>{source.source_collection_error}</p>)}
        <ul className="custom-integration-source-evidence" aria-label="Source collection evidence">{sourceEvidence.map((item, index) => <li key={`${item.source_uri ?? item.original_url ?? item.kind}:${index}`}>
          <p><strong>{item.kind} — {item.status}</strong>{' '}<code>{item.source_uri ?? item.original_url ?? item.name ?? 'Named source'}</code></p>
          {item.source_id && <p>Source ID: <code>{item.source_id}</code></p>}
          {item.hash && <p>Snapshot hash: <code>{item.hash}</code></p>}
          {item.bytes !== undefined && <p>{item.bytes} bytes reported by native collection.</p>}
          {item.redirects?.length ? <p>Redirects: {item.redirects.join(' → ')}</p> : null}
          {item.redirect_to && <p>Redirect target: <code>{item.redirect_to}</code></p>}
          {item.error && <p>Collection diagnostic: {item.error}</p>}
          <details><summary>Native source metadata</summary><pre>{JSON.stringify(item, null, 2)}</pre></details>
        </li>)}</ul>
      </section>}
      {(unvisitedLinks.length > 0 || linkLimitReached) && <section className="ise-section" aria-label="Documentation links outside collection scope">
        <h3>Documentation links</h3>
        <p>{hasDiscoverySources ? 'Discover mode records bounded native follow/stop decisions separately above. The following unvisited/out-of-scope links are not complete website coverage or API contracts.' : 'Only explicitly supplied public URLs are collected. Links discovered in prose are not crawled or proof of all-linked-site coverage; supply required documentation explicitly or upload a text export.'}</p>
        {linkLimitReached && <p>{hasDiscoverySources ? 'Link discovery limit reached. The offered links and native follow/stop decisions are bounded, not a complete site inventory.' : 'Link discovery limit reached. The displayed navigation links are bounded, not a complete site inventory; no additional links were fetched.'}</p>}
        <ul className="custom-integration-source-evidence" aria-label="Unvisited documentation links">{unvisitedLinks.map((link, index) => <li key={`${link.url}:${index}`}><code>{link.url}</code> — {link.status === 'supplied' ? 'Explicitly supplied; inspect native collection status' : link.status === 'blocked_scheme' ? 'Unvisited — blocked link scheme' : 'Unvisited — outside supplied scope'}</li>)}</ul>
      </section>}
      </details>
      {definition && <>
          <h4 className="ci-agent-name">{definition.name}</h4>
          <p>{definition.description}</p>
          <p>{record?.enabled ? 'An active version is installed. Connection changes require a new test and activation.' : 'Inactive draft. Review destinations and coverage before activation.'}</p>
          <details className="ci-disclosure"><summary>Catalog details</summary>
          <h4>API destinations</h4>
          <ul aria-label="API destinations">{destinations.map(server => <li key={server}><code>{server}</code></li>)}</ul>
          <p>Authentication: {authentication ? 'native operation security alternatives' : definition.auth.type}</p>
          {!authentication && definition.auth.type === 'unsupported' && <p>Unsupported authentication contract. The catalog is retained for review, not treated as unauthenticated execution.</p>}
          {definition.auth.token_url && <p>Token URL: <code>{definition.auth.token_url}</code></p>}
          </details>
          {definition.coverage ? <p className="custom-integration-coverage">
            <strong>{proseDraft ? 'Prose inventory — exhaustiveness cannot be proven' : definition.coverage.complete ? 'Inventory enumeration complete' : 'Incomplete inventory coverage'}</strong>
            {' — '}{definition.coverage.source_count} sources; {definition.coverage.known_operations} known operations; {definition.coverage.unsupported_operations} unsupported operations.
            {definition.coverage.reference_documents !== undefined && <> {definition.coverage.reference_documents} reference documents (reference scope, not extra primary APIs).</>}
          </p> : <p>Inventory completeness has not been reported for this draft.</p>}
          {proseDraft && <section aria-label="Prose extraction evidence">
            <h4>Prose extraction and supplied scope</h4>
            <p>Extraction: {coverage?.extraction_complete === true ? 'processed supplied prose' : 'incomplete'}. Structured-source union: {coverage?.structured_complete === true ? 'reconciled' : 'incomplete'}. All found operations remain in the catalog, including unsupported requirements; neither extraction nor a healthy test proves prose exhaustive.</p>
            <p>{grounding?.matches_draft === true ? 'Native grounding matches this saved draft.' : 'Native grounding is unavailable or does not match this draft.'} A public diagnostic digest is not native proof or permission.</p>
            {coverage?.limits && <p>Native processing limits: {coverage.limits.documents} documents; {coverage.limits.source_text_bytes} source-text bytes; {coverage.limits.request_bytes} request bytes; {coverage.limits.response_bytes} response bytes. Oversized extraction is rejected, not silently truncated; reduce the scope or supply a bounded text export.</p>}
            {coverage?.blocking_gaps?.length ? <ul aria-label="Blocking prose gaps">{coverage.blocking_gaps.map((gap, index) => <li key={index}><strong>{gap.kind}</strong>: {gap.message}{gap.source_ids.length ? ` — sources: ${gap.source_ids.join(', ')}` : ''}</li>)}</ul> : <p>No blocking gaps reported for this supplied scope; exhaustiveness remains unknown.</p>}
            {coverage?.grounded_catalog_digest && <p>Grounded catalog digest (public diagnostic only, not proof): <code>{coverage.grounded_catalog_digest}</code></p>}
          </section>}
          <p className="ci-hint">A complete inventory is not a promise that every operation can run. Open an operation to inspect its requirements.</p>
          <h4>{definition.operations.length} documented operations</h4>
          <p className="ci-hint">Operations require approval unless explicitly reviewed as non-mutating. You’ll choose a safe test request in step 4.</p>
          <label className="custom-integration-search">Search documented operations
            <input type="search" value={operationQuery} aria-describedby="custom-operation-count" onChange={event => { setOperationQuery(event.target.value); setOperationPage(0); }} />
          </label>
          <p id="custom-operation-count" aria-live="polite">Showing {matchingOperations.length ? page * PAGE_SIZE + 1 : 0}–{page * PAGE_SIZE + visibleOperations.length} of {matchingOperations.length} matching operations ({definition.operations.length} total).</p>
          <ul className="custom-integration-operations" aria-label="Documented operations">
            {visibleOperations.map((operation, index) => {
              const targets = operation.effective_servers === undefined ? baseDestinations : documentedServerUrls(operation.effective_servers);
              const destinationLabel = !targets.length && boundCandidateEndpoint ? ` — candidate endpoint ${definition.endpoint_binding!.api_base_url}` : destinations.length > 1 || !targets.length ? ` — ${targets.join(', ') || 'destination unresolved'}` : '';
              const security = authentication?.operations.find(item => item.id === operation.id);
              const evidencePreview = operationEvidencePreview(operation, definition.reference_evidence);
              return <li key={`${operation.id}:${page * PAGE_SIZE + index}`}>
              <div className="ci-operation-heading"><code>{operation.method} {operation.path}</code><span>{operation.summary || operation.id}</span></div>
              <p className="ci-operation-state">{operation.unsupported_reason ? 'Needs review' : reviewed.includes(operation.id) ? 'Reviewed read' : 'Approval required'}</p>
              <details className="ci-operation-details"><summary>Operation details and source evidence</summary>
              {destinations.length > 1 && targets.length > 0 && <p>Documented destination: <code>{targets.join(', ')}</code></p>}
              {!targets.length && <p>{boundCandidateEndpoint ? 'No execution server was declared in this operation; the saved native candidate endpoint supplies its destination.' : 'Documented destination unavailable; inspect operation diagnostics before reviewing access.'}</p>}
              {security && <label className="custom-integration-auth-choice">Documented authentication alternative
                <select aria-label={`Authentication for ${operation.method} ${operation.path} (${operation.id})`} disabled={busy || generating} value={authSelections[operation.id] ?? ''} onChange={event => {
                  const selected = event.target.value;
                  changeAuthentication({ [operation.id]: selected === '' ? undefined : Number(selected) });
                }}>
                  <option value="">Choose a documented security alternative</option>
                  {security.alternatives.map(alternative => <option key={alternative.index} value={alternative.index} disabled={!alternative.supported}>
                    {alternative.scheme_ids.join(' + ') || 'Public / no credentials'}{alternative.supported ? '' : ` — ${alternative.reason || 'Unsupported'}`}
                  </option>)}
                </select>
              </label>}
              {['GET', 'POST'].includes(operation.method) && !operation.unsupported_reason ? <label className="ise-checkbox-label">
                <input type="checkbox" disabled={busy || generating || (!authentication && definition.auth.type === 'unsupported') || (!targets.length && !boundCandidateEndpoint)} checked={reviewed.includes(operation.id)} onChange={event => {
                  const next = event.target.checked ? [...reviewed, operation.id] : reviewed.filter(id => id !== operation.id);
                  setReviewed(next);
                  setDefinition({ ...definition, test_operation: next.includes(definition.test_operation ?? '') ? definition.test_operation : null });
                  setDirty(true);
                }} />I reviewed {operation.method} {operation.path} as non-mutating{destinationLabel}
              </label> : null}
              <p>{operation.unsupported_reason ?? (!authentication && definition.auth.type === 'unsupported' ? 'Unsupported authentication — execution is unavailable.' : ['GET', 'POST'].includes(operation.method) && reviewed.includes(operation.id)
                ? 'Reviewed non-mutating read — no change approval required.' : 'Approval required — review the exact request before execution.')}</p>
                {evidencePreview.missing && <p role="alert">Native reference citation is missing or malformed. Reopen the draft; reference slots are not primary evidence.</p>}
                <pre aria-label="Operation contract and evidence">{JSON.stringify(evidencePreview.operation, null, 2)}</pre>
              </details>
            </li>;
            })}
          </ul>
          {matchingOperations.length > PAGE_SIZE && <nav className="custom-integration-pages" aria-label="Operation pages">
            <button type="button" className="ise-btn-secondary" disabled={busy || page === 0} onClick={() => setOperationPage(page - 1)}>Previous page</button>
            <span>Page {page + 1} of {Math.ceil(matchingOperations.length / PAGE_SIZE)} · {PAGE_SIZE} operations per page</span>
            <button type="button" className="ise-btn-secondary" disabled={busy || (page + 1) * PAGE_SIZE >= matchingOperations.length} onClick={() => setOperationPage(page + 1)}>Next page</button>
          </nav>}
          <h4>Sources</h4>
          {definition.sources.length ? <ul>{definition.sources.map((source, index) => <li key={index}>{source}</li>)}</ul> : <p>No source supplied; coverage needs review.</p>}
          {definition.warnings.length > 0 && <><h4>Warnings</h4><ul>{definition.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul></>}
          <details className="ci-disclosure"><summary>Generated definition</summary><pre>{JSON.stringify(previewDefinition, null, 2)}</pre></details>
          <div className="ci-step-actions">
            <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(1)}>Back</button>
            <button type="button" className="ise-btn-secondary" disabled={busy || generating} onClick={() => void save()}>Save draft</button>
            <button type="button" className="ise-btn-primary" data-wizard-navigation onClick={() => navigate(3)}>Continue to connection</button>
          </div>
      </>}
      </section>
      {definition && <>
        <section hidden={step !== 3} className="ise-section ci-step-panel" aria-label="Draft connection settings">
          <h3 data-step-title="3" tabIndex={-1}>Connect your API</h3>
          <p className="ci-step-intro">Confirm the API address, review an initial read, and enter the required credentials. No request is sent until Test.</p>
          {!authenticationStale && !endpointNeedsConfirmation && connectionRequirements.length > 0 && <section className="ci-feedback ci-feedback-warning" aria-label="Connection requirements" id="custom-connection-requirements" aria-live="polite"><div><strong>Required before saving</strong><ul>{connectionRequirements.map(requirement => <li key={requirement}>{requirement}</li>)}</ul></div></section>}
          {showEndpoint && <details className="ci-disclosure ci-endpoint-disclosure" open={endpointNeedsConfirmation}><summary>{endpointNeedsConfirmation ? 'Confirm your API address' : definition.endpoint_binding?.api_base_url ? `API address: ${definition.endpoint_binding.api_base_url}` : 'API address and server options'}</summary><fieldset className="custom-integration-fields ci-endpoint" aria-label="API endpoint binding" disabled={busy || generating}>
            <legend>1. Confirm the API address</legend>
            <p>Your instance address plus the documented API prefix—not the documentation URL.</p>
            <label><span className="ci-field-label">API server scope<span className="ci-required" aria-hidden="true">Required</span></span><select aria-label="API server scope" required value={endpoint.scope} onChange={event => {
              setEndpoint(current => ({ ...current, scope: event.target.value, httpAcknowledged: false, edited: true })); clearPendingCredentials();
            }}>
              <option value="">Choose a documented server group</option>
              {endpointOptions.map((option, index) => <option key={option.scope} value={option.scope}>{documentedServerUrls(option.documented_servers).join(' or ') || `Server group ${index + 1}`} — {option.operation_count} operations</option>)}
            </select></label>
            {!endpointOptions.length && <p>Save the draft first to load its documented server groups.</p>}
            <label><span className="ci-field-label">API base URL (including documented prefix)<span className="ci-required" aria-hidden="true">Required</span></span><input type="url" aria-label="API base URL (including documented prefix)" required placeholder="https://your-instance.example/api/v1" value={endpoint.url} onChange={event => {
              setEndpoint(current => ({ ...current, url: event.target.value, httpAcknowledged: false, edited: true })); clearPendingCredentials();
            }} /></label>
            {endpointIsHttp && <div className="ci-feedback ci-feedback-warning"><p id="custom-endpoint-http-warning">HTTP sends credentials and API payloads without encryption. Use HTTPS whenever possible; acknowledge this exposure only for the exact candidate URL and scope you selected.</p>
              <label className="ise-checkbox-label"><input type="checkbox" required aria-describedby="custom-endpoint-http-warning" checked={endpoint.httpAcknowledged} onChange={event => setEndpoint(current => ({ ...current, httpAcknowledged: event.target.checked, edited: true }))} />I understand HTTP exposes credentials and API payloads without encryption for this URL and scope</label></div>}
            <details className="ci-disclosure"><summary>Endpoint details</summary>
              <p aria-label="Candidate actual API origins">Candidate actual API origins (native saved state): {authentication?.api_origins.join(', ') || 'Not yet reported by native configuration.'}</p>
              <p aria-label="Installed API endpoint">Installed API endpoint: {record?.active?.endpoint_binding?.api_base_url ?? 'Not separately reported for the installed version; documented servers are not assumed to be actual origins.'}</p>
              <ul aria-label="Documented endpoint candidates">{endpointOptions.map(option => <li key={option.scope}><strong>{option.scope}</strong> — {option.operation_count} operations<pre>{JSON.stringify(option.documented_servers, null, 2)}</pre></li>)}</ul>
            </details>
            {authentication?.endpoint_binding_error && <p className="ci-hint" role="alert">{authentication.endpoint_binding_error}</p>}
            {endpoint.edited && <p className="ci-hint">Save this endpoint before configuring credentials, testing or activating the candidate.</p>}
            <small>No connection test is sent. The installed endpoint stays unchanged.</small>
          </fieldset></details>}
          {authenticationStale && <p className="ci-hint">Save this draft first to load its native connection choices. No credentials will be configured by that save.</p>}
          <div hidden={authenticationStale || endpointNeedsConfirmation}>
          <h4>{showEndpoint ? '2. Add connection settings' : 'Connection settings'}</h4>
          <fieldset className="custom-integration-fields ci-initial-read" aria-label="Initial read review" disabled={busy || generating}>
            <legend>Initial read permission <span className="ci-required" aria-hidden="true">Required</span></legend>
            <p id="custom-initial-read-description" className="ci-hint">Before the connection can be saved, choose one supported request and confirm that it cannot change remote state. No request is sent here.</p>
            <label>Initial safe read<select aria-label="Initial safe read" required aria-describedby="custom-initial-read-description" value={definition.test_operation ?? ''} onChange={event => {
              setDefinition({ ...definition, test_operation: event.target.value || null }); setDirty(true);
            }}>
              <option value="">Choose an initial read to review</option>
              {testCandidates.map(operation => <option key={operation.id} value={operation.id}>{operation.method} {operation.path}</option>)}
            </select></label>
            {!testCandidates.length && <p>No supported argument-free read is available. Check the API endpoint and operation diagnostics in Review before saving a connection.</p>}
            {testCandidate && <><code>{testCandidate.method} {testCandidate.path}</code><label className="ise-checkbox-label"><input type="checkbox" required aria-describedby="custom-initial-read-description" checked={reviewed.includes(testCandidate.id)} onChange={event => {
              setReviewed(current => event.target.checked ? [...new Set([...current, testCandidate.id])] : current.filter(id => id !== testCandidate.id)); setDirty(true);
            }} />I reviewed this initial request as non-mutating</label></>}
          </fieldset>
          {authenticationMethods.size > 0 && <div className="custom-integration-fields">
            <label><span className="ci-field-label">Authentication method{missingAuthentication > 0 && <span className="ci-required" aria-hidden="true">Required</span>}</span><select aria-label="Authentication method" required={missingAuthentication > 0} value={commonAuthentication} disabled={busy || generating} onChange={event => {
              const method = authenticationMethods.get(event.target.value);
              if (method) changeAuthentication(method.selections);
            }}>
              <option value="">{missingAuthentication ? 'Choose a documented method' : 'Mixed per-operation authentication'}</option>
              {[...authenticationMethods].map(([key, method]) => <option key={key} value={key}>{method.label} — {Object.keys(method.selections).length} operations</option>)}
            </select></label>
            <small>Applies only where that exact method is documented. Individual overrides are in Review → Operation details and source evidence.</small>
            {missingAuthentication > 0 && <p className="ci-hint">{missingAuthentication} operations still need an authentication choice before the connection can be saved.</p>}
          </div>}
          {credentialNotice && <p>{credentialNotice}</p>}
          <p className="ci-hint">Selecting a vault chooses encrypted storage, not the API credentials. Enter fields marked Required; compatible stored values can stay blank.</p>
          <details className="ci-disclosure"><summary>How connection changes work</summary><p>For authenticated schemes, create and unlock an envelope in the Vault view. Public/None needs no credentials. Blank individual fields preserve only compatible stored values; authentication, origin, envelope or fixed-setting changes can require full re-entry. Saving draft connection/security changes does not replace the installed connection. Test the draft and explicitly activate it. Clearing credentials, vault locking, rotation, or disabling can still revoke execution.</p></details>
          {authentication && <div>
            <p>Native credential status: {authentication.configured ? 'configured' : 'not configured'}. Connection test: {record?.tested ? 'passed for the saved configuration' : 'required before activation'}.</p>
            <p>API origins: {authentication.api_origins.join(', ') || 'No executable origin known.'}</p>
            {!authentication.vault_unlocked && selectedSchemes.length > 0 && <p>Vault locked. Open the Vault view, unlock the selected envelope, then retry saving or testing. Stored secrets are never displayed.</p>}
            {authentication.requires_reentry && <p>Credential re-entry required: {authentication.reentry_reason || 'The authentication or destination context changed.'}</p>}
            {authentication.schemes.some(scheme => !scheme.supported) && <ul aria-label="Unsupported authentication schemes">{authentication.schemes.filter(scheme => !scheme.supported).map(scheme => <li key={scheme.id}>{scheme.id}: {scheme.reason || 'Unsupported authentication; no anonymous fallback.'}</li>)}</ul>}
          </div>}
          <details className="ci-disclosure"><summary>Connection test requirements</summary><p>Connection tests send no per-call arguments. Only native-verified fixed scalar header/query settings may come from saved configuration. Unmanaged parameters or required request bodies cannot be connection tests, even when reviewed as non-mutating.</p></details>
          <fieldset className="custom-integration-fields" disabled={busy || generating}>
            <label><span className="ci-field-label">Vault envelope{vaultRequired && <span className="ci-required" aria-hidden="true">Required</span>}</span><select aria-label="Vault envelope" required={vaultRequired} value={envelopeId} onChange={event => {
              if (event.target.value === envelopeId) return;
              setEnvelopeId(event.target.value); invalidatePendingRealmCredentials();
            }}>
              <option value="">Select an unlocked envelope</option>
              {envelopes.map(envelope => <option key={envelope.id} value={envelope.id}>{envelope.name}</option>)}
            </select></label>
            {definition.fields.filter(field => !field.secret).map(field => {
              const key = field.source_id ?? field.key;
              const change = (value: CustomIntegrationScalar | undefined) => {
                if (Object.is(values[key], value)) return;
                setValues(current => { const next = { ...current }; if (value === undefined) delete next[key]; else next[key] = value; return next; });
                invalidatePendingRealmCredentials();
              };
              return <div key={key}>
                <label><span className="ci-field-label">{field.label}{field.required && <span className="ci-required" aria-hidden="true">Required</span>}</span>
                  {field.enum ? <select aria-label={field.label} required={field.required} value={field.enum.findIndex(value => Object.is(value, values[key])) < 0 ? '' : String(field.enum.findIndex(value => Object.is(value, values[key])))} onChange={event => change(event.target.value === '' ? undefined : field.enum![Number(event.target.value)])}>
                    <option value="">Select a documented value</option>
                    {field.enum.map((value, index) => <option key={index} value={index}>{String(value)}</option>)}
                  </select> : field.type === 'boolean' ? field.default === undefined ? <select aria-label={field.label} required={field.required} value={values[key] === undefined ? '' : String(values[key])} onChange={event => change(event.target.value === '' ? undefined : event.target.value === 'true')}>
                    <option value="">Not configured</option><option value="true">True</option><option value="false">False</option>
                  </select> : <input type="checkbox" aria-label={field.label} checked={values[key] === true} onChange={event => change(event.target.checked)} />
                    : field.type === 'integer' || field.type === 'number' ? <input type="number" aria-label={field.label} required={field.required} step={field.type === 'integer' ? 1 : 'any'} value={values[key] === undefined ? '' : Number(values[key])} onChange={event => change(event.target.value === '' ? undefined : Number(event.target.value))} />
                      : <input aria-label={field.label} required={field.required} value={String(values[key] ?? '')} onChange={event => change(event.target.value)} />}
                </label>
                {field.source_id && <small>{field.location} <code>{field.name}</code>{field.required ? ' · Required' : ' · Optional'} — documented binding; AI cannot change its type, defaults, or constraints.</small>}
                {field.schema !== undefined && <details><summary>Documented constraints for {field.label}</summary><pre>{JSON.stringify({ schema: field.schema, default: field.default, enum: field.enum }, null, 2)}</pre></details>}
              </div>;
            })}
            {authenticationStale ? <p>Save this imported draft to review its native authentication choices before entering credentials.</p>
              : authentication ? selectedSchemes.map(scheme => <fieldset key={scheme.id} className="custom-integration-fields" aria-label={`Credentials for ${scheme.id}`} disabled={!scheme.supported}>
                <legend>{{ basic: 'Basic credentials', api_key: 'API key', bearer: 'Bearer token', oauth2: 'OAuth credentials', unsupported: 'Unsupported authentication' }[scheme.type]}</legend>
                {scheme.location && scheme.name && <p className="ci-hint">Sent in {scheme.location}: <code>{scheme.name}</code></p>}
                <p>{scheme.configured ? 'Stored credentials configured; values are never returned.' : 'Credentials not configured.'}</p>
                {!scheme.supported && <p>{scheme.reason || 'Unsupported authentication scheme.'}</p>}
                {scheme.oauth && oauth[scheme.id] && <>
                  <label>OAuth token URL<select value={oauth[scheme.id].token_url} onChange={event => changeOAuth(scheme.id, { token_url: event.target.value })}>
                    {scheme.oauth.token_urls.map(url => <option key={url} value={url}>{url}</option>)}
                  </select></label>
                  <p>Token origin: {tokenOrigin(oauth[scheme.id].token_url)}</p>
                  <label>OAuth client authentication<select value={oauth[scheme.id].client_auth} onChange={event => changeOAuth(scheme.id, { client_auth: event.target.value as 'basic' | 'form' })}>
                    {scheme.oauth.client_auth.map(mode => <option key={mode} value={mode}>{mode === 'basic' ? 'HTTP Basic' : 'Form body'}</option>)}
                  </select></label>
                  <p>Requested scopes — documented choices only:</p>
                  {scheme.oauth.scopes.map(scope => <label key={scope} className="ise-checkbox-label">
                    <input type="checkbox" checked={oauth[scheme.id].scopes.includes(scope)} onChange={event => changeOAuth(scheme.id, { scopes: event.target.checked ? [...oauth[scheme.id].scopes, scope] : oauth[scheme.id].scopes.filter(value => value !== scope) })} />Scope {scope}
                  </label>)}
                  <label className="ise-checkbox-label"><input type="checkbox" checked={oauth[scheme.id].reviewed} onChange={event => { const reviewed = event.target.checked; setOauth(current => ({ ...current, [scheme.id]: { ...current[scheme.id], reviewed } })); setDirty(true); }} />I reviewed the token URL, origin, scopes and client authentication</label>
                </>}
                {scheme.fields.map(field => <label key={field.name}><span className="ci-field-label">{field.label}{credentialEntryRequired(scheme.configured) && <span className="ci-required" aria-hidden="true">Required</span>}</span>
                  <input type="password" aria-label={field.label} required={credentialEntryRequired(scheme.configured)} autoComplete="off" value={schemeCredentials[scheme.id]?.[field.name] ?? ''} placeholder={credentialEntryRequired(scheme.configured) ? `Enter ${field.label}` : 'Blank preserves a compatible stored field'} onChange={event => {
                    const value = event.target.value;
                    setSchemeCredentials(current => ({ ...current, [scheme.id]: { ...current[scheme.id], [field.name]: value } })); setDirty(true);
                  }} />
                </label>)}
              </fieldset>)
                : [...(authFields[definition.auth.type] ?? []), ...definition.fields.filter(field => field.secret).map(field => [field.key, field.label])].map(([key, label]) => <label key={key}>{label}
                  <input type="password" autoComplete="off" value={credentials[key] ?? ''} onChange={event => { setCredentials({ ...credentials, [key]: event.target.value }); setDirty(true); }} />
                </label>)}
            {authentication && <details className="ci-disclosure"><summary>Custom server certificates</summary><fieldset className="custom-integration-fields" aria-label="Trusted server certificates">
              <legend>Trusted server certificate / CA bundle</legend>
              <p>Optional public server certificates or CA bundle in PEM: 256 KiB and at most 8 certificates per origin. This adds server trust only, never a client identity or mTLS; private keys are rejected. Trust applies only to the exact selected origin, not other API or token origins. Native TLS still validates the server chain, hostname and usage; system trust remains enabled.</p>
              <label>Certificate trust origin<select value={caOrigin} onChange={event => setCaOrigin(event.target.value)}>
                {!authentication.ca_origins.length && <option value="">No native-known origin available</option>}
                {authentication.ca_origins.map(origin => <option key={origin} value={origin}>{origin}</option>)}
              </select></label>
              <label>Trusted server certificate / CA bundle file<input type="file" accept=".pem,.crt,application/x-pem-file" disabled={!authentication.ca_origins.includes(caOrigin)} onChange={event => {
                const file = event.currentTarget.files?.[0]; event.currentTarget.value = ''; void uploadPublicCa(file);
              }} /></label>
              {authentication.tls.length ? <ul aria-label="Configured server trust">{authentication.tls.map(ca => <li key={ca.origin}>
                <span>{ca.origin} — trusted server certificates configured.</span>{' '}
                <button type="button" className="ise-btn-secondary" disabled={Boolean(caChanges[ca.origin]?.clear)} onClick={() => { setCaChanges(current => ({ ...current, [ca.origin]: { origin: ca.origin, clear: true } })); setDirty(true); }}>Remove trust for {ca.origin}</button>
              </li>)}</ul> : <p>No server certificate trust overrides configured.</p>}
              {Object.keys(caChanges).length > 0 && <ul aria-label="Pending server trust changes">{Object.values(caChanges).map(change => <li key={change.origin}>
                <span>{change.origin} — {change.clear ? 'removal pending; save to apply' : `${change.name} (${change.bytes} bytes), pending save`}</span>{' '}
                <button type="button" className="ise-btn-secondary" onClick={() => setCaChanges(current => { const next = { ...current }; delete next[change.origin]; return next; })}>Discard trust change for {change.origin}</button>
              </li>)}</ul>}
            </fieldset></details>}
          </fieldset>
          {record?.authentication && (record.authentication.requires_reentry || record.authentication.schemes.some(scheme => scheme.configured)) && (confirmClear
            ? <fieldset className="custom-integration-fields" aria-label="Confirm credential removal" disabled={busy}>
              <p>Clear stored credentials for {record.draft.name}? This will disable this integration and Network Architect access, revoke pending requests, and remove stored credential fields. It does not undo remote operations.</p>
              <div className="custom-integration-pages">
                <button type="button" className="ise-btn-secondary" onClick={() => setConfirmClear(false)}>Keep credentials</button>
                <button type="button" className="ise-btn-secondary" onClick={() => void clearStoredCredentials()}>Clear credentials and disable integration</button>
              </div>
            </fieldset>
            : <button type="button" className="ise-btn-secondary" disabled={busy || generating} onClick={() => setConfirmClear(true)}>Clear stored credentials…</button>)}
          </div>
          <div className="ci-step-actions">
            <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(2)}>Back</button>
            {endpointNeedsConfirmation ? <button type="button" className="ise-btn-primary" disabled={busy || generating || !endpointOption || !endpointValid || (endpointIsHttp && !endpoint.httpAcknowledged)} onClick={() => void saveEndpoint()}>Save API endpoint</button> : <>
              <button type="button" className={dirty || !record?.configured ? 'ise-btn-primary' : 'ise-btn-secondary'} disabled={busy || generating || Boolean(record && !authenticationStale && (endpoint.edited || endpointUnavailable || connectionRequirements.length > 0))} aria-describedby={record && !authenticationStale && connectionRequirements.length ? 'custom-connection-requirements' : undefined} onClick={() => void save()}>{authenticationStale || !record ? 'Save draft' : 'Save connection'}</button>
              <button type="button" className="ise-btn-primary" data-wizard-navigation disabled={!record?.configured || dirty || authenticationUnavailable || endpoint.edited || endpointUnavailable} onClick={() => navigate(4)}>Continue to test</button>
            </>}
          </div>
        </section>
        <section hidden={step !== 4} className="ise-section ci-step-panel" aria-label="Connection test">
          <h3 data-step-title="4" tabIndex={-1}>Test a safe request</h3>
          <p className="ci-step-intro">Choose one operation, confirm that it cannot change remote state, then test your saved connection.</p>
          {testFeedback && <ConnectionTestOutcome result={testFeedback} current={testFeedbackCurrent} active={step === 4} />}
          {(!record?.configured || authenticationUnavailable || endpointUnavailable) && <p className="ci-feedback">Save the API endpoint and connection settings in Connect before testing. <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(3)}>Go to Connect</button></p>}
          <fieldset className="custom-integration-fields" disabled={busy || generating}>
            <label><span className="ci-field-label">Connection test operation<span className="ci-required" aria-hidden="true">Required</span></span><select aria-label="Connection test operation" required value={definition.test_operation ?? ''} onChange={event => {
              setDefinition({ ...definition, test_operation: event.target.value || null }); setDirty(true);
            }}>
              <option value="">Choose an operation to review</option>
              {testCandidates.map(operation => <option key={operation.id} value={operation.id}>{operation.method} {operation.path}</option>)}
            </select></label>
            {!testCandidates.length && <p>No argument-free, supported read is available yet. Review the catalog and connection details; unsupported or file-only APIs cannot be connection tests.</p>}
            {testCandidate && <div className="ci-test-request"><code>{testCandidate.method} {testCandidate.path}</code><p>{testCandidate.summary || 'Review the documented behavior before allowing this request.'}</p>
              <label className="ise-checkbox-label"><input type="checkbox" required checked={reviewed.includes(testCandidate.id)} onChange={event => {
                setReviewed(current => event.target.checked ? [...new Set([...current, testCandidate.id])] : current.filter(id => id !== testCandidate.id)); setDirty(true);
              }} />I reviewed {testCandidate.method} {testCandidate.path} as non-mutating</label>
              <small>A GET or POST verb alone does not prove that an operation is safe.</small>
            </div>}
          </fieldset>
          {proseDraft && <section aria-label="Prose inventory review">
            <p>Prose exhaustiveness cannot be proven. Review all operations found in the supplied scope, including unsupported contracts and source gaps. This acknowledgement grants no write permission and never bypasses exact native change approvals.</p>
            {!proseReady && <p>Native grounding is missing, stale, or has unresolved extraction, structured-source, authentication or contract gaps. Supply missing nonsecret details and regenerate before reviewing this inventory.</p>}
            <label className="ise-checkbox-label"><input type="checkbox" checked={Boolean(proseAcknowledged)} disabled={busy || generating || !proseReady} onChange={event => {
              setProseReview({ scope: proseScope, checked: event.target.checked, changed: true }); setDirty(true);
            }} />I reviewed the supplied prose inventory and understand that exhaustiveness cannot be proven</label>
            {proseAcknowledged && (!savedProseAcknowledgement || proseAckChanged) && <p>Save this review, then run a fresh safe connection test for this exact revision before activation.</p>}
          </section>}
          {testBlockReason && <p id="custom-test-requirements" className="ci-save-reason" aria-live="polite">{testBlockReason}</p>}
          <div className="ci-step-actions">
            <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(3)}>Back</button>
            <button type="button" className={dirty ? 'ise-btn-primary' : 'ise-btn-secondary'} disabled={busy || generating || !testOperation || endpointUnavailable || endpoint.edited} onClick={() => void save()}>Save test selection</button>
            <button className={dirty || testFeedbackCurrent ? 'ise-btn-secondary' : 'ise-btn-primary'} aria-describedby={testBlockReason ? 'custom-test-requirements' : undefined} disabled={busy || generating || dirty || !record?.configured || !testOperation || authenticationUnavailable || endpoint.edited || endpointUnavailable} onClick={() => void test()}>Test connection</button>
            {record?.tested && record.test_receipt && <button type="button" className="ise-btn-primary" data-wizard-navigation disabled={busy || generating || dirty || !testOperation || authenticationUnavailable || endpoint.edited || endpointUnavailable} onClick={() => navigate(5)}>Continue to Activate</button>}
          </div>
          <p className="ci-hint">A successful connection test verifies that operation only—not every API in the inventory.</p>
        </section>
        <section hidden={step !== 5} className="ise-section ci-step-panel" aria-label="Activation and installed version">
          <h3 data-step-title="5" tabIndex={-1}>{alreadyInstalled ? 'Your integration is installed' : 'Activate your agent'}</h3>
          <p className="ci-step-intro">{alreadyInstalled ? 'Manage the installed version or return to Describe to prepare a separate draft.' : 'Activation makes this tested version available in the agent picker. Review replacement changes before continuing.'}</p>
          {!record?.tested && !alreadyInstalled && <p className="ci-feedback">Pass a fresh connection test before activation. <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(4)}>Go to Test</button></p>}
          {record && <>
            <label className="ise-checkbox-label">
              <input type="checkbox" checked={record.architect_enabled ?? false} disabled={busy || generating || !record.enabled || !record.active}
                onChange={event => void setArchitectEnabled(event.target.checked)} />Use in Network Architect
            </label>
            <p className="ci-hint">Optional after activation. Turning this off keeps the standalone agent available.</p>
            <details className="ci-disclosure"><summary>Network Architect permissions</summary>
              <p>Network Architect’s strict catalog lane combines opted-in custom native integrations—all supported operations, with exact approval for changes—with vetted built-in inventory reads only.</p>
              <p>Legacy Python, SSH, MCP, proxy, query, and shell tools are blocked in this lane. Built-in standalone agents and built-in-only Network Architect runs are unchanged.</p>
              <p>Activate the integration before opting in. Turning this off leaves the standalone agent active.</p>
            </details>
          </>}
          {record?.active && !alreadyInstalled && <fieldset className="custom-integration-fields" aria-label="Replacement review" disabled={busy || generating}>
            <legend>Review replacement</legend>
            <p>Active revision {record.active_revision ?? 'unknown'} remains installed. Draft revision {record.revision} is separate until you test and activate this replacement.</p>
            <p>Review operations, destinations, authentication, settings, side effects and newly exposed authority. Credential values are never part of this comparison.</p>
            {record.replacement_review ? <>
              <div><strong>Newly exposed authority</strong>
                {Array.isArray(record.replacement_review.new_authority) && record.replacement_review.new_authority.length > 0
                  ? <ul aria-label="Newly exposed authority">{record.replacement_review.new_authority.map((item, index) => <li key={index}>{typeof item === 'string' ? item
                    : item && typeof item === 'object' && typeof item.reason === 'string' ? `${typeof item.operation_id === 'string' ? `${item.operation_id}: ` : ''}${item.reason}` : JSON.stringify(item)}</li>)}</ul>
                  : <p>No additional authority reported by the native comparison.</p>}
              </div>
              <details><summary>Full native authority comparison</summary><pre>{JSON.stringify(record.replacement_review, null, 2)}</pre></details>
            </> : <p>Native comparison unavailable. Reopen this integration before replacing it.</p>}
            <label className="ise-checkbox-label"><input type="checkbox" checked={replacementAccepted} disabled={dirty || !record.tested || !record.test_receipt || !record.replacement_review}
              onChange={event => setReplacementAcceptedKey(event.target.checked ? replacementReviewKey : null)} />I reviewed this replacement and its newly exposed authority</label>
          </fieldset>}
          <div className="ise-actions ci-step-actions">
            <button type="button" className="ise-btn-secondary" data-wizard-navigation onClick={() => navigate(4)}>Back</button>
            <button hidden={alreadyInstalled} className="ise-btn-primary" disabled={busy || generating || dirty || !record?.tested || !record.test_receipt || alreadyInstalled || Boolean(record.active && !replacementAccepted) || !testOperation || authenticationUnavailable || !coverageAllowsActivation || endpoint.edited || endpointUnavailable} onClick={() => void activate()}>{record?.active ? 'Activate replacement' : 'Activate'}</button>
            {record?.active && !record.enabled && <button className="ise-btn-secondary" disabled={busy || Boolean(record.active_recovery)} title={record.active_recovery ?? undefined} onClick={() => void setInstalledEnabled(true)}>Enable installed version</button>}
            {record?.active_recovery && <p>Installed-version recovery is required. Configure, test, review and activate the exact replacement before enabling it; the native recovery message above explains why.</p>}
            {record?.enabled && <button className="ise-btn-secondary" disabled={busy} onClick={() => void setInstalledEnabled(false)}>Disable integration</button>}
          </div>
          {definition.coverage?.complete === false && !proseDraft && <p>Resolve inventory diagnostics such as unresolved references, cycles, or conflicts, then reimport before activation. A successful health test does not complete the inventory.</p>}
          <p>A successful connection test verifies that operation only—not every API in the inventory.</p>
        </section>
      </>}
    </div>
  );
}
