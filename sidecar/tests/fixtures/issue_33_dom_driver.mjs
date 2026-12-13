/** TEST ONLY. Loaded solely by issue_33_vite.mjs through Vite's module pipeline.
 * Typed JSON operations, not an evaluator. Never replaces the Tauri SDK/bridge.
 * Browser-protocol mode deliberately never becomes native-ready.
 * @typedef {{selector?:string,text?:string,index?:number,exact?:boolean}} Target
 * @typedef {{op:'click',target:Target}|{op:'fill'|'select',target:Target,value:string}|{op:'check',target:Target,checked:boolean}|{op:'wait',target?:Target,text?:string,state?:'visible'|'attached'|'hidden',timeoutMs?:number}|{op:'snapshot',selector?:string,maxChars?:number}|{op:'invoke',command:string,args?:object}|{op:'upload_public_ca',target:Target}} Command
 */
import { invoke, isTauri } from '@tauri-apps/api/core';
import { getIdentifier } from '@tauri-apps/api/app';
import { getCurrentWindow } from '@tauri-apps/api/window';

const PREFIX = '/__issue33/';
const error = code => { throw new Error(code); };
const visible = el => el instanceof HTMLElement && el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden';
const normalize = value => value.replace(/\s+/g, ' ').trim();
function find(target, optional = false, attached = false) {
  let elements;
  try { elements = [...document.querySelectorAll(target.selector ?? 'button,[role="button"],label,summary,[role="menuitem"],input,textarea,select')]; }
  catch { error('invalid_selector'); }
  if (target.text !== undefined) elements = elements.filter(el => {
    const content = normalize(el.getAttribute('aria-label') ?? el.innerText ?? el.textContent ?? '');
    return target.exact === false ? content.includes(normalize(target.text)) : content === normalize(target.text);
  });
  if (!attached) elements = elements.filter(visible);
  if (target.index !== undefined) return elements[target.index] ?? (optional ? null : error('target_not_found'));
  if (!elements.length && optional) return null;
  if (elements.length !== 1) error(elements.length ? 'ambiguous_target' : 'target_not_found');
  return elements[0];
}
function interactive(el) {
  if (el.closest('.xterm,.monaco-editor,.cm-editor,[role="terminal"]')) error('terminal_or_editor_target_not_allowed');
  if (el.matches(':disabled') || el.closest('[inert]') || el.getAttribute('aria-disabled') === 'true') error('target_disabled');
}
function safeMetadata(el) {
  const value = { tag: el.tagName.toLowerCase(), id: el.id || null, type: el.getAttribute('type'), role: el.getAttribute('role'), label: el.getAttribute('aria-label'), title: el.getAttribute('title'), text: el.matches('button,[role="button"]') ? el.innerText.slice(0, 200) : undefined, placeholder: el.getAttribute('placeholder'), disabled: el.matches(':disabled'), visible: visible(el) };
  if (el instanceof HTMLInputElement && el.type === 'checkbox') value.checked = el.checked;
  if (el instanceof HTMLSelectElement) value.options = [...el.options].slice(0, 100).map(option => ({ text: option.text, value: option.value, selected: option.selected, disabled: option.disabled }));
  // No input/textarea values, outerHTML, dataset or arbitrary attributes.
  return value;
}
function snapshot(command) {
  let root;
  try { root = command.selector ? document.querySelector(command.selector) : document.body; } catch { error('invalid_selector'); }
  if (!(root instanceof HTMLElement)) error('target_not_found');
  const text = root.innerText; const max = command.maxChars ?? 32000;
  return { text: text.slice(0, max), truncated: text.length > max, totalChars: text.length, dimensions: { width: innerWidth, height: innerHeight, documentScrollWidth: document.documentElement.scrollWidth, documentScrollHeight: document.documentElement.scrollHeight, targetWidth: root.clientWidth, targetScrollWidth: root.scrollWidth }, elements: [...root.querySelectorAll('button,input,textarea,select,[role="button"]')].slice(0, 200).map(safeMetadata) };
}
function waitFor(command) {
  return new Promise((resolve, reject) => {
    let observer; let timer;
    const finish = (value, failure) => { observer?.disconnect(); clearTimeout(timer); removeEventListener('resize', check); failure ? reject(new Error(failure)) : resolve(value); };
    const check = () => {
      try {
        const el = command.target ? find(command.target, true, command.state === 'attached') : document.body;
        const match = el && (command.state === 'attached' || visible(el)) && (command.text === undefined || el.innerText.includes(command.text));
        if (command.state === 'hidden' ? !match : match) finish({ matched: true });
      } catch { finish(null, 'invalid_wait_target'); }
    };
    observer = new MutationObserver(check); observer.observe(document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true });
    timer = setTimeout(() => finish(null, 'wait_timeout'), command.timeoutMs ?? 60000); addEventListener('resize', check); check();
  });
}
function projectNative(name, value) {
  if (name === 'ai_save_config') return { saved: true };
  if (name === 'ai_get_config') return value ? { provider: value.provider, model: value.model, baseUrl: value.baseUrl, apiKeyConfigured: Boolean(value.apiKey), maxAgentSteps: value.maxAgentSteps } : null;
  if (name === 'vault_unlock') return { unlocked: true, envelopeId: value };
  if (name === 'agents_list') return value.map(agent => ({ id: agent.id, name: agent.name, description: agent.description }));
  if (name === 'custom_integrations_list') return value.map(record => ({
    id: record.id, revision: record.revision, active_revision: record.active_revision, configured: record.configured, tested: record.tested,
    enabled: record.enabled, architect_enabled: record.architect_enabled, has_pending_replacement: record.has_pending_replacement,
    active_recovery: record.active_recovery, testReceiptPresent: Boolean(record.test_receipt), draft: record.draft, active: record.active,
    builder: record.builder ? { status: record.builder.status, phase: record.builder.phase, error: record.builder.error, job_id: record.builder.job_id, generation: record.builder.generation, questions: record.builder.questions, prose_grounding: record.builder.prose_grounding, documents: record.builder.documents?.map(doc => ({ name: doc.name, kind: doc.kind, hash: doc.hash, source_id: doc.source_id, source_collection_error: doc.source_collection_error, source_extraction_error: doc.source_extraction_error })) } : null,
  }));
  return value; // HOME (already attested), envelope metadata and unlocked IDs only.
}
async function perform(command, envelope, config, nativeReady) {
  if (command.op === 'snapshot') return snapshot(command);
  if (command.op === 'wait') return waitFor(command);
  if (command.op === 'invoke') {
    if (!nativeReady || !config.nativeCommands.includes(command.command)) error('native_command_not_allowed');
    try { return projectNative(command.command, await invoke(command.command, command.args ?? {})); } catch { error('native_setup_or_observation_failed'); }
  }
  const el = find(command.target); interactive(el);
  if (command.op === 'click') {
    if (!el.matches('button,[role="button"],summary,label,[role="menuitem"],input[type="checkbox"],input[type="radio"],input[type="file"]')) error('target_not_clickable');
    el.click(); return { clicked: true };
  }
  if (command.op === 'fill') {
    if (!(el instanceof HTMLTextAreaElement) && !(el instanceof HTMLInputElement && ['text', 'password', 'url', 'email', 'number', 'search'].includes(el.type))) error('target_not_fillable');
    if (el.readOnly) error('target_read_only');
    const prototype = el instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    Object.getOwnPropertyDescriptor(prototype, 'value').set.call(el, command.value);
    el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true }));
    return { filled: true, type: el instanceof HTMLTextAreaElement ? 'textarea' : el.type };
  }
  if (command.op === 'select') {
    if (!(el instanceof HTMLSelectElement)) error('target_not_select');
    const option = [...el.options].find(option => option.value === command.value); if (!option || option.disabled) error('option_unavailable');
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(el, command.value);
    el.dispatchEvent(new Event('input', { bubbles: true })); el.dispatchEvent(new Event('change', { bubbles: true })); return { selected: true };
  }
  if (command.op === 'check') {
    if (!(el instanceof HTMLInputElement) || el.type !== 'checkbox') error('target_not_checkbox');
    if (el.checked !== command.checked) el.click(); return { checked: el.checked };
  }
  if (command.op === 'upload_public_ca') {
    if (!nativeReady || !envelope.publicCa || !(el instanceof HTMLInputElement) || el.type !== 'file' || !el.accept.includes('.pem') || el.closest('fieldset')?.getAttribute('aria-label') !== 'Trusted server certificates') error('owned_public_ca_target_required');
    const data = new DataTransfer(); data.items.add(new File([envelope.publicCa.pem], envelope.publicCa.filename, { type: 'application/x-pem-file' })); el.files = data.files; el.dispatchEvent(new Event('change', { bubbles: true }));
    return { uploadedPublicCa: true, size: envelope.publicCa.size, sha256: envelope.publicCa.sha256 };
  }
  error('unsupported_command');
}

