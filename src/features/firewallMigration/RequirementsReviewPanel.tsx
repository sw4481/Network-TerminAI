import type { SourceQuestionBinding } from './SourceQuestionsPanel';

export const REQUIREMENT_CODES = [
  'exact_manager_domain_device_supported_release',
  'ad_realm_exact_directory_target_group_user_ids_not_display_names',
  'verified_source_target_directory_correspondence',
  'supported_user_ip_architecture_trust_reachability_cert_version_license',
  'unknown_stale_logout_ip_reuse_outage_behavior', 'nat_stage_shared_ip_multiuser_behavior',
  'ipv6_identity_coverage', 'nested_directory_membership_evidence',
  'correct_wrong_unknown_stale_identity_enforcement_evidence',
  'exact_target_release_device_api_capabilities_licenses',
  'source_release_defaults_effective_architecture_unresolved',
  'separate_human_replacement_mapping_approval',
  'target_signature_category_application_ids_not_display_names', 'residual_vendor_nonequivalence',
  'g4_positive_negative_encrypted_bypass_failure_live_evidence',
  'file_malware_actions_order_failure', 'intrusion_actions_order_failure',
  'application_actions_order_failure', 'url_dns_actions_order_failure',
  'tls_architecture_privacy_trust_failure_exclusions',
] as const;

export type RequirementView = Readonly<{
  id: string;
  component: 'identity' | 'inspection';
  family: 'identity' | 'inspection' | 'file_malware' | 'intrusion' | 'application' | 'url_dns' | 'tls' | 'profile_group';
  label: string;
  status: 'UNVERIFIED';
  requirementCode?: typeof REQUIREMENT_CODES[number];
  occurrenceCount?: number;
}>;
export type RequirementsReviewView = Readonly<{
  binding: SourceQuestionBinding;
  requirements: readonly RequirementView[];
  totalOccurrences?: number;
}>;
export type RequirementsReviewPanelProps = Readonly<{
  binding: SourceQuestionBinding;
  view?: RequirementsReviewView;
  staleForDraft?: boolean;
}>;

// Trusted minimized projection only; this component does not validate target capabilities.
export function RequirementsReviewPanel({ binding, view, staleForDraft = false }: RequirementsReviewPanelProps) {
  const rows = view && view.binding.sourceSha256 === binding.sourceSha256 &&
    view.binding.contextKey === binding.contextKey && view.binding.assessmentDigest === binding.assessmentDigest
    ? view.requirements : undefined;
  return <section className="fm-assessment" aria-label="Target/runtime requirements review">
    <h3>Target/runtime prerequisites — read only</h3>
    {staleForDraft && rows !== undefined && <p>PREVIOUS assessment — not fresh draft requirements. Source facts retained read only; no recomputation or resolution.</p>}
    {rows === undefined ? <p>Unknown/unlisted — no requirements view matches the current assessment binding.</p> : <>
      {view?.totalOccurrences !== undefined
        ? <p>Observed {view.totalOccurrences} unverified requirement occurrences across {rows.length} groups.</p>
        : <p>Observed {rows.length} unverified requirements.</p>}
      {view?.totalOccurrences !== undefined && <p>Complete counted category summary; individual requirement identities remain in the immutable encrypted assessment.</p>}
      {view?.totalOccurrences === undefined && rows.length > 50 && <p>Showing first 50 of {rows.length} requirements; {rows.length - 50} details omitted.</p>}
      <ul>{(view?.totalOccurrences !== undefined ? rows : rows.slice(0, 50)).map((row) => <li key={row.id}>
        <p>{row.label}</p>
        {view?.totalOccurrences !== undefined && <p>{row.occurrenceCount} occurrences</p>}
        <p>{row.component} / {row.family}</p>
        <p>UNVERIFIED</p>
      </li>)}</ul>
    </>}
    <p>This list is not coverage, readiness or absence proof. These are target/runtime prerequisites, not source blockers or source questions.</p>
    <p>Source answers do not verify these prerequisites. Target equivalence, AD enforcement and effective behavior remain unresolved.</p>
    <p>No target validation, deployment, live enforcement, approval or execution authority is established. Nothing is connected, saved or executed.</p>
  </section>;
}
