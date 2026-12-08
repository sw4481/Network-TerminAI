import type { JobIdentity } from './native';
import type { SourceQuestionBinding } from './SourceQuestionsPanel';
export type SourceExcerptRequest = Readonly<{ identity: JobIdentity; binding: SourceQuestionBinding; findingKey: string; exampleIndex: number; offsetLine: number }>;
export type SourceExcerpt = Readonly<{ binding: SourceQuestionBinding; findingKey: string; exampleIndex: number; sourceStartLine: number; sourceEndLine: number; startLine: number; endLine: number; text: string; redacted: boolean; nextOffsetLine: number | null }>;
const bad = (): never => { throw new Error('FW_MIGRATION_INVALID_RESPONSE'); };
const object = (v: unknown): Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v) ? v as Record<string, unknown> : bad();
const integer = (v: unknown): number => typeof v === 'number' && Number.isSafeInteger(v) && v >= 0 && v <= 268_435_412 ? v : bad();
export function decodeSourceExcerpt(value: unknown, expected: SourceExcerptRequest): SourceExcerpt {
  const r = object(value), keys = ['binding', 'findingKey', 'exampleIndex', 'sourceStartLine', 'sourceEndLine', 'startLine', 'endLine', 'text', 'redacted', 'nextOffsetLine'];
  if (Object.keys(r).length !== keys.length || keys.some(k => !Object.prototype.hasOwnProperty.call(r, k))) bad();
  const b = object(r.binding);
  if (Object.keys(b).length !== 3 || (['sourceSha256', 'contextKey', 'assessmentDigest'] as const).some(k => b[k] !== expected.binding[k])) bad();
  if (r.findingKey !== expected.findingKey || r.exampleIndex !== expected.exampleIndex || typeof r.text !== 'string' || !r.text.length || new TextEncoder().encode(r.text).length > 65536 || typeof r.redacted !== 'boolean') bad();
  const sourceStartLine = integer(r.sourceStartLine), sourceEndLine = integer(r.sourceEndLine), startLine = integer(r.startLine), endLine = integer(r.endLine);
  if (!sourceStartLine || sourceEndLine < sourceStartLine || startLine !== sourceStartLine + expected.offsetLine || endLine < startLine || endLine > sourceEndLine || endLine - startLine >= 80) bad();
  const nextOffsetLine = r.nextOffsetLine === null ? null : integer(r.nextOffsetLine);
  if ((nextOffsetLine === null && endLine !== sourceEndLine) || (nextOffsetLine !== null && (endLine >= sourceEndLine || nextOffsetLine !== endLine - sourceStartLine + 1))) bad();
  return { binding: { ...expected.binding }, findingKey: expected.findingKey, exampleIndex: expected.exampleIndex, sourceStartLine, sourceEndLine, startLine, endLine, text: r.text as string, redacted: r.redacted as boolean, nextOffsetLine };
}
