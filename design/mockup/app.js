/* Clickable mockup of the web app. No build step, no network: open index.html.
 * One simulated plant drives every screen, so a change on one is seen on all of them.
 * All names, hosts and values are invented sample data. */

'use strict';

const LIMIT = 80;
const HOLD = 60; // seconds above the limit before the workflow acts
const TICK = 2.5; // simulated seconds per tick
const BASE_TIME = 14 * 3600 + 2 * 60;

const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];
const clock = (s) => {
  const at = Math.floor(BASE_TIME + s);
  const v = ((at % 86400) + 86400) % 86400;
  const time = [v / 3600, (v / 60) % 60, v % 60].map((n) => String(Math.floor(n)).padStart(2, '0')).join(':');
  return at < 0 ? `yesterday ${time}` : time;
};
const cap = (word) => word[0].toUpperCase() + word.slice(1);

const ICONS = {
  plc: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M7 9h2M11 9h2M15 9h2M7 15h10"/>',
  meter: '<circle cx="12" cy="12" r="9"/><path d="M12 12l4-4M7 16h10"/>',
  wave: '<path d="M2 12h4l3-7 4 14 3-9 2 2h4"/>',
  branch: '<path d="M6 3v6a6 6 0 006 6h6M6 9v12M15 12l3 3-3 3"/>',
  ticket: '<path d="M4 7h16v4a2 2 0 000 4v3H4v-3a2 2 0 000-4z"/><path d="M14 7v11"/>',
  send: '<path d="M21 3L3 11l7 2 2 7z"/><path d="M10 13l5-4"/>',
  stop: '<circle cx="12" cy="12" r="9"/><path d="M8 12h8"/>',
  map: '<circle cx="5" cy="6" r="2"/><circle cx="5" cy="18" r="2"/><circle cx="19" cy="12" r="2"/><path d="M7 6c6 0 4 6 10 6M7 18c6 0 4-6 10-6"/>',
  flow: '<rect x="3" y="3" width="7" height="6" rx="1"/><rect x="14" y="15" width="7" height="6" rx="1"/><path d="M10 6h5a2 2 0 012 2v7"/>',
  runs: '<path d="M4 6h9M8 12h10M12 18h8"/>',
  bell: '<path d="M6 16V10a6 6 0 0112 0v6l2 2H4z"/><path d="M10 21h4"/>',
  plug: '<path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 01-12 0zM12 17v4"/>',
  moon: '<path d="M20 14a8 8 0 01-10-10 8 8 0 1010 10z"/>',
};
const icon = (name, size = 18) =>
  `<svg class="i" width="${size}" height="${size}" viewBox="0 0 24 24" aria-hidden="true">${ICONS[name]}</svg>`;

/* Writes only what changed. Replacing a node under the pointer loses the click, and restarts
 * the movement along a line. */
function html(element, markup) {
  if (element.written === markup) return;
  element.written = markup;
  element.innerHTML = markup;
}

/* ------------------------------------------------------------------ the plant */

const sim = {
  t: 0,
  temp: 74.2,
  target: 74.2,
  over: 0,
  fired: false,
  speed: 1,
  hist: [],
  run: null,
  runs: [],
  alerts: [
    { id: 'a2', title: 'Meter gateway unreachable', asset: 'EM-07', sev: 'warn', state: 'open', at: -1320, note: 'No answer for 3 polls' },
    { id: 'a1', title: 'Pump vibration high', asset: 'P-101', sev: 'warn', state: 'resolved', at: -86000, note: 'Resolved by A. Rivera' },
  ],
  listeners: new Set(),
};

let seed = 7;
const noise = () => ((seed = (seed * 48271) % 2147483647) / 2147483647 - 0.5);

/* What one run does, in ticks after it starts. `ms` is what the step took. */
const PLAN = [
  { key: 'read', at: 0, end: 1, ms: 14, offset: 0 },
  { key: 'normalize', at: 1, end: 2, ms: 1, offset: 14 },
  { key: 'condition', at: 2, end: 3, ms: 1, offset: 15 },
  { key: 'ticket', at: 3, end: 9, ms: 2412, offset: 16 },
  { key: 'telegram', at: 9, end: 11, ms: 230, offset: 2428 },
];

const STEPS = {
  read: { title: 'Read TT-201', sub: 'Chiller PLC · holding 40001 · every 5 s', icon: 'plc', kind: 'Trigger' },
  normalize: { title: 'Scale to °C', sub: 'raw ÷ 10', icon: 'wave', kind: 'Transform' },
  condition: { title: `Above ${LIMIT} °C?`, sub: `for ${HOLD} s`, icon: 'branch', kind: 'Condition' },
  ticket: { title: 'Open service ticket', sub: 'CRM · POST /tickets', icon: 'ticket', kind: 'Action' },
  telegram: { title: 'Tell maintenance', sub: 'Telegram · on-call group', icon: 'send', kind: 'Notify' },
  end: { title: 'End quietly', sub: 'nothing is sent', icon: 'stop', kind: 'End' },
};

function startRun() {
  const n = 41 + sim.runs.length;
  sim.run = { id: `run_00${n}`, started: sim.t, tick: 0, value: sim.temp, done: false };
  sim.alerts.unshift({ id: `a${n}`, title: 'Supply temperature high', asset: 'TT-201', sev: 'danger', state: 'open', at: sim.t, note: `${sim.temp.toFixed(1)} °C, limit ${LIMIT}` });
}

