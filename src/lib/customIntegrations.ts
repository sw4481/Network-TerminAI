import { invoke } from '@tauri-apps/api/core';

export type CustomIntegrationField = {
  key: string; label: string; required?: boolean; secret?: boolean;
  default?: string; location: 'header' | 'query'; name: string;
};
export type CustomIntegrationOperation = {
  id: string; method: string; path: string; summary?: string; read_only: boolean;
  parameters?: unknown[]; request_body?: unknown; unsupported_reason?: string;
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
  coverage?: { complete: boolean; source_count: number; known_operations: number; unsupported_operations: number };
};
export type CustomIntegrationRecord = {
  id: string; draft: CustomIntegrationDefinition; active: CustomIntegrationDefinition | null;
  values: Record<string, string | string[]>; configured: boolean; tested: boolean;
  enabled: boolean; architect_enabled: boolean; revision: number;
};
export type IntegrationDocument = { name: string; text: string } | { url: string };
export type IntegrationMessage = { role: 'user' | 'assistant'; content: string };
export type IntegrationBuildRequest = {
  message: string; documents: IntegrationDocument[]; history: IntegrationMessage[];
  current: CustomIntegrationDefinition | null;
};
export type IntegrationBuildResult = {
  reply: string; definition: CustomIntegrationDefinition | null; questions: string[];
};
export type CustomIntegrationApprovalRequest = {
  request_id: string; integration_id: string; operation_id: string; name: string;
  method: string; url: string; query: unknown; headers: Record<string, string>;
  body: unknown; has_body: boolean; summary: string; expires_at_ms: number;
};

export const customIntegrationsList = () => invoke<CustomIntegrationRecord[]>('custom_integrations_list');
export const customIntegrationsBuild = (request: IntegrationBuildRequest) =>
  invoke<IntegrationBuildResult>('custom_integrations_build', { ...request });
export const customIntegrationsSave = (id: string | null, definition: CustomIntegrationDefinition) =>
  invoke<CustomIntegrationRecord>('custom_integrations_save', { id, definition });
export const customIntegrationsConfigure = (id: string, values: Record<string, string | string[]>, credentials: Record<string, string>) =>
  invoke<CustomIntegrationRecord>('custom_integrations_configure', { id, values, credentials });
export const customIntegrationsTest = (id: string) =>
  invoke<{ ok: boolean; message: string }>('custom_integrations_test', { id });
export const customIntegrationsActivate = (id: string) =>
  invoke<CustomIntegrationRecord>('custom_integrations_activate', { id });
export const customIntegrationsSetEnabled = (id: string, enabled: boolean, architectEnabled: boolean) =>
  invoke<CustomIntegrationRecord>('custom_integrations_set_enabled', { id, enabled, architectEnabled });
export const customIntegrationsResolve = (requestId: string, approved: boolean) =>
  invoke<void>('custom_integrations_resolve', { requestId, approved });
