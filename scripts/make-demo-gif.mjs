// Builds docs/demo/tilework.gif from the browser simulation docs/demo/index.html.
//
// Runs Microsoft Edge headless and drives it over the DevTools protocol with
// Node's built-in WebSocket. Every step is a real pointer or click event on the
// page; nothing is visible on screen. Frames are then assembled by
// scripts/make-demo-gif.py (Pillow).
//
// Usage: node scripts/make-demo-gif.mjs
// Optional env: TILEWORK_EDGE (path to msedge.exe), TILEWORK_GIF_TMP (temp profile
// and frame folder, default: <os temp>/tilework-gif).

import { spawn, execFile, execFileSync } from 'node:child_process';
import { mkdir, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..');
const demoUrl = pathToFileURL(path.join(repo, 'docs', 'demo', 'index.html')).href;
const gifPath = path.join(repo, 'docs', 'demo', 'tilework.gif');
const pyScript = path.join(here, 'make-demo-gif.py');
const edgePath = process.env.TILEWORK_EDGE || 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const tmpRoot = process.env.TILEWORK_GIF_TMP || path.join(os.tmpdir(), 'tilework-gif');
const profileDir = path.join(tmpRoot, 'profile');
const framesDir = path.join(tmpRoot, 'frames');
const manifestPath = path.join(tmpRoot, 'manifest.json');

const VIEWPORT = { width: 1200, height: 900 };
const T0 = Date.now();
const log = msg => console.log(`[${((Date.now() - T0) / 1000).toFixed(1)}s] ${msg}`);

await rm(profileDir, { recursive: true, force: true });
await rm(framesDir, { recursive: true, force: true });
await mkdir(framesDir, { recursive: true });

// 1. Start Edge headless with a temporary profile; keep the child handle to close only it.
const edge = spawn(edgePath, [
  '--headless=new',
  '--remote-debugging-port=0',
  '--remote-allow-origins=*',
  `--user-data-dir=${profileDir}`,
  '--no-first-run',
  '--no-default-browser-check',
  '--disable-extensions',
  '--disable-gpu',
  '--hide-scrollbars',
  `--window-size=${VIEWPORT.width},${VIEWPORT.height}`,
  'about:blank',
], { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true });

const browserWs = await new Promise((resolve, reject) => {
  let buf = '';
  const timer = setTimeout(() => reject(new Error('Edge printed no DevTools address')), 30000);
  edge.stderr.on('data', chunk => {
    buf += chunk.toString();
    const m = buf.match(/DevTools listening on (ws:\/\/\S+)/);
    if (m) { clearTimeout(timer); resolve(m[1]); }
  });
  edge.on('exit', code => { clearTimeout(timer); reject(new Error(`Edge exited early (${code})`)); });
});
const port = new URL(browserWs).port;
log(`Edge started (pid ${edge.pid}), DevTools port ${port}`);

// 2. Attach to the page target.
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = targets.find(t => t.type === 'page');
if (!page) throw new Error('no page target');

const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((res, rej) => { ws.onopen = res; ws.onerror = rej; });

let nextId = 0;
const pending = new Map();
const eventWaiters = [];
ws.onmessage = ev => {
  const msg = JSON.parse(ev.data);
  if (msg.id) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p.reject(new Error(`${p.method}: ${JSON.stringify(msg.error)}`));
    else p.resolve(msg.result);
  } else if (msg.method) {
    for (const w of [...eventWaiters]) if (w.method === msg.method) { eventWaiters.splice(eventWaiters.indexOf(w), 1); w.resolve(msg.params); }
  }
};
const send = (method, params = {}) => new Promise((resolve, reject) => {
  const id = ++nextId;
  pending.set(id, { resolve, reject, method });
  ws.send(JSON.stringify({ id, method, params }));
});
const eventOnce = method => new Promise(resolve => eventWaiters.push({ method, resolve }));
const evaluate = async expression => {
  const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error(`page error: ${r.exceptionDetails.text}`);
  return r.result.value;
};

await send('Page.enable');
await send('Runtime.enable');
await send('Emulation.setDeviceMetricsOverride', { ...VIEWPORT, deviceScaleFactor: 1, mobile: false });
const loaded = eventOnce('Page.loadEventFired');
await send('Page.navigate', { url: demoUrl });
await loaded;
const ready = await evaluate(`document.getElementById('app').dataset.ready === '1'`);
if (!ready) throw new Error('demo did not initialise');
log('demo loaded');

