import { useEffect, useRef, useState } from 'react';
import { SourceEvidencePanel, type LoadSourceEvidence } from './SourceEvidencePanel';
import type { IssueAdvice, IssueFinding, IssuesReportView } from './issuesReport';

type Props = Readonly<{ view?: IssuesReportView; onGetAdvice: (findingKey: string) => Promise<IssueAdvice>; onGetSource?: LoadSourceEvidence }>;
const sections = [
  { category: 'migration_blocker', title: 'Blocking automatic migration', intro: 'These findings need a supported mapping or an explicit engineering decision before automatic migration.' },
  { category: 'review', title: 'Decisions to review', intro: 'These findings need review. They do not necessarily mean the existing firewall configuration is wrong.' },
  { category: 'verification', title: 'Checks still needed', intro: 'These are evidence or validation gaps—not confirmed configuration faults.' },
] as const;
export function IssuesReportPanel({ view, onGetAdvice, onGetSource }: Props) {
  const [suggestions, setSuggestions] = useState<ReadonlyMap<string, IssueAdvice>>(new Map());
  const [pending, setPending] = useState<string>();
  const [errorKey, setErrorKey] = useState<string>();
  const lifecycle = useRef({ live: false, busy: false, version: 0 });
  useEffect(() => { lifecycle.current.live = true; return () => { lifecycle.current.live = false; lifecycle.current.version += 1; }; }, []);
  async function suggest(finding: IssueFinding) {
    if (lifecycle.current.busy || !lifecycle.current.live || !finding.aiAvailable) return;
    lifecycle.current.busy = true; const version = lifecycle.current.version;
    setPending(finding.key); setErrorKey(undefined);
    try {
      const result = await onGetAdvice(finding.key);
      if (!lifecycle.current.live || lifecycle.current.version !== version) return;
      if (result.findingKey !== finding.key) throw new Error('Invalid suggestion binding');
      setSuggestions(previous => new Map(previous).set(finding.key, result));
    } catch {
      if (lifecycle.current.live && lifecycle.current.version === version) setErrorKey(finding.key);
    } finally {
      if (lifecycle.current.live && lifecycle.current.version === version) { lifecycle.current.busy = false; setPending(undefined); }
    }
  }
  if (!view) return <section className="fm-issues-report" aria-label="Issues report"><h2>Issues report</h2><p>This saved response does not include the readable report yet. Reload the issues report after the app update; you do not need to rerun analysis.</p></section>;
  const firstCategory = sections.find(section => view.findings.some(finding => finding.category === section.category))?.category;
  return <section className="fm-issues-report" aria-label="Issues report">
    <header><h2>Issues report</h2><p>{view.findings.length} grouped findings across {view.totalAffectedLocations.toLocaleString()} source locations. Start with migration blockers, then review the engineering decisions and validation checks. Missing evidence is not the same as a broken firewall configuration.</p><p>AI guidance uses your configured provider. Only the finding type and counts are sent; your configuration stays local.</p></header>
    {view.findings.length === 0 && <p>No structured migration findings were recorded in this assessment. This is not a certification of target compatibility.</p>}
    {sections.map(section => {
      const findings = view.findings.filter(f => f.category === section.category).sort((a, b) => b.affectedCount - a.affectedCount || a.title.localeCompare(b.title));
      if (!findings.length) return null;
      return <section key={section.category} aria-label={section.title}><details className="fm-report-category" open={section.category === firstCategory}><summary><h3>{section.title} ({findings.length})</h3></summary><p>{section.intro}</p>{findings.map(finding => {
        const advice = suggestions.get(finding.key);
        return <article key={finding.key} className="fm-issue-finding">
          <h4>{finding.title}</h4>
          <p className="fm-issue-affected">Affected: {finding.affectedCount.toLocaleString()} source {finding.affectedCount === 1 ? 'location' : 'locations'}{finding.blocksMigration ? ' · Blocks automatic migration in the selected scope' : ''}</p>
          <dl><dt>What was found</dt><dd>{finding.whatFound}</dd><dt>Why it matters</dt><dd>{finding.whyMatters}</dd><dt>Suggested next step</dt><dd>{finding.nextStep}</dd></dl>
          {finding.examples.length > 0 && (onGetSource ? <SourceEvidencePanel finding={finding} load={onGetSource} /> : <details className="fm-issue-evidence"><summary>Where to look in the source</summary><p>{finding.diagnosticCount.toLocaleString()} recorded diagnostics across {finding.affectedCount.toLocaleString()} source locations; {finding.examples.length} representative evidence positions shown.</p><ul>{finding.examples.map((example, index) => <li key={index}>{example.label}: {example.startLine === example.endLine ? `line ${example.startLine}` : `lines ${example.startLine}–${example.endLine}`}</li>)}</ul></details>)}
          {finding.aiAvailable && <button type="button" disabled={pending !== undefined} onClick={() => void suggest(finding)}>{pending === finding.key ? 'Generating AI suggestion…' : advice ? 'Refresh AI suggestion' : 'Get AI suggestion'}</button>}
          {pending === finding.key && <p role="status">Your configured model is reviewing this finding. Only the finding type and counts are sent—not your configuration.</p>}
          {errorKey === finding.key && <p role="alert">AI guidance could not be generated. Check your AI provider settings or reload this report, then try again. The recorded finding and suggested next step are unchanged.</p>}
          {advice && <section className="fm-issue-ai" aria-label={`AI suggestion for ${finding.title}`}><h5>AI suggestion — not independently verified</h5><p>{advice.recommendation}</p><h6>How to validate</h6><ul>{advice.validation.map((text, i) => <li key={i}>{text}</li>)}</ul>{advice.cautions.length > 0 && <><h6>Important cautions</h6><ul>{advice.cautions.map((text, i) => <li key={i}>{text}</li>)}</ul></>}</section>}
        </article>;
      })}</details></section>;
    })}
    <p className="fm-report-boundary">This is an offline source assessment. Cisco compatibility, identity enforcement and live traffic behavior still require target validation. Recommendations do not change configuration.</p>
  </section>;
}
