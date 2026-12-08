import { afterEach, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
const captured = vi.hoisted(() => ({ rows: vi.fn() }));
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: { ...Object.fromEntries(Object.keys(actual.migrationNative).map(k => [k, vi.fn()])), sourceRows: captured.rows } };
});
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { migrationNative } from './native';
import { decodeSourceRows, SOURCE_TABLES, type SourceRowsQuery } from './sourceRows';
import { SourceConfigurationTable } from './SourceConfigurationTable';
const api = vi.mocked(migrationNative);
const bound = { sourceSha256: 'a'.repeat(64), contextKey: 'global', assessmentDigest: 'b'.repeat(64) };
const request: SourceRowsQuery = { identity: { projectId: 'project', jobId: 'job', attempt: 1, generation: 1 }, binding: null, category: 'policies', offset: 0, limit: 25, query: '' };
function sample(category: SourceRowsQuery['category'] = 'policies') {
  return { binding: bound, category, offset: 0, limit: 25, total: 1, matched: 1, scope: 'selected', rows: [{ id: `r_${'c'.repeat(64)}`, type: category === 'nat' ? 'vip' : 'uninterpreted', order: 1, cells: Object.fromEntries(Object.keys(SOURCE_TABLES[category].columns).map(k => [k, k === 'name' ? '<img src=x onerror=alert(1)>' : 'Synthetic value'])), limitedFields: [] as string[] }] };
}

it.each(Object.keys(SOURCE_TABLES) as SourceRowsQuery['category'][])('decodes complete bounded %s pages without adding authority', category => {
  const page = decodeSourceRows(sample(category), { ...request, category });
  expect(page.category).toBe(category);
  expect(page.rows).toHaveLength(1);
  expect(page).not.toHaveProperty('approved');
});
it.each(['unknown-root', 'unknown-cell', 'wrong-binding', 'wrong-category', 'wrong-offset', 'wrong-limit', 'negative-total', 'fractional-count', 'too-many-rows', 'unknown-type', 'oversized-cell', 'unknown-limit-field'] as const)('rejects %s source projections', scenario => {
  const page = sample();
  const raw = page as unknown as Record<string, unknown>;
  if (scenario === 'unknown-root') raw.secret = 'SYNTHETIC_SECRET';
  if (scenario === 'unknown-cell') page.rows[0].cells.password = 'SYNTHETIC_SECRET';
  if (scenario === 'wrong-binding') page.binding = { ...bound, sourceSha256: 'invalid' };
  if (scenario === 'wrong-category') raw.category = 'nat';
  if (scenario === 'wrong-offset') raw.offset = 25;
  if (scenario === 'wrong-limit') raw.limit = 100;
  if (scenario === 'negative-total') raw.total = -1;
  if (scenario === 'fractional-count') raw.matched = 0.5;
  if (scenario === 'too-many-rows') page.rows.push(page.rows[0]);
  if (scenario === 'unknown-type') page.rows[0].type = 'converted';
  if (scenario === 'oversized-cell') page.rows[0].cells.name = 'x'.repeat(513);
  if (scenario === 'unknown-limit-field') page.rows[0].limitedFields = ['password'];
  expect(() => decodeSourceRows(page, request)).toThrow('FW_MIGRATION_INVALID_RESPONSE');
});
it('escapes source values and marks shortened cells visibly', async () => {
  const fixture = sample(); fixture.rows[0].limitedFields = ['name'];
  const load = vi.fn().mockResolvedValue(decodeSourceRows(fixture, request));
  render(<SourceConfigurationTable identity={request.identity} sourceSha256={bound.sourceSha256} load={load} />);
  expect(await screen.findByText('<img src=x onerror=alert(1)>')).toBeVisible();
  expect(document.querySelector('img')).toBeNull();
  expect(screen.getByText('Shortened for display; source unchanged')).toBeVisible();
});
afterEach(() => { cleanup(); vi.resetAllMocks(); });