// 3. Helpers: element geometry, real mouse input, screenshots of the demo panel.
const rectOf = sel => evaluate(`(() => { const e = document.querySelector(${JSON.stringify(sel)}); if (!e) return null;
  const r = e.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; })()`);
const windowsInfo = () => evaluate(`[...document.querySelectorAll('.window[data-window-id]')].map(w => {
  const r = w.getBoundingClientRect(); return { id: w.dataset.windowId, sel: w.classList.contains('sel'),
  x: r.left, y: r.top, w: r.width, h: r.height }; })`);
const hintText = () => evaluate(`document.querySelector('#preview .preview-hint')?.textContent || ''`);
const statusText = () => evaluate(`document.getElementById('status').textContent`);

const mouse = (type, x, y, pressed) => send('Input.dispatchMouseEvent', {
  type, x, y,
  button: pressed || type === 'mouseReleased' ? 'left' : 'none',
  buttons: pressed ? 1 : 0,
  clickCount: type === 'mouseMoved' ? 0 : 1,
});
async function clickAt(sel) {
  const r = await rectOf(sel);
  const x = r.x + r.w / 2, y = r.y + r.h / 2;
  await mouse('mouseMoved', x, y, false);
  await mouse('mousePressed', x, y, true);
  await mouse('mouseReleased', x, y, false);
}

// The GIF shows the simulated desktop only (windows, titles, taskbar), no buttons or status lines.
const screenRect = await rectOf('#screen');
const clip = { x: Math.floor(screenRect.x), y: Math.floor(screenRect.y), width: Math.ceil(screenRect.w), height: Math.ceil(screenRect.h) };

// Visible text in the desktop is German in the demo. Translate it at runtime (the page itself is not
// edited) before every capture, because the page re-renders German text on each change.
const TRANSLATE_IN_PAGE = `(() => {
  const exact = {
    'Browser': 'Browser', 'Editor': 'Editor', 'Terminal': 'Terminal', 'Discord': 'Discord',
    'Dateien': 'Files', 'Notizen': 'Notes', 'Musik': 'Music', 'Chat': 'Chat', 'Mail': 'Mail',
    'Kalender': 'Calendar', 'Monitor': 'Monitor', 'Projekt': 'Project',
    'Hauptbereich': '', 'Tilework': 'Tilework', '⊞': '⊞', '◫': '◫',
    'Desktop-Simulation ◫': 'Simulation ◫',
    'Noch keine Fenster – mit „+ Neues Fenster“ beginnen.': 'No windows yet. Click “+ New window” to start.',
    'Nur das Zielfenster links unterteilen': 'Split only the target window on the left',
    'Nur das Zielfenster rechts unterteilen': 'Split only the target window on the right',
    'Nur das Zielfenster oben unterteilen': 'Split only the target window at the top',
    'Nur das Zielfenster unten unterteilen': 'Split only the target window at the bottom',
    'Fenster tauschen': 'Swap windows',
    'Neue durchgehende Zone': 'New full-length zone',
  };
  const translate = s => {
    if (Object.prototype.hasOwnProperty.call(exact, s)) return exact[s];
    let m = s.match(/^(\\d+) Fenster$/); if (m) return m[1] + (m[1] === '1' ? ' window' : ' windows');
    if (/^Unterteilung · Ebene \\d+$/.test(s)) return '';
    return s;
  };
  const screen = document.getElementById('screen');
  const walker = document.createTreeWalker(screen, NodeFilter.SHOW_TEXT);
  const nodes = []; while (walker.nextNode()) nodes.push(walker.currentNode);
  for (const n of nodes) { const t = n.nodeValue.trim(); if (t) n.nodeValue = n.nodeValue.replace(t, translate(t)); }
  const left = nodes.map(n => n.nodeValue.trim()).filter(t => /[äöüÄÖÜß]|Fenster|Zone|Ebene|Unterteilung|Hauptbereich|Dateien|tauschen|Zielfenster|Noch keine/.test(t));
  return left;
})()`;

