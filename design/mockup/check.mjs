/* Drives the mockup in a real browser and fails on a script error or a dead control.
 *   node design/mockup/check.mjs            needs Edge or Chrome; set BROWSER to override
 *   SHOTS=dir node design/mockup/check.mjs  also saves a picture of every screen */

import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const browser = process.env.BROWSER || [
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
].find(existsSync);
if (!browser) throw new Error('no browser found; set BROWSER');

const page = pathToFileURL(join(dirname(fileURLToPath(import.meta.url)), 'index.html')).href;
const profile = mkdtempSync(join(tmpdir(), 'mockup-'));
const child = spawn(browser, ['--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
  '--remote-debugging-port=0', `--user-data-dir=${profile}`, ...(process.env.CI ? ['--no-sandbox'] : []), 'about:blank'], { stdio: ['ignore', 'ignore', 'pipe'] });
const endpoint = await new Promise((resolve, reject) => {
  let text = '';
  child.stderr.on('data', (chunk) => {
    text += chunk;
    const found = text.match(/DevTools listening on (ws:\/\/\S+)/);
    if (found) resolve(found[1]);
  });
  child.on('exit', () => reject(new Error(`browser exited: ${text.slice(-500)}`)));
});

const port = new URL(endpoint).port;
const targets = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const ws = new WebSocket(targets.find((t) => t.type === 'page').webSocketDebuggerUrl);
await new Promise((resolve) => { ws.onopen = resolve; });

let id = 0;
const pending = new Map();
const errors = [];
ws.onmessage = ({ data }) => {
  const message = JSON.parse(data);
  if (message.id) { pending.get(message.id)(message); pending.delete(message.id); return; }
  if (message.method === 'Runtime.exceptionThrown') errors.push(message.params.exceptionDetails.exception?.description ?? 'exception');
  if (message.method === 'Runtime.consoleAPICalled' && message.params.type === 'error') errors.push(message.params.args.map((a) => a.value).join(' '));
};
const send = (method, params = {}) => new Promise((resolve, reject) => {
  pending.set(++id, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
  ws.send(JSON.stringify({ id, method, params }));
});
const run = async (expression) => {
  const out = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true });
  if (out.exceptionDetails) throw new Error(`${expression}: ${out.exceptionDetails.exception?.description}`);
  return out.result.value;
};
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const size = (width, height) => send('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
const open = async (suffix) => {
  await send('Page.navigate', { url: 'about:blank' });
  await send('Page.navigate', { url: page + suffix });
  for (let i = 0; i < 100 && !(await run('!!document.querySelector("#app > div")').catch(() => false)); i += 1) await wait(50);
};
const centre = (selector) => run(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()`);
const mouse = (type, x, y) => send('Input.dispatchMouseEvent', { type, x, y, button: 'left', buttons: type === 'mouseReleased' ? 0 : 1, clickCount: 1 });
const click = async (selector) => {
  await run(`document.querySelector(${JSON.stringify(selector)}).scrollIntoView({ block: 'center' })`);
  const [x, y] = await centre(selector);
  await mouse('mousePressed', x, y);
  await mouse('mouseReleased', x, y);
};

const failures = [];
const expect = (what, ok) => { console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`); if (!ok) failures.push(what); };

await send('Runtime.enable');
await send('Page.enable');
await size(1440, 900);

const SCREENS = ['', 'overview', 'device', 'workflow', 'runs', 'alerts', 'connections'];
for (const name of SCREENS) {
  for (const width of [1440, 390]) {
    await size(width, 900);
    await open(`?still=1&demo=alarm#/${name}`);
    const overflow = await run('document.documentElement.scrollWidth - innerWidth');
    expect(`${name || 'home'} at ${width}px renders without sideways scrolling`, overflow <= 0);
    if (process.env.SHOTS && width === 1440) {
      mkdirSync(process.env.SHOTS, { recursive: true });
      const height = await run('document.documentElement.scrollHeight');
      await size(width, Math.max(900, height));
      const shot = await send('Page.captureScreenshot', { format: 'png' });
      writeFileSync(join(process.env.SHOTS, `${name || 'home'}.png`), Buffer.from(shot.data, 'base64'));
    }
  }
}
await size(1440, 900);

/* The whole story, live: overheat, wait for the hold, watch the run finish. */
await open('#/overview');
await click('[data-act="heat"]');
await wait(14000);
expect('overheating raises an alert and finishes a run', await run('sim.runs.length === 1 && sim.alerts[0].asset === "TT-201"'));
await click('[data-node="tt"]');
await wait(200);
expect('a device on the map opens its page', await run('location.hash === "#/device"'));
const [cx, cy] = await centre('[data-chart="dev"] svg');
await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: cx, y: cy });
await wait(100);
expect('hovering the chart shows a reading', await run('!document.querySelector("[data-chart=dev] .tip").hidden'));

await open('?still=1#/workflow');
const before = await run('layout.ticket.join()');
const [nx, ny] = await centre('[data-key="ticket"]');
await mouse('mousePressed', nx, ny);
await mouse('mouseMoved', nx - 40, ny + 90);
await mouse('mouseReleased', nx - 40, ny + 90);
expect('a workflow step can be dragged', (await run('layout.ticket.join()')) !== before);
expect('the pressed step is inspected', await run('document.querySelector(".inspector b").textContent === "Open service ticket"'));

await open('?still=1&demo=alarm#/runs');
await click('[data-step="telegram"]');
expect('a step of a run shows its payload', await run('document.querySelector("[data-bind=payload]").textContent.includes("delivered")'));

await open('?still=1&demo=alarm#/alerts');
await click('[data-to="acknowledged"]');
expect('an alert can be acknowledged', await run('sim.alerts[0].state === "acknowledged"'));

await open('?still=1#/connections');
await click('[data-open]');
await click('[data-test]');
await wait(1500);
expect('a connection test lists its steps', await run('document.querySelectorAll(".teststeps li").length === 3'));

/* The page redraws while the plant runs; a click that spans a redraw must still land. */
await open('?demo=alarm#/runs');
await run('document.querySelector("[data-step=read]").scrollIntoView({ block: "center" })');
const [rx, ry] = await centre('[data-step="read"]');
await mouse('mousePressed', rx, ry);
await wait(700);
await mouse('mouseReleased', rx, ry);
await wait(100);
expect('a slow click lands while the page is live', await run('document.querySelector("[data-bind=sname]").textContent === "Read TT-201"'));

await open('?demo=alarm#/workflow');
await run('window.firstWire = document.querySelector(".links path")');
await wait(700);
expect('the workflow lines are not redrawn while nothing changes', await run('window.firstWire.isConnected'));

expect(`no script errors${errors.length ? `: ${errors[0]}` : ''}`, errors.length === 0);

ws.close();
child.kill();
await wait(500);
try { rmSync(profile, { recursive: true, force: true }); } catch { /* the browser may still hold a file */ }
process.exit(failures.length ? 1 : 0);
