'use strict';
const slides = [...document.querySelectorAll('.slide')];
const previous = document.getElementById('previous');
const next = document.getElementById('next');
const jump = document.getElementById('jump');
const counter = document.getElementById('counter');
const dialog = document.getElementById('sources');
const fullscreen = document.getElementById('fullscreen');
const message = document.getElementById('message');
let current = 0;
slides.forEach((slide, i) => {
  slide.setAttribute('aria-label', `${i + 1} of ${slides.length}`);
  const option = document.createElement('option');
  option.value = String(i);
  option.textContent = `${i + 1}. ${slide.dataset.title}`;
  jump.append(option);
});
function show(index, focus = true) {
  current = Math.min(slides.length - 1, Math.max(0, index));
  slides.forEach((slide, i) => { slide.hidden = i !== current; });
  previous.disabled = current === 0;
  next.disabled = current === slides.length - 1;
  jump.value = String(current);
  counter.textContent = `${current + 1} of ${slides.length}`;
  history.replaceState(null, '', `#slide-${current + 1}`);
  if (focus) slides[current].querySelector('h2').focus({preventScroll:true});
  window.scrollTo(0, 0);
}
function openSources() { if (!dialog.open) dialog.showModal(); }
async function toggleFullscreen() {
  try { if (document.fullscreenElement) await document.exitFullscreen(); else await document.documentElement.requestFullscreen(); }
  catch (_) { message.textContent = 'Fullscreen is not available here. The slide navigation still works.'; message.hidden = false; }
}
previous.addEventListener('click', () => show(current - 1));
next.addEventListener('click', () => show(current + 1));
jump.addEventListener('change', () => show(Number(jump.value)));
document.getElementById('source-button').addEventListener('click', openSources);
document.getElementById('review-status').addEventListener('click', openSources);
document.getElementById('close-sources').addEventListener('click', () => dialog.close());
fullscreen.addEventListener('click', toggleFullscreen);
document.addEventListener('fullscreenchange', () => { fullscreen.textContent = document.fullscreenElement ? 'Exit fullscreen' : 'Fullscreen'; });
if (!document.fullscreenEnabled) { fullscreen.disabled = true; fullscreen.title = 'Fullscreen is not supported by this browser.'; }
document.addEventListener('keydown', event => {
  if (dialog.open || event.altKey || event.ctrlKey || event.metaKey || event.target.closest('input,select,textarea,[contenteditable]')) return;
  if (event.key === ' ' && event.target.closest('button,a,summary')) return;
  // Preserve native scrolling/focus inside an oversized block.
  if (event.target.closest('.content')) return;
  const key = event.key;
  if (['ArrowRight','PageDown',' '].includes(key)) { event.preventDefault(); show(current + 1); }
  else if (['ArrowLeft','PageUp'].includes(key)) { event.preventDefault(); show(current - 1); }
  else if (key === 'Home') { event.preventDefault(); show(0); }
  else if (key === 'End') { event.preventDefault(); show(slides.length - 1); }
  else if (key.toLowerCase() === 'f') { event.preventDefault(); void toggleFullscreen(); }
});
const requested = /^#slide-(\d+)$/.exec(location.hash);
show(requested ? Number(requested[1]) - 1 : 0, false);
