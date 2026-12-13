import { invoke } from '@tauri-apps/api/core';

export type CustomIntegrationScalar = string | number | boolean;
export type CustomIntegrationOAuth = { token_url: string; client_auth: 'basic' | 'form'; scopes: string[]; reviewed: boolean };
export type CustomIntegrationCa = { origin: string; ca_pem?: string; clear?: boolean };
export type CustomIntegrationValues = Record<string, unknown> & {
  vault_envelope_id?: string; reviewed_reads?: string[]; settings?: Record<string, CustomIntegrationScalar>;
  auth?: { selections: Record<string, number>; oauth: Record<string, CustomIntegrationOAuth> }; tls?: CustomIntegrationCa[];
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
};
export type CustomIntegrationField = {
  key: string; source_id?: string; label: string; required?: boolean; secret?: boolean;
  type?: 'string' | 'integer' | 'number' | 'boolean'; schema?: unknown; operation_ids?: string[];
  default?: CustomIntegrationScalar; enum?: CustomIntegrationScalar[];
  location: 'header' | 'query'; name: string;
};
export type CustomIntegrationOperation = {
  id: string; method: string; path: string; summary?: string; read_only: boolean;
  parameters?: unknown[]; request_body?: unknown; unsupported_reason?: string;
  connection_test_without_arguments?: boolean;
  source_evidence?: { source: string; pointer: string; hash: string; version?: string | null }[];
  effective_servers?: { url: string; [key: string]: unknown }[];
  effective_security?: unknown; security_schemes?: Record<string, unknown>;
  media_types?: { request: string[]; response: string[] };
  definition_version?: string | null; documented_id?: string | null;
  diagnostics?: string[]; documented_contract?: unknown;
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
  coverage?: { complete: boolean; source_count: number; known_operations: number; unsupported_operations: number; reference_documents?: number };
  source_provenance?: IntegrationSourceProvenance[];
};
export type CustomIntegrationRecord = {
  id: string; draft: CustomIntegrationDefinition; active: CustomIntegrationDefinition | null;
  values: CustomIntegrationValues; configured: boolean; tested: boolean;
  enabled: boolean; architect_enabled: boolean; revision: number;
  authentication?: CustomIntegrationAuthentication;
  builder?: { messages: IntegrationMessage[]; documents: IntegrationDocument[]; questions: string[];
    job_id: string; status: IntegrationBuilderStatus; phase?: string | null; cleanup_error?: string | null; error?: string; generation: number };
};
export type IntegrationSourceProvenance = {
  kind: 'primary' | 'reference'; original_url?: string; source_uri?: string;
  status: 'requested' | 'loaded' | 'redirect' | 'failed' | 'blocked' | 'limit'; hash?: string;
  redirects?: string[]; redirect_to?: string; error?: string; bytes?: number;
  pinned_addresses?: string[]; connected_address?: string; [key: string]: unknown;
};
export type IntegrationCachedReference = {
  source_uri: string; original_url?: string; text: string; hash: string; reference_only: true;
  contains_openapi?: boolean; source_provenance?: IntegrationSourceProvenance[]; [key: string]: unknown;
};
export type IntegrationNamedDocument = {
  name: string; text: string; source_uri?: string; original_url?: string; hash?: string;
  reference_documents?: IntegrationCachedReference[]; source_provenance?: IntegrationSourceProvenance[];
  source_collection_error?: string | null; [key: string]: unknown;
};
export type IntegrationDocument = IntegrationNamedDocument | { url: string; [key: string]: unknown };
export type IntegrationMessage = { role: 'user' | 'assistant'; content: string };
export type IntegrationBuilderStatus = 'running' | 'cleanup_pending' | 'completed' | 'failed' | 'cancelled' | 'interrupted' | 'obsolete' | 'unknown';
export type IntegrationBuilderJob = {
  job_id: string; status: IntegrationBuilderStatus; phase?: string | null; record_id?: string | null;
  record?: CustomIntegrationRecord | null; error?: string; cleanup_error?: string | null;
};
export type IntegrationBuildRequest = {
  id?: string | null; jobId?: string;
  message: string; documents: IntegrationDocument[]; history: IntegrationMessage[];
  current: CustomIntegrationDefinition | null;
};
export type IntegrationBuildResult = {
  reply: string; definition: CustomIntegrationDefinition | null; questions: string[];
  record?: CustomIntegrationRecord | null; job_id?: string; status?: IntegrationBuilderStatus; error?: string;
  phase?: string | null; cleanup_error?: string | null;
};
export type CustomIntegrationApprovalRequest = {
  request_id: string; integration_id: string; operation_id: string; name: string;
  method: string; url: string; query: unknown; headers: Record<string, string>;
  body: unknown; has_body: boolean; summary: string; expires_at_ms: number;
};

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
  invoke<{ ok: boolean; message: string }>('custom_integrations_test', { id });
export const customIntegrationsActivate = (id: string) =>
  invoke<CustomIntegrationRecord>('custom_integrations_activate', { id });
export const customIntegrationsSetEnabled = (id: string, enabled: boolean, architectEnabled: boolean) =>
  invoke<CustomIntegrationRecord>('custom_integrations_set_enabled', { id, enabled, architectEnabled });
export const customIntegrationsResolve = (requestId: string, approved: boolean) =>
  invoke<void>('custom_integrations_resolve', { requestId, approved });
