import { useEffect, useRef, useState } from 'react';
import type { IssueFinding } from './issuesReport';
import type { SourceExcerpt } from './sourceEvidence';
export type LoadSourceEvidence = (findingKey: string, exampleIndex: number, offsetLine: number) => Promise<SourceExcerpt>;
export function SourceEvidencePanel({ finding, load }: Readonly<{ finding: IssueFinding; load: LoadSourceEvidence }>) {
  const [open, setOpen] = useState(false);
  return <details className="fm-issue-evidence" onToggle={event => setOpen(event.currentTarget.open)}><summary>Source configuration</summary>
    <p>Showing {finding.examples.length} saved configuration excerpts. {finding.affectedCount.toLocaleString()} source entries are affected; these are representative examples.</p>
    {finding.examples.map((example, index) => <SourceBlock key={`${finding.key}:${index}:${example.startLine}:${example.endLine}`} findingKey={finding.key} index={index} start={example.startLine} end={example.endLine} active={open} load={load} />)}
  </details>;
}
function SourceBlock({ findingKey, index, start, end, active, load }: Readonly<{ findingKey: string; index: number; start: number; end: number; active: boolean; load: LoadSourceEvidence }>) {
  const [pages, setPages] = useState<readonly SourceExcerpt[]>([]);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState(false);
  const life = useRef({ live: false, busy: false });
  const loader = useRef(load); loader.current = load;
  useEffect(() => { life.current.live = true; return () => { life.current.live = false; }; }, []);
  async function read(offset: number) {
    if (!life.current.live || life.current.busy) return;
    life.current.busy = true; setPending(true); setError(false);
    try {
      const result = await loader.current(findingKey, index, offset);
      if (!life.current.live) return;
      if (result.findingKey !== findingKey || result.exampleIndex !== index || result.sourceStartLine !== start || result.sourceEndLine !== end || result.startLine !== start + offset) throw new Error('Invalid evidence binding');
      setPages(previous => offset === 0 ? [result] : [...previous, result]);
    } catch { if (life.current.live) setError(true); }
    finally { if (life.current.live) { life.current.busy = false; setPending(false); } }
  }
  useEffect(() => {
    if (active && pages.length === 0 && !pending) void read(0);
    // Source/range changes remount this block; collapse/reopen keeps its verified page.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);
  const text = pages.map(page => page.text).join('');
  const last = pages[pages.length - 1];
  const limited = new TextEncoder().encode(text).length >= 262144;
  return <section className="fm-source-excerpt" aria-label={`Saved source configuration, lines ${start}–${end}`}>
    <h5>Source lines {start}–{last?.endLine ?? end}</h5>
    {last?.nextOffsetLine != null && <p>This excerpt continues through line {end}; more configuration is available below.</p>}
    {pending && <p role="status">Loading saved configuration…</p>}
    {error && <div role="alert"><p>Source configuration could not be loaded. Unlock the vault or reload the report, then retry. No configuration was changed.</p><button type="button" disabled={pending} onClick={() => void read(last?.nextOffsetLine ?? 0)}>Retry source configuration</button></div>}
    {pages.length > 0 && <><p>{pages.some(page => page.redacted) ? 'Recognised sensitive values are hidden. The saved source is unchanged.' : 'Exact saved source text · read only'}</p><pre tabIndex={0} role="region" aria-label="Saved configuration text"><code data-testid={`source-config-${index}`}>{text}</code></pre>
      {last.nextOffsetLine !== null && !limited && <button type="button" disabled={pending} onClick={() => void read(last.nextOffsetLine!)}>Show more configuration</button>}
      {last.nextOffsetLine !== null && limited && <p>More source text exists beyond this display limit. The excerpt is not complete.</p>}
    </>}
  </section>;
}
