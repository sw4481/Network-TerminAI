import { useEffect, useRef, useState } from 'react';
import {
  ciscoSseGetConfig,
  ciscoSseSaveConfig,
  ciscoSseTestConnection,
  type CiscoSseConfig,
} from '../../lib/tauri';
import './IseSettingsTab.css';

export default function CiscoSseSettingsTab() {
  const [cfg, setCfg] = useState<CiscoSseConfig>({
    apiKey: '', apiSecret: '', deployment: 'global', childOrgId: '',
  });
  const edited = useRef(new Set<keyof CiscoSseConfig>());
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [pending, setPending] = useState<'save' | 'test' | null>(null);
  const [status, setStatus] = useState<{ kind: 'ok' | 'err'; text: string } | null>(null);

  useEffect(() => {
    let cancelled = false;
    ciscoSseGetConfig().then(config => {
      if (cancelled || !config) return;
      setCfg(current => ({
        apiKey: edited.current.has('apiKey') ? current.apiKey : config.apiKey,
        apiSecret: edited.current.has('apiSecret') ? current.apiSecret : config.apiSecret,
        deployment: edited.current.has('deployment') ? current.deployment : config.deployment,
        childOrgId: edited.current.has('childOrgId') ? current.childOrgId : config.childOrgId,
      }));
    }).catch(error => {
      if (!cancelled) setLoadError(`Load failed: ${String(error)}. Enter all credentials before saving.`);
    }).finally(() => {
      if (!cancelled) setLoading(false);
    });
    return () => { cancelled = true; };
  }, []);

  function update<K extends keyof CiscoSseConfig>(key: K, value: CiscoSseConfig[K]) {
    edited.current.add(key);
    setCfg(current => ({ ...current, [key]: value }));
    setStatus(null);
  }

  async function run(action: 'save' | 'test') {
    if (!cfg.apiKey.trim() || !cfg.apiSecret.trim()) {
      setStatus({ kind: 'err', text: 'Enter an API key and API secret before saving or testing.' });
      return;
    }
    setPending(action);
    setStatus(null);
    try {
      if (action === 'save') {
        await ciscoSseSaveConfig(cfg);
        setStatus({ kind: 'ok', text: 'Configuration saved successfully.' });
      } else {
        const result = await ciscoSseTestConnection(cfg);
        setStatus({ kind: result.ok ? 'ok' : 'err', text: result.message });
      }
    } catch (error) {
      setStatus({ kind: 'err', text: `${action === 'save' ? 'Save' : 'Test'} failed: ${String(error)}` });
    } finally {
      setPending(null);
    }
  }

  return (
    <div className="ise-tab" style={{ overflowWrap: 'anywhere' }}>
      <div className="ise-header">
        <h2>Cisco SSE</h2>
        <p className="ise-subtitle">Cisco Secure Access</p>
      </div>
      {loading && <p role="status">Loading configuration…</p>}
      {loadError && <p role="alert">{loadError}</p>}
      <div className="ise-section">
        <h3>Connection & credentials</h3>
        <div className="ise-grid" style={{ gridTemplateColumns: 'minmax(0, 1fr)' }}>
          <label htmlFor="cisco-sse-deployment" style={{ textAlign: 'left' }}>Deployment</label>
          <select id="cisco-sse-deployment" value={cfg.deployment} disabled={pending !== null} style={{ minWidth: 0, maxWidth: '100%' }}
            onChange={e => update('deployment', e.target.value === 'australia' ? 'australia' : 'global')} aria-describedby="cisco-sse-deployment-help">
            <option value="global">Global (api.sse.cisco.com)</option>
            <option value="australia">Australia LDR (api.au.sse.cisco.com)</option>
          </select>
          <p id="cisco-sse-deployment-help" className="ise-field-desc">
            Australia LDR availability and operations may differ from Global. Government and China are not supported. TLS certificates are always verified.
          </p>
          <label htmlFor="cisco-sse-api-key" style={{ textAlign: 'left' }}>API Key</label>
          <input id="cisco-sse-api-key" type="text" autoComplete="off" required style={{ minWidth: 0 }}
            value={cfg.apiKey} disabled={pending !== null} onChange={e => update('apiKey', e.target.value)} />
          <label htmlFor="cisco-sse-api-secret" style={{ textAlign: 'left' }}>API Secret</label>
          <input id="cisco-sse-api-secret" type="password" autoComplete="off" required style={{ minWidth: 0 }}
            value={cfg.apiSecret} disabled={pending !== null} onChange={e => update('apiSecret', e.target.value)} />
          <label htmlFor="cisco-sse-child-org" style={{ textAlign: 'left' }}>Child organization ID (optional)</label>
          <input id="cisco-sse-child-org" type="text" style={{ minWidth: 0 }} aria-describedby="cisco-sse-org-help"
            value={cfg.childOrgId} disabled={pending !== null} onChange={e => update('childOrgId', e.target.value)} />
          <p id="cisco-sse-org-help" className="ise-field-desc">
            Only for managed-child / multi-org credentials. Leave blank for a normal single-organization key.
          </p>
        </div>
      </div>
      <div className="ise-section">
        <h3>Setup & permissions</h3>
        <p>Start with a read-only key and operation-specific permissions. Check key expiry and source-network restrictions: this computer’s egress IP must be allowed.</p>
        <p>Test Connection uses the current form without saving: token authentication, then GET /deployments/v2/networktunnelgroups?limit=1 (scope deployments.networktunnelgroups:read). Authentication can succeed while this read probe is forbidden; success does not verify every API permission.</p>
        <p>Credentials use the app’s existing local settings storage, not encrypted-vault storage.</p>
        <a href="https://developer.cisco.com/docs/cloud-security/secure-access-api-getting-started/" target="_blank" rel="noopener noreferrer">Cisco Secure Access setup guide</a>
      </div>
      <div className="ise-actions" style={{ flexWrap: 'wrap' }}>
        <button className="ise-btn-primary" disabled={loading || pending !== null} onClick={() => void run('save')}>
          {pending === 'save' ? 'Saving…' : 'Save'}
        </button>
        <button className="ise-btn-secondary" disabled={loading || pending !== null} onClick={() => void run('test')}>
          {pending === 'test' ? 'Testing…' : 'Test Connection'}
        </button>
      </div>
      {status && <div role={status.kind === 'err' ? 'alert' : 'status'} className={`ise-status ise-status--${status.kind}`} style={{ overflowWrap: 'anywhere' }}>{status.text}</div>}
    </div>
  );
}