it('ignores a late policy response after switching to NAT and retains the authoritative binding', async () => {
  let resolve!: (value: ReturnType<typeof decodeSourceRows>) => void;
  const load = vi.fn().mockImplementationOnce(() => new Promise(r => { resolve = r; })).mockResolvedValueOnce(decodeSourceRows(sample('nat'), { ...request, category: 'nat' }));
  render(<SourceConfigurationTable identity={request.identity} sourceSha256={bound.sourceSha256} load={load} />);
  await userEvent.click(screen.getByRole('tab', { name: 'NAT' }));
  expect(await screen.findByRole('table', { name: 'Source NAT declarations' })).toBeVisible();
  await act(async () => resolve(decodeSourceRows(sample(), request)));
  expect(screen.queryByRole('table', { name: 'Source firewall policies' })).toBeNull();
  expect(screen.getByRole('table', { name: 'Source NAT declarations' })).toBeVisible();
});
it('supports arrow-key navigation between configuration tabs', async () => {
  const load = vi.fn().mockImplementation(async (q: SourceRowsQuery) => decodeSourceRows(sample(q.category), q));
  render(<SourceConfigurationTable identity={request.identity} sourceSha256={bound.sourceSha256} load={load} />);
  const user = userEvent.setup();
  screen.getByRole('tab', { name: 'Firewall policies' }).focus();
  await user.keyboard('{ArrowRight}');
  expect(screen.getByRole('tab', { name: 'NAT' })).toHaveFocus();
  expect(screen.getByRole('tab', { name: 'NAT' })).toHaveAttribute('aria-selected', 'true');
  await user.keyboard('{End}');
  expect(screen.getByRole('tab', { name: 'Routes' })).toHaveFocus();
  await user.keyboard('{Home}');
  expect(screen.getByRole('tab', { name: 'Firewall policies' })).toHaveFocus();
});
it('never displays rows from a different expected assessment', async () => {
  render(<SourceConfigurationTable identity={request.identity} sourceSha256={bound.sourceSha256} expectedBinding={{ ...bound, assessmentDigest: 'd'.repeat(64) }} load={vi.fn().mockResolvedValue(decodeSourceRows(sample(), request))} />);
  expect(await screen.findByRole('alert')).toHaveTextContent('no longer match');
  expect(screen.queryByText('<img src=x onerror=alert(1)>')).toBeNull();
});

it('does not block Context discovery behind an eagerly loaded saved questionnaire', async () => {
  const saved = { projectId: 'saved-project', jobId: 'saved-analysis', attempt: 1, generation: 1 };
  const discover = { ...saved, jobId: 'new-discovery', generation: 2 };
  let oldReviewStarted = false;
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false, sourceRows: true });
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Synthetic vault', unlocked: true }]);
  api.listProjects.mockResolvedValue([{ projectId: saved.projectId, snapshotId: 'snapshot', sourceSha256: bound.sourceSha256, sourceByteLength: 100, envelopeId: 'vault', lastJob: saved }]);
  api.status.mockImplementation(async identity => ({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true }));
  api.review.mockImplementation(async identity => {
    if (identity.jobId === saved.jobId) { oldReviewStarted = true; return new Promise(() => {}); }
    return { kind: 'discovery', view: { kind: 'discovery', contexts: [], requiresContextBinding: true, sourceMetadata: { version: null, build: null, completeness: 'unknown' } } };
  });
  api.start.mockImplementation(async () => {
    // The real native Core serializes mutation calls behind a full review read.
    if (oldReviewStarted) return new Promise(() => {});
    return discover;
  });
  render(<FirewallMigrationTab />);
  const user = userEvent.setup();
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'vault');
  await user.selectOptions(screen.getByRole('combobox', { name: 'Saved source project' }), 'saved-project/snapshot');
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  expect(await screen.findByRole('combobox', { name: 'Source context' })).toBeVisible();
  expect(api.review).not.toHaveBeenCalledWith(saved);
  expect(api.start).toHaveBeenCalledExactlyOnceWith({ projectId: saved.projectId, snapshotId: 'snapshot', kind: 'discover' });
});

