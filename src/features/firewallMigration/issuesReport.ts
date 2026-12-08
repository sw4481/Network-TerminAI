import type { SourceQuestionBinding } from './SourceQuestionsPanel';
export const ISSUE_COMPONENTS = ['ipv4_addresses', 'ipv6_addresses', 'protocol_services', 'schedules', 'networking', 'policies', 'nat', 'identity', 'inspection'] as const;
export type IssueFinding = Readonly<{ key: string; component: typeof ISSUE_COMPONENTS[number]; code: string; title: string; category: 'migration_blocker' | 'review' | 'verification'; whatFound: string; whyMatters: string; nextStep: string; diagnosticCount: number; affectedCount: number; blocksMigration: boolean; aiAvailable: boolean; examples: readonly { label: string; startLine: number; endLine: number }[] }>;
export type IssuesReportView = Readonly<{ binding: SourceQuestionBinding; totalDiagnosticCount: number; totalAffectedLocations: number; findings: readonly IssueFinding[] }>;
export type IssueAdvice = Readonly<{ findingKey: string; recommendation: string; validation: readonly string[]; cautions: readonly string[] }>;
const bad = (): never => { throw new Error('FW_MIGRATION_INVALID_RESPONSE'); };
const object = (v: unknown): Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, unknown> : bad();
const exact = (v: Record<string, unknown>, keys: readonly string[]) => { if (Object.keys(v).length !== keys.length || keys.some(k => !Object.prototype.hasOwnProperty.call(v, k))) bad(); };
const integer = (v: unknown, max = 6_000_000): number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 && v <= max ? v : bad();
const text = (v: unknown, max: number): string => typeof v === 'string' && v.length > 0 && [...v].length <= max ? v : bad();
const boolean = (v: unknown): boolean => typeof v === 'boolean' ? v : bad();
export function decodeIssuesReport(value: unknown, expected: SourceQuestionBinding): IssuesReportView {
  const r = object(value); exact(r, ['binding', 'totalDiagnosticCount', 'totalAffectedLocations', 'findings']);
  const b = object(r.binding); exact(b, ['sourceSha256', 'contextKey', 'assessmentDigest']);
  for (const key of ['sourceSha256', 'contextKey', 'assessmentDigest'] as const) if (b[key] !== expected[key]) bad();
  if (!Array.isArray(r.findings) || r.findings.length > 512) bad();
  const keys = new Set<string>(); let diagnostics = 0, maxAffected = 0, affectedSum = 0;
  const findings = (r.findings as unknown[]).map(value => {
    const f = object(value); exact(f, ['key', 'component', 'code', 'title', 'category', 'whatFound', 'whyMatters', 'nextStep', 'diagnosticCount', 'affectedCount', 'blocksMigration', 'aiAvailable', 'examples']);
    const component = text(f.component, 32) as IssueFinding['component'], code = text(f.code, 128), key = text(f.key, 180);
    if (!ISSUE_COMPONENTS.includes(component) || !/^[a-z][a-z0-9_]*$/.test(code) || key !== `${component}:${code}` || keys.has(key) || !['migration_blocker', 'review', 'verification'].includes(f.category as string)) bad();
    keys.add(key);
    const diagnosticCount = integer(f.diagnosticCount), affectedCount = integer(f.affectedCount);
    if (!diagnosticCount || !affectedCount || affectedCount > diagnosticCount || !Array.isArray(f.examples) || f.examples.length > Math.min(3, diagnosticCount)) bad();
    diagnostics += diagnosticCount; affectedSum += affectedCount; maxAffected = Math.max(maxAffected, affectedCount);
    const examples = (f.examples as unknown[]).map(value => { const e = object(value); exact(e, ['label', 'startLine', 'endLine']); const startLine = integer(e.startLine, 268_435_412), endLine = integer(e.endLine, 268_435_412); if (!startLine || endLine < startLine) bad(); return { label: text(e.label, 80), startLine, endLine }; });
    return { key, component, code, title: text(f.title, 160), category: f.category as IssueFinding['category'], whatFound: text(f.whatFound, 768), whyMatters: text(f.whyMatters, 768), nextStep: text(f.nextStep, 768), diagnosticCount, affectedCount, blocksMigration: boolean(f.blocksMigration), aiAvailable: boolean(f.aiAvailable), examples };
  });
  const totalDiagnosticCount = integer(r.totalDiagnosticCount), totalAffectedLocations = integer(r.totalAffectedLocations);
  if (diagnostics !== totalDiagnosticCount || totalAffectedLocations > affectedSum || totalAffectedLocations < maxAffected || (!findings.length && totalAffectedLocations !== 0)) bad();
  return { binding: { ...expected }, totalDiagnosticCount, totalAffectedLocations, findings };
}
export function decodeIssueAdvice(value: unknown, expectedKey: string): IssueAdvice {
  const r = object(value); exact(r, ['findingKey', 'recommendation', 'validation', 'cautions']);
  if (r.findingKey !== expectedKey || !Array.isArray(r.validation) || !r.validation.length || r.validation.length > 6 || !Array.isArray(r.cautions) || r.cautions.length > 6) bad();
  return { findingKey: expectedKey, recommendation: text(r.recommendation, 2400), validation: (r.validation as unknown[]).map(v => text(v, 512)), cautions: (r.cautions as unknown[]).map(v => text(v, 512)) };
}
