// The window is drawn on animation frames, which stop while it is hidden or minimized. Without this, a window that
// was just closed could not take in the last key presses.
const nextFrame = window.requestAnimationFrame.bind(window);
window.requestAnimationFrame = (draw) => {
  let drawn = false;
  const once = () => { if (!drawn) { drawn = true; draw(performance.now()); } };
  setTimeout(once, 100);
  return nextFrame(once);
};

// Keys that work anywhere in the window. The app listens through window.diaryKeys.
addEventListener('keydown', (event) => {
  const key = event.key.toLowerCase();
  const ctrl = event.ctrlKey && !event.altKey && !event.shiftKey;
  const tell = (name) => { event.preventDefault(); window.diaryKeys?.(name); };
  if (ctrl && key === 'n') return tell('new');
  if (ctrl && key === 'e') return tell('edit');
  if (key === 'escape') return tell('escape');
  if (ctrl && key === 'f') {
    event.preventDefault();
    document.getElementById('search')?.select();
  }
  if (event.target.id === 'body' && ctrl && (key === 'b' || key === 'i')) {
    event.preventDefault();
    diaryFormat(key === 'b' ? 'bold' : 'italic');
  }
  // Loading the page again would lose the window's state.
  if (key === 'f5' || (event.ctrlKey && (key === 'r' || key === 'p'))) event.preventDefault();
}, true);

addEventListener('contextmenu', (event) => {
  if (!event.target.closest('input, textarea') && getSelection().isCollapsed) event.preventDefault();
});
// Dropping a file or link would leave the page.
addEventListener('dragover', (event) => event.preventDefault());
addEventListener('drop', (event) => { if (!event.target.closest('input, textarea')) event.preventDefault(); });

// The formatting buttons. Typing the change in, rather than setting it, keeps undo working.
function diaryFormat(kind) {
  const box = document.getElementById('body');
  if (!box) return;
  box.focus();
  const { selectionStart: start, selectionEnd: end, value } = box;
  const picked = value.slice(start, end);
  const insert = (text, from, to) => {
    if (text) document.execCommand('insertText', false, text);
    else document.execCommand('delete');
    box.setSelectionRange(from, to);
  };
  const wraps = { bold: '**', italic: '*', code: '`' };
  if (wraps[kind]) {
    const mark = wraps[kind];
    const size = mark.length;
    const wrapped = picked.length > 2 * size && picked.startsWith(mark) && picked.endsWith(mark)
      && !(kind === 'italic' && picked.startsWith('**'));
    if (wrapped) return insert(picked.slice(size, -size), start, end - 2 * size);
    return insert(mark + picked + mark, start + size, end + size);
  }
  if (kind === 'time') {
    const text = new Date().toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' }) + ' ';
    return insert(text, start + text.length, start + text.length);
  }
  // The rest go at the start of every line that is touched.
  const prefix = { heading: '### ', list: '- ', task: '- [ ] ', quote: '> ' }[kind];
  const from = value.lastIndexOf('\n', start - 1) + 1;
  const next = value.indexOf('\n', end);
  const to = next === -1 ? value.length : next;
  const lines = value.slice(from, to).split('\n');
  const on = lines.every((line) => line.startsWith(prefix));
  const text = lines.map((line) => on ? line.slice(prefix.length) : prefix + line).join('\n');
  box.setSelectionRange(from, to);
  const caret = from + text.length;
  insert(text, lines.length > 1 ? from : caret, caret);
}
