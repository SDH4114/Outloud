// What pages can't do from Rust: keep hold of the pointer, hear pinches, and hear keys when nothing has the focus.
addEventListener('pointerdown', e => {
  const wave = e.target.closest?.('[data-grab]');
  if (wave) wave.setPointerCapture(e.pointerId);
}, true);
let scale = 1;
addEventListener('gesturestart', e => { scale = 1; e.preventDefault(); });
addEventListener('gesturechange', e => {
  e.preventDefault();
  const deltaY = -Math.log(e.scale / scale) * 100;
  scale = e.scale;
  e.target.dispatchEvent(new WheelEvent('wheel', { deltaY, ctrlKey: true, bubbles: true, clientX: e.clientX, clientY: e.clientY }));
});
addEventListener('keydown', e => {
  const root = document.querySelector('.root');
  // The browser's own shortcuts: find, print, reload, save, open.
  if ((e.ctrlKey || e.metaKey) && 'fgprso'.includes(e.key.toLowerCase()) || e.key === 'F5' || e.key === 'F3') e.preventDefault();
  if (root && e.target === document.body) root.dispatchEvent(new KeyboardEvent('keydown', e));
});
// Zooming would only blur the page.
addEventListener('wheel', e => { if (e.ctrlKey) e.preventDefault(); }, { passive: false });