function stepState(run, key) {
  const step = PLAN.find((s) => s.key === key);
  if (!run || !step) return 'idle';
  if (run.tick >= step.end) return 'ok';
  if (run.tick >= step.at) return key === 'ticket' && run.tick >= 5 ? 'retry' : 'run';
  return 'wait';
}

function tick() {
  sim.t += TICK;
  sim.temp += (sim.target - sim.temp) * 0.11 + noise() * 0.35;
  if (sim.temp > LIMIT) sim.over += TICK;
  else sim.over = 0;
  if (sim.temp < LIMIT - 2) sim.fired = false;
  if (!sim.fired && sim.over >= HOLD) {
    sim.fired = true;
    startRun();
  }
  if (sim.run && !sim.run.done) {
    sim.run.tick += 1;
    if (sim.run.tick >= PLAN.at(-1).end) {
      sim.run.done = true;
      sim.runs.unshift(sim.run);
    }
  }
  sim.hist.push({ t: sim.t, v: sim.temp });
  if (sim.hist.length > 120) sim.hist.shift();
  sim.listeners.forEach((fn) => fn());
}

const alarm = () => sim.temp > LIMIT;
const heat = () => { sim.target = 85.5; refresh(); };
const cool = () => { sim.target = 74.2; refresh(); };
const refresh = () => sim.listeners.forEach((fn) => fn());

/* ------------------------------------------------------------------ pieces */

function simButtons() {
  return `<div class="simbar" role="group" aria-label="Simulation">
    <span class="simlabel">Simulate</span>
    <button class="btn hot" data-act="heat">Overheat the chiller</button>
    <button class="btn" data-act="cool">Restore cooling</button>
    <span class="simstate" data-bind="simstate"></span>
  </div>`;
}

function simText() {
  if (sim.run && !sim.run.done) return 'Workflow is running';
  if (alarm() && !sim.fired) return `Above ${LIMIT} °C for ${Math.round(sim.over)} of ${HOLD} s`;
  if (alarm()) return 'Alarm handled, still hot';
  return 'Normal operation';
}

/* The signature picture: what is connected to what, and what is moving through it. */
function topology(compact) {
  const node = (id, x, y, w, ic, title, sub, href) => `
    <g class="tnode" data-node="${id}" transform="translate(${x},${y})" ${href ? `data-href="${href}" tabindex="0" role="link" aria-label="${title}"` : ''}>
      <rect width="${w}" height="64" rx="6"/>
      <g transform="translate(14,22)" class="ticon">${icon(ic, 20)}</g>
      <text x="44" y="27" class="tt">${title}</text>
      <text x="44" y="46" class="ts" data-sub="${id}">${sub}</text>
    </g>`;
  const edge = (id, d) => `<path class="wire" data-edge="${id}" d="${d}"/><path class="flow" data-flow="${id}" d="${d}"/>`;
  return `<svg class="topo" viewBox="0 0 1000 ${compact ? 300 : 340}" role="img" aria-label="Devices feed a workflow that opens tickets and sends messages">
    <text x="20" y="18" class="lane">PLANT · read only</text>
    <text x="400" y="18" class="lane">WORKFLOW</text>
    <text x="760" y="18" class="lane">SYSTEMS</text>
    ${edge('tt', 'M240 72 C320 72 320 142 400 142')}
    ${edge('pt', 'M240 162 C320 162 320 158 400 158')}
    ${edge('em', 'M240 252 C320 252 320 174 400 174')}
    ${edge('crm', 'M600 148 C680 148 680 102 760 102')}
    ${edge('tg', 'M600 168 C680 168 680 222 760 222')}
    ${node('tt', 20, 40, 220, 'plc', 'TT-201 supply temp', '74.2 °C', '#/device')}
    ${node('pt', 20, 130, 220, 'plc', 'PT-202 pressure', '3.1 bar')}
    ${node('em', 20, 220, 220, 'meter', 'EM-07 energy meter', 'no answer')}
    ${node('wf', 400, 126, 200, 'flow', 'High temperature', 'watching', '#/workflow')}
    ${node('crm', 760, 70, 220, 'ticket', 'Service desk CRM', 'REST · healthy', '#/connections')}
    ${node('tg', 760, 190, 220, 'send', 'Telegram on-call', 'ready', '#/connections')}
  </svg>`;
}

function updateTopology(root) {
  const hot = alarm();
  const run = sim.run;
  const set = (sel, cls, on) => $$(sel, root).forEach((e) => e.classList.toggle(cls, on));
  const acting = run && !run.done;
  set('[data-node="tt"]', 'bad', hot);
  set('[data-edge="tt"],[data-flow="tt"]', 'bad', hot);
  set('[data-node="em"]', 'off', true);
  set('[data-edge="em"],[data-flow="em"]', 'off', true);
  set('[data-node="wf"]', 'busy', acting);
  const ticket = stepState(run, 'ticket');
  const tg = stepState(run, 'telegram');
  set('[data-flow="crm"],[data-edge="crm"]', 'live', ticket === 'run' || ticket === 'retry');
  set('[data-flow="tg"],[data-edge="tg"]', 'live', tg === 'run');
  set('[data-flow="crm"],[data-flow="tg"]', 'quiet', !(acting));
  set('[data-node="crm"]', 'warned', ticket === 'retry');
  set('[data-node="crm"]', 'good', ticket === 'ok' && hot);
  set('[data-node="tg"]', 'good', tg === 'ok' && hot);
  const sub = (id, text) => { const e = $(`[data-sub="${id}"]`, root); if (e) e.textContent = text; };
  sub('tt', `${sim.temp.toFixed(1)} °C`);
  sub('pt', `${(3.1 + (sim.temp - 74) * 0.012).toFixed(2)} bar`);
  sub('wf', acting ? 'running…' : sim.over > 0 && !sim.fired ? `holding ${Math.round(sim.over)}/${HOLD} s` : 'watching');
  sub('crm', ticket === 'retry' ? '503, retrying' : ticket === 'run' ? 'sending ticket' : ticket === 'ok' && hot ? 'ticket CRM-1042' : 'REST · healthy');
  sub('tg', tg === 'run' ? 'sending' : tg === 'ok' && hot ? 'delivered' : 'ready');
}

