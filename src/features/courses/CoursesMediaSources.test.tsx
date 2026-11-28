import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { open } from '@tauri-apps/plugin-dialog';
import { CourseSources } from './CourseSources';
import type { CourseDetail } from './types';
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));
const detail: CourseDetail = { course: { id: 'source-course', title: 'Sources', revision: 1, intake: { baseline: '', goals: 'Learn from speech', study_minutes: 30, mode: 'concise', generate_videos: false }, plan: null, fingerprint: '', active_approval_id: null }, state: 'draft', sources: [], jobs: [], costs: { currency: null, authorized_micros: null, known_micros: 0, held_micros: 0, unknown_count: 0, remaining_micros: null, overrun: false }, progress: { revision: 1, last_lesson_id: null, position: 0, completed_lesson_ids: [] }, outputs: null, blockers: [] };
function mount(media: boolean) {
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockResolvedValue({ id: 'import-job', course_id: 'source-course', revision: 1, approval_id: null, kind: 'import', state: 'queued', sequence: 0, stage: 'Queued', completed_items: 0, total_items: null, tasks: [], error: null });
  vi.mocked(open).mockReset();
  const yes={available:true,reason:null};
  const caps={documents:yes,advanced_documents:yes,audio_wav:yes,analysis:yes,video:{available:false,reason:'Videos off'},export:yes,platform:'test',media_sources:{available:media,reason:media?null:'Configure a trusted decoder for MP3 and MP4'}};
  render(<CourseSources detail={detail} capabilities={caps} busy={false} run={async action=>{await action?.();}} />);
}
afterEach(cleanup);
it('offers configured MP3/MP4 transcript imports without generating teaching videos', async()=>{
  mount(true);
  vi.mocked(open).mockResolvedValue(['/selected/speech.mp3','/selected/lesson.mp4']);
  fireEvent.change(screen.getByLabelText('Local file extraction'),{target:{value:'audio'}});
  fireEvent.click(screen.getByRole('button',{name:'Choose source files'}));
  await waitFor(()=>expect(open).toHaveBeenCalledWith(expect.objectContaining({filters:[expect.objectContaining({extensions:['wav','mp3','mp4']})]})));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('course_add_sources',{request:{course_id:'source-course',expected_revision:1,sources:[{kind:'file',path:'/selected/speech.mp3',title:null,extractor:'audio'},{kind:'file',path:'/selected/lesson.mp4',title:null,extractor:'audio'}]}}));
  expect(screen.getByText(/video frames are not interpreted/)).toBeInTheDocument();
  expect(vi.mocked(invoke).mock.calls.every(([name])=>name==='course_add_sources')).toBe(true);
});
it('retains WAV-only selection and setup guidance when the optional decoder is absent',async()=>{
  mount(false);
  vi.mocked(open).mockResolvedValue('/selected/speech.wav');
  fireEvent.change(screen.getByLabelText('Local file extraction'),{target:{value:'audio'}});
  fireEvent.click(screen.getByRole('button',{name:'Choose source files'}));
  await waitFor(()=>expect(open).toHaveBeenCalledWith(expect.objectContaining({filters:[expect.objectContaining({extensions:['wav']})]})));
  expect(screen.getByText('Configure a trusted decoder for MP3 and MP4')).toBeInTheDocument();
});
it('imports a direct public media URL without granting a crawl or inference',async()=>{
  mount(true);
  fireEvent.change(screen.getByLabelText('Public source URL'),{target:{value:'https://media.fixture.org/lesson.mp4'}});
  fireEvent.click(screen.getByRole('button',{name:'Import this URL only'}));
  await waitFor(()=>expect(invoke).toHaveBeenCalledWith('course_add_sources',{request:{course_id:'source-course',expected_revision:1,sources:[{kind:'url',url:'https://media.fixture.org/lesson.mp4',title:null}]}}));
  expect(vi.mocked(invoke).mock.calls.every(([name])=>name==='course_add_sources')).toBe(true);
});