const HIDE_OLD_LABELS = `(() => {
  document.querySelectorAll('#canvas .window .titlebar span, #canvas .window .body *').forEach(e => { e.style.visibility = 'hidden'; });
  return true;
})()`;

async function translateVisible() {
  const leftover = await evaluate(TRANSLATE_IN_PAGE);
  if (leftover.length) throw new Error(`untranslated text on screen: ${JSON.stringify(leftover)}`);
}

const manifest = { width: clip.width, height: clip.height, frames: [] };
let frameNo = 0;
async function shot(label, durationMs, cursor = null) {
  await translateVisible();
  const { data } = await send('Page.captureScreenshot', { format: 'png', clip: { ...clip, scale: 1 } });
  const file = path.join(framesDir, `${String(frameNo++).padStart(2, '0')}-${label}.png`);
  await writeFile(file, Buffer.from(data, 'base64'));
  manifest.frames.push({
    file,
    label,
    durationMs,
    cursor: cursor ? { x: cursor.x - clip.x, y: cursor.y - clip.y } : null,
  });
  log(`frame ${label}`);
}

// 4. Scene: clear the demo, then add five windows one after another with real clicks.
await clickAt('#reset');
const emptyStatus = await statusText();
await shot('empty', 1400);

const addDurations = [1000, 1000, 1000, 1000, 2000];
for (let i = 0; i < 5; i++) {
  await clickAt('#add');
  const count = await evaluate(`document.querySelectorAll('.window[data-window-id]').length`);
  if (count !== i + 1) throw new Error(`expected ${i + 1} windows, found ${count}`);
  await shot(`add-${i + 1}`, addDurations[i]);
}

// 5. Drag: press the title bar of the newly selected window and move it over a side
//    of another window until the drop preview names a split of that single window.
const wins = await windowsInfo();
const source = wins.find(w => w.sel);
const others = wins.filter(w => w.id !== source.id);
const sourceGrab = { x: source.x + 70, y: source.y + 14 };
await mouse('mouseMoved', sourceGrab.x, sourceGrab.y, false);
await mouse('mousePressed', sourceGrab.x, sourceGrab.y, true);
await shot('press', 900, sourceGrab);

let chosen = null;
let at = sourceGrab;
const steps = 12;
search: for (const t of others) {
  const points = [
    { x: t.x + t.w * 0.88, y: t.y + t.h * 0.5 },
    { x: t.x + t.w * 0.12, y: t.y + t.h * 0.5 },
    { x: t.x + t.w * 0.5, y: t.y + t.h * 0.88 },
  ];
  for (const p of points) {
    // Move in small steps so pointermove fires along the way, like a real drag.
    for (let s = 1; s <= steps; s++) {
      const x = at.x + ((p.x - at.x) * s) / steps;
      const y = at.y + ((p.y - at.y) * s) / steps;
      await mouse('mouseMoved', x, y, true);
    }
    at = p;
    const hint = await hintText();
    if (hint.startsWith('Nur das Zielfenster')) { chosen = { target: t.id, point: p, hint }; break search; }
  }
}
if (!chosen) throw new Error('no split preview found for any target');
log(`preview: ${chosen.hint}`);
// The dimmed old labels would overlap the preview labels, so hide the old window text during the preview.
await evaluate(HIDE_OLD_LABELS);
await shot('preview', 2200, chosen.point);

// 6. Release: the layout changes, the preview disappears.
await mouse('mouseReleased', chosen.point.x, chosen.point.y, false);
const finalStatus = await statusText();
const finalCount = await evaluate(`document.querySelectorAll('.window[data-window-id]').length`);
const previewLeft = await evaluate(`!!document.querySelector('#preview')`);
if (previewLeft) throw new Error('preview still visible after release');
log(`released: ${finalStatus} (${finalCount} windows)`);
await shot('released', 3200);

// 7. Shut down: close the page session and only the Edge process started above.
ws.close();
await new Promise(resolve => execFile('taskkill', ['/PID', String(edge.pid), '/T', '/F'], () => resolve()));
log('Edge closed');

await writeFile(manifestPath, JSON.stringify({ ...manifest, emptyStatus, finalStatus }, null, 2));
execFileSync('python', ['-X', 'utf8', '-I', pyScript, manifestPath, gifPath], { stdio: 'inherit' });
log(`done: ${gifPath}`);
