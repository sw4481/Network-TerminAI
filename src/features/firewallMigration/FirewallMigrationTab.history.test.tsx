import { afterEach, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import { useVault } from '../../state/vaultStore';
import userEvent from '@testing-library/user-event';
const bridge = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('./sealedInvoke', () => ({ sealedInvoke: bridge.invoke }));
vi.mock('./native', async original => {
  const actual = await original<typeof import('./native')>();
  return { ...actual, migrationNative: Object.fromEntries(Object.keys(actual.migrationNative).map(key => [key, vi.fn()])) };
});
import { FirewallMigrationTab } from './FirewallMigrationTab';
import { migrationNative } from './native';
import { SOURCE_TABLES } from './sourceRows';
const api = vi.mocked(migrationNative);
const initialUnlockedIds = useVault.getState().unlockedIds;
afterEach(() => { cleanup(); useVault.setState({ unlockedIds: initialUnlockedIds }); vi.resetAllMocks(); });

function setup(unlocked = true) {
  const analysis = { projectId: 'project', jobId: 'completed-analysis', attempt: 1, generation: 1 };
  const discovery = { ...analysis, jobId: 'newer-discovery', generation: 2 };
  const project = { projectId: 'project', snapshotId: 'snapshot', envelopeId: 'vault', sourceSha256: 'a'.repeat(64), sourceByteLength: 100, lastJob: discovery, analyses: [{ identity: analysis, completedAt: 1_700_000_000 }], analysesTruncated: false };
  api.capabilities.mockResolvedValue({ supported: true, platform: 'macos', sourceAssessmentOnly: true, targetWritesEnabled: false, sourceRows: true });
  api.vaults.mockResolvedValue([{ id: 'vault', name: 'Saved vault', unlocked }]);
  api.listProjects.mockResolvedValue([project]);
  api.status.mockImplementation(async identity => ({ identity, state: 'finished', owned: false, cancellationRequested: false, resultAvailable: true, vaultUnlocked: unlocked }));
  api.sourceRows.mockResolvedValue({ binding: { sourceSha256: project.sourceSha256, contextKey: 'context', assessmentDigest: 'b'.repeat(64) }, category: 'policies', offset: 0, limit: 25, total: 1, matched: 1, scope: 'selected', rows: [{ id: `r_${'c'.repeat(64)}`, type: 'ipv4-policy', order: 1, cells: Object.fromEntries(Object.keys(SOURCE_TABLES.policies.columns).map(k => [k, k === 'name' ? 'Previously assessed policy' : 'Saved value'])), limitedFields: [] }] });
  return { project, analysis };
}

it('opens an older completed analysis directly at policy tables despite a newer discovery job', async () => {
  const { analysis } = setup(); render(<FirewallMigrationTab />);
  expect(await screen.findByRole('heading', { name: 'Past analyses' })).toBeVisible();
  expect(api.status).not.toHaveBeenCalled();
  expect(api.sourceRows).not.toHaveBeenCalled();
  await userEvent.click(await screen.findByRole('button', { name: 'Open analysis' }));
  expect(await screen.findByRole('table', { name: 'Source firewall policies' })).toBeVisible();
  expect(screen.getByText('Previously assessed policy')).toBeVisible();
  expect(screen.getByText('Step 4 of 4: Review')).toBeVisible();
  expect(api.status).toHaveBeenCalledWith(analysis);
  expect(api.sourceRows).toHaveBeenCalledWith(expect.objectContaining({ identity: analysis }));
  expect(api.start).not.toHaveBeenCalled();
  expect(api.reassess).not.toHaveBeenCalled();
  expect(api.chooseImport).not.toHaveBeenCalled();
  expect(api.review).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole('button', { name: 'Past analyses' }));
  await userEvent.click(screen.getByRole('button', { name: 'Open analysis' }));
  expect(await screen.findByRole('table', { name: 'Source firewall policies' })).toBeVisible();
  expect(api.status).toHaveBeenCalledTimes(2);
  expect(api.start).not.toHaveBeenCalled();
});

it.each(['unknown-project', 'wrong-snapshot', 'duplicate', 'bad-time', 'invalid-generation', 'malformed-limit', 'too-many'] as const)('rejects malformed history metadata: %s', async scenario => {
  const { project, analysis } = setup();
  const record = { identity: { ...analysis }, snapshotId: project.snapshotId, completedAt: 1_700_000_000 };
  const body = { projects: [project], analyses: [record], analysesTruncated: false as unknown };
  if (scenario === 'unknown-project') record.identity.projectId = 'other';
  if (scenario === 'wrong-snapshot') record.snapshotId = 'other';
  if (scenario === 'duplicate') body.analyses.push(record);
  if (scenario === 'bad-time') record.completedAt = -1;
  if (scenario === 'invalid-generation') record.identity.generation = 2;
  if (scenario === 'malformed-limit') body.analysesTruncated = 'false';
  if (scenario === 'too-many') body.analyses = Array.from({ length: 1001 }, () => record);
  bridge.invoke.mockResolvedValue(body);
  const real = await vi.importActual<typeof import('./native')>('./native');
  await expect(real.migrationNative.listProjects()).rejects.toThrow();
});
it('decodes history without carrying arbitrary metadata into the UI', async () => {
  const { project, analysis } = setup();
  bridge.invoke.mockResolvedValue({ projects: [project], analyses: [{ identity: analysis, snapshotId: project.snapshotId, completedAt: 1_700_000_000, password: 'SYNTHETIC_PRIVATE' }], analysesTruncated: false });
  const real = await vi.importActual<typeof import('./native')>('./native');
  const result = await real.migrationNative.listProjects();
  expect(result[0].analyses).toEqual([{ identity: analysis, completedAt: 1_700_000_000 }]);
  expect(JSON.stringify(result)).not.toContain('SYNTHETIC_PRIVATE');
});
it('enables Open after a normal vault unlock without reading protected results or requiring refresh', async () => {
  setup(false); render(<FirewallMigrationTab />);
  expect(await screen.findByRole('button', { name: 'Unlock vault to open' })).toBeDisabled();
  act(() => useVault.setState({ unlockedIds: new Set(['vault']) }));
  expect(await screen.findByRole('button', { name: 'Open analysis' })).toBeEnabled();
  expect(api.status).not.toHaveBeenCalled(); expect(api.sourceRows).not.toHaveBeenCalled(); expect(api.start).not.toHaveBeenCalled();
});
it('keeps locked analysis metadata visible but never reads its protected result', async () => {
  setup(false); render(<FirewallMigrationTab />);
  expect(await screen.findByRole('heading', { name: 'Past analyses' })).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Unlock vault to open' })).toBeDisabled();
  expect(api.sourceRows).not.toHaveBeenCalled(); expect(api.start).not.toHaveBeenCalled();
});
