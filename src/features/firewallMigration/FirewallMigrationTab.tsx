import { useEffect, useRef, useState } from 'react';
import { isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useVault } from '../../state/vaultStore';
import { MigrationReviewWorkspace } from './MigrationReviewWorkspace';
import { SourceConfigurationTable } from './SourceConfigurationTable';
import { PastAnalysesPanel } from './PastAnalysesPanel';
import { IssuesReportPanel } from './IssuesReportPanel';
import './FirewallMigrationTab.css';

const STEPS = ['File', 'Context', 'Scope', 'Review'] as const;
const FEATURE_NAMES: Record<MigrationFeature, string> = {
  network_objects: 'Network objects and groups', service_objects: 'Services and groups',
  interfaces_zones: 'Interfaces and zones', static_routes: 'Static routes',
  access_policies: 'Access policies', nat: 'NAT', identity: 'Identity', inspection: 'Inspection',
};
const sourceSize = (bytes: number) => bytes < 1024 ? `${bytes} bytes` : bytes < 1024 * 1024 ? `${(bytes / 1024).toFixed(1)} KB` : `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
import type { MigrationFeature } from './AssessmentReviewPanel';
import type { SourceQuestionProposal } from './SourceQuestionsPanel';
import { FEATURES, migrationNative as native, migrationErrorMessage, migrationFailureReason, isMigrationLocked, MigrationNativeError, sameBinding, sameIdentity } from './native';
import type { AssessmentView, Capabilities, DiscoveryView, ImportReceipt, JobIdentity, JobStatus, SavedAnalysis, SavedProject, SourceContext, Vault } from './native';

export type FirewallMigrationTabProps = Readonly<{
  onOpenVaultSettings?: () => void;
  onIdentityChange?: (value: Readonly<{ projectId: string; snapshotId: string; job?: JobIdentity }>) => void;
}>;

export function FirewallMigrationTab({ onOpenVaultSettings, onIdentityChange }: FirewallMigrationTabProps) {
  const [step, setStep] = useState(0);
  const [reviewPanel, setReviewPanel] = useState<'configuration' | 'issues'>('configuration');
  const scrollRegion = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!scrollRegion.current) return;
    scrollRegion.current.scrollTop = 0;
    scrollRegion.current.focus({ preventScroll: true });
  }, [step, reviewPanel]);
  const [capabilities, setCapabilities] = useState<Capabilities>();
  const [vaults, setVaults] = useState<readonly Vault[]>([]);
  const [projects, setProjects] = useState<readonly SavedProject[]>([]);
  const [vaultId, setVaultId] = useState('');
  const [source, setSource] = useState<ImportReceipt>();
  const [job, setJob] = useState<JobIdentity>();
  const [status, setStatus] = useState<JobStatus & { reviewState?: 'loading' | 'error' }>();
  const [discovery, setDiscovery] = useState<DiscoveryView>();
  const [assessment, setAssessment] = useState<AssessmentView>();
  const [reviewStale, setReviewStale] = useState(false);
  const reviewInvalidated = useRef(false);
  const reviewRequested = useRef(false);
  const [contextChoice, setContextChoice] = useState('');
  const [vdom, setVdom] = useState('');
  const [bindUnwrapped, setBindUnwrapped] = useState(false);
  const [selected, setSelected] = useState<readonly MigrationFeature[]>([...FEATURES]);
  const [answers, setAnswers] = useState<ReadonlyMap<string, SourceQuestionProposal>>(new Map());
  const [scope, setScope] = useState<readonly MigrationFeature[]>();
  const [locked, setLocked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [refresh, setRefresh] = useState(0);
  const live = useRef(false), epoch = useRef(0), action = useRef(false);
  const statusRead = useRef<{ identity: JobIdentity; epoch: number; promise: Promise<JobStatus> } | undefined>(undefined);
  const ready = capabilities?.supported === true;
  const unlocked = vaults.some(v => v.id === vaultId && v.unlocked) && !locked;
  const active = !!job && (!status || status.state === 'running' || status.state === 'publishing');
  const clearDrafts = () => { setAnswers(new Map()); setScope(undefined); };
  const clearViews = () => { reviewRequested.current = false; reviewInvalidated.current = false; setReviewStale(false); setDiscovery(undefined); setAssessment(undefined); setContextChoice(''); setVdom(''); setBindUnwrapped(false); clearDrafts(); };
  const editInitialChoices = () => {
    clearDrafts();
    if (assessment) { reviewInvalidated.current = true; setReviewStale(true); }
  };
  const lockViews = () => { epoch.current += 1; setLocked(true); setStep(0); setStatus(previous => previous && { ...previous, reviewState: undefined }); clearViews(); };
  const resetSource = () => {
    epoch.current += 1; setStep(0); setReviewPanel('configuration'); setSource(undefined); setJob(undefined); setStatus(undefined); clearViews(); setSelected([...FEATURES]); setLocked(false); setError('');
  };
  const fail = (e: unknown) => {
    if (isMigrationLocked(e)) lockViews();
    const safeCode = capabilities?.sourceRows && e instanceof MigrationNativeError && /^FW_MIGRATION_[A-Z_]+$/.test(e.code) ? ` (${e.code})` : '';
    setError(migrationErrorMessage(e) + safeCode);
  };
  async function loadLists() {
    const current = epoch.current;
    const [nextVaults, nextProjects] = await Promise.all([native.vaults(), native.listProjects()]);
    if (!live.current || current !== epoch.current) return;
    setVaults(nextVaults); setProjects(nextProjects);
    if (vaultId && !nextVaults.some(v => v.id === vaultId && v.unlocked)) lockViews();
    else setLocked(false);
  }
  useEffect(() => {
    live.current = true;
    let disposed = false;
    void (async () => {
      if (!globalThis.crypto?.subtle || typeof globalThis.crypto.getRandomValues !== 'function') {
        setError('Secure source assessment requires WebCrypto.'); return;
      }
      try {
        const c = await native.capabilities(); if (disposed) return; setCapabilities(c);
        if (c.supported) await loadLists();
      } catch (e) { if (!disposed) fail(e); }
    })();
    return () => { disposed = true; live.current = false; epoch.current += 1; };
    // Mount only: no source restore or analysis is started here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const lockSelected = () => {
      if (disposed || !live.current) return;
      lockViews(); setError('Vault locked. Unlock it in Vault settings, then refresh.');
    };
    const unsubscribe = useVault.subscribe((next, previous) => {
      if (next.unlockedIds !== previous.unlockedIds && !disposed && live.current) setVaults(values => values.map(v => ({ ...v, unlocked: next.unlockedIds.has(v.id) })));
      if (vaultId && previous.unlockedIds.has(vaultId) && !next.unlockedIds.has(vaultId)) lockSelected();
    });
    // Reuse the native ID-only notification even when Vault settings is not mounted.
    if (vaultId && isTauri()) void listen<string[]>('vault://auto-locked', event => {
      if (Array.isArray(event.payload) && event.payload.includes(vaultId)) lockSelected();
    }).then(fn => { if (disposed) fn(); else unlisten = fn; }).catch(() => {
      if (!disposed && live.current) {
        lockViews(); setError('Vault lock notifications are unavailable. Refresh vault status before continuing.');
      }
    });
    return () => { disposed = true; unsubscribe(); unlisten?.(); };
    // Subscription only invalidates memory; unlock never triggers source reads.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [vaultId]);

  useEffect(() => {
    if (!job) return;
    let disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const current = epoch.current;
    const valid = () => !disposed && live.current && current === epoch.current;
    const readStatus = async (): Promise<JobStatus | undefined> => {
      if (!valid()) return;
      const pending = statusRead.current;
      if (pending) {
        const matches = pending.epoch === current && sameIdentity(pending.identity, job);
        try {
          const result = await pending.promise;
          if (matches) return result;
        } catch (e) { if (matches) throw e; }
        // A different source/lock epoch waits for the old call to settle, but
        // must make a fresh authorized read rather than reuse its result.
        return readStatus();
      }
      const flight = { identity: job, epoch: current, promise: native.status(job) };
      statusRead.current = flight;
      try { return await flight.promise; }
      finally { if (statusRead.current === flight) statusRead.current = undefined; }
    };
    const poll = async () => {
      let readingReview = false;
      try {
        const next = await readStatus(); if (!valid() || !next) return;
        if (!sameIdentity(next.identity, job)) throw new MigrationNativeError();
        setStatus(next);
        if (!next.vaultUnlocked) { lockViews(); setError('Vault locked. Unlock it in Vault settings, then refresh.'); return; }
        if (next.state === 'running' || next.state === 'publishing') { timer = setTimeout(() => void poll(), 1000); return; }
        if (next.state === 'finished' && next.resultAvailable && capabilities?.sourceRows) void loadLists().catch(e => { if (valid()) fail(e); });
        if (next.state === 'finished' && next.resultAvailable && (capabilities?.sourceRows !== true || reviewRequested.current)) {
          readingReview = true; setStatus({ ...next, reviewState: 'loading' });
          const result = await native.review(job); if (!valid()) return;
          if (result.kind === 'discovery') { setDiscovery(result.view); if (step === 3) setStep(1); }
          else {
            if (result.view.questionsView.binding.sourceSha256 !== source?.sourceSha256) throw new MigrationNativeError();
            if (!reviewInvalidated.current) {
              if (!assessment || !sameBinding(assessment.questionsView.binding, result.view.questionsView.binding)) {
                setSelected(FEATURES.filter(f => result.view.assessmentView.selected.includes(f)));
                clearDrafts();
              }
              setAssessment(result.view); setStep(3);
            }
          }
          setStatus(next);
        }
      } catch (e) {
        if (valid()) {
          if (readingReview) setStatus(previous => previous && { ...previous, reviewState: 'error' });
          fail(e);
        }
      }
    };
    void poll();
    return () => { disposed = true; if (timer !== undefined) clearTimeout(timer); };
    // A new identity/source epoch or explicit refresh invalidates every pending completion.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [job, refresh]);

  async function perform(work: () => Promise<void>) {
    if (action.current) return;
    action.current = true; setBusy(true); setError('');
    const current = epoch.current;
    try { await work(); } catch (e) { if (live.current && current === epoch.current) fail(e); }
    finally { action.current = false; if (live.current) setBusy(false); }
  }
  function acceptJob(next: JobIdentity, loadReview = capabilities?.sourceRows !== true) {
    reviewRequested.current = loadReview; setReviewPanel('configuration');
    epoch.current += 1; reviewInvalidated.current = false; setReviewStale(false); setJob(next); setStatus(undefined); setAssessment(undefined); clearDrafts();
    if (source) onIdentityChange?.({ projectId: source.projectId, snapshotId: source.snapshotId, job: next });
  }
  async function chooseImport() {
    const current = epoch.current;
    const result = await native.chooseImport(vaultId);
    if (!live.current || current !== epoch.current || result.dismissed) return;
    resetSource(); setSource({ projectId: result.projectId, snapshotId: result.snapshotId, sourceSha256: result.sourceSha256, sourceByteLength: result.sourceByteLength });
    onIdentityChange?.({ projectId: result.projectId, snapshotId: result.snapshotId });
  }
  async function start(kind: 'discover' | 'analyze') {
    if (!source || !unlocked) return;
    const current = epoch.current;
    const next = await native.start({ projectId: source.projectId, snapshotId: source.snapshotId, kind,
      ...(kind === 'analyze' && chosenContext ? { context: chosenContext, selected,
        ...(discovery?.requiresContextBinding ? { bindUnwrapped: true } : {}) } : {}) });
    if (live.current && current === epoch.current) { acceptJob(next, kind === 'discover' || capabilities?.sourceRows !== true); if (kind === 'analyze') setStep(3); }
  }
  const chosenContext: SourceContext | undefined = discovery?.requiresContextBinding
    ? contextChoice === 'global' ? { kind: 'global', vdom: null } : contextChoice === 'vdom' && vdom.trim() ? { kind: 'vdom', vdom: vdom.trim() } : undefined
    : contextChoice === 'global' && discovery?.contexts.some(c => c.kind === 'global') ? { kind: 'global', vdom: null }
      : discovery?.contexts.some(c => c.kind === 'vdom' && `vdom:${c.vdom}` === contextChoice) ? { kind: 'vdom', vdom: contextChoice.slice(5) } : undefined;
  const canAnalyze = !!source && unlocked && !!chosenContext && (!discovery?.requiresContextBinding || bindUnwrapped) && selected.length > 0 && !busy && !active;
  async function reassess(withAnswers: boolean) {
    if (!job || !assessment || reviewInvalidated.current || !unlocked || active) return;
    const current = epoch.current;
    const next = await native.reassess({ identity: job, baselineBinding: assessment.questionsView.binding,
      ...(withAnswers ? { answerProposals: [...answers.values()] } : { selected: scope }) });
    if (live.current && current === epoch.current) acceptJob(next);
  }
  function showIssuesReport(forceReload = false) {
    setReviewPanel('issues');
    if ((forceReload || !assessment?.issuesView) && status?.reviewState !== 'loading') {
      reviewRequested.current = true; setError(''); setRefresh(n => n + 1);
    }
  }
  async function getSourceEvidence(findingKey: string, exampleIndex: number, offsetLine: number) {
    if (!job || !assessment?.issuesView || !unlocked || reviewInvalidated.current) throw new MigrationNativeError();
    const current = epoch.current;
    const result = await native.sourceExcerpt({ identity: job, binding: assessment.issuesView.binding, findingKey, exampleIndex, offsetLine });
    if (!live.current || current !== epoch.current || reviewInvalidated.current) throw new MigrationNativeError();
    return result;
  }
  async function getIssueAdvice(findingKey: string) {
    if (!job || !assessment?.issuesView || !unlocked || reviewInvalidated.current) throw new MigrationNativeError();
    const current = epoch.current;
    const result = await native.recommendIssues({ identity: job, binding: assessment.issuesView.binding, findingKey });
    if (!live.current || current !== epoch.current || reviewInvalidated.current) throw new MigrationNativeError();
    return result;
  }
  function openPastAnalysis(project: SavedProject, analysis: SavedAnalysis) {
    if (!vaults.some(v => v.id === project.envelopeId && v.unlocked)) { fail(new MigrationNativeError('FW_MIGRATION_LOCKED')); return; }
    resetSource();
    setVaultId(project.envelopeId);
    setSource({ projectId: project.projectId, snapshotId: project.snapshotId, sourceSha256: project.sourceSha256, sourceByteLength: project.sourceByteLength });
    setJob(analysis.identity); setRefresh(n => n + 1); setStep(3);
    onIdentityChange?.({ projectId: project.projectId, snapshotId: project.snapshotId, job: analysis.identity });
  }
  function proposeAnswer(p: SourceQuestionProposal) {
    if (!assessment || reviewInvalidated.current || scope || !sameBinding(p, assessment.questionsView.binding)) return;
    setAnswers(previous => { const next = new Map(previous); if (p.choice === null) next.delete(p.questionId); else next.set(p.questionId, { ...p }); return next; });
  }

  const contextReady = !!chosenContext && (!discovery?.requiresContextBinding || bindUnwrapped);
  const jobFailed = status?.state === 'failed' || status?.state === 'interrupted';
  return <section className="fm-assessment fm-wizard" aria-label="Firewall migration">
    <header className="fm-wizard-header"><div><span className="fm-wizard-eyebrow">Firewall migration</span><h1>Source assessment</h1></div><div className="fm-history-actions"><button type="button" onClick={() => { setStep(0); if (scrollRegion.current) scrollRegion.current.scrollTop = 0; }}>Past analyses</button><span className="fm-wizard-readonly">Read-only · No target changes</span></div></header>
    <div className="fm-wizard-layout">
    <nav className="fm-wizard-progress" aria-label="Migration steps"><ol>{STEPS.map((name, index) => <li key={name}><button type="button" aria-current={step === index ? 'step' : undefined} disabled={index !== step && (index === 1 ? !source || !unlocked : index === 2 ? !contextReady || !unlocked : index === 3 ? !assessment || reviewStale || !unlocked : false)} onClick={() => setStep(index)}><span>{index + 1}</span>{name}</button></li>)}</ol></nav>
    <div className="fm-wizard-main"><div ref={scrollRegion} className="fm-wizard-scroll" data-testid="migration-wizard-scroll" role="region" aria-label="Migration step content" tabIndex={0}>
    <div className="fm-wizard-step-heading"><span aria-live="polite" aria-atomic="true">Step {step + 1} of 4: {STEPS[step]}</span><h2>{['Choose a source file', 'Choose the source context', 'Set the assessment scope', 'Review the source assessment'][step]}</h2></div>
    {error && <p role="alert">{error}</p>}
    {reviewStale && <p role="status">Previous assessment is out of date for these choices. Run analysis explicitly from Scope to create a new review. The saved result is unchanged.</p>}
    {capabilities && !ready && <p>Source assessment is not supported on this platform.</p>}
    {ready && <>
      <div hidden={step !== 0}>
      <PastAnalysesPanel projects={projects} vaults={vaults} busy={busy} onOpen={openPastAnalysis} onRefresh={() => void perform(loadLists)} onUnlock={onOpenVaultSettings} />
      <h2>New analysis</h2>
      <p>Import a local FortiGate configuration to assess its source features. Choose encrypted storage first.</p>
      <label>Vault <select aria-label="Vault" value={vaultId} disabled={busy} onChange={e => { resetSource(); setVaultId(e.currentTarget.value); }}>
        <option value="">Choose a vault…</option>{vaults.map(v => <option key={v.id} value={v.id}>{v.name}{v.unlocked ? '' : ' (locked)'}</option>)}
      </select></label>
      {onOpenVaultSettings && <button type="button" onClick={onOpenVaultSettings}>Open Vault settings</button>}
      <button type="button" disabled={busy} onClick={() => void perform(loadLists)}>Refresh vaults and saved projects</button>
      <p>Unlock or create a vault in existing Vault settings. No passphrase or vault key is held by this tab.</p>
      <div className="fm-wizard-document"><span className="fm-wizard-eyebrow">Local configuration</span><h3>{source ? 'Source imported' : 'Select your source export'}</h3><p>The native OS chooser imports locally. Source contents and paths never enter this view.</p><button type="button" disabled={!unlocked || busy || active} onClick={() => void perform(chooseImport)}>Choose source file</button>{source && <p>Imported source: {sourceSize(source.sourceByteLength)}. Source completeness unverified.</p>}</div>
      <h3>Reuse a saved source for a new analysis</h3>
      <label>Saved source project <select aria-label="Saved source project" value={source && projects.some(p => p.projectId === source.projectId && p.snapshotId === source.snapshotId) ? `${source.projectId}/${source.snapshotId}` : ''} disabled={busy} onChange={e => {
        const p = projects.find(p => `${p.projectId}/${p.snapshotId}` === e.currentTarget.value);
        resetSource(); if (!p) return;
        setVaultId(p.envelopeId); setSource({ projectId: p.projectId, snapshotId: p.snapshotId, sourceSha256: p.sourceSha256, sourceByteLength: p.sourceByteLength });
        if (p.lastJob) setJob(p.lastJob);
        onIdentityChange?.({ projectId: p.projectId, snapshotId: p.snapshotId, ...(p.lastJob ? { job: p.lastJob } : {}) });
      }}><option value="">Choose a saved project…</option>{projects.map((p, index) => <option key={`${p.projectId}/${p.snapshotId}`} value={`${p.projectId}/${p.snapshotId}`}>Saved source {index + 1} · {sourceSize(p.sourceByteLength)}</option>)}</select></label>
      {capabilities?.sourceRows && job && status?.state === 'finished' && status.resultAvailable && <button type="button" disabled={!unlocked || busy} onClick={() => setStep(3)}>Open saved configuration review</button>}
      {source && <details><summary>Source identifiers</summary><p>Project: {source.projectId} / Snapshot: {source.snapshotId}</p><p>{source.sourceByteLength} bytes</p></details>}
      </div>
      <div hidden={step !== 1}>
      <p>Discover the contexts present in this source, then choose one explicitly. Nothing is inferred from the filename.</p>
      {source && <button type="button" disabled={!unlocked || busy || active} onClick={() => void perform(() => start('discover'))}>Discover source contexts</button>}
      </div>
      {job && <>
        <details className="fm-run-details" open={!(capabilities?.sourceRows && step === 3 && status?.state === 'finished')}><summary>Run details</summary>
        <p>Job state: {status?.state ?? 'checking'}</p>
        {active && status?.cancellationRequested && <p>Cancellation requested; awaiting native terminal status.</p>}
        <button type="button" className="fm-wizard-job-refresh" disabled={busy || status?.reviewState === 'loading'} onClick={() => { setError(''); setRefresh(n => n + 1); }}>Refresh job status</button>
        {active && status?.owned && <button type="button" disabled={busy || status.cancellationRequested} onClick={() => void perform(async () => {
          const current = epoch.current, result = await native.cancel(job);
          if (live.current && current === epoch.current && sameIdentity(result.identity, job)) setStatus(previous => previous && { ...previous, cancellationRequested: result.cancellationRequested });
        })}>Request cancellation</button>}
        </details>
        {status?.reviewState === 'loading' && <p role="status">{capabilities?.sourceRows ? 'Preparing the readable report from your saved assessment…' : 'Loading the finished job review. This can take a while; no new analysis is being started.'}</p>}
        {status?.reviewState === 'error' && <div><p>{capabilities?.sourceRows ? 'Unable to load the saved report. The analysis has not been restarted.' : 'Unable to load the finished job review. The analysis has not been restarted.'}</p><button type="button" disabled={busy || !unlocked} onClick={() => { setError(''); setRefresh(n => n + 1); }}>Retry loading review</button></div>}
      </>}
      {discovery && unlocked && <section aria-label="Source discovery" hidden={step !== 1}>
        <details><summary>Source metadata and limitations</summary><p>Observed compact configuration token: {discovery.sourceMetadata.compactVersionToken ?? 'unknown'}. Not a full OS release or user-profile proof.</p>
        <p>Completeness: unknown. All context choices are explicit; no root or filename-derived default.</p></details>
        <label>Source context <select aria-label="Source context" value={contextChoice} disabled={busy || active} onChange={e => { editInitialChoices(); setContextChoice(e.currentTarget.value); setBindUnwrapped(false); setVdom(''); }}>
          <option value="">Choose source context…</option>
          {discovery.requiresContextBinding ? <><option value="global">Global</option><option value="vdom">VDOM (enter actual name)</option></> : discovery.contexts.map(c => <option key={c.kind === 'global' ? 'global' : `vdom:${c.vdom}`} value={c.kind === 'global' ? 'global' : `vdom:${c.vdom}`}>{c.kind === 'global' ? 'Global' : `VDOM: ${c.vdom}`}</option>)}
        </select></label>
        {discovery.requiresContextBinding && <>
          {contextChoice === 'vdom' && <label>Actual VDOM name <input aria-label="Actual VDOM name" value={vdom} disabled={busy || active} onChange={e => { editInitialChoices(); setVdom(e.currentTarget.value); setBindUnwrapped(false); }} /></label>}
          <label><input type="checkbox" checked={bindUnwrapped} disabled={!chosenContext || busy || active} onChange={e => { editInitialChoices(); setBindUnwrapped(e.currentTarget.checked); }} />Bind this unwrapped source to my chosen context</label>
        </>}
      </section>}
      <section hidden={step !== 2} aria-label="Assessment scope">
        <fieldset disabled={busy || active}><legend>Source features · {selected.length} of 8 selected</legend>
          {FEATURES.map(f => <label key={f}><input type="checkbox" checked={selected.includes(f)} onChange={e => { const checked = e.currentTarget.checked; editInitialChoices(); setSelected(old => FEATURES.filter(key => key === f ? checked : old.includes(key))); }} />{FEATURE_NAMES[f]}</label>)}
        </fieldset>
        <p>Dependencies are never automatically selected. At least one category is needed for analysis. Selection is not support certification.</p>
      </section>
      {capabilities?.sourceRows && job && source && unlocked && step === 3 && !reviewStale && status?.state === 'finished' && status.resultAvailable && <>
        <div className="fm-review-views" role="group" aria-label="Review views"><button type="button" aria-pressed={reviewPanel === 'configuration'} onClick={() => setReviewPanel('configuration')}>Configuration tables</button><button type="button" aria-pressed={reviewPanel === 'issues'} onClick={() => showIssuesReport()}>Issues report</button>{reviewPanel === 'issues' && assessment && <button type="button" disabled={status.reviewState === 'loading'} onClick={() => showIssuesReport(true)}>Reload report</button>}</div>
        <div hidden={reviewPanel !== 'configuration'}><SourceConfigurationTable key={JSON.stringify([job.projectId, job.jobId, job.attempt, job.generation])} identity={job} sourceSha256={source.sourceSha256} expectedBinding={assessment?.questionsView.binding} load={native.sourceRows} /></div>
      </>}
      {capabilities?.sourceRows && step === 3 && unlocked && status?.state === 'finished' && status.resultAvailable && !assessment && <section aria-label="Detailed assessment loading"><p>Read a clear issues report from this saved assessment. This does not rerun analysis or change configuration.</p><button type="button" disabled={status.reviewState === 'loading'} onClick={() => showIssuesReport()}>Load issues report</button></section>}
      {assessment && unlocked && <div hidden={step !== 3 || reviewStale || (!!capabilities?.sourceRows && reviewPanel !== 'issues')} className="fm-wizard-review">
        {capabilities?.sourceRows ? <IssuesReportPanel key={JSON.stringify([job, assessment.questionsView.binding])} view={assessment.issuesView} onGetAdvice={getIssueAdvice} onGetSource={getSourceEvidence} /> : <>
        <details open={capabilities?.sourceRows ? undefined : true} className="fm-source-issues"><summary>Issues to resolve ({assessment.questionsView.questions.length}) and assessment details</summary>
        <p>Context: {chosenContext ? chosenContext.kind === 'global' ? 'Global' : `VDOM: ${chosenContext.vdom}` : 'Saved context'}</p>
        <div onChangeCapture={e => { if (e.target instanceof HTMLInputElement && e.target.type === 'checkbox') clearDrafts(); }} onClickCapture={e => { if (e.target instanceof Element && e.target.closest('button')) setScope(undefined); }}>
          <MigrationReviewWorkspace {...assessment} onProposeAnswer={proposeAnswer} onProposeScope={p => {
            if (reviewInvalidated.current || !sameBinding(p.binding, assessment.questionsView.binding)) return;
            setAnswers(new Map()); setScope([...p.selected]);
          }} />
        </div>
        <p>App proposals are memory-only. Only the explicit buttons below request a new native assessment job.</p>
        <button type="button" disabled={busy || active || answers.size === 0 || scope !== undefined} onClick={() => void perform(() => reassess(true))}>Reassess with draft answers</button>
        <button type="button" disabled={busy || active || !scope?.length} onClick={() => void perform(() => reassess(false))}>Run reassessment</button>
        </details>
        </>}
      </div>}
      {jobFailed && status && unlocked && <section role="alert">
        <h3>{status.state === 'interrupted' ? 'Assessment interrupted' : 'Assessment failed'}</h3>
        <p>{migrationFailureReason(status)}</p>
        <p>Review the source context, then go back to Scope to review your selections before explicitly starting another analysis. Navigation does not start a job.</p>
        <button type="button" onClick={() => setStep(1)}>Review source context</button>
        {contextReady && <button type="button" onClick={() => setStep(2)}>Back to Scope</button>}
        {status.diagnosticCode && status.diagnosticStage && <details><summary>Technical details</summary><p>Code: {status.diagnosticCode} · Stage: {status.diagnosticStage}</p></details>}
      </section>}
      {step === 3 && !assessment && !jobFailed && !status?.reviewState && !(capabilities?.sourceRows && status?.state === 'finished' && status.resultAvailable) && <p>{active ? 'Assessment in progress. Review will appear when the native job finishes.'
        : !job ? 'No assessment is available. Choose a source context and scope to begin.'
          : status?.state === 'finished' && !status.resultAvailable ? 'The finished job has no review result available. Refresh job status to check again.'
            : discovery ? 'Source discovery is available. Choose a source context and scope to begin.'
              : 'This job has no assessment to display. Review the job status before explicitly starting another analysis.'}</p>}
    </>}
    {!(capabilities?.sourceRows && step === 3) && <details className="fm-wizard-limitations"><summary>Assessment limitations</summary><p>Partial coverage; completeness and source authenticity unverified. No target writes, approval, deployment or traffic-equivalence claim.</p></details>}
    </div>
    <footer className="fm-wizard-footer" data-testid="migration-wizard-footer"><button type="button" disabled={step === 0} onClick={() => setStep(step === 3 && !discovery ? 0 : step - 1)}>Back</button><span>{STEPS[step]}</span>
      {step === 0 && <button type="button" className="fm-wizard-primary" disabled={!ready || !source || !unlocked || busy} onClick={() => setStep(1)}>Continue to Context</button>}
      {step === 1 && <button type="button" className="fm-wizard-primary" disabled={!contextReady || !unlocked || busy || active} onClick={() => setStep(2)}>Continue to Scope</button>}
      {step === 2 && <button type="button" className="fm-wizard-primary" disabled={!canAnalyze} onClick={() => void perform(async () => { await start('analyze'); })}>Analyze selected source categories</button>}
      {step !== 3 && assessment && !reviewStale && unlocked && <button type="button" onClick={() => setStep(3)}>Open saved review</button>}
    </footer></div></div>
  </section>;
}