/* One series, one axis, the limit drawn where it matters. */
function chart(id, w, h) {
  return `<div class="chart" data-chart="${id}">
    <svg viewBox="0 0 ${w} ${h}" data-w="${w}" data-h="${h}" role="img" aria-label="Supply temperature over the last five minutes"></svg>
    <div class="tip" hidden></div>
  </div>`;
}

function drawChart(box) {
  const svg = $('svg', box);
  const w = +svg.dataset.w;
  const h = +svg.dataset.h;
  const pad = { l: 36, r: 12, t: 10, b: 22 };
  const min = 68;
  const max = 92;
  const x = (i) => pad.l + (i / 119) * (w - pad.l - pad.r);
  const y = (v) => pad.t + (1 - (Math.min(max, Math.max(min, v)) - min) / (max - min)) * (h - pad.t - pad.b);
  const offset = 120 - sim.hist.length;
  const line = sim.hist.map((p, i) => `${i ? 'L' : 'M'}${x(i + offset).toFixed(1)} ${y(p.v).toFixed(1)}`).join('');
  const area = sim.hist.length ? `${line}L${x(119)} ${y(LIMIT)}L${x(offset)} ${y(LIMIT)}Z` : '';
  const grid = [70, 75, 80, 85, 90]
    .map((v) => `<line class="grid" x1="${pad.l}" x2="${w - pad.r}" y1="${y(v)}" y2="${y(v)}"/><text class="axis" x="${pad.l - 6}" y="${y(v) + 4}" text-anchor="end">${v}</text>`)
    .join('');
  const id = box.dataset.chart;
  const last = sim.hist.at(-1);
  svg.innerHTML = `<defs><clipPath id="over-${id}"><rect x="0" y="0" width="${w}" height="${y(LIMIT)}"/></clipPath></defs>
    ${grid}
    <path class="excess" d="${area}" clip-path="url(#over-${id})"/>
    <line class="limit" x1="${pad.l}" x2="${w - pad.r}" y1="${y(LIMIT)}" y2="${y(LIMIT)}"/>
    <text class="limitlabel" x="${pad.l + 4}" y="${y(LIMIT) - 5}">limit ${LIMIT} °C</text>
    <path class="series" d="${line}"/>
    <path class="series over" d="${line}" clip-path="url(#over-${id})"/>
    ${last ? `<circle class="head ${alarm() ? 'bad' : ''}" cx="${x(119)}" cy="${y(last.v)}" r="4.5"/>` : ''}
    <line class="cross" y1="${pad.t}" y2="${h - pad.b}" x1="-9" x2="-9"/>
    <text class="axis" x="${pad.l}" y="${h - 6}">5 min ago</text>
    <text class="axis" x="${w - pad.r}" y="${h - 6}" text-anchor="end">now</text>`;
  if (box.hoverAt != null) showTip(box, box.hoverAt);
}

function showTip(box, fraction) {
  const svg = $('svg', box);
  const w = +svg.dataset.w;
  const vx = fraction * w;
  const i = Math.round(((vx - 36) / (w - 48)) * 119) - (120 - sim.hist.length);
  const p = sim.hist[i];
  const tip = $('.tip', box);
  if (!p) { tip.hidden = true; return; }
  const line = $('.cross', svg);
  line.setAttribute('x1', vx);
  line.setAttribute('x2', vx);
  tip.hidden = false;
  tip.style.left = `${fraction * 100}%`;
  tip.classList.toggle('flip', fraction > 0.7);
  tip.innerHTML = `<b>${p.v.toFixed(1)} °C</b><span>${clock(p.t)}</span>`;
}

function waterfall(run, selected) {
  const total = 2700;
  const bar = (from, ms, cls) => `<i class="bar ${cls}" style="left:${(from / total) * 100}%;width:max(3px,${(ms / total) * 100}%)"></i>`;
  return PLAN.map((s) => {
    const done = stepState(run, s.key);
    let bars = '';
    if (done === 'ok' && s.key === 'ticket') bars = bar(16, 180, 'bad') + bar(196, 2000, 'wait') + bar(2196, 232, 'ok');
    else if (done === 'ok') bars = bar(s.offset, s.ms, 'ok');
    else if (done === 'run' || done === 'retry') bars = bar(s.offset, 160, 'run');
    return `<button class="wrow ${selected === s.key ? 'on' : ''}" data-step="${s.key}">
      <span class="wname">${icon(STEPS[s.key].icon, 16)}${STEPS[s.key].title}</span>
      <span class="wtrack">${bars}</span>
      <span class="wms">${done === 'ok' ? `${s.ms.toLocaleString('en')} ms` : done === 'retry' ? 'retrying' : done === 'run' ? 'running' : ''}</span>
    </button>`;
  }).join('') + `<div class="waxis"><span></span><span class="ticks"><em>0</em><em>675 ms</em><em>1.35 s</em><em>2.0 s</em><em>2.7 s</em></span><span></span></div>`;
}

