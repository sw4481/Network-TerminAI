import { invoke } from '@tauri-apps/api/core';

export type CustomIntegrationScalar = string | number | boolean;
export type CustomIntegrationOAuth = { token_url: string; client_auth: 'basic' | 'form'; scopes: string[]; reviewed: boolean };
export type CustomIntegrationCa = { origin: string; ca_pem?: string; clear?: boolean };
export type CustomIntegrationValues = Record<string, unknown> & {
  vault_envelope_id?: string; reviewed_reads?: string[]; settings?: Record<string, CustomIntegrationScalar>;
  auth?: { selections: Record<string, number>; oauth: Record<string, CustomIntegrationOAuth> }; tls?: CustomIntegrationCa[];
  prose_inventory_ack?: boolean; prose_inventory_revision?: number;
};
export type CustomIntegrationCredentials = Record<string, string> | { schemes: Record<string, Record<string, string>> };
export type CustomIntegrationAuthentication = {
  schemes: { id: string; type: 'basic' | 'api_key' | 'bearer' | 'oauth2' | 'unsupported'; supported: boolean; configured: boolean;
    reason: string | null; fields: { name: string; label: string }[]; name?: string; location?: 'header' | 'query';
    oauth?: { token_url: string; token_urls: string[]; scopes: string[]; client_auth: ('basic' | 'form')[] } }[];
  operations: { id: string; selection: number | null; alternatives: { index: number; scheme_ids: string[];
    scopes: Record<string, string[]>; supported: boolean; reason: string | null }[] }[];
  api_origins: string[]; ca_origins: string[]; configured: boolean; vault_unlocked: boolean;
  requires_reentry: boolean; reentry_reason: string | null; tls: { origin: string; configured: boolean }[];
  endpoint_options?: { scope: string; documented_servers: unknown[]; operation_count: number }[];
  endpoint_binding_required?: boolean; endpoint_binding_error?: string | null;
};
export type CustomIntegrationField = {
  key: string; source_id?: string; label: string; required?: boolean; secret?: boolean;
  type?: 'string' | 'integer' | 'number' | 'boolean'; schema?: unknown; operation_ids?: string[];
  default?: CustomIntegrationScalar; enum?: CustomIntegrationScalar[];
  location: 'header' | 'query'; name: string;
};
export type IntegrationSourceEvidenceRow = { source: string; pointer: string; hash: string; version?: unknown; source_role?: 'primary' | 'reference'; [key: string]: unknown };
export type IntegrationReferenceSlot = { reference_id: string; source_role: 'reference' };
export type IntegrationEndpointBinding = { server_scope: string; api_base_url: string; insecure_http_acknowledged: boolean };
export type CustomIntegrationOperation = {
  id: string; method: string; path: string; summary?: string; read_only: boolean;
  parameters?: unknown[]; request_body?: unknown; unsupported_reason?: string;
  connection_test_without_arguments?: boolean; prose_grounded?: boolean;
  source_evidence?: (IntegrationSourceEvidenceRow | IntegrationReferenceSlot)[];
  effective_servers?: { url: string; [key: string]: unknown }[];
  effective_security?: unknown; security_schemes?: Record<string, unknown>;
  media_types?: { request: string[]; response: string[] };
  definition_version?: string | null; documented_id?: string | null;
  diagnostics?: string[]; documented_contract?: unknown;
};
export type IntegrationProseGap = { kind: 'missing_contract' | 'unvisited_link' | 'conflict' | 'unsupported' | 'limit'; source_ids: string[]; message: string };
export type IntegrationUnvisitedLink = { url: string; status: 'outside_supplied_scope' | 'supplied' | 'blocked_scheme' };
export type IntegrationProseGrounding = {
  digest: string; matches_draft: boolean; extraction_complete: boolean; structured_complete: boolean; blocking_gaps: IntegrationProseGap[];
};
export type CustomIntegrationDefinition = {
  name: string; description: string; instructions: string; servers: string[];
  auth: {
    type: 'none' | 'api_key' | 'bearer' | 'basic' | 'oauth2_client_credentials' | 'unsupported';
    name?: string; location?: 'header' | 'query'; token_url?: string;
    scopes?: string[]; client_auth?: 'basic' | 'body';
  };
  fields: CustomIntegrationField[]; operations: CustomIntegrationOperation[];
  test_operation: string | null; sources: string[]; warnings: string[];
  coverage?: { complete: boolean; source_count: number; known_operations: number; unsupported_operations: number; reference_documents?: number;
    kind?: 'prose_unproven'; extraction_complete?: boolean; structured_complete?: boolean; blocking_gaps?: IntegrationProseGap[];
    limits?: { documents: number; source_text_bytes: number; request_bytes: number; response_bytes: number };
    grounded_catalog_digest?: string; unvisited_links?: IntegrationUnvisitedLink[]; discovered_link_limit_reached?: boolean };
  source_provenance?: IntegrationSourceProvenance[];
  endpoint_binding?: IntegrationEndpointBinding; endpoint_binding_required?: true;
  reference_evidence?: Record<string, IntegrationSourceEvidenceRow>;
};
export type CustomIntegrationRecord = {
  id: string; draft: CustomIntegrationDefinition; active: CustomIntegrationDefinition | null;
  values: CustomIntegrationValues; configured: boolean; tested: boolean;
  enabled: boolean; architect_enabled: boolean; revision: number;
  active_revision?: number | null; active_values?: CustomIntegrationValues | null; active_tested?: boolean; has_pending_replacement?: boolean;
  active_recovery?: string | null;
  test_receipt?: string | null; replacement_review?: Record<string, unknown> | null;
  authentication?: CustomIntegrationAuthentication;
  builder?: { messages: IntegrationMessage[]; documents: IntegrationDocument[]; questions: string[];
    job_id: string; status: IntegrationBuilderStatus; phase?: string | null; cleanup_error?: string | null; error?: string; generation: number;
    prose_grounding?: IntegrationProseGrounding | null };
};
export type IntegrationSourceProvenance = {
  kind: 'primary' | 'reference' | 'prose' | 'structured_revision'; source_id?: string; name?: string; original_url?: string; source_uri?: string;
  status: 'requested' | 'loaded' | 'redirect' | 'failed' | 'blocked' | 'limit' | 'extracted' | 'superseded'; hash?: string;
  redirects?: string[]; redirect_to?: string; error?: string; bytes?: number;
  pinned_addresses?: string[]; connected_address?: string; [key: string]: unknown;
};
export type IntegrationCachedReference = {
  source_uri: string; original_url?: string; text: string; hash: string; reference_only: true;
  contains_openapi?: boolean; source_provenance?: IntegrationSourceProvenance[]; [key: string]: unknown;
};
export type IntegrationNamedDocument = {
  name: string; text?: string; kind?: 'prose' | 'discover' | 'discovery'; source_uri?: string; original_url?: string; hash?: string;
  evidence_kind?: 'navigation_only'; visible_text?: string; truncated?: boolean; links_truncated?: boolean;
  raw_bytes?: number; snapshot_kind?: 'bounded_navigation_not_exact_replay';
  links?: { link_id: string; label: string; url: string }[];
  discovery_decision?: { action: 'follow'; link_id: string } | { action: 'stop'; questions: string[] };
  discovered_contract?: boolean;
  reference_documents?: IntegrationCachedReference[]; source_provenance?: IntegrationSourceProvenance[];
  source_collection_error?: string | null; source_id?: string; extraction_hash?: string; extraction_bytes?: number;
  source_format?: 'utf8_text' | 'html_visible_text'; unvisited_links?: IntegrationUnvisitedLink[]; discovered_link_limit_reached?: boolean;
  [key: string]: unknown;
};
export type IntegrationDocument = IntegrationNamedDocument | { url: string; kind?: 'prose' | 'discover'; [key: string]: unknown };
export type IntegrationSourceProgress = { stage: string; decisions?: number; primary_documents?: number; decoded_bytes?: number; [key: string]: unknown };
export type IntegrationMessage = { role: 'user' | 'assistant'; content: string };
export type IntegrationBuilderStatus = 'running' | 'cleanup_pending' | 'completed' | 'failed' | 'cancelled' | 'interrupted' | 'obsolete' | 'unknown';
export type IntegrationBuilderJob = {
  job_id: string; status: IntegrationBuilderStatus; phase?: string | null; record_id?: string | null;
  record?: CustomIntegrationRecord | null; error?: string; cleanup_error?: string | null; source_progress?: IntegrationSourceProgress;
};
export type IntegrationBuildRequest = {
  id?: string | null; jobId?: string;
  message: string; documents: IntegrationDocument[]; history: IntegrationMessage[];
  current: CustomIntegrationDefinition | null;
};
export type IntegrationBuildResult = {
  reply: string; definition: CustomIntegrationDefinition | null; questions: string[];
  record?: CustomIntegrationRecord | null; job_id?: string; status?: IntegrationBuilderStatus; error?: string;
  phase?: string | null; cleanup_error?: string | null; source_progress?: IntegrationSourceProgress;
};
export type CustomIntegrationFileHandle = {
  id: string; filename: string; sha256: string; size: number; expires_at_ms: number;
};
export type CustomIntegrationResponseContent = {
  base64: string; content_type: string; size: number; sha256: string; handle_id: string;
};
export type CustomIntegrationApprovalRequest = {
  request_id: string; integration_id: string; operation_id: string; name: string;
  method: string; url: string; query: unknown; headers: Record<string, string>;
  body: unknown; has_body: boolean; summary: string; expires_at_ms: number;
  content_type?: string | null; serialized_body?: unknown; body_sha256?: string | null;
  files?: CustomIntegrationFileHandle[];
};

