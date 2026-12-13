import { useEffect, useRef, useState } from 'react';
import {
  customIntegrationsActivate, customIntegrationsBuild, customIntegrationsConfigure,
  customIntegrationsList, customIntegrationsSave, customIntegrationsSetEnabled,
  customIntegrationsImport, customIntegrationsBuilderStatus, customIntegrationsBuilderCancel,
  customIntegrationsTest, type CustomIntegrationDefinition, type CustomIntegrationRecord,
  type IntegrationDocument, type IntegrationMessage, type CustomIntegrationScalar, type IntegrationBuilderJob, type IntegrationBuildResult, type IntegrationBuilderStatus,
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
const PAGE_SIZE = 100;
const DEFAULT_BUILD_REQUEST = 'Create an agent for all documented REST operations in the supplied specifications; ask for missing details.';

function builderPending(status: IntegrationBuilderStatus | undefined) {
  return status === 'running' || status === 'cleanup_pending';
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

type BuilderOwner = {
  jobId: string; recordId: string | null; job: IntegrationBuilderJob;
  cancelRequested?: boolean; polling?: boolean; recordRecovered?: boolean; cancelling?: boolean;
};

export default function CustomIntegrationsSettingsTab() {
  const [definition, setDefinition] = useState<CustomIntegrationDefinition | null>(null);
  const [record, setRecord] = useState<CustomIntegrationRecord | null>(null);
  const [records, setRecords] = useState<CustomIntegrationRecord[]>([]);
  const [envelopes, setEnvelopes] = useState<EnvelopeDto[]>([]);
  const [envelopeId, setEnvelopeId] = useState('');
  const [reviewed, setReviewed] = useState<string[]>([]);
  const [message, setMessage] = useState('');
  const [url, setUrl] = useState('');
  const [docs, setDocs] = useState('');
  const [uploads, setUploads] = useState<{ name: string; text: string }[]>([]);
  const [operationQuery, setOperationQuery] = useState('');
  const [operationPage, setOperationPage] = useState(0);
  const [history, setHistory] = useState<IntegrationMessage[]>([]);
  const [questions, setQuestions] = useState<string[]>([]);
  const [values, setValues] = useState<Record<string, CustomIntegrationScalar>>({});
  const [credentials, setCredentials] = useState<Record<string, string>>({});
  const [credentialNotice, setCredentialNotice] = useState('');
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(true);
  const [builderJob, setBuilderJob] = useState<IntegrationBuilderJob | null>(null);
  const [cancellingJob, setCancellingJob] = useState(false);
  const activeJob = useRef<BuilderOwner | null>(null);
  const jobs = useRef(new Map<string, BuilderOwner>());
  const recordCache = useRef<CustomIntegrationRecord[]>([]);
  const selection = useRef(0);
  const mounted = useRef(true);
  const generating = builderPending(builderJob?.status);
  const builderProgress = builderJob?.status === 'cleanup_pending'
    ? `Native process cleanup is pending${builderJob.phase === 'cancelling' || builderJob.phase === 'finishing' ? ` (${builderJob.phase})` : ''}. Process termination is not confirmed. ${builderJob.cleanup_error || builderJob.error || 'Status will retry; cancellation remains available.'}`
    : builderJob?.phase || 'Generating metadata…';
  const [status, setStatus] = useState('');
  const [error, setError] = useState<string | null>(null);
  const baseDestinations = documentedServerUrls(definition?.servers);
  const destinations = [...new Set([...baseDestinations, ...(definition?.operations.flatMap(operation => documentedServerUrls(operation.effective_servers)) ?? [])])];
  const testOperations = definition?.operations.filter(operation =>
    ['GET', 'POST'].includes(operation.method) && !operation.unsupported_reason && reviewed.includes(operation.id) &&
    (operation.effective_servers === undefined ? baseDestinations.length > 0 : documentedServerUrls(operation.effective_servers).length > 0) &&
    (operation.connection_test_without_arguments ?? !operation.parameters?.length) && !(operation.request_body && typeof operation.request_body === 'object' &&
      'required' in operation.request_body && operation.request_body.required === true)) ?? [];
  const testOperation = testOperations.find(operation => operation.id === definition?.test_operation)?.id ?? null;
  const search = operationQuery.trim().toLowerCase();
  const matchingOperations = definition?.operations.filter(operation =>
    [operation.id, operation.method, operation.path, operation.summary, operation.unsupported_reason]
      .some(value => value?.toLowerCase().includes(search))) ?? [];
  const page = Math.min(operationPage, Math.max(0, Math.ceil(matchingOperations.length / PAGE_SIZE) - 1));
  const visibleOperations = matchingOperations.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE);
  const previewDefinition = definition && { ...definition, fields: definition.fields.map(field => field.secret
    ? { ...field, default: undefined, enum: undefined, schema: undefined } : field) };

  useEffect(() => {
    let active = true;
    mounted.current = true;
    customIntegrationsList().then(items => { if (active) cacheRecords(items); })
      .catch(() => { if (active) setError('Could not load integrations. Reopen this page to retry.'); });
    vault.listEnvelopes().then(items => { if (active) setEnvelopes(items); })
      .catch(() => { if (active) setError('Could not load vault envelopes. Open the Vault view and retry.'); });
    return () => { active = false; mounted.current = false; activeJob.current = null; jobs.current.clear(); };
  }, []);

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
        if (persisted && activeJob.current === owner) applyBuilderRecord(persisted);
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
  async function refreshRecords() {
    const items = await customIntegrationsList();
    return mounted.current ? cacheRecords(items) : [];
  }
  function updateRecord(item: CustomIntegrationRecord) {
    setRecord(cacheRecords([item]).find(saved => saved.id === item.id) ?? item);
  }
  function showRecord(item: CustomIntegrationRecord | null) {
    setRecord(item); setDefinition(item?.draft ?? null);
    setEnvelopeId(typeof item?.values.vault_envelope_id === 'string' ? item.values.vault_envelope_id : '');
    setReviewed(Array.isArray(item?.values.reviewed_reads) ? item.values.reviewed_reads : []);
    setValues(item ? fieldValues(item.draft, item) : {}); setCredentials({}); setCredentialNotice('');
    setHistory(item?.builder?.messages ?? []); setQuestions(item?.builder?.questions ?? []);
    setMessage(''); setDocs(''); setUploads((item?.builder?.documents ?? []).filter((source): source is { name: string; text: string } => 'name' in source));
    setOperationQuery(''); setOperationPage(0);
    setUrl(item?.builder?.documents.find((source): source is { url: string } => 'url' in source)?.url ?? '');
    setError(item?.builder?.error ?? (item?.builder?.status === 'interrupted' ? 'Generation was interrupted. Review the saved conversation and retry.' : null));
    setStatus(''); setDirty(false); setCancellingJob(false);
    const owner = [...jobs.current.values()].reverse().find(candidate => candidate.recordId === (item?.id ?? null) && builderPending(candidate.job.status));
    activeJob.current = owner ?? null;
    setCancellingJob(Boolean(owner?.cancelling));
    setBuilderJob(owner?.job ?? (item?.builder ? { job_id: item.builder.job_id, status: item.builder.status, phase: item.builder.phase, cleanup_error: item.builder.cleanup_error, error: item.builder.error } : null));
  }
  function openRecord(id: string) {
    const version = ++selection.current;
    showRecord(recordCache.current.find(item => item.id === id) ?? null);
    void refreshRecords().then(items => {
      if (!mounted.current || selection.current !== version) return;
      const fresh = items.find(item => item.id === id);
      const owner = activeJob.current;
      if (fresh?.builder && owner?.recordId === id && fresh.builder.job_id === owner.jobId && !builderPending(fresh.builder.status)) {
        applyBuilderJob({ job_id: owner.jobId, status: fresh.builder.status, error: fresh.builder.error, record: fresh }, owner);
      } else if (fresh && (owner?.recordId === id || builderPending(fresh.builder?.status))) showRecord(fresh);
    }).catch(() => {
      if (mounted.current && selection.current === version && activeJob.current) setError('Could not refresh the running draft. Its job is still tracked; retry reopening it or check status.');
    });
  }
  async function perform(work: () => Promise<void>) {
    setBusy(true); setError(null); setStatus('');
    try { await work(); } catch (cause) { setError(String(cause)); }
    finally { setBusy(false); }
  }
  function validateSources(sources: { name: string; size: number }[]) {
    if (sources.length + Number(Boolean(url.trim())) > MAX_DOCUMENTS) throw new Error('Use at most 16 documents per import. Remove a source and retry; the current draft is unchanged.');
    if (sources.some(source => source.size > MAX_DOCUMENT_BYTES)) throw new Error('Each document is limited to 2 MiB of UTF-8 text. Remove or reduce the source and retry; the current draft is unchanged.');
    if (sources.reduce((total, source) => total + source.size, 0) > MAX_TOTAL_DOCUMENT_BYTES) throw new Error('Documents are limited to 8 MiB combined. Remove a source and retry; the current draft is unchanged.');
  }
  async function uploadFiles(files: File[]) {
    if (!files.length) return;
    await perform(async () => {
      if (files.some(file => !/\.(json|ya?ml)$/i.test(file.name))) throw new Error('Choose OpenAPI/Swagger JSON or YAML files (.json, .yaml, .yml).');
      const existing = [...uploads, ...(docs.trim() ? [{ name: 'Pasted documentation', text: docs }] : [])];
      validateSources([...existing.map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })), ...files]);
      const documents = await Promise.all(files.map(file => new Promise<{ name: string; text: string }>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve({ name: file.name, text: String(reader.result ?? '') });
        reader.onerror = () => reject(new Error(`Could not read ${file.name}. Reselect the file and retry.`));
        reader.onabort = () => reject(new Error(`Reading ${file.name} was cancelled. Reselect the file and retry.`));
        reader.readAsText(file);
      })));
      validateSources([...existing, ...documents].map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })));
      setUploads(current => [...current, ...documents]);
    });
  }
  function builderDocuments(): IntegrationDocument[] {
    const structured = [...uploads, ...(docs.trim() ? [{ name: 'Pasted documentation', text: docs }] : [])];
    validateSources(structured.map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })));
    return [...(url.trim() ? [{ url: url.trim() }] : []), ...structured];
  }
  function clearPendingCredentials() {
    setCredentials({});
    setCredentialNotice('Re-enter any unsaved credentials before configuring this replaced draft. Stored active credentials remain in the vault; they were not copied.');
  }
  function applyBuilderRecord(item: CustomIntegrationRecord) {
    item = cacheRecords([item]).find(saved => saved.id === item.id) ?? item;
    setRecord(item); setDefinition(item.draft); clearPendingCredentials();
    if (activeJob.current) activeJob.current.recordId = item.id;
    setValues(current => ({ ...fieldValues(item.draft, item), ...current }));
    setReviewed(Array.isArray(item.values.reviewed_reads) ? item.values.reviewed_reads : []);
    if (item.builder) {
      setHistory(item.builder.messages); setQuestions(item.builder.questions);
      setUploads(item.builder.documents.filter((source): source is { name: string; text: string } => 'name' in source));
      setDocs('');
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
    const resultRecord = job.record && (!job.record.builder || job.record.builder.job_id === job.job_id) ? job.record : null;
    if (resultRecord) { owner.recordId = resultRecord.id; cacheRecords([resultRecord]); }
    else cacheRecords(recordCache.current);
    if (!visible) { void refreshRecords().catch(() => {}); return; }
    activeJob.current = null; setCancellingJob(false);
    if (resultRecord) applyBuilderRecord(resultRecord);
    if (job.status === 'completed') { setStatus('Metadata generation completed. Review the canonical catalog and connection settings before saving.'); setMessage(''); setDirty(true); }
    else if (job.status === 'cancelled') setStatus('Generation cancelled; no remote rollback was performed. The installed integration is unchanged.');
    else setError(job.error ?? job.record?.builder?.error ?? `Generation ${job.status}. Review the saved draft and retry.`);
  }
  function applyImportedDefinition(result: IntegrationBuildResult) {
    setQuestions(result.questions);
    if (result.definition) {
      setDefinition(result.definition); setValues(fieldValues(result.definition)); clearPendingCredentials();
      setReviewed([]); setDirty(true); setOperationQuery(''); setOperationPage(0);
    }
  }
  async function importCatalog() {
    await perform(async () => {
      const result = await customIntegrationsImport(builderDocuments());
      applyImportedDefinition(result);
      setStatus(result.reply || 'Catalog imported. Review coverage before configuring or activating.');
    });
  }
  async function build() {
    if (activeJob.current || busy) return;
    let documents: IntegrationDocument[];
    try { documents = builderDocuments(); } catch (cause) { setError(String(cause)); return; }
    if (!message.trim() && !documents.length) return;
    const jobId = crypto.randomUUID();
    const owner: BuilderOwner = { jobId, recordId: record?.id ?? null,
      job: { job_id: jobId, status: 'running', phase: 'Generating metadata with the configured AI provider…' } };
    jobs.current.set(jobId, owner);
    activeJob.current = owner;
    setBuilderJob(owner.job);
    setError(null); setStatus(''); setCancellingJob(false);
    const requestMessage = message.trim() || DEFAULT_BUILD_REQUEST;
    setHistory(items => [...items, { role: 'user', content: requestMessage }]);
    try {
      const pending = customIntegrationsBuild({ id: record?.id ?? null, jobId: owner.jobId, message: requestMessage, documents, history, current: previewDefinition });
      void pollBuilderJob(owner);
      const result = await pending;
      if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status) || (result.job_id && result.job_id !== owner.jobId)) return;
      if (result.record || result.status) {
        applyBuilderJob({ job_id: owner.jobId, status: result.status ?? 'completed', record: result.record, error: result.error, phase: result.phase, cleanup_error: result.cleanup_error }, owner);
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
        setHistory(items => [...items, { role: 'assistant', content: result.reply }]); setMessage('');
      }
    } catch (cause) {
      if (!mounted.current || jobs.current.get(owner.jobId) !== owner || !builderPending(owner.job.status)) return;
      owner.job = { ...owner.job, phase: 'Generation request failed; native work may still be running. Status will retry; you may cancel.' };
      if (activeJob.current === owner) {
        setBuilderJob(owner.job);
        setError(`Generation request failed: ${String(cause)}. Native work may still be running; check status or cancel. The installed integration is unchanged.`);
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
  async function save() {
    await perform(async () => {
      if (!definition) return;
      const reviewedDefinition = { ...definition, test_operation: testOperation, operations: definition.operations.map(operation => ({
        ...operation, read_only: reviewed.includes(operation.id),
      })) };
      let saved = await customIntegrationsSave(record?.id ?? null, reviewedDefinition);
      updateRecord(saved);
      if (envelopeId) {
        const canonical = definition.fields.filter(field => !field.secret && field.source_id);
        const settings = Object.fromEntries(canonical.filter(field => Object.prototype.hasOwnProperty.call(values, field.source_id!)).map(field => [field.source_id!, values[field.source_id!]]));
        const legacyValues = Object.fromEntries(definition.fields.filter(field => !field.secret && !field.source_id && Object.prototype.hasOwnProperty.call(values, field.key)).map(field => [field.key, values[field.key]]));
        saved = await customIntegrationsConfigure(saved.id, {
          ...legacyValues, vault_envelope_id: envelopeId, reviewed_reads: reviewed, ...(canonical.length ? { settings } : {}),
        }, credentials);
        updateRecord(saved); setCredentials({});
      }
      setDirty(false); setCredentialNotice('');
      setStatus(saved.configured ? 'Draft and encrypted connection settings saved. Run the connection test next.' : 'Inactive draft saved. Configure an unlocked vault and reviewed read before testing.');
    });
  }
  async function test() {
    await perform(async () => {
      if (!record) return;
      const result = await customIntegrationsTest(record.id);
      const updated = (await customIntegrationsList()).find(item => item.id === record.id);
      if (!updated) throw new Error('Integration no longer exists. Reopen it before continuing.');
      updateRecord(updated); setStatus(result.message);
    });
  }
  async function activate() {
    await perform(async () => {
      if (!record) return;
      updateRecord(await customIntegrationsActivate(record.id));
      useAgentsStore.getState().setAgents(await agentsList());
      setStatus('Integration activated. Select its agent in the normal agent picker.');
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
  async function disable() {
    await perform(async () => {
      if (!record) return;
      updateRecord(await customIntegrationsSetEnabled(record.id, false, false));
      useAgentsStore.getState().setAgents(await agentsList());
      setStatus('Integration disabled. New requests and stale runs are rejected.');
    });
  }

  return (
    <div className="ise-tab custom-integrations-tab">
      <header className="ise-header">
        <h2>Custom Integrations</h2>
        <p className="ise-subtitle">Import, review, test, then activate a standalone REST agent.</p>
      </header>
      <p>Import OpenAPI and Swagger catalogs from JSON or YAML files and pasted text. Import inventories documented operations; it does not prove every API can execute.</p>
      <p>Native execution currently supports Basic authentication and static GET, POST, PUT, PATCH, DELETE operations with JSON bodies. Only explicitly reviewed non-mutating GET/POST operations can run without approval; other supported operations require approval of the exact native request.</p>
      <p>Network Architect supports direct calls and delegated specialists through the same native approval boundary. Documented scalar header/query settings are bound from your configuration, never model-supplied values. URL imports, other authentication, path/server templates, nested parameters, and form/file uploads follow later.</p>
      {error && <p role="alert">{error}</p>}
      {status && <p role="status">{status}</p>}
      <label className="custom-integration-picker">Saved integrations
        <select aria-label="Saved integrations" value={record?.id ?? ''} disabled={busy} onChange={event => openRecord(event.target.value)}>
          <option value="">New integration</option>
          {records.map(item => <option key={item.id} value={item.id}>{item.draft.name}{item.enabled ? ' — active' : ' — inactive'}</option>)}
        </select>
      </label>
      <section className="ise-section" aria-label="Integration builder">
        <h3>Build with documentation</h3>
        <p>Do not put credentials in the request or documentation. Use the separate encrypted connection form.</p>
        <p>Generate metadata using the AI provider already configured in Settings, or import the catalog without AI. Native code preserves the full canonical operation inventory and documented setting constraints. Generation never configures, tests, activates, or calls the product API.</p>
        <ol className="custom-integration-history" aria-label="Conversation" aria-live="polite">
          {history.map((item, index) => <li key={index}><strong>{item.role === 'user' ? 'You' : 'Importer'}</strong><p>{item.content}</p></li>)}
        </ol>
        {questions.length > 0 && <ul aria-label="Questions">{questions.map((question, index) => <li key={index}>{question}</li>)}</ul>}
        <fieldset disabled={busy || generating} className="custom-integration-fields">
          <label>Request or revision<textarea value={message} rows={2} onChange={event => setMessage(event.target.value)} /></label>
          <label>Documentation URL<input type="url" value={url} onChange={event => setUrl(event.target.value)} aria-describedby="custom-url-limit" /></label>
          <small id="custom-url-limit">URL import is not enabled yet; upload or paste structured documents below. No URL is fetched by this form.</small>
          <label>Upload API documents<input type="file" multiple accept=".json,.yaml,.yml,application/json,application/yaml,text/yaml" aria-describedby="custom-upload-limits" onChange={event => {
            const files = Array.from(event.currentTarget.files ?? []); event.currentTarget.value = ''; void uploadFiles(files);
          }} /></label>
          <small id="custom-upload-limits">Up to 16 documents; 2 MiB UTF-8 text per document, 8 MiB combined. Limits reject the import without replacing the draft; native diagnostics identify incomplete coverage.</small>
          <label>Paste documentation<textarea value={docs} rows={6} onChange={event => {
            const text = event.target.value;
            if (new TextEncoder().encode(text).byteLength > MAX_DOCUMENT_BYTES) {
              setError('Pasted documentation is limited to 2 MiB of UTF-8 text; the previous source is unchanged. Reduce the document and retry.');
              return;
            }
            setDocs(text);
          }} /></label>
        </fieldset>
        {uploads.length > 0 && <ul className="custom-integration-uploads" aria-label="Uploaded API documents">
          {uploads.map((source, index) => <li key={`${source.name}:${index}`}><span>{source.name}</span>
            <button type="button" className="ise-btn-secondary" disabled={busy || generating} aria-label={`Remove ${source.name}`} onClick={() => setUploads(current => current.filter((_, position) => position !== index))}>Remove</button>
          </li>)}
        </ul>}
        <div className="custom-integration-pages">
          <button type="button" className="ise-btn-secondary" disabled={busy || generating || (!docs.trim() && !uploads.length)} onClick={() => void importCatalog()}>Import catalog</button>
          <button className="ise-btn-primary" disabled={busy || generating || (!message.trim() && !docs.trim() && !uploads.length)} onClick={() => void build()}>
            {builderJob?.status === 'cleanup_pending' ? 'Cleanup pending…' : generating ? 'Generating…' : busy ? 'Working…' : definition ? 'Revise draft' : 'Generate draft'}
          </button>
          {generating && <button type="button" className="ise-btn-secondary" disabled={cancellingJob} onClick={() => void cancelGeneration()}>{cancellingJob ? 'Cancelling…' : 'Cancel generation'}</button>}
        </div>
        {generating && <p role="status"><span>{builderProgress}</span> You can select another saved integration while this job runs.</p>}
      </section>
      {definition && <>
        <section className="ise-section" aria-label="Draft preview">
          <h3>{definition.name}</h3>
          <p>{definition.description}</p>
          <p>{record?.enabled ? 'An active version is installed. Connection changes require a new test and activation.' : 'Inactive draft. Review destinations and coverage before activation.'}</p>
          <h4>API destinations</h4>
          <ul aria-label="API destinations">{destinations.map(server => <li key={server}><code>{server}</code></li>)}</ul>
          <p>Authentication: {definition.auth.type}</p>
          {definition.auth.type === 'unsupported' && <p>Unsupported authentication contract. The catalog is retained for review, not treated as unauthenticated execution.</p>}
          {definition.auth.token_url && <p>Token URL: <code>{definition.auth.token_url}</code></p>}
          {definition.coverage ? <p className="custom-integration-coverage">
            <strong>{definition.coverage.complete ? 'Inventory enumeration complete' : 'Incomplete inventory coverage'}</strong>
            {' — '}{definition.coverage.source_count} sources; {definition.coverage.known_operations} known operations; {definition.coverage.unsupported_operations} unsupported operations.
          </p> : <p>Inventory completeness has not been reported for this draft.</p>}
          <p>Inventory completeness is not execution coverage. Unsupported operations stay in the catalog; inspect diagnostics and source evidence before relying on coverage.</p>
          <h4>{definition.operations.length} documented operations</h4>
          <p>Select only GET/POST operations you have verified cannot change remote state. The HTTP verb alone is not proof of read-only behavior. Leave changes and uncertain operations unchecked so they require approval.</p>
          <label className="custom-integration-search">Search documented operations
            <input type="search" value={operationQuery} aria-describedby="custom-operation-count" onChange={event => { setOperationQuery(event.target.value); setOperationPage(0); }} />
          </label>
          <p id="custom-operation-count" aria-live="polite">Showing {matchingOperations.length ? page * PAGE_SIZE + 1 : 0}–{page * PAGE_SIZE + visibleOperations.length} of {matchingOperations.length} matching operations ({definition.operations.length} total).</p>
          <ul className="custom-integration-operations" aria-label="Documented operations">
            {visibleOperations.map((operation, index) => {
              const targets = operation.effective_servers === undefined ? baseDestinations : documentedServerUrls(operation.effective_servers);
              const destinationLabel = destinations.length > 1 || !targets.length ? ` — ${targets.join(', ') || 'destination unresolved'}` : '';
              return <li key={`${operation.id}:${page * PAGE_SIZE + index}`}>
              <code>{operation.method} {operation.path}</code> — {operation.summary || operation.id}
              {destinations.length > 1 && targets.length > 0 && <p>Documented destination: <code>{targets.join(', ')}</code></p>}
              {!targets.length && <p>Documented destination unavailable; inspect operation diagnostics before reviewing access.</p>}
              {['GET', 'POST'].includes(operation.method) && !operation.unsupported_reason ? <label className="ise-checkbox-label">
                <input type="checkbox" disabled={busy || generating || definition.auth.type === 'unsupported' || !targets.length} checked={reviewed.includes(operation.id)} onChange={event => {
                  const next = event.target.checked ? [...reviewed, operation.id] : reviewed.filter(id => id !== operation.id);
                  setReviewed(next);
                  setDefinition({ ...definition, test_operation: next.includes(definition.test_operation ?? '') ? definition.test_operation : null });
                  setDirty(true);
                }} />I reviewed {operation.method} {operation.path} as non-mutating{destinationLabel}
              </label> : null}
              <p>{operation.unsupported_reason ?? (definition.auth.type === 'unsupported' ? 'Unsupported authentication — execution is unavailable.' : ['GET', 'POST'].includes(operation.method) && reviewed.includes(operation.id)
                ? 'Reviewed non-mutating read — no change approval required.' : 'Approval required — review the exact request before execution.')}</p>
              <details><summary>Operation details and source evidence</summary>
                <pre aria-label="Operation contract and evidence">{JSON.stringify(operation, null, 2)}</pre>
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
          <details><summary>Generated definition</summary><pre>{JSON.stringify(previewDefinition, null, 2)}</pre></details>
        </section>
        <section className="ise-section" aria-label="Draft connection settings">
          <h3>Connection & credentials</h3>
          {credentialNotice && <p>{credentialNotice}</p>}
          <p>Create and unlock an envelope in the app’s Vault view first. Credentials are stored separately; blank fields preserve an existing pair. Saving connection changes disables execution until tested and activated again.</p>
          <p>Connection tests send no per-call arguments. Only native-verified fixed scalar header/query settings may come from saved configuration. Unmanaged parameters or required request bodies cannot be connection tests, even when reviewed as non-mutating.</p>
          <fieldset className="custom-integration-fields" disabled={busy || generating}>
            <label>Connection test operation<select aria-label="Connection test operation" value={testOperation ?? ''} onChange={event => {
              setDefinition({ ...definition, test_operation: event.target.value || null }); setDirty(true);
            }}>
              <option value="">Select a reviewed read</option>
              {testOperations.map(operation => <option key={operation.id} value={operation.id}>{operation.method} {operation.path}</option>)}
            </select></label>
            <label>Vault envelope<select aria-label="Vault envelope" value={envelopeId} onChange={event => { setEnvelopeId(event.target.value); setDirty(true); }}>
              <option value="">Select an unlocked envelope</option>
              {envelopes.map(envelope => <option key={envelope.id} value={envelope.id}>{envelope.name}</option>)}
            </select></label>
            {definition.fields.filter(field => !field.secret).map(field => {
              const key = field.source_id ?? field.key;
              const change = (value: CustomIntegrationScalar | undefined) => {
                setValues(current => { const next = { ...current }; if (value === undefined) delete next[key]; else next[key] = value; return next; });
                setDirty(true);
              };
              return <div key={key}>
                <label>{field.label}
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
            {[...(authFields[definition.auth.type] ?? []), ...definition.fields.filter(field => field.secret).map(field => [field.key, field.label])].map(([key, label]) => <label key={key}>{label}
              <input type="password" autoComplete="off" value={credentials[key] ?? ''} onChange={event => { setCredentials({ ...credentials, [key]: event.target.value }); setDirty(true); }} />
            </label>)}
          </fieldset>
          {record && <>
            <label className="ise-checkbox-label">
              <input type="checkbox" checked={record.architect_enabled ?? false} disabled={busy || generating || !record.enabled || !record.active}
                onChange={event => void setArchitectEnabled(event.target.checked)} />Use in Network Architect
            </label>
            <p>Network Architect’s strict catalog lane combines opted-in custom native integrations—all supported operations, with exact approval for changes—with vetted built-in inventory reads only.</p>
            <p>Legacy Python, SSH, MCP, proxy, query, and shell tools are blocked in this lane. Built-in standalone agents and built-in-only Network Architect runs are unchanged.</p>
            <p>Activate the integration before opting in. Turning this off leaves the standalone agent active.</p>
          </>}
          <div className="ise-actions">
            <button className="ise-btn-secondary" disabled={busy || generating} onClick={() => void save()}>Save draft</button>
            <button className="ise-btn-secondary" disabled={busy || generating || dirty || !record?.configured || !testOperation || definition.auth.type === 'unsupported'} onClick={() => void test()}>Test connection</button>
            <button className="ise-btn-primary" disabled={busy || generating || dirty || !record?.tested || record.enabled || !testOperation || definition.auth.type === 'unsupported' || definition.coverage?.complete === false} onClick={() => void activate()}>Activate</button>
            {record?.enabled && <button className="ise-btn-secondary" disabled={busy} onClick={() => void disable()}>Disable integration</button>}
          </div>
          {definition.coverage?.complete === false && <p>Resolve inventory diagnostics such as unresolved references, cycles, or conflicts, then reimport before activation. A successful health test does not complete the inventory.</p>}
          <p>A successful connection test verifies that operation only—not every API in the inventory.</p>
        </section>
      </>}
    </div>
  );
}