const PAYLOADS = {
  read: { in: '{ "register": 40001, "unit": 1 }', out: '{ "raw": 842 }' },
  normalize: { in: '{ "raw": 842 }', out: '{ "temperature": 84.2, "unit": "celsius" }' },
  condition: { in: '{ "temperature": 84.2, "limit": 80, "held_s": 60 }', out: '{ "result": true }' },
  ticket: { in: '{ "asset": "chiller-2",\n  "temperature": 84.2,\n  "authorization": "[redacted]" }', out: '{ "status": 201, "ticket_id": "CRM-1042" }', note: 'Attempt 1: 503 from CRM. Waited 2 s. Attempt 2: 201. Same idempotency key, so one ticket.' },
  telegram: { in: '{ "template": "high-temperature",\n  "ticket": "CRM-1042" }', out: '{ "delivered": true }' },
};

/* ------------------------------------------------------------------ screens */

const screens = {};

screens.home = () => ({
  bare: true,
  html: `
  <header class="lhead">
    <a class="brand" href="#/">${mark()}<span>AXTRELIA</span></a>
    <nav><a href="#/overview">Product tour</a><button class="btn icon" data-act="theme" aria-label="Switch theme">${icon('moon')}</button><a class="btn primary" href="#/overview">Sign in</a></nav>
  </header>
  <main class="land">
    <section class="hero">
      <h1>A hot chiller should open its own ticket.</h1>
      <p>AXTRELIA reads your plant, decides with a workflow you can see, and tells the systems your people already use. Press the button and watch one value travel the whole way.</p>
      <div class="cta">
        <button class="btn hot big" data-act="heat">Overheat the chiller</button>
        <button class="btn big" data-act="cool">Restore cooling</button>
        <span class="simstate" data-bind="simstate"></span>
      </div>
    </section>
    <section class="stage">
      <div class="stagetop"><span class="tag">LIVE DEMO · simulated data</span><span class="big-read" data-bind="temp"></span></div>
      ${topology(true)}
      ${chart('hero', 1000, 170)}
    </section>
    <section class="split">
      <div>
        <h2>Every run can be read back</h2>
        <p>What went in, what came out, how long it took, and what happened when the other side answered 503.</p>
        <a class="textlink" href="#/runs">Open the run viewer</a>
      </div>
      <div class="panel" data-bind="heroRun"></div>
    </section>
    <section class="facts">
      <h2>Built for plants that cannot afford surprises</h2>
      <dl>
        <div><dt>Devices are read, never written</dt><dd>Writes to industrial equipment are refused by the platform, not by a setting someone can flip.</dd></div>
        <div><dt>Secrets go in and do not come out</dt><dd>Credentials are encrypted when saved. No screen and no API returns them.</dd></div>
        <div><dt>One organization cannot see another</dt><dd>The database enforces it on every row, below the application.</dd></div>
        <div><dt>Every change has a name on it</dt><dd>Sensitive actions and refusals are written to an audit log that cannot be edited.</dd></div>
      </dl>
    </section>
    <footer>Early development. The name and the contracts are provisional.</footer>
  </main>`,
  update(root) {
    updateTopology(root);
    drawChart($('[data-chart="hero"]', root));
    const t = $('[data-bind="temp"]', root);
    t.innerHTML = `${sim.temp.toFixed(1)}<small>°C</small>`;
    t.classList.toggle('bad', alarm());
    const run = sim.run || { tick: 99, id: 'run_0040' };
    html($('[data-bind="heroRun"]', root), `<div class="ph"><b>${run.id}</b><span class="muted">High temperature ticket</span></div>${waterfall(run, 'ticket')}`);
  },
});

screens.overview = () => ({
  crumbs: ['Cooling loop', 'Overview'],
  html: `
    <div class="head"><div><h1>Cooling loop</h1><p>Plant North · what is connected, and what it is doing now</p></div>${simButtons()}</div>
    <div class="vitals" data-bind="vitals"></div>
    <section class="panel map">${topology(false)}</section>
    <div class="two">
      <section class="panel"><div class="ph"><b>TT-201 supply temperature</b><a class="textlink" href="#/device">Open device</a></div>${chart('ov', 640, 190)}</section>
      <section class="panel"><div class="ph"><b>What happened</b><a class="textlink" href="#/runs">All runs</a></div><ol class="feed" data-bind="feed"></ol></section>
    </div>`,
  update(root) {
    updateTopology(root);
    drawChart($('[data-chart="ov"]', root));
    const open = sim.alerts.filter((a) => a.state === 'open');
    html($('[data-bind="vitals"]', root), [
      ['Devices answering', '2 of 3', 'EM-07 is silent', 'warn'],
      ['Open alerts', open.length, open[0] ? open[0].title : 'none', open.some((a) => a.sev === 'danger') ? 'danger' : 'warn'],
      ['Runs today', 40 + sim.runs.length, 'none failed', 'ok'],
      ['Workflow', 'v3 in staging', 'v4 is a draft', 'ok'],
    ].map(([k, v, s, tone]) => `<div class="vital ${tone}"><span>${k}</span><b>${v}</b><em>${s}</em></div>`).join(''));
    const feed = [];
    if (sim.run) {
      for (const s of PLAN) {
        const st = stepState(sim.run, s.key);
        if (st !== 'wait') feed.unshift([clock(sim.run.started), STEPS[s.key].title, st === 'ok' ? 'done' : st === 'retry' ? 'retrying after 503' : 'running', st]);
      }
    }
    feed.push([clock(-1320), 'EM-07 stopped answering', 'alert raised', 'retry'], [clock(-3900), 'Workflow v3 deployed to staging', 'approved by A. Rivera', 'ok']);
    html($('[data-bind="feed"]', root), feed.slice(0, 6).map(([at, what, how, st]) => `<li class="${st}"><time>${at}</time><span>${what}<em>${how}</em></span></li>`).join(''));
  },
});