// Selected file paths and contents never cross the staging contracts. The picker is native-owned.
export const customIntegrationsSelectFile = (integrationId: string) =>
  invoke<CustomIntegrationFileHandle | null>('custom_integrations_select_file', { integrationId });
export const customIntegrationsListFiles = (integrationId: string) =>
  invoke<CustomIntegrationFileHandle[]>('custom_integrations_list_files', { integrationId });
export const customIntegrationsRemoveFile = (integrationId: string, handleId: string) =>
  invoke<void>('custom_integrations_remove_file', { integrationId, handleId });
// Explicit trusted-UI use only; ordinary JSON results never authorize content retrieval.
export const customIntegrationsResponseContent = (integrationId: string, handleId: string) =>
  invoke<CustomIntegrationResponseContent>('custom_integrations_response_content', { integrationId, handleId });
export const customIntegrationsList = () => invoke<CustomIntegrationRecord[]>('custom_integrations_list');
export const customIntegrationsBuild = (request: IntegrationBuildRequest) =>
  invoke<IntegrationBuildResult>('custom_integrations_build', { ...request });
export const customIntegrationsImport = (documents: IntegrationDocument[]) =>
  invoke<IntegrationBuildResult>('custom_integrations_import', { documents });
export const customIntegrationsImportPublic = (request: { id: string | null; jobId: string; documents: IntegrationDocument[] }) =>
  invoke<IntegrationBuildResult>('custom_integrations_import_public', { ...request });
