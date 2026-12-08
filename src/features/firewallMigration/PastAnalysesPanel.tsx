import { useState } from 'react';
import type { SavedAnalysis, SavedProject, Vault } from './native';

type Props = Readonly<{ projects: readonly SavedProject[]; vaults: readonly Vault[]; busy: boolean; onOpen: (project: SavedProject, analysis: SavedAnalysis) => void; onRefresh: () => void; onUnlock?: () => void }>;
export function PastAnalysesPanel({ projects, vaults, busy, onOpen, onRefresh, onUnlock }: Props) {
  const [page, setPage] = useState(0);
  const entries = projects.flatMap((project, sourceIndex) => (project.analyses ?? []).map(analysis => ({ project, analysis, sourceIndex }))).sort((a, b) => b.analysis.completedAt - a.analysis.completedAt);
  const index = Math.min(page, Math.max(0, Math.ceil(entries.length / 25) - 1));
  const visible = entries.slice(index * 25, index * 25 + 25);
  const unavailable = projects.length > 0 && projects.every(p => p.analyses === undefined);
  const locked = entries.some(e => !vaults.some(v => v.id === e.project.envelopeId && v.unlocked));
  return <section className="fm-past-analyses" aria-label="Past analyses">
    <div className="fm-source-heading"><div><h2>Past analyses</h2><p>Open a completed result directly. No import, discovery or analysis is rerun.</p></div><button type="button" disabled={busy} onClick={onRefresh}>Refresh past analyses</button></div>
    {locked && <p>Unlock the saved result’s vault to open its configuration. {onUnlock && <button type="button" onClick={onUnlock}>Unlock in Vault settings</button>}</p>}
    {unavailable ? <p>Past-analysis history requires the updated native app. Existing source imports are unchanged.</p> : entries.length === 0 ? <p>No completed analyses are listed yet. Start a new analysis below, or refresh after unlocking your vault.</p> : <>
      <ul className="fm-history-list" aria-label="Completed analyses">{visible.map(({ project, analysis, sourceIndex }) => {
        const unlocked = vaults.some(v => v.id === project.envelopeId && v.unlocked);
        return <li key={JSON.stringify(analysis.identity)}><div><time dateTime={new Date(analysis.completedAt * 1000).toISOString()}>{new Date(analysis.completedAt * 1000).toLocaleString()}</time><span>Saved source {sourceIndex + 1} · {(project.sourceByteLength / 1024).toFixed(1)} KiB · {analysis.identity.jobId.slice(0, 12)} · attempt {analysis.identity.attempt}</span></div><button type="button" disabled={busy || !unlocked} onClick={() => onOpen(project, analysis)}>{unlocked ? 'Open analysis' : 'Unlock vault to open'}</button></li>;
      })}</ul>
      {entries.length > 25 && <div className="fm-source-pagination"><button type="button" disabled={index === 0 || busy} onClick={() => setPage(index - 1)}>Newer analyses</button><span>Analyses {index * 25 + 1}–{Math.min((index + 1) * 25, entries.length)} of {entries.length}</span><button type="button" disabled={(index + 1) * 25 >= entries.length || busy} onClick={() => setPage(index + 1)}>Older analyses</button></div>}
      {projects.some(p => p.analysesTruncated) && <p>The most recent 1,000 completed analyses are shown.</p>}
    </>}
  </section>;
}