screens.device = () => ({
  crumbs: ['Cooling loop', 'Devices', 'TT-201'],
  html: `
    <div class="head"><div><h1>TT-201 <span class="muted">supply temperature</span></h1><p>Chiller 2 · Chiller PLC · Modbus TCP 10.20.0.15:502, unit 1</p></div>${simButtons()}</div>
    <section class="panel reading">
      <div class="now"><span class="big-read" data-bind="temp"></span><span data-bind="band"></span></div>
      <dl class="minis"><div><dt>Lowest, 5 min</dt><dd data-bind="min"></dd></div><div><dt>Highest, 5 min</dt><dd data-bind="max"></dd></div><div><dt>Seconds over limit</dt><dd data-bind="over"></dd></div></dl>
      ${chart('dev', 1100, 280)}
      <details><summary>Show as table</summary><table><thead><tr><th>Time</th><th>°C</th></tr></thead><tbody data-bind="table"></tbody></table></details>
    </section>
    <div class="two">
      <section class="panel"><div class="ph"><b>Registers</b><span class="tag">read only</span></div>
        <table><thead><tr><th>Address</th><th>Point</th><th>Raw</th><th>Value</th></tr></thead><tbody data-bind="regs"></tbody></table></section>
      <section class="panel"><div class="ph"><b>Used by</b></div>
        <a class="usedby" href="#/workflow">${icon('flow')}<span><b>High temperature ticket</b><em>v3 in staging · acts above ${LIMIT} °C for ${HOLD} s</em></span></a>
        <a class="usedby" href="#/alerts">${icon('bell')}<span><b>Alert rule: supply temperature high</b><em>one alert until it is resolved</em></span></a></section>
    </div>`,
  update(root) {
    const t = $('[data-bind="temp"]', root);
    t.innerHTML = `${sim.temp.toFixed(1)}<small>°C</small>`;
    t.classList.toggle('bad', alarm());
    $('[data-bind="band"]', root).innerHTML = alarm() ? '<span class="chip danger">Above limit</span>' : '<span class="chip ok">In range</span>';
    const values = sim.hist.map((p) => p.v);
    $('[data-bind="min"]', root).textContent = `${Math.min(...values).toFixed(1)} °C`;
    $('[data-bind="max"]', root).textContent = `${Math.max(...values).toFixed(1)} °C`;
    $('[data-bind="over"]', root).textContent = `${Math.round(sim.over)}`;
    drawChart($('[data-chart="dev"]', root));
    if ($('details', root).open) $('[data-bind="table"]', root).innerHTML = sim.hist.slice(-12).reverse().map((p) => `<tr><td>${clock(p.t)}</td><td>${p.v.toFixed(1)}</td></tr>`).join('');
    $('[data-bind="regs"]', root).innerHTML = [
      ['40001', 'Supply temperature', Math.round(sim.temp * 10), `${sim.temp.toFixed(1)} °C`],
      ['40002', 'Return temperature', Math.round(sim.temp * 10 + 52), `${(sim.temp + 5.2).toFixed(1)} °C`],
      ['40003', 'Compressor state', 1, 'running'],
    ].map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join('')}</tr>`).join('');
  },
});

/* Positions are kept while the page lives, so a moved step stays where it was put. */
const layout = {
  read: [8, 150], normalize: [204, 150], condition: [400, 150],
  ticket: [604, 66], telegram: [800, 66], end: [604, 262],
};
const LINKS = [
  ['read', 'normalize'], ['normalize', 'condition'], ['condition', 'ticket', 'true'],
  ['condition', 'end', 'false'], ['ticket', 'telegram'],
];
const NODE = { w: 168, h: 92 };
const BOARD = { w: 976, h: 420 };

screens.workflow = () => {
  let selected = 'condition';
  const inspector = () => {
    const s = STEPS[selected];
    const fields = {
      read: [['Connection', 'Chiller PLC'], ['Register', 'holding 40001'], ['Every', '5 seconds']],
      normalize: [['Input', 'payload.raw'], ['Expression', 'raw / 10'], ['Output', 'temperature (°C)']],
      condition: [['Value', 'temperature'], ['Is greater than', String(LIMIT)], ['For at least', `${HOLD} seconds`]],
      ticket: [['Connection', 'Service desk CRM'], ['Request', 'POST /tickets'], ['Retries', '5, backing off'], ['Idempotency key', 'run id + step']],
      telegram: [['Channel', 'On-call group'], ['Template', 'high-temperature'], ['If it fails', 'retry, then alert']],
      end: [['Result', 'The run ends. No ticket, no message.']],
    }[selected];
    return `<div class="ph"><b>${s.title}</b><span class="tag">${s.kind}</span></div>
      ${fields.map(([k, v]) => `<label>${k}<input value="${v}" readonly></label>`).join('')}
      ${PAYLOADS[selected] ? `<label>Last output<pre>${PAYLOADS[selected].out}</pre></label>` : ''}`;
  };
  return {
    crumbs: ['Cooling loop', 'Workflows', 'High temperature ticket'],
    wide: true,
    html: `
      <div class="head"><div><h1>High temperature ticket</h1><p>Draft v4. v3 runs in staging. Drag steps to arrange them.</p></div>${simButtons()}</div>
      <div class="builder">
        <div class="canvas">
          <div class="board">
            <svg class="links" width="${BOARD.w}" height="${BOARD.h}" aria-hidden="true"></svg>
            ${Object.entries(STEPS).map(([k, s]) => `<div class="node kind-${s.kind.toLowerCase()}" data-key="${k}" tabindex="0" role="button" aria-label="${s.title}">
              <span class="ni">${icon(s.icon)}</span><span><b>${s.title}</b><em>${s.sub}</em></span>
              <span class="state" data-state="${k}"></span><i class="port in"></i><i class="port out"></i></div>`).join('')}
          </div>
          <div class="palette">${[['wave', 'Transform'], ['branch', 'Condition'], ['ticket', 'HTTP'], ['send', 'Notify']].map(([i, t]) => `<button class="btn" disabled title="Adding steps comes with the workflow engine">${icon(i, 15)}${t}</button>`).join('')}</div>
        </div>
        <aside class="panel inspector"></aside>
      </div>`,
    mount(root) {
      const board = $('.board', root);
      const place = () => {
        $$('.node', board).forEach((n) => { const [x, y] = layout[n.dataset.key]; n.style.transform = `translate(${x}px,${y}px)`; });
        this.update(root);
      };
      const choose = (key) => { selected = key; $('.inspector', root).innerHTML = inspector(); this.update(root); };
      $$('.node', board).forEach((n) => {
        n.addEventListener('pointerdown', (e) => {
          const key = n.dataset.key;
          const [sx, sy] = layout[key];
          const from = [e.clientX, e.clientY];
          n.setPointerCapture(e.pointerId);
          const move = (ev) => {
            layout[key] = [Math.max(0, Math.min(BOARD.w - NODE.w, sx + ev.clientX - from[0])), Math.max(0, Math.min(BOARD.h - NODE.h, sy + ev.clientY - from[1]))];
            place();
          };
          const up = () => { n.removeEventListener('pointermove', move); n.removeEventListener('pointerup', up); };
          n.addEventListener('pointermove', move);
          n.addEventListener('pointerup', up);
          choose(key);
        });
        n.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); choose(n.dataset.key); } });
      });
      $('.inspector', root).innerHTML = inspector();
      place();
    },
    update(root) {
      const run = sim.run;
      const state = (k) => (k === 'end' ? 'idle' : stepState(run, k));
      html($('.links', root), LINKS.map(([a, b, label]) => {
        const [ax, ay] = layout[a];
        const [bx, by] = layout[b];
        const x1 = ax + NODE.w;
        const y1 = ay + NODE.h / 2;
        const y2 = by + NODE.h / 2;
        const bend = Math.max(40, Math.abs(bx - x1) / 2);
        const d = `M${x1} ${y1}C${x1 + bend} ${y1} ${bx - bend} ${y2} ${bx} ${y2}`;
        const taken = run && b !== 'end' && ['run', 'retry', 'ok'].includes(state(b));
        const moving = taken && !run.done;
        return `<path class="wire ${taken ? 'taken' : ''}" d="${d}"/>${moving ? `<path class="flow live" d="${d}"/>` : ''}
          ${label ? `<text class="branch" x="${(x1 + bx) / 2}" y="${(y1 + y2) / 2 - 8}" text-anchor="middle">${label}</text>` : ''}`;
      }).join(''));
      $$('.node', root).forEach((n) => {
        const key = n.dataset.key;
        n.dataset.status = state(key);
        n.classList.toggle('on', key === selected);
        const s = state(key);
        const plan = PLAN.find((p) => p.key === key);
        $(`[data-state="${key}"]`, root).textContent = s === 'ok' ? `✓ ${plan.ms.toLocaleString('en')} ms` : s === 'retry' ? '↻ attempt 2' : s === 'run' ? '● running' : key === 'condition' && sim.over > 0 && !sim.fired ? `${Math.round(sim.over)}/${HOLD} s` : '';
      });
    },
  };
};

screens.runs = () => {
  let selected = 'ticket';
  return {
    crumbs: ['Cooling loop', 'Runs'],
    html: `
      <div class="head"><div><h1>Runs</h1><p>Each time a workflow acted</p></div>${simButtons()}</div>
      <section class="panel"><div class="ph" data-bind="title"></div><div data-bind="water"></div></section>
      <div class="two">
        <section class="panel"><div class="ph"><b data-bind="sname"></b></div><div data-bind="payload"></div></section>
        <section class="panel"><div class="ph"><b>Earlier runs</b></div><table><thead><tr><th>Run</th><th>Started</th><th>Reading</th><th>Result</th></tr></thead><tbody data-bind="list"></tbody></table></section>
      </div>`,
    mount(root) {
      root.addEventListener('click', (e) => {
        const row = e.target.closest('[data-step]');
        if (row) { selected = row.dataset.step; this.update(root); }
      });
      this.update(root);
    },
    update(root) {
      const run = sim.run || { tick: 99, id: 'run_0040', started: -5400, value: 81.3 };
      const done = run.tick >= PLAN.at(-1).end;
      html($('[data-bind="title"]', root), `<span><b>${run.id}</b> <span class="muted">started ${clock(run.started)} · held ${HOLD} s above the limit first</span></span><span class="chip ${done ? 'ok' : 'info'}">${done ? 'Succeeded' : 'Running'}</span>`);
      html($('[data-bind="water"]', root), waterfall(run, selected));
      $('[data-bind="sname"]', root).textContent = STEPS[selected].title;
      const p = PAYLOADS[selected];
      const seen = stepState(run, selected);
      html($('[data-bind="payload"]', root), seen === 'wait' ? '<p class="muted">Not reached yet.</p>' : `<label>Input<pre>${p.in}</pre></label>${seen === 'ok' ? `<label>Output<pre>${p.out}</pre></label>` : ''}${p.note && seen === 'ok' ? `<p class="muted">${p.note}</p>` : ''}`);
      html($('[data-bind="list"]', root), [...sim.runs, { id: 'run_0040', started: -5400, value: 81.3 }, { id: 'run_0039', started: -19800, value: 80.6 }]
        .map((r) => `<tr><td class="mono">${r.id}</td><td>${clock(r.started)}</td><td>${r.value.toFixed(1)} °C</td><td><span class="chip ok">Succeeded</span></td></tr>`).join(''));
    },
  };
};

screens.alerts = () => ({
  crumbs: ['Cooling loop', 'Alerts'],
  env: 'production',
  html: `
    <div class="head"><div><h1>Alerts</h1><p>Each alert shows the reading that raised it. Every action is audited.</p></div>${simButtons()}</div>
    <div class="alerts" data-bind="alerts"></div>`,
  mount(root) {
    root.addEventListener('click', (e) => {
      const b = e.target.closest('[data-alert]');
      if (!b) return;
      sim.alerts.find((a) => a.id === b.dataset.alert).state = b.dataset.to;
      root.sig = '';
      this.update(root);
    });
    this.update(root);
  },
  update(root) {
    const sig = sim.alerts.map((a) => a.id + a.state).join();
    if (root.sig !== sig) {
      root.sig = sig;
      $('[data-bind="alerts"]', root).innerHTML = sim.alerts.map((a) => `
        <article class="alert ${a.state === 'resolved' ? 'done' : a.sev}">
          <div><h3>${a.title}</h3><p><b class="mono">${a.asset}</b> · ${clock(a.at)} · ${a.note}</p></div>
          ${a.asset === 'TT-201' ? chart(a.id, 420, 110) : '<span></span>'}
          <div class="acts"><span class="chip ${a.state === 'resolved' ? 'ok' : a.state === 'open' ? a.sev : 'info'}">${cap(a.state)}</span>
            ${a.state === 'open' ? `<button class="btn" data-alert="${a.id}" data-to="acknowledged">Acknowledge</button>` : ''}
            ${a.state !== 'resolved' ? `<button class="btn" data-alert="${a.id}" data-to="resolved">Resolve</button>` : ''}</div>
        </article>`).join('');
    }
    $$('.chart', root).forEach(drawChart);
  },
});

/* Drawn from the connector's manifest: the fields, their order and which are secret. */
const REST_FIELDS = [
  ['base_url', 'Base URL', 'https://crm.example.com/api'],
  ['auth_type', 'Authentication', ['bearer', 'none', 'basic', 'api_key']],
  ['token', 'Token', '', true],
  ['health_path', 'Health check path', '/health'],
];

screens.connections = () => ({
  crumbs: ['Cooling loop', 'Connections'],
  html: `
    <div class="head"><div><h1>Connections</h1><p>Staging environment</p></div><button class="btn primary" data-open>New connection</button></div>
    <section class="panel"><table class="conns"><thead><tr><th>Name</th><th>Target</th><th>Last 12 tests</th><th>Status</th></tr></thead><tbody>
      ${[['plc', 'Chiller PLC', 'Modbus TCP', '10.20.0.15:502', '111111111111', 'ok', 'Healthy · 14 ms'],
        ['ticket', 'Service desk CRM', 'REST', 'crm.example.com', '111111011111', 'ok', 'Healthy · 180 ms'],
        ['meter', 'Meter gateway', 'Modbus TCP', '10.20.0.31:502', '111111110000', 'danger', 'Timeout']]
    .map(([i, n, t, target, past, tone, text]) => `<tr><td><span class="cname">${icon(i)}<span><b>${n}</b><em>${t}</em></span></span></td><td class="mono">${target}</td>
        <td><span class="beats" role="img" aria-label="${past.split('').filter((c) => c === '0').length} of 12 tests failed">${past.split('').map((c) => `<i class="${c === '1' ? '' : 'no'}"></i>`).join('')}</span></td><td><span class="chip ${tone}">${text}</span></td></tr>`).join('')}
    </tbody></table></section>
    <aside class="drawer" hidden aria-label="New connection">
      <div class="ph"><b>New REST connection</b><button class="btn" data-close>Close</button></div>
      <label>Name<input value="Ticketing"></label>
      ${REST_FIELDS.map(([, label, value, secret]) => `<label>${label}${Array.isArray(value)
    ? `<select>${value.map((v) => `<option>${v}</option>`).join('')}</select>`
    : `<input type="${secret ? 'password' : 'text'}" value="${value}" ${secret ? 'placeholder="write only, never shown again"' : ''}>`}</label>`).join('')}
      <div class="row"><button class="btn" data-test>Test connection</button><button class="btn primary" data-close>Save</button></div>
      <ol class="teststeps"></ol>
    </aside>`,
  mount(root) {
    const drawer = $('.drawer', root);
    root.addEventListener('click', (e) => {
      if (e.target.closest('[data-open]')) drawer.hidden = false;
      if (e.target.closest('[data-close]')) drawer.hidden = true;
      if (e.target.closest('[data-test]')) {
        const out = $('.teststeps', root);
        out.innerHTML = '';
        [['Resolve host', '2 ms'], ['TLS handshake', '41 ms'], ['GET /health', '137 ms']].forEach(([n, ms], i) => {
          setTimeout(() => out.insertAdjacentHTML('beforeend', `<li><span>${n}</span><em>${ms}</em></li>`), 350 * (i + 1));
        });
      }
    });
  },
  update() {},
});

/* ------------------------------------------------------------------ shell */

function mark() {
  return '<svg class="mark" width="26" height="26" viewBox="0 0 28 28" aria-hidden="true"><rect width="28" height="28" rx="7"/><path d="M8 8l6 6-6 6M14 14h6"/><circle cx="8" cy="8" r="3"/><circle cx="8" cy="20" r="3"/><circle cx="20" cy="14" r="3"/></svg>';
}

const NAV = [['overview', 'map', 'Overview'], ['device', 'plc', 'Devices'], ['workflow', 'flow', 'Workflows'], ['runs', 'runs', 'Runs'], ['alerts', 'bell', 'Alerts'], ['connections', 'plug', 'Connections']];

function shell(name, screen) {
  if (screen.bare) return screen.html;
  const env = screen.env || 'staging';
  return `<div class="app">
    <nav class="rail" aria-label="Main">
      <a class="brand" href="#/" title="AXTRELIA">${mark()}</a>
      ${NAV.map(([route, ic, label]) => `<a href="#/${route}" class="${route === name ? 'on' : ''}" ${route === name ? 'aria-current="page"' : ''}>${icon(ic, 20)}<span>${label}</span></a>`).join('')}
    </nav>
    <div class="main">
      <header class="top"><span class="crumbs">Demo Industries${screen.crumbs.map((c) => ` <i>/</i> ${c}`).join('')}</span>
        <span class="chip ${env === 'production' ? 'danger' : 'warn'}">${cap(env)}</span>
        <button class="btn icon" data-act="theme" aria-label="Switch theme">${icon('moon')}</button></header>
      <div class="content ${screen.wide ? 'wide' : ''}">${screen.html}</div>
    </div></div>`;
}

let current;
function route() {
  const name = location.hash.replace(/^#\/?/, '') || 'home';
  const screen = (screens[name] || screens.home)();
  if (current) sim.listeners.delete(current);
  const app = $('#app');
  const root = document.createElement('div');
  root.innerHTML = shell(name, screen);
  app.replaceChildren(root);
  current = () => {
    screen.update(root);
    $$('[data-bind="simstate"]', root).forEach((e) => { e.textContent = simText(); e.classList.toggle('bad', alarm()); });
  };
  if (screen.mount) screen.mount(root);
  sim.listeners.add(current);
  current();
  window.scrollTo(0, 0);
}

document.addEventListener('click', (e) => {
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'heat') heat();
  if (act === 'cool') cool();
  if (act === 'theme') {
    const dark = document.documentElement.dataset.theme
      ? document.documentElement.dataset.theme === 'dark'
      : matchMedia('(prefers-color-scheme: dark)').matches;
    document.documentElement.dataset.theme = dark ? 'light' : 'dark';
  }
  const href = e.target.closest('[data-href]')?.dataset.href;
  if (href) location.hash = href;
});
document.addEventListener('keydown', (e) => {
  const href = e.target.closest?.('[data-href]')?.dataset.href;
  if (href && e.key === 'Enter') location.hash = href;
});
document.addEventListener('pointermove', (e) => {
  const box = e.target.closest?.('.chart');
  $$('.chart').forEach((c) => {
    if (c !== box) { c.hoverAt = null; $('.tip', c).hidden = true; $('.cross', c)?.setAttribute('x1', -9); $('.cross', c)?.setAttribute('x2', -9); }
  });
  if (!box) return;
  const r = box.getBoundingClientRect();
  box.hoverAt = (e.clientX - r.left) / r.width;
  showTip(box, box.hoverAt);
});
window.addEventListener('hashchange', route);

/* `?theme=dark` and `?demo=alarm` or `?demo=mid` open a given moment, for review pictures. */
const query = new URLSearchParams(location.search);
if (query.get('theme')) document.documentElement.dataset.theme = query.get('theme');
for (let i = 0; i < 90; i += 1) tick();
if (query.get('demo')) {
  sim.target = 85.5;
  let guard = 0;
  while (!sim.run && guard++ < 200) tick();
  const extra = query.get('demo') === 'mid' ? 6 : 16;
  for (let i = 0; i < extra; i += 1) tick();
}
route();
if (!query.get('still')) setInterval(tick, 260);
