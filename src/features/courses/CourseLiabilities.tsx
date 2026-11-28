import { useEffect, useRef, useState } from 'react';
import { courseCall, isActiveJob, money, parseMicros } from './api';
import { Field, type RunCourseAction } from './CoursesWorkspace';
import type { CostEntry, CourseDetail, Usage } from './types';

type Props = { detail: CourseDetail; run: RunCourseAction; busy: boolean };
export function CourseLiabilities(props: Props) {
  return <Liabilities key={`${props.detail.course.id}:${props.detail.course.revision}`} {...props} />;
}
function Liabilities({ detail, run, busy }: Props) {
  const ref = { course_id: detail.course.id, expected_revision: detail.course.revision };
  const alive = useRef(true);
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  const [entries, setEntries] = useState<CostEntry[] | null>(null);
  const [selected, setSelected] = useState<CostEntry | null>(null);
  const [amount, setAmount] = useState('');
  const [input, setInput] = useState('');
  const [output, setOutput] = useState('');
  const [requestId, setRequestId] = useState('');
  const [provenance, setProvenance] = useState('');
  const [ack, setAck] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const blocked = busy || pending || detail.jobs.some(isActiveJob);
  const load = async () => {
    const result = await courseCall('course_costs_get', ref);
    if (alive.current) { setEntries(result); setSelected(null); }
  };
  const perform = async (action: () => Promise<void>) => {
    if (blocked) return;
    setPending(true); setError(null);
    await run(async () => {
      try { await action(); }
      catch (e) { if (alive.current) setError(String(e)); }
      finally { if (alive.current) setPending(false); }
    });
  };
  const choose = (entry: CostEntry) => {
    setSelected(entry); setAmount(''); setInput(''); setOutput('');
    setRequestId(entry.usage.provider_request_id ?? ''); setProvenance(''); setAck(false); setError(null); setStatus(null);
  };
  let verified: { actual_micros: number; usage: Usage } | null = null;
  let validation = 'Enter and verify the actual amount, provider request identity and provenance. Blank usage means unknown, not zero.';
  try {
    const tokens = (value: string) => {
      if (value === '') return null;
      if (!/^\d+$/.test(value) || !Number.isSafeInteger(Number(value))) throw Error('Token counts must be nonnegative safe integers or blank for unknown.');
      return Number(value);
    };
    const actual = parseMicros(amount);
    if (!/^[\x21-\x7e]{1,256}$/.test(requestId)) throw Error('Enter the verified provider request ID (1–256 printable ASCII characters, no spaces).');
    if (selected?.usage.provider_request_id && requestId !== selected.usage.provider_request_id) throw Error('The recorded provider request ID cannot be changed.');
    if (!provenance.trim() || new TextEncoder().encode(provenance).length > 4096 || /[\x00-\x1f\x7f-\x9f]/.test(provenance)) throw Error('Enter nonblank, single-line provenance of at most 4096 bytes.');
    verified = { actual_micros: actual, usage: { input_tokens: tokens(input), output_tokens: tokens(output), provider_request_id: requestId } };
    validation = 'Values entered. Verify them against the provider record, including any zero amount or unknown usage.';
  } catch (e) { if (amount) validation = e instanceof Error ? e.message : String(e); }
  return <section aria-label="Individual charge reconciliation">
    <button disabled={blocked} onClick={() => void perform(load)}>Review individual charges</button>
    {error && <p role="alert">{error} Unknown charges remain blocking until reconciliation succeeds.</p>}
    {status && <p role="status">{status}</p>}
    {entries && <>
      <p>Unknown is not zero. Reconciliation is not retry acknowledgement and does not discard a charge. Verify even an actual amount of zero. Overruns are preserved; a new spending approval is needed before further billable work.</p>
      {detail.jobs.some(isActiveJob) && <p role="status">Stop active jobs before reconciling charges.</p>}
      {!entries.length && <p>No individual charges recorded.</p>}
      <ul>{entries.map(entry => <li key={entry.request_id}>
        <p>Ledger request: {entry.request_id} · State: {entry.state} · Task: {entry.task_key} · Attempt: {entry.attempt} · Revision: {entry.revision}</p>
        <p>Provider request ID: {entry.usage.provider_request_id ?? 'Unknown'}</p>
        <p>Actual: {money(entry.actual_micros, entry.currency)}</p>
        <p>Input tokens: {entry.usage.input_tokens ?? 'Unknown'} · Output tokens: {entry.usage.output_tokens ?? 'Unknown'}</p>
        {entry.state === 'unknown' && <button disabled={blocked} onClick={() => choose(entry)}>Verify charge {entry.request_id}</button>}
      </li>)}</ul>
      {selected && <form onSubmit={event => {
        event.preventDefault();
        if (blocked || !ack || !verified || selected.state !== 'unknown') return;
        const payload = { ...ref, expected: selected, ...verified, acknowledge_verified_charge: ack, provenance };
        void perform(async () => {
          const settled = await courseCall('course_cost_reconcile', payload);
          if (!alive.current) return;
          setSelected(null); setEntries(null);
          setStatus(`Verified charge reconciled: ${money(settled.actual_micros, settled.currency)}. Overruns remain recorded; obtain a new spending approval before further billable work.`);
          await load();
        });
      }}><fieldset disabled={blocked}><legend>Verify unknown charge {selected.request_id}</legend>
        <Field label={`Verified actual amount (${selected.currency})`}><input inputMode="decimal" value={amount} onChange={e => { setAmount(e.target.value); setAck(false); }} /></Field>
        <Field label="Verified input tokens (blank means unknown)"><input inputMode="numeric" value={input} onChange={e => { setInput(e.target.value); setAck(false); }} /></Field>
        <Field label="Verified output tokens (blank means unknown)"><input inputMode="numeric" value={output} onChange={e => { setOutput(e.target.value); setAck(false); }} /></Field>
        <Field label="Verified provider request ID"><input value={requestId} readOnly={!!selected.usage.provider_request_id} onChange={e => { setRequestId(e.target.value); setAck(false); }} /></Field>
        <Field label="Verification provenance"><input value={provenance} onChange={e => { setProvenance(e.target.value); setAck(false); }} /></Field>
        <p>Record the billing source and verification date, not secrets, credentials or private tokens.</p>
        <p role="status">{validation}</p>
        <label className="courses-check"><input type="checkbox" checked={ack} onChange={e => setAck(e.target.checked)} />I verified the actual charge (including zero), usage or explicitly unknown usage, provider request ID and provenance against the provider record.</label>
        <button type="submit" disabled={!ack || !verified}>Reconcile verified charge</button>
      </fieldset></form>}
    </>}
  </section>;
}