it('shows real source policy rows while the separate assessment questionnaire is still loading', async () => {
  const discovery = { projectId: 'synthetic-project', jobId: 'discovery', attempt: 1, generation: 1 };
  const analysis = { ...discovery, jobId: 'analysis', generation: 2 };
  const binding = { sourceSha256: 'a'.repeat(64), contextKey: 'global', assessmentDigest: 'b'.repeat(64) };
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false, sourceRows: true });
  api.vaults.mockResolvedValue([{ id: 'synthetic-vault', name: 'Synthetic vault', unlocked: true }]);
  api.listProjects.mockResolvedValue([]);
  api.chooseImport.mockResolvedValue({ dismissed: false, projectId: discovery.projectId, snapshotId: 'snapshot', sourceSha256: binding.sourceSha256, sourceByteLength: 100 });
  api.start.mockResolvedValueOnce(discovery).mockResolvedValueOnce(analysis);
  api.status.mockImplementation(async identity => ({ identity, state: 'finished', owned: true, cancellationRequested: false, resultAvailable: true, vaultUnlocked: true }));
  api.review.mockResolvedValueOnce({ kind: 'discovery', view: { kind: 'discovery', contexts: [], requiresContextBinding: true, sourceMetadata: { version: null, build: null, completeness: 'unknown' } } }).mockImplementationOnce(() => new Promise(() => {}));
  captured.rows.mockResolvedValue({ binding, category: 'policies', offset: 0, limit: 25, total: 1, matched: 1, scope: 'selected', rows: [{ id: `r_${'c'.repeat(64)}`, type: 'ipv4-policy', order: 1, cells: { policyId: '17', name: 'Synthetic Internet access', enabled: 'enable', action: 'accept', from: 'inside', to: 'outside', source: 'LAN_USERS', destination: 'all', service: 'HTTPS', schedule: 'always', identity: 'Engineering', inspection: 'IPS_PROFILE', logging: 'all' }, limitedFields: [] }] });
  render(<FirewallMigrationTab />);
  const user = userEvent.setup();
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Vault' }), 'synthetic-vault');
  await user.click(screen.getByRole('button', { name: 'Choose source file' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Context' }));
  await user.click(screen.getByRole('button', { name: 'Discover source contexts' }));
  await user.selectOptions(await screen.findByRole('combobox', { name: 'Source context' }), 'global');
  await user.click(screen.getByRole('checkbox', { name: 'Bind this unwrapped source to my chosen context' }));
  await user.click(screen.getByRole('button', { name: 'Continue to Scope' }));
  await user.click(screen.getByRole('button', { name: 'Analyze selected source categories' }));
  expect(await screen.findByRole('table', { name: 'Source firewall policies' })).toBeVisible();
  expect(screen.getByText('Synthetic Internet access')).toBeVisible();
  expect(screen.getByText('LAN_USERS')).toBeVisible();
  expect(screen.getByText('Engineering')).toBeVisible();
  expect(screen.getByText('Not generated')).toBeVisible();
  expect(captured.rows).toHaveBeenCalledWith(expect.objectContaining({ identity: analysis, binding: null, category: 'policies', offset: 0, limit: 25, query: '' }));
  expect(api.start).toHaveBeenCalledTimes(2);
  expect(api.review).toHaveBeenCalledTimes(1); // Discovery only; no eager large questionnaire.
  await user.click(screen.getByRole('button', { name: 'Load issues report' }));
  expect(api.review).toHaveBeenCalledTimes(2);
  await user.click(screen.getByRole('button', { name: 'Configuration tables' }));
  expect(screen.getByRole('table', { name: 'Source firewall policies' })).toBeVisible();
});