let bootstrapReporter = () => {};
export function markBootstrapResumed() { bootstrapReporter('bootstrap_resumed'); }

export async function startDriver(config) {
  if (location.origin !== config.origin || (new URLSearchParams(location.search).get('view') && !['main', 'settings'].includes(new URLSearchParams(location.search).get('view')))) return false;
  const instance = crypto.randomUUID(); let nativeReady = false; let label = config.browserProtocol ? 'browser-protocol' : 'browser-rejected';
  let reason = config.browserProtocol ? 'browser_protocol_only' : 'native_sdk_unavailable'; let identifier = null; let visibleWindow = false; let homeMatches = false; let initialEmpty;
  // [DEBUG-issue33] Fixed enums bound to this registered native instance;
  // no fake window rows, values, raw exceptions or input/command payloads.
  function diagnostic(stage) {
    void fetch(`${PREFIX}diagnostics`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ window: label, instance, stage }), keepalive: true }).then(response => response.arrayBuffer()).catch(() => {});
  }
  bootstrapReporter = diagnostic;
  const controller = new AbortController(); addEventListener('pagehide', () => { diagnostic('pagehide'); controller.abort(); }, { once: true });
  addEventListener('error', () => diagnostic('js_error'));
  addEventListener('unhandledrejection', () => diagnostic('js_error'));
  async function post(route, value) {
    const response = await fetch(`${PREFIX}${route}`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(value), signal: controller.signal });
    if (!response.ok) error('bridge_request_rejected'); return response.json();
  }
  if (!config.browserProtocol) {
    const transport = typeof window.ipc?.postMessage === 'function' || typeof window.webkit?.messageHandlers?.ipc?.postMessage === 'function' || typeof window.__TAURI_INTERNALS__?.postMessage === 'function';
    if (isTauri() && typeof window.__TAURI_INTERNALS__?.invoke === 'function' && transport) {
      try {
        const current = getCurrentWindow(); const actualIdentifier = await getIdentifier();
        if (!['main', 'settings'].includes(current.label) || actualIdentifier !== config.appId) reason = 'native_identity_rejected';
        else {
          label = current.label;
          const home = await invoke('editor_get_home_directory');
          homeMatches = typeof home === 'string' && home.replace(/\/+$/, '') === config.expectedHome.replace(/\/+$/, '');
          if (!homeMatches) reason = 'unsafe_home';
          else {
            const policy = await (await fetch(`${PREFIX}policy`, { signal: controller.signal })).json();
            if (policy.needsInitialEmpty) {
              const integrations = await invoke('custom_integrations_list'); const envelopes = await invoke('vault_list_envelopes');
              if (!Array.isArray(integrations) || !Array.isArray(envelopes) || integrations.length || envelopes.length) reason = 'not_empty_profile';
              else initialEmpty = { integrations: 0, envelopes: 0 };
            }
            if (!policy.needsInitialEmpty || initialEmpty) {
              visibleWindow = await current.isVisible();
              if (typeof visibleWindow !== 'boolean') reason = 'native_probe_failed';
              else { identifier = actualIdentifier; nativeReady = true; reason = null; }
            }
          }
        }
      } catch { reason = 'native_probe_failed'; }
    }
  }
  diagnostic('before_ready');
  await post('ready', { window: label, instance, nativeReady, identifier, visible: visibleWindow, reason, homeMatches, ...(initialEmpty ? { initialEmpty } : {}) });
  diagnostic('after_ready');
  if (!nativeReady && !config.browserProtocol) return false;
  setTimeout(() => diagnostic('alive_after_idle'), 30000); // [DEBUG-issue33] one-shot, not polling
  requestAnimationFrame(() => diagnostic('first_animation_frame'));
  // No command is retried after dispatch. An uncertain native/UI action requires
  // explicit observation and a fresh parent command, not automatic resubmission.
  const runLoop = async () => {
    diagnostic('loop_start');
    while (!controller.signal.aborted) {
      try {
        const pending = fetch(`${PREFIX}next?window=${encodeURIComponent(label)}&instance=${encodeURIComponent(instance)}&wait=25000`, { signal: controller.signal });
        diagnostic('next_request_created');
        const response = await pending;
        diagnostic('next_headers');
        if (!response.ok && response.status !== 204) diagnostic('next_rejected');
        if (response.status === 204) { diagnostic('next_idle_204'); continue; }
        if (!response.ok) error('bridge_request_rejected');
        const envelope = await response.json(); let result;
        try { result = { ok: true, result: await perform(envelope.command, envelope, config, nativeReady) }; }
        catch (failure) { result = { ok: false, error: /^[a-z0-9_]{1,80}$/.test(failure.message) ? failure.message : 'dom_operation_failed' }; }
        if (new TextEncoder().encode(JSON.stringify(result)).byteLength > 384 * 1024) result = { ok: false, error: 'result_limit' };
        await post('result', { window: label, instance, id: envelope.id, ...result });
      } catch {
        diagnostic('loop_error');
        if (controller.signal.aborted) break;
        await new Promise(resolve => setTimeout(resolve, 1000));
      }
    }
    diagnostic('loop_exit');
  };
  // Start the typed bridge without awaiting its lifetime. The fixed wrapper
  // imports the real frontend only after all native identity/profile gates pass;
  // browser-protocol mode keeps its toy page and never imports the actual app.
  void runLoop();
  diagnostic('driver_returning');
  return nativeReady;
}
