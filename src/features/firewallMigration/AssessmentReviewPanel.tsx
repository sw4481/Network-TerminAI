import { useId } from 'react';
import './AssessmentReviewPanel.css';

export type MigrationFeature = 'network_objects' | 'service_objects' | 'interfaces_zones' |
  'static_routes' | 'access_policies' | 'nat' | 'identity' | 'inspection';

export type AssessmentReviewView = Readonly<{
  selected: readonly MigrationFeature[];
  approvedDependencies?: readonly MigrationFeature[];
  excluded?: readonly MigrationFeature[];
  discovered: Readonly<Partial<Record<MigrationFeature | 'schedules', number | null>>>;
  blockers: readonly string[];
  questions: readonly string[];
  dependencies: readonly Readonly<{
    dependent: MigrationFeature;
    required: MigrationFeature;
    reason: string;
  }>[];
}>;

type Props = Readonly<{
  view: AssessmentReviewView;
  onProposeSelection: (selected: readonly MigrationFeature[]) => void;
}>;

const FEATURES: readonly (readonly [MigrationFeature, string])[] = [
  ['network_objects', 'Network objects and groups'],
  ['service_objects', 'Service objects and groups'],
  ['interfaces_zones', 'Interfaces, subinterfaces and zones'],
  ['static_routes', 'Static routes'],
  ['access_policies', 'Access-control policies/rules'],
  ['nat', 'NAT'],
  ['identity', 'AD identity bindings and prerequisites'],
  ['inspection', 'Inspection-policy mappings'],
];
export const migrationFeatureLabel = (feature: MigrationFeature) => FEATURES.find(([id]) => id === feature)![1];
const count = (value: number | null | undefined) =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : 'Unknown';

