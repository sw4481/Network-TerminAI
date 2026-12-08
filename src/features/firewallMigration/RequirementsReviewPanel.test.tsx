import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { RequirementsReviewPanel, type RequirementsReviewView } from './RequirementsReviewPanel';

afterEach(() => { cleanup(); vi.unstubAllGlobals(); });
const binding = { sourceSha256: 'source', contextKey: 'context', assessmentDigest: 'digest' };
const row = { id: 'r', component: 'identity' as const, family: 'identity' as const, label: '<img src=x onerror=alert(1)> **canary**', status: 'UNVERIFIED' as const };
const view: RequirementsReviewView = { binding, requirements: [row] };

it('distinguishes unknown/unlisted from an observed empty list without proof', () => {
  const { rerender } = render(<RequirementsReviewPanel binding={binding} />);
  expect(screen.getByText(/Unknown\/unlisted/)).toBeTruthy();
  expect(screen.queryByText(/Observed 0/)).toBeNull();
  rerender(<RequirementsReviewPanel binding={binding} view={{ binding, requirements: [] }} />);
  expect(screen.getByText('Observed 0 unverified requirements.')).toBeTruthy();
  expect(screen.getByText(/not coverage, readiness or absence proof/)).toBeTruthy();
  expect(screen.getByText(/Target equivalence, AD enforcement and effective behavior remain unresolved/)).toBeTruthy();
});

it.each(['sourceSha256', 'contextKey', 'assessmentDigest'] as const)('immediately hides old details on %s mismatch', (key) => {
  const { rerender } = render(<RequirementsReviewPanel binding={binding} view={view} />);
  expect(screen.getByText(row.label)).toBeTruthy();
  rerender(<RequirementsReviewPanel binding={{ ...binding, [key]: 'new' }} view={view} />);
  expect(screen.queryByText(row.label)).toBeNull();
  expect(screen.getByText(/Unknown\/unlisted/)).toBeTruthy();
});

it('counts all mixed-family rows but limits details to 50, with safe text and hard-coded unverified status only', () => {
  const fetch = vi.fn(); const invoke = vi.fn(); vi.stubGlobal('fetch', fetch); vi.stubGlobal('__TAURI_INTERNALS__', { invoke });
  const families = ['identity', 'inspection', 'file_malware', 'intrusion', 'application', 'url_dns', 'tls', 'profile_group'] as const;
  const requirements = Array.from({ length: 58 }, (_, i) => ({ ...row, id: String(i), family: families[i % families.length], component: i % 2 ? 'inspection' as const : 'identity' as const, label: i === 0 ? row.label : `Requirement ${i}`, status: 'VERIFIED' as 'UNVERIFIED' }));
  const { container } = render(<RequirementsReviewPanel binding={binding} view={{ binding, requirements }} />);
  expect(screen.getByText('Observed 58 unverified requirements.')).toBeTruthy();
  expect(screen.getByText('Showing first 50 of 58 requirements; 8 details omitted.')).toBeTruthy();
  expect(screen.getAllByRole('listitem')).toHaveLength(50);
  expect(screen.getAllByText('UNVERIFIED')).toHaveLength(50);
  expect(screen.queryByText('VERIFIED')).toBeNull();
  expect(screen.getByText(row.label)).toBeTruthy();
  expect(screen.queryByText('Requirement 50')).toBeNull();
  expect(container.querySelector('img, script, strong, input, button, select, a')).toBeNull();
  expect(screen.queryByRole('status')).toBeNull(); expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByRole('heading', { name: /source blockers|source questions/i })).toBeNull();
  expect(screen.getByText(/Source answers do not verify these prerequisites/)).toBeTruthy();
  expect(fetch).not.toHaveBeenCalled(); expect(invoke).not.toHaveBeenCalled();
});

it('retains source facts read-only while explicitly marking previous assessment requirements', () => {
  render(<RequirementsReviewPanel binding={binding} view={view} staleForDraft />);
  expect(screen.getByText(/PREVIOUS assessment — not fresh draft requirements/)).toBeTruthy();
  expect(screen.getByText(row.label)).toBeTruthy();
});
