import { useEffect, useRef, useState } from 'react';
import { equalSourceBinding, SOURCE_TABLES, type SourceCategory, type SourceRowsPage, type SourceRowsQuery } from './sourceRows';
import type { SourceQuestionBinding } from './SourceQuestionsPanel';
import type { JobIdentity } from './native';

type Props = Readonly<{ identity: JobIdentity; sourceSha256: string; expectedBinding?: SourceQuestionBinding; load: (request: SourceRowsQuery) => Promise<SourceRowsPage> }>;
export function SourceConfigurationTable(props: Props) {
  const [category, setCategory] = useState<SourceCategory>('policies');
  const [query, setQuery] = useState('');
  const [search, setSearch] = useState('');
  const [offset, setOffset] = useState(0);
  const [page, setPage] = useState<(SourceRowsPage & { requestKey: string })>();
  const [state, setState] = useState<'loading' | 'ready' | 'error'>('loading');
  const [retry, setRetry] = useState(0);
  const binding = useRef<SourceQuestionBinding | null>(null);
  const loader = useRef(props.load); loader.current = props.load;
  const expected = props.expectedBinding;
  const requestKey = JSON.stringify([props.identity.projectId, props.identity.jobId, props.identity.attempt, props.identity.generation, props.sourceSha256, category, offset, search]);
  const currentPage = page?.requestKey === requestKey;
  const validBinding = !page || (page.binding.sourceSha256 === props.sourceSha256 && (!expected || equalSourceBinding(expected, page.binding)));
  useEffect(() => { const timer = setTimeout(() => { setSearch(query); setOffset(0); }, 300); return () => clearTimeout(timer); }, [query]);
  useEffect(() => {
    let disposed = false;
    setState('loading'); setPage(undefined);
    const request: SourceRowsQuery = { identity: props.identity, binding: binding.current, category, offset, limit: 25, query: search };
    void loader.current(request).then(next => {
      if (disposed) return;
      if (next.binding.sourceSha256 !== props.sourceSha256 || (expected && !equalSourceBinding(expected, next.binding)) || (binding.current && !equalSourceBinding(binding.current, next.binding))) { setState('error'); return; }
      binding.current = next.binding; setPage({ ...next, requestKey }); setState('ready');
    }).catch(() => { if (!disposed) setState('error'); });
    return () => { disposed = true; };
    // The parent keys this component by exact job identity; callbacks need not restart a read.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [props.identity.projectId, props.identity.jobId, props.identity.attempt, props.identity.generation, props.sourceSha256, category, offset, search, retry, expected?.sourceSha256, expected?.contextKey, expected?.assessmentDigest]);
  const table = SOURCE_TABLES[category];
  const categories = Object.keys(SOURCE_TABLES) as SourceCategory[];
  const chooseCategory = (key: SourceCategory) => { setCategory(key); setOffset(0); setQuery(''); setSearch(''); };
  return <section className="fm-source-tables" aria-label="Source configuration review">
    <div className="fm-source-heading"><div><h2>Configuration review</h2><p>FortiGate source declarations. Read only; not translated or validated for Cisco.</p></div><div className="fm-source-target"><span>Cisco configuration</span><strong>Not generated</strong></div></div>
    <div className="fm-source-tabs" role="tablist" aria-label="Configuration categories">{categories.map((key, index) => <button type="button" role="tab" key={key} tabIndex={key === category ? 0 : -1} aria-selected={key === category} aria-controls="fm-source-table-panel" id={`fm-source-tab-${key}`} onClick={() => chooseCategory(key)} onKeyDown={event => {
      const next = event.key === 'ArrowRight' ? (index + 1) % categories.length : event.key === 'ArrowLeft' ? (index + categories.length - 1) % categories.length : event.key === 'Home' ? 0 : event.key === 'End' ? categories.length - 1 : -1;
      if (next < 0) return;
      event.preventDefault(); chooseCategory(categories[next]);
      (event.currentTarget.parentElement?.children[next] as HTMLButtonElement | undefined)?.focus();
    }}>{SOURCE_TABLES[key].label}</button>)}</div>
    <div id="fm-source-table-panel" role="tabpanel" aria-labelledby={`fm-source-tab-${category}`}>
      <div className="fm-source-tools"><label>Search table fields<input type="search" value={query} maxLength={160} onChange={e => setQuery(e.currentTarget.value)} placeholder="Policy, object, address or service…" /></label>{state === 'ready' && page && currentPage && validBinding && <span>{page.matched.toLocaleString()} matching / {page.total.toLocaleString()} declarations</span>}</div>
      {(state === 'loading' || (state === 'ready' && !currentPage)) && <p role="status">Loading source {table.label.toLowerCase()}…</p>}
      {(state === 'error' || !validBinding) && <div role="alert"><p>Source rows could not be loaded or no longer match this assessment. No configuration was changed.</p><button type="button" onClick={() => setRetry(n => n + 1)}>Retry source rows</button></div>}
      {state === 'ready' && page && currentPage && validBinding && <>
        {page.scope === 'not_selected' ? <p>This category was not selected in this assessment. Change Scope and explicitly reassess to include it.</p> : <>
          {category === 'nat' && <p className="fm-source-note">VIP definitions, policy SNAT and central SNAT are separate source declaration types—not verified effective or ordered Cisco NAT rules.</p>}
          <div className="fm-source-table-scroll" tabIndex={0} role="region" aria-label={`${table.label} table scroll area`}><table aria-label={table.aria}><thead><tr><th scope="col">Order</th><th scope="col">Declaration</th>{Object.entries(table.columns).map(([key, label]) => <th scope="col" key={key}>{label}</th>)}</tr></thead><tbody>{page.rows.map(row => <tr key={row.id}><td>{row.order ?? '—'}</td><td>{row.type.split('-').join(' ')}</td>{Object.keys(table.columns).map(key => <td key={key}><span>{row.cells[key]}</span>{row.limitedFields.includes(key) && <small>Shortened for display; source unchanged</small>}</td>)}</tr>)}</tbody></table></div>
          {page.matched === 0 && <p>{page.total ? 'No source declarations match this search.' : 'No matching declarations were found in the selected source context. This is not a target validation result.'}</p>}
          <div className="fm-source-pagination"><button type="button" disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - 25))}>Previous page</button><span>Rows {page.matched ? offset + 1 : 0}–{Math.min(offset + page.rows.length, page.matched)} of {page.matched.toLocaleString()} · 25 per page</span><button type="button" disabled={offset + page.rows.length >= page.matched} onClick={() => setOffset(offset + 25)}>Next page</button></div>
        </>}
      </>}
    </div>
  </section>;
}
