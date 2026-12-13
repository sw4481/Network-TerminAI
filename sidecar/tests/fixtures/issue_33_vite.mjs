#!/usr/bin/env node
/** TEST ONLY. Owned loopback DOM transport, never imported by production config.
 * node sidecar/tests/fixtures/issue_33_vite.mjs --app-id dev.issue33.acceptance \
 *   --expected-home /OWNED/acceptance-home --origin http://localhost:1420 --port 1420 \
 *   --provider-origin http://127.0.0.1:18033 --public-ca /OWNED_FIXTURE/ca.pem
 * --self-check checks HTTP/queue validation ONLY; --browser-protocol permits a
 * non-native DOM seam at /__issue33/browser, always nativeReady:false.
 * No command payloads, input values, native errors or private files are logged.
 */
import assert from 'node:assert/strict';
import { createServer as createHttpServer } from 'node:http';
import { readFile, stat } from 'node:fs/promises';
import { createHash, randomUUID } from 'node:crypto';
import { dirname, isAbsolute, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export let ORIGIN = 'http://127.0.0.1:1445';
const PREFIX = '/__issue33/';
const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const MAX_BODY = 512 * 1024;
const NATIVE = new Set(['editor_get_home_directory', 'ai_save_config', 'ai_get_config', 'vault_create_envelope', 'vault_unlock', 'vault_list_envelopes', 'vault_unlocked_ids', 'agents_list', 'custom_integrations_list']);
const fail = (code, status = 400) => { throw Object.assign(new Error(code), { status }); };
const object = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const text = (value, max = 512) => typeof value === 'string' && value.length > 0 && value.length <= max;
const exact = (value, keys) => object(value) && Object.keys(value).every(key => keys.includes(key));
const loopbackOrigin = value => { try { const u = new URL(value); return u.origin === value && u.protocol === 'http:' && u.hostname === '127.0.0.1' && Boolean(u.port) && !u.username && !u.password; } catch { return false; } };
function target(value) {
  if (!exact(value, ['selector', 'text', 'index', 'exact'])) fail('invalid_target');
  if ((!text(value.selector) && !text(value.text)) || (value.selector !== undefined && !text(value.selector)) || (value.text !== undefined && !text(value.text))) fail('invalid_target');
  if (value.index !== undefined && (!Number.isInteger(value.index) || value.index < 0 || value.index > 200)) fail('invalid_target');
  if (value.exact !== undefined && typeof value.exact !== 'boolean') fail('invalid_target');
}
export function validateCommand(command, options) {
  if (!object(command)) fail('invalid_command');
  const allowed = {
    click: ['op', 'target'], fill: ['op', 'target', 'value'], select: ['op', 'target', 'value'], check: ['op', 'target', 'checked'],
    wait: ['op', 'target', 'text', 'state', 'timeoutMs'], snapshot: ['op', 'selector', 'maxChars'], invoke: ['op', 'command', 'args'],
    upload_public_ca: ['op', 'target'],
  }[command.op];
  if (!Array.isArray(allowed) || !exact(command, allowed)) fail('unsupported_command');
  if (['click', 'fill', 'select', 'check', 'upload_public_ca'].includes(command.op)) target(command.target);
  if (['fill', 'select'].includes(command.op) && (typeof command.value !== 'string' || command.value.length > 256 * 1024)) fail('invalid_value');
  if (command.op === 'check' && typeof command.checked !== 'boolean') fail('invalid_checked');
  if (command.op === 'wait') {
    if (command.target) target(command.target);
    if (!command.target && !text(command.text, 4096)) fail('invalid_wait');
    if (command.text !== undefined && !text(command.text, 4096)) fail('invalid_wait');
    if (command.state !== undefined && !['visible', 'attached', 'hidden'].includes(command.state)) fail('invalid_wait');
    if (command.timeoutMs !== undefined && (!Number.isInteger(command.timeoutMs) || command.timeoutMs < 1 || command.timeoutMs > 120000)) fail('invalid_timeout');
  }
  if (command.op === 'snapshot' && ((command.selector !== undefined && !text(command.selector)) || (command.maxChars !== undefined && (!Number.isInteger(command.maxChars) || command.maxChars < 1 || command.maxChars > 128000)))) fail('invalid_snapshot');
  if (command.op === 'upload_public_ca' && !options.publicCa) fail('owned_public_ca_not_configured');
  if (command.op === 'invoke') {
    if (!NATIVE.has(command.command)) fail('native_command_not_allowed');
    const args = command.args ?? {};
    if (!object(args)) fail('invalid_native_args');
    if (command.command === 'ai_save_config') {
      const c = args.config;
      if (!exact(args, ['config']) || !exact(c, ['provider', 'model', 'apiKey', 'baseUrl', 'maxAgentSteps']) || c.provider !== 'vllm' || !text(c.model, 160) || !options.providerOrigin) fail('invalid_owned_provider');
      let url; try { url = new URL(c.baseUrl); } catch { fail('invalid_owned_provider'); }
      if (url.origin !== options.providerOrigin || !['', '/', '/v1', '/v1/'].includes(url.pathname) || url.username || url.password || url.search || url.hash) fail('invalid_owned_provider');
      if (c.apiKey !== undefined && (typeof c.apiKey !== 'string' || c.apiKey.length > 256)) fail('invalid_owned_provider');
      if (c.maxAgentSteps !== undefined && c.maxAgentSteps !== null && (!Number.isInteger(c.maxAgentSteps) || c.maxAgentSteps < 1 || c.maxAgentSteps > 100)) fail('invalid_owned_provider');
    } else if (['vault_create_envelope', 'vault_unlock'].includes(command.command)) {
      const keys = command.command === 'vault_create_envelope' ? ['name', 'description', 'passphrase'] : ['name', 'passphrase'];
      if (!exact(args, keys) || !text(args.name, 80) || !/^(issue[-_ ]?33|acceptance)/i.test(args.name) || !text(args.passphrase, 256) || args.passphrase.length < 8 || (args.description !== undefined && args.description !== null && (typeof args.description !== 'string' || args.description.length > 256))) fail('invalid_owned_vault');
    } else if (Object.keys(args).length) fail('unexpected_native_args');
  }
  return command;
}

export function createBridge(options) {
  const windows = new Map(); const rows = new Map(); const nextWaiters = new Map(); const resultWaiters = new Map();
  let initialAttested = false;
  const clientStages = new Map();
  const stageNames = new Set(['before_ready', 'after_ready', 'loop_start', 'next_headers', 'next_idle_204', 'next_rejected', 'loop_error', 'loop_exit', 'alive_after_idle', 'pagehide', 'js_error', 'next_request_created', 'driver_returning', 'bootstrap_resumed', 'first_animation_frame']);
  // [DEBUG-issue33] Fixed route/status/lifecycle counters only: no headers,
  // query values, command payloads, native values or exception text.
  const counters = Object.create(null); const events = [];
  const count = key => { counters[key] = (counters[key] ?? 0) + 1; };
  const mark = event => { events.push({ event, atMs: Date.now() }); if (events.length > 32) events.shift(); };
  function send(res, status, value) {
    if (res.writableEnded || res.destroyed) { count('send_closed_response'); return; }
    count(`status_${status}`);
    res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff' }); res.end(value === undefined ? '' : JSON.stringify(value));
  }
  function wait(res, collection, key, ms, timeout) {
    const kind = collection === nextWaiters ? 'next' : 'result'; count(`${kind}_waiter_open`); mark(`${kind}_waiter_open`);
    const done = (cause = 'wake') => { count(`${kind}_waiter_${cause}`); mark(`${kind}_waiter_${cause}`); clearTimeout(timer); collection.get(key)?.delete(done); timeout(); };
    const timer = setTimeout(() => done('timeout'), ms); if (!collection.has(key)) collection.set(key, new Set()); collection.get(key).add(done);
    res.once('close', () => { clearTimeout(timer); if (collection.get(key)?.delete(done)) { count(`${kind}_waiter_removed_on_close`); mark(`${kind}_waiter_removed_on_close`); } });
    return done;
  }
  function wake(collection, key) {
    const kind = collection === nextWaiters ? 'next' : 'result'; count(`${kind}_wake_call`);
    if (!collection.get(key)?.size) { count(`${kind}_wake_without_waiter`); mark(`${kind}_wake_without_waiter`); }
    for (const done of [...collection.get(key) ?? []]) done();
  }
  function windowFor(url) {
    const w = windows.get(url.searchParams.get('window'));
    if (!w) { count('next_window_missing'); fail('window_not_registered', 409); }
    if (w.instance !== url.searchParams.get('instance')) { count('next_instance_mismatch'); fail('window_not_registered', 409); }
    count('next_instance_matched'); w.lastSeenMs = Date.now(); return w;
  }
  function mayDrive(w) { return w.nativeReady || (options.browserProtocol && w.window === 'browser-protocol'); }
  function result(res, row) {
    if (row.status === 'done') send(res, 200, { id: row.id, window: row.window, status: 'done', ...row.response });
    else send(res, 202, { id: row.id, window: row.window, status: row.status });
  }
  function next(res, w) {
    const row = [...rows.values()].find(r => r.window === w.window && r.instance === w.instance && r.status === 'queued');
    if (!row) { count('next_dispatch_empty'); mark('next_dispatch_empty'); send(res, 204); return; }
    count('next_dispatch_found'); mark('next_dispatch_found'); row.status = 'running'; send(res, 200, { id: row.id, command: row.command, ...(row.command.op === 'upload_public_ca' ? { publicCa: options.publicCa } : {}) });
  }
  async function body(req) {
    if (req.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') fail('json_content_type_required', 415);
    let bytes = 0; const chunks = [];
    for await (const chunk of req) { bytes += chunk.length; if (bytes > MAX_BODY) fail('body_limit', 413); chunks.push(chunk); }
    try { return JSON.parse(Buffer.concat(chunks).toString('utf8')); } catch { fail('invalid_json'); }
  }
  const middleware = async (req, res, pass = () => send(res, 404, { error: 'not_found' })) => {
    let observed = 'other';
    try { const name = new URL(req.url, ORIGIN).pathname.slice(PREFIX.length); if (['windows', 'policy', 'ready', 'next', 'command', 'result', 'diagnostics', 'browser', 'driver.js'].includes(name)) observed = name.replace('.', '_'); } catch {}
    if (observed !== 'other') count(`ingress_${['GET', 'POST'].includes(req.method) ? req.method : 'OTHER'}_${observed}`);
    if (observed === 'next') {
      mark('next_ingress'); req.once('aborted', () => { count('next_request_aborted'); mark('next_request_aborted'); });
      res.once('finish', () => { count('next_response_finish'); mark('next_response_finish'); });
      res.once('close', () => { if (!res.writableFinished) { count('next_response_closed_before_finish'); mark('next_response_closed_before_finish'); } });
      if (!req.url.startsWith(PREFIX)) count('next_nonrelative_uri_skipped');
    }
    if (!req.url?.startsWith(PREFIX) || req.url.startsWith(`${PREFIX}browser`) || req.url.startsWith(`${PREFIX}driver`)) { pass(); return; }
    try {
      const remote = req.socket.remoteAddress;
      if (!['127.0.0.1', '::ffff:127.0.0.1', '::1'].includes(remote) || req.headers.host !== new URL(ORIGIN).host) { count('guard_host_rejected'); fail('loopback_host_required', 403); }
      if ((req.headers.origin && req.headers.origin !== ORIGIN) || (req.headers['sec-fetch-site'] && !['same-origin', 'none'].includes(req.headers['sec-fetch-site']))) { count('guard_origin_rejected'); fail('same_origin_required', 403); }
      if (req.method === 'POST' && req.headers.origin !== ORIGIN) fail('same_origin_required', 403);
      if (!['GET', 'POST'].includes(req.method)) fail('method_not_allowed', 405);
      const url = new URL(req.url, ORIGIN); const route = url.pathname.slice(PREFIX.length);
      const ms = Number(url.searchParams.get('wait') ?? 25000);
      if (!Number.isInteger(ms) || ms < 0 || ms > 25000) fail('invalid_wait');
      if (route === 'diagnostics' && req.method === 'GET') {
        send(res, 200, { scope: 'DEBUG-issue33 fixed transport counters ONLY', counters: { ...counters }, events: [...events], clientStages: [...clientStages.entries()].map(([window, stages]) => ({ window, stages })), windows: [...windows.values()].map(w => ({ window: w.window, nativeReady: w.nativeReady, nextWaiters: nextWaiters.get(w.window)?.size ?? 0, queuedMatchingInstance: [...rows.values()].filter(r => r.window === w.window && r.instance === w.instance && r.status === 'queued').length, queuedOtherInstance: [...rows.values()].filter(r => r.window === w.window && r.instance !== w.instance && r.status === 'queued').length, runningMatchingInstance: [...rows.values()].filter(r => r.window === w.window && r.instance === w.instance && r.status === 'running').length })) }); return;
      }
      if (route === 'diagnostics' && req.method === 'POST') {
        const d = await body(req); const w = windows.get(d.window);
        if (!exact(d, ['window', 'instance', 'stage']) || !stageNames.has(d.stage)) fail('invalid_diagnostic');
        if (!w || w.instance !== d.instance || !mayDrive(w)) fail('stale_diagnostic', 409);
        const stages = clientStages.get(w.window) ?? Object.create(null); stages[d.stage] = Date.now(); clientStages.set(w.window, stages);
        count(`client_${d.stage}`); mark(`client_${d.stage}`); send(res, 200, { accepted: true }); return;
      }
      if (route === 'policy' && req.method === 'GET') { send(res, 200, { needsInitialEmpty: !initialAttested }); return; }
      if (route === 'windows' && req.method === 'GET') { send(res, 200, { mode: options.browserProtocol ? 'browser-protocol-only' : 'native-required', windows: [...windows.values()].map(({ instance, ...w }) => w) }); return; }
      if (route === 'ready' && req.method === 'POST') {
        const d = await body(req);
        if (!exact(d, ['window', 'instance', 'nativeReady', 'identifier', 'visible', 'reason', 'homeMatches', 'initialEmpty']) || !text(d.window, 64) || !/^[\w-]+$/.test(d.window) || !text(d.instance, 64) || typeof d.nativeReady !== 'boolean') fail('invalid_registration');
        if (d.nativeReady && (options.browserProtocol || !['main', 'settings'].includes(d.window) || d.identifier !== options.appId || typeof d.visible !== 'boolean' || d.homeMatches !== true)) fail('native_identity_rejected', 403);
        if (d.nativeReady && !initialAttested && (!exact(d.initialEmpty, ['integrations', 'envelopes']) || d.initialEmpty.integrations !== 0 || d.initialEmpty.envelopes !== 0)) fail('empty_profile_attestation_required', 403);
        if (d.nativeReady) initialAttested = true;
        if (windows.size >= 8 && !windows.has(d.window)) fail('window_limit', 429);
        const previous = windows.get(d.window);
        if (previous && previous.instance !== d.instance) for (const row of rows.values()) if (row.window === d.window && row.status !== 'done') { row.status = 'done'; row.command = null; row.response = { ok: false, error: 'window_replaced' }; wake(resultWaiters, row.id); }
        if (!previous || previous.instance !== d.instance) clientStages.delete(d.window);
        windows.set(d.window, { window: d.window, instance: d.instance, nativeReady: d.nativeReady, identifier: d.nativeReady ? options.appId : null, visible: d.nativeReady ? d.visible : false, homeMatches: d.homeMatches === true, initialProfileEmpty: initialAttested, reason: d.nativeReady ? null : ['native_sdk_unavailable', 'native_identity_rejected', 'native_probe_failed', 'browser_protocol_only', 'unsafe_home', 'not_empty_profile'].includes(d.reason) ? d.reason : 'native_probe_failed', lastSeenMs: Date.now() });
        send(res, 200, { registered: true, nativeReady: d.nativeReady }); return;
      }
      if (route === 'command' && req.method === 'POST') {
        const d = await body(req); if (!exact(d, ['window', 'command']) || !text(d.window, 64)) fail('invalid_command');
        const w = windows.get(d.window); if (!w || !mayDrive(w)) fail('native_window_not_ready', 409);
        validateCommand(d.command, options); if (d.command.op === 'invoke' && !w.nativeReady) fail('native_window_not_ready', 409);
        if ([...rows.values()].filter(r => r.status !== 'done').length >= 64) fail('queue_limit', 429);
        while (rows.size >= 128) { const done = [...rows.values()].find(r => r.status === 'done'); if (!done) fail('queue_limit', 429); rows.delete(done.id); }
        count('command_queued'); mark('command_queued');
        const id = randomUUID(); rows.set(id, { id, window: w.window, instance: w.instance, command: d.command, status: 'queued' }); send(res, 202, { id, window: w.window, status: 'queued' }); wake(nextWaiters, w.window); return;
      }
      if (route === 'next' && req.method === 'GET') {
        const w = windowFor(url); if (!mayDrive(w)) { count('next_native_gate_rejected'); fail('native_window_not_ready', 409); }
        count('next_accepted'); mark('next_accepted');
        if ([...rows.values()].some(r => r.window === w.window && r.instance === w.instance && r.status === 'queued') || !ms) next(res, w);
        else { if (nextWaiters.get(w.window)?.size) fail('consumer_already_waiting', 409); wait(res, nextWaiters, w.window, ms, () => next(res, w)); }
        return;
      }
      if (route === 'result' && req.method === 'POST') {
        const d = await body(req); if (!exact(d, ['window', 'instance', 'id', 'ok', 'result', 'error']) || typeof d.ok !== 'boolean') fail('invalid_result');
        const row = rows.get(d.id); const w = windows.get(d.window);
        if (!row || !w || row.window !== w.window || row.instance !== d.instance || w.instance !== d.instance || row.status !== 'running') fail('stale_result', 409);
        if (!d.ok && (!text(d.error, 80) || !/^[a-z0-9_]+$/.test(d.error))) fail('invalid_result');
        row.status = 'done'; row.response = d.ok ? { ok: true, result: d.result ?? null } : { ok: false, error: d.error }; row.command = null; send(res, 200, { accepted: true }); wake(resultWaiters, row.id); return;
      }
      if (route === 'result' && req.method === 'GET') {
        const row = rows.get(url.searchParams.get('id')); if (!row) fail('unknown_command', 404);
        if (row.status === 'done' || !ms) result(res, row);
        else { if ((resultWaiters.get(row.id)?.size ?? 0) >= 4) fail('waiter_limit', 429); wait(res, resultWaiters, row.id, ms, () => result(res, row)); }
        return;
      }
      fail('not_found', 404);
    } catch (error) { send(res, error.status ?? 500, { error: error.status ? error.message : 'internal_error' }); }
  };
  return { middleware };
}

async function publicCertificate(path) {
  if (!path) return null;
  const info = await stat(path); if (!info.isFile() || info.size > 65536) fail('invalid_owned_public_ca');
  const pem = await readFile(path, 'utf8');
  const blocks = pem.match(/-----BEGIN CERTIFICATE-----[\s\S]*?-----END CERTIFICATE-----/g) ?? [];
  if (!blocks.length || blocks.length > 8 || pem.replace(/-----BEGIN CERTIFICATE-----[\s\S]*?-----END CERTIFICATE-----/g, '').trim()) fail('public_certificates_only');
  return { pem, filename: 'issue33-public-ca.pem', size: Buffer.byteLength(pem), sha256: createHash('sha256').update(pem).digest('hex') };
}

async function selfCheck() {
  const options = { appId: 'dev.issue33.protocol', browserProtocol: true, providerOrigin: 'http://127.0.0.1:18033', publicCa: null };
  const bridge = createBridge(options); const server = createHttpServer(bridge.middleware);
  await new Promise((resolve, reject) => { server.once('error', reject); server.listen(1445, '127.0.0.1', resolve); });
  const post = (route, data, origin = ORIGIN) => fetch(`${ORIGIN}${PREFIX}${route}`, { method: 'POST', headers: { Origin: origin, 'Content-Type': 'application/json' }, body: JSON.stringify(data) });
  try {
    const identity = { window: 'browser-protocol', instance: randomUUID(), nativeReady: false, reason: 'browser_protocol_only' };
    assert.equal((await post('ready', identity)).status, 200);
    assert.equal((await post('diagnostics', { window: identity.window, instance: identity.instance, stage: 'bootstrap_resumed' })).status, 200);
    assert.equal((await post('diagnostics', { window: identity.window, instance: identity.instance, stage: 'not_a_fixed_stage', value: 'not_accepted' })).status, 400);
    assert.equal((await post('ready', { window: 'main', instance: randomUUID(), nativeReady: false, homeMatches: false, reason: 'unsafe_home' })).status, 200);
    assert.equal((await post('command', { window: 'main', command: { op: 'snapshot' } })).status, 409);
    assert.equal((await post('ready', { ...identity, nativeReady: true, identifier: options.appId, visible: true })).status, 403);
    assert.equal((await post('command', { window: identity.window, command: { op: 'click', target: { text: 'Owned button' } } }, 'https://foreign.example')).status, 403);
    assert.equal((await fetch(`${ORIGIN}${PREFIX}command`, { method: 'POST', headers: { Origin: ORIGIN, 'Content-Type': 'text/plain' }, body: '{}' })).status, 415);
    assert.equal((await post('command', { window: identity.window, command: { op: 'eval', code: '1' } })).status, 400);
    assert.throws(() => validateCommand({ op: 'invoke', command: 'custom_integrations_resolve', args: { approved: true } }, options));
    assert.throws(() => validateCommand({ op: 'invoke', command: 'ai_save_config', args: { config: { provider: 'openai', model: 'fixture', baseUrl: 'https://outside.example/v1' } } }, options));
    assert.equal((await post('command', { window: identity.window, command: { op: 'invoke', command: 'agents_list' } })).status, 409);
    const next = fetch(`${ORIGIN}${PREFIX}next?window=${identity.window}&instance=${identity.instance}&wait=25000`);
    const queued = await (await post('command', { window: identity.window, command: { op: 'click', target: { text: 'Owned button' } } })).json();
    const lease = await (await next).json(); assert.equal(lease.id, queued.id);
    const result = fetch(`${ORIGIN}${PREFIX}result?id=${queued.id}&wait=25000`);
    assert.equal((await post('result', { ...identity, nativeReady: undefined, reason: undefined, id: queued.id, ok: true, result: { clicked: true } })).status, 200);
    assert.deepEqual((await (await result).json()).result, { clicked: true });
    assert.equal((await post('result', { window: identity.window, instance: identity.instance, id: queued.id, ok: true })).status, 409);
    const diagnostics = await (await fetch(`${ORIGIN}${PREFIX}diagnostics`)).json();
    assert(diagnostics.counters.ingress_GET_next >= 1 && diagnostics.counters.next_accepted >= 1 && diagnostics.counters.next_dispatch_found >= 1);
    assert.equal(diagnostics.windows.find(w => w.window === identity.window).queuedMatchingInstance, 0);
    console.log(JSON.stringify({ selfCheck: 'passed', scope: 'HTTP queue/protocol validation ONLY; NOT native app, SDK, DOM, picker or acceptance proof', port: 1445 }));
  } finally { server.closeAllConnections(); await new Promise(resolve => server.close(resolve)); }
}

async function main() {
  const args = process.argv.slice(2); const options = { appId: '', expectedHome: '', providerOrigin: null, publicCa: null, browserProtocol: false }; let ca; let port = 1420; let origin;
  while (args.length) {
    const arg = args.shift();
    if (arg === '--self-check') { await selfCheck(); return; }
    if (arg === '--help') { console.log('TEST ONLY: --app-id OWNED_ISSUE33_IDENTIFIER --expected-home OWNED_ACCEPTANCE_HOME [--origin http://localhost:1420 --port 1420] [--provider-origin http://127.0.0.1:PORT] [--public-ca OWNED_PUBLIC_CA_PEM]\nBrowser seam: --browser-protocol --port 1445 --origin http://127.0.0.1:1445 (always nativeReady:false). --self-check uses1445 and proves HTTP/queue ONLY.\nBind127.0.0.1,strictPort; no.env loading. Native mode requires canonical localhost1420, unique app-id, matching native HOME and first integration/vault lists EMPTY. Keep this server alive across same-home app restarts.\nGET /__issue33/windows; POST /__issue33/command {window,command}→{id}; GET /__issue33/result?id=UUID&wait=25000→200{status:done,ok,result|error} or202pending. POST requires Origin matching configured origin +Content-Type:application/json.\nOps: click{target},fill/select{target,value},check{target,checked},wait{target?|text?,state?,timeoutMs?},snapshot{selector?,maxChars?},invoke{command,args?},upload_public_ca{target}; target:{selector?,text?,index?,exact?}. Password/input values are never returned.\nSetup provider: invoke ai_save_config args:{config:{provider:vllm,model:FIXTURE_MODEL,baseUrl:OWNED_PROVIDER_ORIGIN/v1,apiKey:FIXTURE_ONLY,maxAgentSteps:40}}. Public CA upload restricted to configured certificate+real trust form.\nNative import/build/configure/test/activate/resolve/select_file are NOT in invoke allowlist; use real DOM. No picker paths, eval, shell, generic files or external requests.'); return; }
    if (arg === '--browser-protocol') options.browserProtocol = true;
    else if (arg === '--app-id') options.appId = args.shift();
    else if (arg === '--expected-home') options.expectedHome = args.shift();
    else if (arg === '--port') port = Number(args.shift());
    else if (arg === '--origin') origin = args.shift();
    else if (arg === '--provider-origin') options.providerOrigin = args.shift();
    else if (arg === '--public-ca') ca = args.shift();
    else fail('unknown_argument');
  }
  if (!text(options.appId, 160) || !/^[\w.-]+$/.test(options.appId) || !/(issue33|acceptance)/i.test(options.appId)) fail('owned_issue33_app_id_required');
  if (!Number.isInteger(port) || ![1420, 1445].includes(port)) fail('owned_port_required');
  ORIGIN = origin ?? (port === 1420 ? 'http://localhost:1420' : 'http://127.0.0.1:1445');
  const parsedOrigin = new URL(ORIGIN);
  if (parsedOrigin.origin !== ORIGIN || parsedOrigin.protocol !== 'http:' || !['localhost', '127.0.0.1'].includes(parsedOrigin.hostname) || Number(parsedOrigin.port) !== port || parsedOrigin.username || parsedOrigin.password) fail('owned_origin_required');
  if (!options.browserProtocol && ORIGIN !== 'http://localhost:1420') fail('native_whitelisted_origin_required');
  if (!options.browserProtocol && (!isAbsolute(options.expectedHome ?? '') || !/(issue[-_]?33|acceptance)/i.test(options.expectedHome))) fail('owned_expected_home_required');
  if (options.providerOrigin && !loopbackOrigin(options.providerOrigin)) fail('owned_loopback_provider_required');
  options.publicCa = await publicCertificate(ca);
  const { createServer, runnerImport } = await import('vite');
  const loaded = await runnerImport(resolve(ROOT, 'vite.config.ts'));
  const base = loaded.module.createTerminaiViteConfig({ command: 'serve', mode: 'development', isSsrBuild: false, isPreview: false });
  const bridge = createBridge(options); const virtual = '\0issue33-dom-driver'; let server;
  const plugin = {
    name: 'issue33-test-only-dom-driver',
    resolveId(id) { if (id === '/__issue33/driver.js') return virtual; },
    load(id) { if (id === virtual) return `import { startDriver, markBootstrapResumed } from '/sidecar/tests/fixtures/issue_33_dom_driver.mjs'; const safe = await startDriver(${JSON.stringify({ origin: ORIGIN, appId: options.appId, expectedHome: options.expectedHome, browserProtocol: options.browserProtocol, nativeCommands: [...NATIVE] })}); markBootstrapResumed(); if (safe) await import('/src/main.tsx');`; },
    transformIndexHtml(html, context) {
      const view = new URL(context.originalUrl ?? context.path, ORIGIN).searchParams.get('view');
      if (view && !['main', 'settings'].includes(view)) return html;
      // Defer the real frontend entry until identity/HOME/initial-empty checks
      // pass. Native Rust startup still requires the parent's isolated HOME.
      return { html: html.replace(/<script\s+type="module"\s+src="\/src\/main\.tsx"><\/script>/, ''), tags: [{ tag: 'script', attrs: { type: 'module', src: '/__issue33/driver.js' }, injectTo: 'head-prepend' }] };
    },
    configureServer(vite) {
      vite.middlewares.use(bridge.middleware);
      vite.middlewares.use(async (req, res, next) => {
        if (req.url !== `${PREFIX}browser` || !options.browserProtocol) { next(); return; }
        const html = await vite.transformIndexHtml(req.url, '<!doctype html><html><head><meta charset="utf-8"><title>Protocol only</title></head><body><p>Browser protocol seam only. Native readiness must remain false.</p><button id="owned-button" onclick="document.getElementById(\'status\').textContent=\'Clicked owned button\'">Owned button</button><p id="status">Waiting</p><label>Owned text<input id="owned-text"></label><label>Owned password<input id="owned-password" type="password"></label><label>Owned select<select id="owned-select"><option value="a">Alpha</option><option value="b">Beta</option></select></label><label><input id="owned-check" type="checkbox">Owned checkbox</label></body></html>');
        res.writeHead(200, { 'Content-Type': 'text/html', 'Cache-Control': 'no-store' }); res.end(html);
      });
    },
  };
  server = await createServer({ ...base, root: ROOT, configFile: false, envFile: false, envDir: false, envPrefix: 'ISSUE33_PUBLIC_', logLevel: 'error', clearScreen: false, plugins: [...base.plugins, plugin], server: { ...base.server, host: '127.0.0.1', port, strictPort: true, open: false, hmr: false } });
  try { await server.listen(); } catch (error) { await server.close(); throw error; }
  console.log(JSON.stringify({ origin: ORIGIN, mode: options.browserProtocol ? 'browser-protocol-only-NOT-native-proof' : 'native-required', appId: options.appId, ownedPublicCa: Boolean(options.publicCa), endpoints: { windows: `${PREFIX}windows`, command: `${PREFIX}command`, result: `${PREFIX}result?id=UUID&wait=25000` }, nativeCommands: [...NATIVE] }));
  for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, () => { void server.close().finally(() => process.exit(0)); });
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main().catch(() => { console.error('issue33 fixture failed; no command payloads were logged'); process.exitCode = 1; });