export const customIntegrationsBuilderStatus = (jobId: string) =>
  invoke<IntegrationBuilderJob>('custom_integrations_builder_status', { jobId });
export const customIntegrationsBuilderCancel = (jobId: string) =>
  invoke<IntegrationBuilderJob>('custom_integrations_builder_cancel', { jobId });
export const customIntegrationsSave = (id: string | null, definition: CustomIntegrationDefinition) =>
  invoke<CustomIntegrationRecord>('custom_integrations_save', { id, definition });
export const customIntegrationsConfigure = (id: string, values: CustomIntegrationValues, credentials: CustomIntegrationCredentials) =>
  invoke<CustomIntegrationRecord>('custom_integrations_configure', { id, values, credentials });
export const customIntegrationsClearCredentials = (id: string) =>
  invoke<CustomIntegrationRecord>('custom_integrations_clear_credentials', { id });
export const customIntegrationsTest = (id: string) =>
  invoke<{ ok: boolean; message: string; revision: number; test_receipt: string }>('custom_integrations_test', { id });
export const customIntegrationsActivate = (id: string, expectedRevision: number, testReceipt: string) =>
  invoke<CustomIntegrationRecord>('custom_integrations_activate', { id, expectedRevision, testReceipt });
export const customIntegrationsSetEnabled = (id: string, enabled: boolean, architectEnabled: boolean) =>
  invoke<CustomIntegrationRecord>('custom_integrations_set_enabled', { id, enabled, architectEnabled });
export const customIntegrationsResolve = (requestId: string, approved: boolean) =>
  invoke<void>('custom_integrations_resolve', { requestId, approved });