// A bounded presentation projection, NOT a validator or a source-to-view adapter.
export function AssessmentReviewPanel({ view, onProposeSelection }: Props) {
  const id = useId();
  const selected = new Set(view.selected);
  const approvedDependencies = new Set(view.approvedDependencies);
  const active = new Set([...selected, ...approvedDependencies]);
  const legacyProposal = view.approvedDependencies === undefined && view.excluded === undefined;
  const excluded = (feature: MigrationFeature) => !active.has(feature) &&
    (legacyProposal || view.excluded?.includes(feature) === true);
  const blockedRequired = new Set<MigrationFeature>();
  const unknownRequired = new Set<MigrationFeature>();
  let blockedEdges = 0;
  for (const edge of view.dependencies) {
    if (active.has(edge.dependent) && !active.has(edge.required)) {
      blockedEdges += 1;
      if (excluded(edge.required)) blockedRequired.add(edge.required);
      else unknownRequired.add(edge.required);
    }
  }
  const objectsOnly = active.size > 0 && [...active].every(
    (feature) => feature === 'network_objects' || feature === 'service_objects',
  );
  const proposeToggle = (feature: MigrationFeature) => onProposeSelection(
    FEATURES.map(([key]) => key).filter((key) =>
      key === feature ? !view.selected.includes(key) : view.selected.includes(key)),
  );

  return <section className="fm-assessment" aria-label="Assessment review">
    <header>
      <h2>Source findings</h2>
      <p>Source-backed review — selection proposals only. No changes are saved or executed.</p>
    </header>
    <details className="fm-review-limitations"><summary>Assessment limitations</summary>
      <p>Source assessment: partial coverage; assessment only.</p>
      <p>Effective behavior: unresolved. Absolute behavior: unresolved. Execution: not admitted.</p>
      <p>Mandatory identity capability: unresolved.</p>
      <p>No source authenticity, target equivalence, approval or execution authority is established here.</p>
      <p>No target change or reuse is authorized.</p>
    <section aria-label="Evidence dimensions">
      <h3>Separate evidence dimensions</h3>
      <ul>
        <li>Target validation: Unverified</li>
        <li>Deployment: Unverified</li>
        <li>Live enforcement: Unverified</li>
      </ul>
    </section>
    <p id={`${id}-support`}>The frozen source projection does not certify category-level support.
      Supported and unsupported totals are unknown; normalization is not Cisco support evidence.</p>
    </details>
    <details className="fm-review-categories"><summary>Adjust categories</summary>
    <div className="fm-assessment-actions">
      <button type="button" disabled aria-describedby={`${id}-support`}>Select all supported</button>
      <button type="button" onClick={() => onProposeSelection([])}>Clear selection</button>
    </div>
    <p>Checkboxes propose explicit categories, not deployable scope. Dependencies are never automatically included.</p>
    {view.selected.length === 0 && <p>No categories selected. No execution scope is authorized.</p>}
    {objectsOnly && <p className="fm-assessment-warning">Objects-only scope is resource migration, not a firewall cutover
      or traffic-equivalence certificate.</p>}
    <div className="fm-assessment-categories">
      {FEATURES.map(([feature, title]) => <fieldset key={feature}>
        <legend>{title}</legend>
        <label>
          <input type="checkbox" checked={view.selected.includes(feature)}
            onChange={() => proposeToggle(feature)} aria-label={title} />
          Propose inclusion
        </label>
        <p>{selected.has(feature) ? 'Selected' : approvedDependencies.has(feature) ?
          'Included as source dependency (unverified)' : excluded(feature) ? 'Excluded' : 'Unknown'}</p>
        <p>Discovered: {count(view.discovered[feature])}</p>
        <p>Supported: Unknown</p>
        <p>Unsupported or blocked: Unknown</p>
      </fieldset>)}
      <fieldset>
        <legend>Schedules and retained policy semantics</legend>
        <p>Dependency only — no independent category switch.</p>
        <p>Discovered: {count(view.discovered.schedules)}</p>
        <p>Schedules, enabled state, logging and default actions cannot be silently removed from retained policies.</p>
      </fieldset>
    </div>
    </details>
    <section aria-label="Required dependencies">
      <h3>Required dependencies</h3>
      {blockedEdges > 0 && <div>
        <p>Known blocked dependency edges: {blockedEdges}.</p>
        {blockedRequired.size > 0 && <p>Excluded required categories: {FEATURES.filter(([feature]) => blockedRequired.has(feature)).map(([, title]) => title).join(', ')}.</p>}
        {unknownRequired.size > 0 && <p>Required categories with unknown scope: {FEATURES.filter(([feature]) => unknownRequired.has(feature)).map(([, title]) => title).join(', ')}.</p>}
      </div>}
      {view.dependencies.length === 0 && <p>No dependency facts supplied; closure is unknown.</p>}
      {/* ponytail: cap visible rows; a separately approved paged adapter is needed for large assessments. */}
      <ul>{view.dependencies.slice(0, 50).map((edge, index) => <li key={index}>
        <p>{!active.has(edge.dependent) ? (excluded(edge.dependent) ? 'Dependent excluded' : 'Dependent scope unknown') :
          !active.has(edge.required) ? (excluded(edge.required) ? 'Blocked' : 'Blocked — required scope unknown') :
            'Included but unresolved'}: {migrationFeatureLabel(edge.dependent)} requires {migrationFeatureLabel(edge.required)}.</p>
        <p>{edge.reason}</p>
      </li>)}</ul>
      {view.dependencies.length > 50 && <p>Only the first 50 dependencies are shown; review is incomplete.</p>}
      <p>Including a dependency is not resolving it. Existing target equivalents are unverified.</p>
    </section>
    <section aria-label="Source blockers">
      <h3>Source blockers</h3>
      {view.blockers.length === 0 && <p>No blockers supplied; this is not readiness evidence.</p>}
      <ul>{view.blockers.slice(0, 50).map((text, index) => <li key={index}>{text}</li>)}</ul>
      {view.blockers.length > 50 && <p>Only the first 50 blockers are shown; review is incomplete.</p>}
    </section>
    <section aria-label="Source questions">
      <h3>Source questions</h3>
      {view.questions.length === 0 && <p>No questions supplied; unresolved facts may remain.</p>}
      <ul>{view.questions.slice(0, 50).map((text, index) => <li key={index}>{text}</li>)}</ul>
      {view.questions.length > 50 && <p>Only the first 50 questions are shown; review is incomplete.</p>}
    </section>
  </section>;
}
