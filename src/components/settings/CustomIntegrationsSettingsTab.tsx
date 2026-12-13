import { useEffect, useState } from 'react';
import {
  customIntegrationsActivate, customIntegrationsBuild, customIntegrationsConfigure,
  customIntegrationsList, customIntegrationsSave, customIntegrationsSetEnabled,
  customIntegrationsTest, type CustomIntegrationDefinition, type CustomIntegrationRecord,
  type IntegrationDocument, type IntegrationMessage,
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

function documentedServerUrls(servers: unknown): string[] {
  if (!Array.isArray(servers)) return [];
  return servers.flatMap((server: unknown) => {
    const url = typeof server === 'string' ? server
      : server && typeof server === 'object' && 'url' in server ? server.url : null;
    return typeof url === 'string' && url.trim() ? [url] : [];
  });
}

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
  const [values, setValues] = useState<Record<string, string>>({});
  const [credentials, setCredentials] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [dirty, setDirty] = useState(true);
  const [status, setStatus] = useState('');
  const [error, setError] = useState<string | null>(null);
  const baseDestinations = documentedServerUrls(definition?.servers);
  const destinations = [...new Set([...baseDestinations, ...(definition?.operations.flatMap(operation => documentedServerUrls(operation.effective_servers)) ?? [])])];
  const testOperations = definition?.operations.filter(operation =>
    ['GET', 'POST'].includes(operation.method) && !operation.unsupported_reason && reviewed.includes(operation.id) &&
    (operation.effective_servers === undefined ? baseDestinations.length > 0 : documentedServerUrls(operation.effective_servers).length > 0) &&
    !operation.parameters?.length && !(operation.request_body && typeof operation.request_body === 'object' &&
      'required' in operation.request_body && operation.request_body.required === true)) ?? [];
  const testOperation = testOperations.find(operation => operation.id === definition?.test_operation)?.id ?? null;
  const search = operationQuery.trim().toLowerCase();
  const matchingOperations = definition?.operations.filter(operation =>
    [operation.id, operation.method, operation.path, operation.summary, operation.unsupported_reason]
      .some(value => value?.toLowerCase().includes(search))) ?? [];
  const page = Math.min(operationPage, Math.max(0, Math.ceil(matchingOperations.length / PAGE_SIZE) - 1));
  const visibleOperations = matchingOperations.slice(page * PAGE_SIZE, (page + 1) * PAGE_SIZE);

  useEffect(() => {
    let active = true;
    customIntegrationsList().then(items => { if (active) setRecords(items); })
      .catch(() => { if (active) setError('Could not load integrations. Reopen this page to retry.'); });
    vault.listEnvelopes().then(items => { if (active) setEnvelopes(items); })
      .catch(() => { if (active) setError('Could not load vault envelopes. Open the Vault view and retry.'); });
    return () => { active = false; };
  }, []);

  function updateRecord(item: CustomIntegrationRecord) {
    setRecord(item);
    setRecords(items => [...items.filter(old => old.id !== item.id), item]);
  }
  function openRecord(id: string) {
    const item = records.find(item => item.id === id) ?? null;
    setRecord(item); setDefinition(item?.draft ?? null);
    setEnvelopeId(typeof item?.values.vault_envelope_id === 'string' ? item.values.vault_envelope_id : '');
    setReviewed(Array.isArray(item?.values.reviewed_reads) ? item.values.reviewed_reads : []);
    setValues({}); setCredentials({}); setHistory([]); setQuestions([]);
    setMessage(''); setDocs(''); setUploads([]); setOperationQuery(''); setOperationPage(0);
    setUrl(''); setError(null); setStatus(''); setDirty(false);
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
  async function build() {
    await perform(async () => {
      const structured = [...uploads, ...(docs.trim() ? [{ name: 'Pasted documentation', text: docs }] : [])];
      validateSources(structured.map(source => ({ name: source.name, size: new TextEncoder().encode(source.text).byteLength })));
      const documents: IntegrationDocument[] = [];
      if (url.trim()) documents.push({ url: url.trim() });
      documents.push(...structured);
      const result = await customIntegrationsBuild({ message, documents, history, current: definition });
      setHistory(items => [...items, { role: 'user', content: message }, { role: 'assistant', content: result.reply }]);
      setQuestions(result.questions);
      if (result.definition) {
        setDefinition(result.definition);
        setValues(Object.fromEntries(result.definition.fields.filter(field => !field.secret).map(field => [field.key, field.default ?? ''])));
        setReviewed([]); setCredentials({}); setDirty(true); setOperationQuery(''); setOperationPage(0);
      }
      setMessage('');
    });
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
        saved = await customIntegrationsConfigure(saved.id, {
          ...values, vault_envelope_id: envelopeId, reviewed_reads: reviewed,
        }, credentials);
        updateRecord(saved); setCredentials({});
      }
      setDirty(false);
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
      <p>Network Architect supports direct calls and delegated specialists through the same native approval boundary. URL imports, conversational AI, other authentication, parameters, custom headers, and form/file uploads follow later.</p>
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
        <ol className="custom-integration-history" aria-label="Conversation" aria-live="polite">
          {history.map((item, index) => <li key={index}><strong>{item.role === 'user' ? 'You' : 'Importer'}</strong><p>{item.content}</p></li>)}
        </ol>
        {questions.length > 0 && <ul aria-label="Questions">{questions.map((question, index) => <li key={index}>{question}</li>)}</ul>}
        <fieldset disabled={busy} className="custom-integration-fields">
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
            <button type="button" className="ise-btn-secondary" disabled={busy} aria-label={`Remove ${source.name}`} onClick={() => setUploads(current => current.filter((_, position) => position !== index))}>Remove</button>
          </li>)}
        </ul>}
        <button className="ise-btn-primary" disabled={busy || (!message.trim() && !docs.trim() && !uploads.length)} onClick={() => void build()}>
          {busy ? 'Working…' : definition ? 'Revise draft' : 'Generate draft'}
        </button>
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
                <input type="checkbox" disabled={busy || definition.auth.type === 'unsupported' || !targets.length} checked={reviewed.includes(operation.id)} onChange={event => {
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
          <details><summary>Generated definition</summary><pre>{JSON.stringify(definition, null, 2)}</pre></details>
        </section>
        <section className="ise-section" aria-label="Draft connection settings">
          <h3>Connection & credentials</h3>
          <p>Create and unlock an envelope in the app’s Vault view first. Credentials are stored separately; blank fields preserve an existing pair. Saving connection changes disables execution until tested and activated again.</p>
          <p>Connection tests send no arguments. Operations with parameters or required request bodies cannot be connection tests, even when reviewed as non-mutating. Select a reviewed read that needs neither.</p>
          <fieldset className="custom-integration-fields" disabled={busy}>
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
            {definition.fields.filter(field => !field.secret).map(field => <label key={field.key}>{field.label}
              <input required={field.required} value={values[field.key] ?? ''} onChange={event => { setValues({ ...values, [field.key]: event.target.value }); setDirty(true); }} />
            </label>)}
            {[...(authFields[definition.auth.type] ?? []), ...definition.fields.filter(field => field.secret).map(field => [field.key, field.label])].map(([key, label]) => <label key={key}>{label}
              <input type="password" autoComplete="off" value={credentials[key] ?? ''} onChange={event => { setCredentials({ ...credentials, [key]: event.target.value }); setDirty(true); }} />
            </label>)}
          </fieldset>
          {record && <>
            <label className="ise-checkbox-label">
              <input type="checkbox" checked={record.architect_enabled ?? false} disabled={busy || !record.enabled || !record.active}
                onChange={event => void setArchitectEnabled(event.target.checked)} />Use in Network Architect
            </label>
            <p>Network Architect’s strict catalog lane combines opted-in custom native integrations—all supported operations, with exact approval for changes—with vetted built-in inventory reads only.</p>
            <p>Legacy Python, SSH, MCP, proxy, query, and shell tools are blocked in this lane. Built-in standalone agents and built-in-only Network Architect runs are unchanged.</p>
            <p>Activate the integration before opting in. Turning this off leaves the standalone agent active.</p>
          </>}
          <div className="ise-actions">
            <button className="ise-btn-secondary" disabled={busy} onClick={() => void save()}>Save draft</button>
            <button className="ise-btn-secondary" disabled={busy || dirty || !record?.configured || !testOperation || definition.auth.type === 'unsupported'} onClick={() => void test()}>Test connection</button>
            <button className="ise-btn-primary" disabled={busy || dirty || !record?.tested || record.enabled || !testOperation || definition.auth.type === 'unsupported' || definition.coverage?.complete === false} onClick={() => void activate()}>Activate</button>
            {record?.enabled && <button className="ise-btn-secondary" disabled={busy} onClick={() => void disable()}>Disable integration</button>}
          </div>
          {definition.coverage?.complete === false && <p>Resolve inventory diagnostics such as unresolved references, cycles, or conflicts, then reimport before activation. A successful health test does not complete the inventory.</p>}
          <p>A successful connection test verifies that operation only—not every API in the inventory.</p>
        </section>
      </>}
    </div>
  );
}
