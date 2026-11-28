import { invoke } from '@tauri-apps/api/core';
import type { AnalysisAuthorization, AnalysisDisclosure, Approval, Budget, Capabilities, Course, CourseDetail, CostEntry, Usage, CourseRef, CoverageEntry, CrawlPage, CrawlPlan, Intake, Job, LessonView, ManualProgress, PricingPolicy, ReviewRequest, RevisionRef, SourceInput, SourceRecord, SourceSection, Syllabus } from './types';

type Commands = {
  course_list: [undefined, Course[]];
  course_capabilities: [undefined, Capabilities];
  course_create: [{ title: string; intake: Intake }, Course];
  course_get: [CourseRef, CourseDetail];
  course_costs_get: [RevisionRef, CostEntry[]];
  course_cost_reconcile: [RevisionRef & { expected: CostEntry; actual_micros: number; usage: Usage; acknowledge_verified_charge: boolean; provenance: string }, CostEntry];
  course_intake_save: [RevisionRef & { title: string; intake: Intake }, Course];
  course_reanalysis_prepare: [RevisionRef & { fingerprint: string }, Course];
  course_add_sources: [RevisionRef & { sources: SourceInput[] }, Job];
  course_source_get: [CourseRef & { source_id: string; offset: number; limit: number }, { source: SourceRecord; sections: SourceSection[]; total: number }];
  course_crawl_preview: [RevisionRef & { root_url: string; max_pages: number }, Job];
  course_crawl_get: [CourseRef & { crawl_id: string }, { plan: CrawlPlan; pages: CrawlPage[] }];
  course_crawl_approve: [RevisionRef & { crawl_id: string; selected_indices: number[] }, CrawlPlan];
  course_crawl_start: [RevisionRef & { crawl_id: string }, Job];
  course_analysis_disclosure: [RevisionRef, AnalysisDisclosure];
  course_analyze_start: [RevisionRef & { authorization: AnalysisAuthorization }, Job];
  course_plan_get: [CourseRef, { course: Course; syllabus: Syllabus | null; analysis_complete: boolean; blockers: string[] }];
  course_coverage_get: [CourseRef & { revision: number; offset: number; limit: number }, { entries: CoverageEntry[]; total: number }];
  course_plan_save: [RevisionRef & { intake: Intake; syllabus: Syllabus }, Course];
  course_plan_approve: [RevisionRef & { fingerprint: string; budget: Budget; provider_fingerprint: string; accept_unknown_pricing: boolean; pricing: PricingPolicy }, Approval];
  course_generate_start: [RevisionRef & { approval_id: string }, Job];
  course_job_get: [CourseRef & { job_id: string }, Job];
  course_job_cancel: [CourseRef & { job_id: string }, Job];
  course_job_resume: [RevisionRef & { job_id: string }, Job];
  course_task_retry: [RevisionRef & { job_id: string; task_key: string; acknowledge_possible_duplicate_charge: boolean }, Job];
  course_lesson_get: [CourseRef & { revision: number; lesson_id: string }, LessonView];
  course_lesson_review_save: [ReviewRequest, LessonView];
  course_progress_save: [RevisionRef & { progress: ManualProgress }, ManualProgress];
  course_media_get: [CourseRef & { revision: number; lesson_id: string; kind: 'video' | 'captions' | 'transcript' }, { mime: string; bytes: number; data_base64: string }];
  course_export: [RevisionRef & { destination: string; overwrite: boolean; allow_incomplete: boolean; presentation?: 'pages' | 'slides' | 'both' }, Job];
};

function validateNumbers(value: unknown, key = ''): void {
  if (typeof value === 'number') {
    if (!Number.isFinite(value) || (value < 0 && key !== 'remaining_micros') || (key === 'position' ? value > 1 : !Number.isSafeInteger(value))) throw new Error('Invalid numeric value in course data');
  } else if (Array.isArray(value)) value.forEach(item => validateNumbers(item));
  else if (value && typeof value === 'object') Object.entries(value).forEach(([name, item]) => validateNumbers(item, name));
}

export async function courseCall<K extends keyof Commands>(command: K, ...args: Commands[K][0] extends undefined ? [] : [Commands[K][0]]): Promise<Commands[K][1]> {
  validateNumbers(args);
  const result = await invoke<Commands[K][1]>(command, args.length ? { request: args[0] } : undefined);
  validateNumbers(result);
  return result;
}

export function isActiveJob(job: Job): boolean { return ['queued', 'running', 'cancelling'].includes(job.state); }

export function money(micros: number | null, currency: string | null): string {
  if (micros === null) return 'Unknown';
  if (!Number.isSafeInteger(micros) || micros < 0) return 'Invalid monetary amount';
  return `${currency ?? 'Currency unspecified'} ${(micros / 1_000_000).toFixed(6)}`;
}

export function parseMicros(amount: string): number {
  if (!/^\d+(\.\d{1,6})?$/.test(amount)) throw new Error('Enter a nonnegative amount with at most six decimal places.');
  const [whole, fraction = ''] = amount.split('.');
  const micros = Number(whole) * 1_000_000 + Number(fraction.padEnd(6, '0'));
  if (!Number.isSafeInteger(micros)) throw new Error('Amount is too large.');
  return micros;
}

export function safeCourseLink(href: string | undefined): string | undefined {
  if (!href) return undefined;
  try {
    const url = new URL(href);
    return ['https:', 'http:'].includes(url.protocol) && !url.username && !url.password ? url.href : undefined;
  } catch { return undefined; }
}
