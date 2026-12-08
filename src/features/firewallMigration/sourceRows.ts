import type { JobIdentity } from './native';
import type { SourceQuestionBinding } from './SourceQuestionsPanel';

export const SOURCE_TABLES = {
  policies: { label: 'Firewall policies', aria: 'Source firewall policies', columns: { policyId: 'Policy ID', name: 'Policy', enabled: 'Enabled', action: 'Action', from: 'From', to: 'To', source: 'Source addresses', destination: 'Destination addresses', service: 'Services', schedule: 'Schedule', identity: 'Identity', inspection: 'Inspection', logging: 'Logging' } },
  nat: { label: 'NAT', aria: 'Source NAT declarations', columns: { name: 'Name', enabled: 'Enabled', mode: 'Mode', from: 'From', to: 'To', originalSource: 'Original source', originalDestination: 'Original destination', originalService: 'Original service', translatedSource: 'Translated source', translatedDestination: 'Translated destination', translatedService: 'Translated service' } },
  objects: { label: 'Objects', aria: 'Source objects', columns: { name: 'Name', value: 'Value', members: 'Members' } },
  interfaces: { label: 'Interfaces & zones', aria: 'Source interfaces and zones', columns: { name: 'Name', address: 'Address', vdom: 'Declared VDOM', members: 'Members' } },
  routes: { label: 'Routes', aria: 'Source static routes', columns: { destination: 'Destination', gateway: 'Gateway', interface: 'Interface', distance: 'Distance', priority: 'Priority', vrf: 'VRF' } },
} as const;
export type SourceCategory = keyof typeof SOURCE_TABLES;
export const ROW_TYPES = ['ipv4-policy', 'ipv6-policy', 'policy-snat', 'central-snat', 'vip', 'address', 'address-group', 'ipv6-address', 'ipv6-address-group', 'service', 'service-group', 'interface', 'zone', 'static-route', 'static6-route', 'uninterpreted'] as const;
export type SourceRow = Readonly<{ id: string; type: typeof ROW_TYPES[number]; order: number | null; cells: Readonly<Record<string, string>>; limitedFields: readonly string[] }>;
export type SourceRowsQuery = Readonly<{ identity: JobIdentity; binding: SourceQuestionBinding | null; category: SourceCategory; offset: number; limit: number; query: string }>;
export type SourceRowsPage = Readonly<{ binding: SourceQuestionBinding; category: SourceCategory; offset: number; limit: number; total: number; matched: number; scope: 'selected' | 'not_selected'; rows: readonly SourceRow[] }>;
const invalid = (): never => { throw new Error('FW_MIGRATION_INVALID_RESPONSE'); };
const object = (v: unknown): Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, unknown> : invalid();
const exact = (v: Record<string, unknown>, keys: readonly string[]) => { if (Object.keys(v).length !== keys.length || keys.some(k => !Object.prototype.hasOwnProperty.call(v, k))) invalid(); };
const integer = (v: unknown): number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 ? v : invalid();
export const equalSourceBinding = (a: SourceQuestionBinding, b: SourceQuestionBinding) => a.sourceSha256 === b.sourceSha256 && a.contextKey === b.contextKey && a.assessmentDigest === b.assessmentDigest;

export function decodeSourceRows(value: unknown, request: SourceRowsQuery): SourceRowsPage {
  const p = object(value); exact(p, ['binding', 'category', 'offset', 'limit', 'total', 'matched', 'scope', 'rows']);
  const b = object(p.binding); exact(b, ['sourceSha256', 'contextKey', 'assessmentDigest']);
  if (typeof b.sourceSha256 !== 'string' || !/^[a-f0-9]{64}$/.test(b.sourceSha256) || typeof b.assessmentDigest !== 'string' || !/^[a-f0-9]{64}$/.test(b.assessmentDigest) || typeof b.contextKey !== 'string' || !b.contextKey.length || b.contextKey.length > 2048) invalid();
  const binding = { sourceSha256: b.sourceSha256 as string, contextKey: b.contextKey as string, assessmentDigest: b.assessmentDigest as string };
  if (request.binding && !equalSourceBinding(request.binding, binding)) invalid();
  if (p.category !== request.category || p.offset !== request.offset || p.limit !== request.limit || !['selected', 'not_selected'].includes(p.scope as string)) invalid();
  const total = integer(p.total), matched = integer(p.matched), offset = integer(p.offset), limit = integer(p.limit);
  if (matched > total || total > 1_000_000 || offset > 1_000_000 || limit < 1 || limit > 25 || !Array.isArray(p.rows) || p.rows.length !== Math.min(limit, Math.max(0, matched - offset))) invalid();
  if (p.scope === 'not_selected' && (total !== 0 || matched !== 0)) invalid();
  const columns = Object.keys(SOURCE_TABLES[request.category].columns), ids = new Set<string>();
  const rows = (p.rows as unknown[]).map(value => {
    const r = object(value); exact(r, ['id', 'type', 'order', 'cells', 'limitedFields']);
    if (typeof r.id !== 'string' || !/^r_[a-f0-9]{64}$/.test(r.id) || ids.has(r.id) || !ROW_TYPES.includes(r.type as SourceRow['type'])) invalid();
    ids.add(r.id as string);
    const order = r.order === null ? null : integer(r.order); if (order === 0 || (order !== null && order > 1_000_000)) invalid();
    const raw = object(r.cells); exact(raw, columns);
    const cells: Record<string, string> = {};
    for (const key of columns) { const text = raw[key]; if (typeof text !== 'string' || [...text].length > 512) invalid(); cells[key] = text as string; }
    if (!Array.isArray(r.limitedFields) || r.limitedFields.some(k => typeof k !== 'string' || !columns.includes(k)) || new Set(r.limitedFields).size !== r.limitedFields.length) invalid();
    return { id: r.id as string, type: r.type as SourceRow['type'], order, cells, limitedFields: [...r.limitedFields as string[]] };
  });
  return { binding, category: request.category, offset, limit, total, matched, scope: p.scope as SourceRowsPage['scope'], rows };
}
