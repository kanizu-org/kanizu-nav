#!/usr/bin/env node
/**
 * Sta.Navi UI Benchmark & Stress Suite — Playwright/Chromium harness for the web targets.
 *
 * Runs scenarios BM-01…BM-12 from docs/ui-benchmark-suite.md and writes the unified v1 JSON
 * scorecard. Every scenario reports measured frame pacing (requestAnimationFrame deltas),
 * input-to-next-paint latency, long tasks, peak JS heap and console errors.
 *
 *   node scripts/bench-ui.mjs                                   # --start: spawn vite preview, run all, stop it
 *   node scripts/bench-ui.mjs --url http://127.0.0.1:5173 --viewport desktop --scenarios BM-01,BM-04
 *   node scripts/bench-ui.mjs --target apps/web-baseline --out /tmp/baseline.json
 *   node scripts/bench-ui.mjs --compare baseline.json candidate.json
 *
 * Playwright is not a dependency of the app. The harness resolves `playwright` (or
 * `playwright-core`) from --playwright <dir>, $PLAYWRIGHT_MODULE, the working directory, the
 * target app, `npm root -g`, or a `playwright` binary on PATH (so `npx -p playwright …` works).
 */
import { execFileSync, execSync, spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath, pathToFileURL } from 'node:url';

const SCHEMA_VERSION = '1.0';
const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const APP_DIR = path.resolve(SCRIPT_DIR, '..');
const HITCH_THRESHOLD_MS = 20;

// ─────────────────────────────────────────── CLI ───────────────────────────────────────────

const HELP = `Sta.Navi UI benchmark harness (scorecard schema v${SCHEMA_VERSION})

Run:
  node scripts/bench-ui.mjs [--url <base>] [options]
    --url <base>           App under test. Omit it (or pass --start) to spawn a server.
    --start                Spawn \`vite preview\` (or \`vite\` with --server dev) on a free port,
                           run, then stop it. Implied when --url is absent.
    --server preview|dev   Server used by --start (default preview; builds dist/ if missing).
    --build                Rebuild dist/ before --start preview.
    --target <label>       Target label in the scorecard (default apps/web). With --start it is
                           also the app directory, resolved from the cwd or the repo root.
    --target-dir <dir>     App directory for --start when it differs from the label, e.g. a
                           worktree of another branch.
    --viewport mobile|desktop   390×844 @2x touch, or 1440×900 @1x (default mobile).
    --scenarios BM-01,…    Subset to run (default all twelve).
    --lang en|ja           Starting UI language (default en).
    --bundle <slug>        Starting package. "synthetic" (default) uses the built-in fixture
                           with no ?bundle= deep link; any other slug adds ?bundle=<slug>.
    --bundles-dir <dir>    Local .knznav bundles for BM-11. They are served to the page by
                           request interception; nothing is copied. Absent: synthetic fallback.
    --out <file>           Write the JSON scorecard here (default: print path-less summary only).
    --md <file>            Also write the Markdown summary here.
    --device <label>       Override the detected device label.
    --gpu                  Use the host GPU instead of SwiftShader (default: SwiftShader, which
                           is deterministic across CI hosts).
    --headed               Show the browser window.
    --strict-budgets       Fail BM-01 when it misses its 800 ms target (default: note only).
    --playwright <dir>     Directory that contains node_modules/playwright (or the package).
    --timeout <ms>         Per-action timeout (default 8000).

Compare:
  node scripts/bench-ui.mjs --compare <baseline.json> <candidate.json> [--md <file>]
`;

function parseArgs(argv) {
  const o = {
    url: null, start: false, server: 'preview', build: false, target: 'apps/web', targetDir: null,
    viewport: 'mobile', scenarios: null, lang: 'en', bundle: 'synthetic', bundlesDir: null,
    out: null, md: null, device: null, gpu: false, headed: false, strictBudgets: false,
    playwright: null, timeout: 8000, compare: null, help: false,
  };
  const need = (i, flag) => {
    if (i >= argv.length || argv[i].startsWith('--')) throw new Error(`${flag} needs a value`);
    return argv[i];
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    switch (a) {
      case '--url': o.url = need(++i, a); break;
      case '--start': o.start = true; break;
      case '--server': o.server = need(++i, a); break;
      case '--build': o.build = true; break;
      case '--target': o.target = need(++i, a); break;
      case '--target-dir': o.targetDir = need(++i, a); break;
      case '--viewport': o.viewport = need(++i, a); break;
      case '--scenarios': o.scenarios = need(++i, a).split(',').map((s) => s.trim().toUpperCase()).filter(Boolean); break;
      case '--lang': o.lang = need(++i, a); break;
      case '--bundle': o.bundle = need(++i, a); break;
      case '--bundles-dir': o.bundlesDir = need(++i, a); break;
      case '--out': o.out = need(++i, a); break;
      case '--md': o.md = need(++i, a); break;
      case '--device': o.device = need(++i, a); break;
      case '--gpu': o.gpu = true; break;
      case '--headed': o.headed = true; break;
      case '--strict-budgets': o.strictBudgets = true; break;
      case '--playwright': o.playwright = need(++i, a); break;
      case '--timeout': o.timeout = Number(need(++i, a)); break;
      case '--compare': o.compare = [need(++i, a), need(++i, a)]; break;
      case '-h': case '--help': o.help = true; break;
      default: throw new Error(`Unknown argument: ${a}`);
    }
  }
  if (!['mobile', 'desktop'].includes(o.viewport)) throw new Error('--viewport must be mobile or desktop');
  if (!['preview', 'dev'].includes(o.server)) throw new Error('--server must be preview or dev');
  if (!['en', 'ja'].includes(o.lang)) throw new Error('--lang must be en or ja');
  if (!/^[a-z0-9][a-z0-9._-]*$/.test(o.bundle)) throw new Error('--bundle must be a lowercase slug');
  if (o.url != null) o.url = validateUrl(o.url);
  if (o.url && o.start) throw new Error('--url and --start are mutually exclusive');
  if (o.scenarios) {
    if (!o.scenarios.length) throw new Error('--scenarios needs at least one scenario id');
    const unknown = o.scenarios.filter((id) => !SCENARIOS.some((s) => s.id === id));
    if (unknown.length) throw new Error(`unknown scenario id(s): ${unknown.join(', ')} (known: ${SCENARIOS.map((s) => s.id).join(', ')})`);
  }
  if (o.bundlesDir != null) {
    if (!o.bundlesDir.trim()) throw new Error('--bundles-dir must not be empty');
    let st = null;
    try {
      st = fs.statSync(o.bundlesDir);
    } catch {}
    if (!st?.isDirectory()) throw new Error(`--bundles-dir ${o.bundlesDir} is not an existing directory`);
  }
  for (const [flag, file] of [['--out', o.out], ['--md', o.md]]) {
    if (file == null) continue;
    if (!file.trim()) throw new Error(`${flag} must not be empty`);
    let st = null;
    try {
      st = fs.statSync(file);
    } catch {}
    if (st?.isDirectory() || /[\\/]$/.test(file)) throw new Error(`${flag} ${file} is a directory; pass a file path`);
    // The nearest existing ancestor must be a directory, or the write fails after the whole run.
    for (let dir = path.dirname(path.resolve(file)); ; dir = path.dirname(dir)) {
      let ancestor = null;
      try {
        ancestor = fs.statSync(dir);
      } catch {}
      if (ancestor) {
        if (!ancestor.isDirectory()) throw new Error(`${flag} ${file}: ${dir} is not a directory`);
        break;
      }
      if (path.dirname(dir) === dir) break;
    }
  }
  if (!Number.isFinite(o.timeout) || o.timeout <= 0) throw new Error('--timeout must be a positive number of milliseconds');
  if (!o.url) o.start = true;
  return o;
}

function validateUrl(raw) {
  if (!raw.trim()) throw new Error('--url must not be empty');
  let u;
  try {
    u = new URL(raw);
  } catch {
    throw new Error(`--url ${raw} is not a valid URL`);
  }
  if (!['http:', 'https:'].includes(u.protocol)) throw new Error(`--url must use http: or https: (got ${u.protocol})`);
  if (u.search || u.hash || raw.includes('?') || raw.includes('#')) throw new Error('--url must not carry a query or hash; the harness sets its own parameters');
  return (u.origin + u.pathname).replace(/\/+$/, '');
}

// ───────────────────────────────────────── statistics ─────────────────────────────────────────

function quantile(values, q) {
  if (!values.length) return null;
  const s = [...values].sort((a, b) => a - b);
  const idx = Math.min(s.length - 1, Math.max(0, Math.ceil(q * s.length) - 1));
  return s[idx];
}
const round = (v, d = 1) => (v == null || !Number.isFinite(v) ? null : Math.round(v * 10 ** d) / 10 ** d);

/** Hitch time: every frame over 20 ms contributes what it ran past one 60 Hz interval. */
function hitchMs(deltas, hz = 60) {
  const budget = 1000 / hz;
  let sum = 0;
  for (const d of deltas) if (d > HITCH_THRESHOLD_MS) sum += d - budget;
  return sum;
}

// ─────────────────────────────────────── in-page probe ───────────────────────────────────────

/**
 * Injected before any app script. A rAF loop records every frame delta and samples the JS heap;
 * a longtask observer counts main-thread stalls; discrete inputs (click, key, text input, drag
 * release) record the time from the event to the first task after the next frame — the same
 * "input to next paint" that INP measures, without INP's 16 ms reporting floor.
 */
const PROBE = `(() => {
  if (window.__bench) return;
  const B = (window.__bench = { deltas: [], longTasks: [], lat: [], peakHeap: 0, t0: performance.now(), last: 0 });
  const heap = () => (performance.memory ? performance.memory.usedJSHeapSize : 0);
  const loop = (t) => {
    if (B.last) B.deltas.push(t - B.last);
    B.last = t;
    const h = heap();
    if (h > B.peakHeap) B.peakHeap = h;
    requestAnimationFrame(loop);
  };
  requestAnimationFrame(loop);
  try {
    new PerformanceObserver((list) => {
      for (const e of list.getEntries()) B.longTasks.push({ start: e.startTime, dur: e.duration });
    }).observe({ type: 'longtask', buffered: true });
  } catch {}
  const record = (e, kind) => {
    const ts = e.timeStamp;
    requestAnimationFrame(() => {
      const ch = new MessageChannel();
      ch.port1.onmessage = () => B.lat.push({ kind, ms: performance.now() - ts, at: ts });
      ch.port2.postMessage(0);
    });
  };
  const opt = { capture: true, passive: true };
  let down = null;
  let lastKey = -1e9;
  addEventListener('pointerdown', (e) => { down = { x: e.clientX, y: e.clientY }; }, opt);
  addEventListener('pointerup', (e) => {
    if (down && Math.hypot(e.clientX - down.x, e.clientY - down.y) > 8) record(e, 'drag');
    down = null;
  }, opt);
  addEventListener('click', (e) => record(e, 'click'), opt);
  addEventListener('keydown', (e) => { lastKey = e.timeStamp; record(e, 'key'); }, opt);
  addEventListener('input', (e) => { if (e.timeStamp - lastKey > 50) record(e, 'input'); }, opt);
  B.reset = () => {
    B.deltas = []; B.longTasks = []; B.lat = []; B.last = 0;
    B.peakHeap = heap(); B.t0 = performance.now();
  };
  B.collect = () => ({
    deltas: B.deltas.slice(),
    longTasks: B.longTasks.filter((l) => l.start >= B.t0),
    lat: B.lat.filter((l) => l.at >= B.t0),
    peakHeap: B.peakHeap,
    hasMemory: Boolean(performance.memory),
    durationMs: performance.now() - B.t0,
  });
})();`;

// ───────────────────────────────────── bilingual selectors ─────────────────────────────────────

/** Accessible names in both UI languages; the harness never depends on the starting language. */
const RX = {
  menu: /^(Menu|メニュー)$/,
  close: /^(Close|閉じる)$/,
  langSwitch: /^(Switch to English|日本語に切り替え)$/,
  view2d: /^(Switch to 2D|2D表示に切り替え)$/,
  view3d: /^(Switch to 3D|3D表示に切り替え)$/,
  floors: /^(Floor switcher|フロア切り替え)$/,
  categories: /^(Categories|カテゴリ)$/,
  platforms: /^(Platforms|のりば)$/,
  catCafes: /^(Cafes & food|カフェ・食事)$/,
  catShops: /^(Shops|ショップ)$/,
  catLockers: /^(Coin lockers|コインロッカー)$/,
  catRestrooms: /^(Restrooms|トイレ)$/,
  catMySpots: /^(My Spots|マイスポット)/,
  routeHere: /^(Route here|Directions|ここへ行く)/,
  routeType: /^(Route type|経路の種類)$/,
  pFastest: /^(Fastest|最速)/,
  pStepFree: /^(Step-free|段差なし)/,
  pIndoor: /^(Indoor|屋内)/,
  swap: /^(Swap start and destination|出発地と目的地を入れ替え)$/,
  start: /^(Start|案内開始)$/,
  // The pre-#19 guidance-sheet button (kept for --target baselines). #19 starts the walk
  // automatically; its Replay / Resume / Pause live in the Demo controls drawer, which BM-05 leaves shut.
  demoWalk: /^(Demo walk|デモ歩行)$/,
  pause: /^(Pause|一時停止)$/,
  walkControl: /^(Demo walk|デモ歩行|Pause|一時停止)$/,
  northUp: /^(Reset to north|北を上に戻す)$/,
  elevatorBlocked: /(Elevator blocked\? Reroute|エレベーターが使えない)/,
  rerouted: /(rerouted|経路に変更しました)/i,
  noRoute: /(No step-free route|段差のない経路がありません|Station staff can help|駅係員がお手伝いします)/,
  stepFreeBtn: /^(Step-free|段差なしルート)$/,
  save: /^(Save|保存)$/,
  saved: /^(Saved|保存済み)$/,
  moreActions: /^(More actions|その他の操作)/,
  rename: /^(Rename|名前を変更)$/,
  remove: /^(Remove|削除)$/,
  undo: /^(Undo|元に戻す)$/,
  thisFloor: /^(This floor|この階)$/,
  hasSpace: /^(Has space|空きあり)$/,
  reserve: /^(Reserve|予約)$/,
  noResults: /(Nothing found|見つかりませんでした)/,
  iconsFonts: /^(Icons & Fonts|アイコン・フォント)$/,
  collapse: /^(Collapse panel|パネルをたたむ)$/,
  expand: /^(Open panel|パネルを開く)$/,
  exportFixture: /(Export this fixture as \.knznav|合成駅を \.knznav で書き出す)/,
  backToSynthetic: /(Back to the synthetic station|合成駅に戻す)/,
  loaded: /( loaded|を読み込みました)$/,
  loadFailed: /(Could not load package|読み込めませんでした)/,
};
const STAIR_WORDS = /(escalator|stairs|エスカレーター|階段)/i;

class SkipError extends Error {}
const skip = (reason) => {
  throw new SkipError(reason);
};

// ──────────────────────────────────────── page helpers ────────────────────────────────────────

const nextPaint = (page) =>
  page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(performance.now())))));

/** A locator if it becomes visible within `ms`, else null — the probe for optional features. */
async function find(locator, ms = 2500) {
  try {
    await locator.first().waitFor({ state: 'visible', timeout: ms });
    return locator.first();
  } catch {
    return null;
  }
}

const panelOf = (page) => page.locator('.sn-sheet, .sn-sidebar, [aria-label="Information panel"], [aria-label="案内パネル"]').first();

/** Wait for the canvas and the search field; resolves with performance.now() at that frame. */
async function waitInteractive(page, timeout = 30000) {
  const h = await page.waitForFunction(
    () => {
      const c = document.querySelector('canvas');
      const s = document.querySelector('input[type="search"], [role="searchbox"], [role="search"] input');
      const ok = c && c.width > 0 && s && s.getBoundingClientRect().height > 0;
      return ok ? performance.now() : false;
    },
    null,
    { timeout, polling: 'raf' },
  );
  return h.jsonValue();
}

async function expandSheet(page, to = 'full') {
  const sheet = page.locator('.sn-sheet');
  if (!(await sheet.count())) return false;
  const handle = page.locator('.sn-sheet__handle[role="slider"]');
  for (let i = 0; i < 3 && (await sheet.getAttribute('data-detent')) !== to; i++) {
    await handle.focus();
    await page.keyboard.press(to === 'peek' ? 'ArrowDown' : 'ArrowUp');
    await page.waitForTimeout(120);
  }
  await page.waitForTimeout(350);
  return true;
}

/** Back out to the home sheet with Escape (the app's own back action). */
async function goHome(page) {
  for (let i = 0; i < 5; i++) {
    if (await page.getByRole('group', { name: RX.categories }).first().isVisible().catch(() => false)) return true;
    await page.keyboard.press('Escape');
    await page.waitForTimeout(250);
  }
  return page.getByRole('group', { name: RX.categories }).first().isVisible().catch(() => false);
}

async function openCategory(page, rx) {
  if (!(await goHome(page))) skip('home category chips not found');
  const chip = await find(page.getByRole('group', { name: RX.categories }).getByRole('button', { name: rx }), 2000);
  if (!chip) skip(`category chip ${rx} not found`);
  await chip.click();
  await nextPaint(page);
  await expandSheet(page, 'full');
  const rows = panelOf(page).locator('[role="list"] > button, [role="list"] .sn-row, [role="list"] [role="listitem"] button');
  await rows.first().waitFor({ state: 'visible', timeout: 4000 });
  return rows;
}

async function openFirstPlatform(page) {
  if (!(await goHome(page))) skip('home sheet not found');
  const card = await find(page.getByRole('group', { name: RX.platforms }).getByRole('button'), 2500);
  if (card) {
    await card.click();
  } else {
    const rows = await openCategory(page, RX.platforms);
    await rows.first().click();
  }
  await nextPaint(page);
}

async function planRouteFromDetail(page) {
  const btn = await find(panelOf(page).getByRole('button', { name: RX.routeHere }), 3000);
  if (!btn) skip('detail sheet has no route button');
  await btn.click();
  const group = await find(page.getByRole('group', { name: RX.routeType }), 4000);
  if (!group) skip('route planner has no profile selector');
  return group;
}

async function setProfile(page, group, rx) {
  const b = group.getByRole('button', { name: rx }).first();
  await b.click();
  await nextPaint(page);
  return (await b.getAttribute('aria-pressed')) === 'true';
}

/** Step titles that use stairs or an escalator, read from the step list. */
const stairSteps = (page) =>
  page.evaluate((src) => {
    const re = new RegExp(src, 'i');
    return [...document.querySelectorAll('.sn-step__title')].filter((e) => re.test(e.textContent ?? '')).length;
  }, STAIR_WORDS.source);

/** The 2D/3D control: a radio pair (apps/web) or a single toggle button (older shells). */
async function toggleView(page, to) {
  const name = to === '3d' ? RX.view3d : RX.view2d;
  const r = await find(page.getByRole('radio', { name }).or(page.getByRole('button', { name })), 1500);
  if (!r) return false;
  try {
    await r.click({ timeout: 3000 });
  } catch {
    throw new Error(`${to.toUpperCase()} control is visible but covered or not clickable`);
  }
  await nextPaint(page);
  const checked = await r.getAttribute('aria-checked').catch(() => null);
  return checked == null || checked === 'true';
}

/**
 * Guidance progress, or null when none is shown. The HUD progress bar comes first, so a reading never
 * switches source while guidance is visible (its fill width is a 2-decimal percent of the route,
 * finer than the whole-metre aria-valuenow); then the scrubber (0.1 m); the "i/n" step counter is coarse.
 */
const walkProgress = (page) =>
  page.evaluate(() => {
    const bar = document.querySelector('.sn-nav-progress[role="progressbar"]');
    if (bar?.hasAttribute('aria-valuenow')) {
      const fill = parseFloat(bar.querySelector('.sn-nav-progress__fill')?.style.width ?? '');
      const max = Number(bar.getAttribute('aria-valuemax'));
      const v = Number.isFinite(fill) && max > 0 ? (fill / 100) * max : Number(bar.getAttribute('aria-valuenow'));
      const end = Number(bar.getAttribute('aria-valuenow')) >= max;
      return { v: Math.round(v * 100) / 100, metres: true, src: 'progress bar', end };
    }
    const r = document.querySelector('.sn-scrubber__input, input[type="range"][aria-label="Route progress"], input[type="range"][aria-label="経路の進み具合"]');
    if (r) return { v: Number(r.value), metres: true, src: 'scrubber', end: Number(r.value) >= Number(r.max) };
    for (const el of document.querySelectorAll('.sn-sub')) {
      const m = /^(\d+)\/(\d+)$/.exec(el.textContent?.trim() ?? '');
      if (m) return { v: Number(m[1]), metres: false, src: 'step counter', end: m[1] === m[2] };
    }
    return null;
  });

/** Which view the map shows now, or null when the target has no 2D/3D control. */
async function currentView(page) {
  const radio = page.getByRole('radio', { name: RX.view3d }).first();
  if (await radio.count()) return (await radio.getAttribute('aria-checked')) === 'true' ? '3d' : '2d';
  if (await page.getByRole('button', { name: RX.view3d }).count()) return '2d';
  if (await page.getByRole('button', { name: RX.view2d }).count()) return '3d';
  return null;
}

/** Centre of a map marker that is actually on top at its own centre (not under a sheet or chrome). */
async function topmostMarker(page, n = 0) {
  return page.evaluate((n) => {
    const hits = [];
    for (const m of document.querySelectorAll('.sn-marker')) {
      const r = m.getBoundingClientRect();
      if (r.width < 4 || r.height < 4) continue;
      const x = r.left + r.width / 2;
      const y = r.top + r.height / 2;
      if (x < 0 || y < 0 || x > innerWidth || y > innerHeight) continue;
      const top = document.elementFromPoint(x, y);
      if (top && (top === m || m.contains(top))) hits.push({ x, y });
    }
    return hits.length ? hits[n % hits.length] : null;
  }, n);
}

/** A point near (fx, fy) of the canvas where the canvas itself, not a marker or chrome, is on top. */
const canvasPoint = (page, fx = 0.5, fy = 0.25) =>
  page.evaluate(([fx, fy]) => {
    const c = document.querySelector('canvas');
    if (!c) return null;
    const r = c.getBoundingClientRect();
    const grid = [];
    for (let gy = 0.1; gy <= 0.6; gy += 0.04) for (let gx = 0.1; gx <= 0.9; gx += 0.05) grid.push([gx, gy]);
    grid.sort((a, b) => Math.hypot(a[0] - fx, a[1] - fy) - Math.hypot(b[0] - fx, b[1] - fy));
    for (const [gx, gy] of grid) {
      const x = r.left + r.width * gx;
      const y = r.top + r.height * gy;
      if (document.elementFromPoint(x, y) === c) return { x, y };
    }
    return null;
  }, [fx, fy]);

/** The Reset-to-north compass: shown only while the map is turned; `rad` is the needle rotation. */
const compassState = (page) =>
  page.evaluate(() => {
    const b = [...document.querySelectorAll('button')].find((el) => /^(Reset to north|北を上に戻す)$/.test(el.getAttribute('aria-label') ?? ''));
    if (!b) return { shown: false, rad: null };
    const m = /rotate\(([-\d.e]+)rad\)/.exec(b.querySelector('svg')?.style.transform ?? '');
    return { shown: b.dataset.hidden !== 'true', rad: m ? Number(m[1]) : null };
  });

const noHorizontalOverflow = (page) =>
  page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1 && document.body.scrollWidth <= innerWidth + 1);

// ─────────────────────────────────────── scenario context ───────────────────────────────────────

class Scenario {
  constructor({ id, name, browser, opts, baseUrl, contextOptions }) {
    Object.assign(this, { id, name, browser, opts, baseUrl, contextOptions });
    this.checks = [];
    this.consoleErrors = [];
    this.agg = { deltas: [], longTasks: 0, lat: [], peakHeap: 0, hasMemory: false };
    this.durationOverride = null;
    this.extra = [];
    // Local package slugs never reach the scorecard, the summary or the log: every detail, note and
    // console error passes through redact(). BM-11 adds its --bundles-dir slugs as pkg-1, pkg-2, …
    this.secrets = opts.bundle !== 'synthetic' ? [[opts.bundle, 'start-pkg']] : [];
  }

  url(params = {}) {
    const u = new URL(this.baseUrl + '/');
    u.searchParams.set('lang', this.opts.lang);
    u.searchParams.set('skipOnboarding', '1');
    if (this.opts.bundle !== 'synthetic') u.searchParams.set('bundle', this.opts.bundle);
    for (const [k, v] of Object.entries(params)) u.searchParams.set(k, v);
    return u.toString();
  }

  async newPage(contextOverrides = {}) {
    this.context = await this.browser.newContext({ ...this.contextOptions, ...contextOverrides });
    this.context.setDefaultTimeout(this.opts.timeout);
    await this.context.addInitScript(PROBE);
    await this.context.addInitScript(() => {
      try {
        localStorage.setItem('kanizu_terms_accepted_v1', 'true');
        localStorage.setItem('kanizu_tutorial_seen_v1', 'true');
      } catch {
        /* storage may be unavailable on non-origin documents */
      }
    });
    if (this.routes) await this.routes(this.context);
    else if (this.opts.bundle === 'synthetic') {
      // Hermetic synthetic runs: never auto-preload local-data/ bundles, and no 404 on targets without the endpoint.
      await this.context.route('**/__demo-bundles/index.json', (route) =>
        route.fulfill({ status: 200, contentType: 'application/json', body: '{"bundles":[]}' }),
      );
    }
    const page = await this.context.newPage();
    page.on('console', (m) => {
      if (m.type() === 'error') this.consoleErrors.push(this.redact(m.text()).slice(0, 300));
    });
    page.on('pageerror', (e) => this.consoleErrors.push(this.redact(`pageerror: ${String(e.message).slice(0, 300)}`)));
    this.page = page;
    return page;
  }

  /** Replace every local slug with its anonymous label, and drop demo-bundle URL tails. */
  redact(text) {
    let out = String(text).replace(/(__demo-bundles\/)[^\s"')]+/g, '$1…');
    for (const [secret, label] of [...this.secrets].sort((a, b) => b[0].length - a[0].length)) out = out.split(secret).join(label);
    return out;
  }

  /**
   * Wait for the interactive map. The store starts on the synthetic station and a ?bundle= deep link
   * loads asynchronously, so with a non-synthetic package also wait for its "loaded" (or failure)
   * toast, then for the map again. Resolves with performance.now() at interactive.
   */
  async ready(page, timeout = 30000, pkg = this.opts.bundle !== 'synthetic') {
    let t = await waitInteractive(page, Math.max(timeout, pkg ? 60000 : 0));
    if (!pkg) return t;
    const outcome = await page
      .waitForFunction(
        ([ok, bad]) => {
          const text = document.body?.innerText ?? '';
          return new RegExp(bad).test(text) ? 'failed' : new RegExp(ok, 'm').test(text) ? 'loaded' : false;
        },
        [RX.loaded.source, RX.loadFailed.source],
        { timeout: 60000, polling: 100 },
      )
      .then((h) => h.jsonValue())
      .catch(() => 'timeout');
    if (outcome !== 'loaded') throw new Error(`the starting package did not load (${outcome})`);
    t = await waitInteractive(page, 60000);
    return t;
  }

  /** Fresh context, navigate, wait for the interactive map, then start the measurement window. */
  async open(params = {}, contextOverrides = {}) {
    const page = await this.newPage(contextOverrides);
    await page.goto(this.url(params), { waitUntil: 'domcontentloaded' });
    await this.ready(page);
    await nextPaint(page);
    await page.evaluate(() => window.__bench.reset());
    return page;
  }

  /** Fold the current document's measurements into the scenario before a reload or navigation. */
  async segment() {
    try {
      const d = await this.page.evaluate(() => window.__bench?.collect());
      if (!d) return;
      this.agg.deltas.push(...d.deltas);
      this.agg.longTasks += d.longTasks.length;
      this.agg.lat.push(...d.lat.map((l) => l.ms));
      this.agg.peakHeap = Math.max(this.agg.peakHeap, d.peakHeap);
      this.agg.hasMemory ||= d.hasMemory;
    } catch {
      /* the document was already gone */
    }
  }

  async check(label, fn) {
    try {
      const detail = await fn();
      this.checks.push({ label, status: 'pass', detail: detail == null ? null : this.redact(detail) });
    } catch (e) {
      if (e instanceof SkipError) this.checks.push({ label, status: 'skipped', detail: this.redact(e.message) });
      else this.checks.push({ label, status: 'fail', detail: this.redact(String(e?.message ?? e).split('\n')[0]).slice(0, 240) });
    }
  }

  note(s) {
    this.extra.push(this.redact(s));
  }
}

// ───────────────────────────────────────── scenarios ─────────────────────────────────────────

const SCENARIOS = [
  {
    id: 'BM-01',
    name: 'Cold start → interactive 3D map',
    async run(s) {
      // No warm-up: a fresh context has an empty HTTP cache and the probe starts with the document.
      const page = await s.newPage();
      await page.goto(s.url(), { waitUntil: 'commit' });
      let t2d = null;
      let t3d = null;
      await s.check('interactive 2D map (canvas + search)', async () => {
        t2d = await s.ready(page);
        return `${Math.round(t2d)} ms`;
      });
      await s.check('switch to 3D and paint', async () => {
        if (t2d == null) skip('map never became interactive');
        if (!(await toggleView(page, '3d'))) skip('no 2D/3D toggle');
        t3d = await nextPaint(page);
        return `${Math.round(t3d)} ms`;
      });
      const paint = await page.evaluate(() => {
        const fcp = performance.getEntriesByName('first-contentful-paint')[0];
        const nav = performance.getEntriesByType('navigation')[0];
        return { fcp: fcp?.startTime ?? null, dcl: nav?.domContentLoadedEventEnd ?? null };
      });
      const ready = t3d ?? t2d;
      s.durationOverride = ready;
      s.note(`fcp_ms=${round(paint.fcp, 0)} dcl_ms=${round(paint.dcl, 0)} interactive_2d_ms=${round(t2d, 0)} interactive_3d_ms=${round(t3d, 0)}`);
      if (ready != null) {
        const over = ready > 800;
        s.note(`budget 800 ms: ${over ? 'OVER' : 'met'} (${Math.round(ready)} ms)`);
        if (over && s.opts.strictBudgets) s.checks.push({ label: 'cold-start budget < 800 ms', status: 'fail', detail: `${Math.round(ready)} ms` });
      }
      await page.waitForTimeout(1500); // first seconds of the 3D maquette, idle
    },
  },
  {
    id: 'BM-02',
    name: 'Floor rail rapid scrubbing (×20 bursts)',
    async run(s) {
      const page = await s.open();
      const rail = await find(page.getByRole('navigation', { name: RX.floors }), 3000);
      let clicks = 0;
      await s.check('20 scrub bursts across every floor (2D ×10, 3D ×10)', async () => {
        if (!rail) skip('no floor rail');
        const buttons = rail.getByRole('button');
        const n = await buttons.count();
        if (n < 2) skip('fewer than two floors');
        let last = 0;
        for (let burst = 0; burst < 20; burst++) {
          if (burst === 10) await toggleView(page, '3d');
          const order = [...Array(n).keys()];
          if (burst % 2) order.reverse();
          for (const i of order) {
            await buttons.nth(i).click();
            clicks++;
            last = i;
          }
        }
        await nextPaint(page);
        const pressed = await buttons.nth(last).getAttribute('aria-pressed');
        if (pressed !== 'true') throw new Error(`last floor tapped is not active (aria-pressed=${pressed})`);
        return `${clicks} floor taps over ${n} floors`;
      });
      await page.waitForTimeout(600);
    },
  },
  {
    id: 'BM-03',
    name: 'Live bilingual search typing & query thrash',
    async run(s) {
      const page = await s.open();
      const box = await find(page.getByRole('searchbox'), 3000);
      if (!box) {
        await s.check('search field', async () => skip('no search field'));
        return;
      }
      await box.click();
      await nextPaint(page);
      const panel = panelOf(page);
      // Result rows live in the sheet's list (apps/web) or in a page-level list (older shells).
      const results = () => panel.locator('[role="list"] > button, [role="list"] .sn-row').or(page.getByRole('listitem').getByRole('button'));
      const field = page.getByRole('searchbox').first();
      const clearField = async () => {
        const v = (await field.inputValue()).length;
        for (let i = 0; i < v; i++) await page.keyboard.press('Backspace', { delay: 0 });
        await nextPaint(page);
      };
      const expectHits = async (q) => {
        await page.keyboard.type(q, { delay: 40 });
        await nextPaint(page);
        const n = await results().count();
        if (!n) throw new Error(`no results for "${q}"`);
        await clearField();
        return n;
      };
      for (const q of ['といれ', 'トイレ', 'locker', 'かいさつ', 'toilet']) {
        await s.check(`results for "${q}"`, async () => `${await expectHits(q)} hits`);
      }
      await s.check('empty state for a nonsense query', async () => {
        await page.keyboard.type('zzqxj', { delay: 30 });
        await nextPaint(page);
        const message = await find(panel.getByText(RX.noResults), 2000);
        const rows = await results().count();
        await clearField();
        if (!message && rows) throw new Error(`${rows} results for a nonsense query`);
        return message ? 'empty-state message shown' : 'no results (target has no empty-state message)';
      });
      await s.check('mid-query JA ↔ EN switch keeps the query', async () => {
        await page.keyboard.type('loc', { delay: 30 });
        const lang = await find(page.getByRole('button', { name: RX.langSwitch }), 1200);
        if (!lang) {
          await clearField();
          skip('language toggle not reachable while searching');
        }
        const before = await page.evaluate(() => document.documentElement.lang);
        await lang.click();
        await nextPaint(page);
        const value = await field.inputValue();
        if (value !== 'loc') throw new Error(`query became "${value}"`);
        await field.click();
        await page.keyboard.type('ker', { delay: 30 });
        await nextPaint(page);
        if (!(await results().count())) throw new Error('no results after language switch');
        await page.getByRole('button', { name: RX.langSwitch }).first().click();
        await nextPaint(page);
        const after = await page.evaluate(() => document.documentElement.lang);
        await field.click();
        await clearField();
        return `lang ${before} → … → ${after}`;
      });
      await s.check('query thrash (type/backspace bursts, no delay)', async () => {
        for (let r = 0; r < 6; r++) {
          await page.keyboard.type(r % 2 ? 'gate' : 'かいさつ', { delay: 0 });
          for (let i = 0; i < 2; i++) await page.keyboard.press('Backspace', { delay: 0 });
          await page.keyboard.type(r % 2 ? 'te' : 'つ', { delay: 0 });
          await clearField();
        }
        await nextPaint(page);
        return '6 bursts';
      });
    },
  },
  {
    id: 'BM-04',
    name: 'Route search & profile toggling',
    async run(s) {
      const page = await s.open();
      let group = null;
      let leaks = 0;
      let fastestStairs = 0;
      await s.check('plan a route to the first platform', async () => {
        await openFirstPlatform(page);
        group = await planRouteFromDetail(page);
      });
      await s.check('15 profile toggles (Fastest → Step-free → Indoor)', async () => {
        if (!group) skip('no route planner');
        const cycle = [RX.pStepFree, RX.pIndoor, RX.pFastest];
        for (let i = 0; i < 15; i++) {
          const rx = cycle[i % 3];
          if (!(await setProfile(page, group, rx))) throw new Error(`profile ${rx} not pressed after tap`);
          if (rx === RX.pStepFree) leaks += await stairSteps(page);
          if (rx === RX.pFastest) fastestStairs = Math.max(fastestStairs, await stairSteps(page));
        }
        return `${leaks} stair steps under Step-free`;
      });
      await s.check('endpoint swap ×6 with a profile change each time', async () => {
        if (!group) skip('no route planner');
        const swap = await find(page.getByRole('button', { name: RX.swap }), 2000);
        if (!swap) skip('no swap control');
        // Phone folds the endpoints into one summary line; desktop shows the from/to rows. The text is
        // compared only, never reported (it names station places).
        const endpoints = () =>
          page.evaluate(() => {
            const line = document.querySelector('.sn-endsum__line');
            if (line) return line.getAttribute('aria-label');
            const rows = [...document.querySelectorAll('.sn-endpoints__row')].map((r) => r.textContent?.trim() ?? '');
            return rows.length ? rows.join(' | ') : null;
          });
        const cycle = [RX.pStepFree, RX.pFastest, RX.pIndoor];
        let changed = 0;
        for (let i = 0; i < 6; i++) {
          const before = await endpoints();
          if (before == null) throw new Error('no endpoint summary or from/to rows shown');
          await swap.click();
          await nextPaint(page);
          const after = await endpoints();
          if (after === before) throw new Error(`swap ${i + 1} left the endpoints unchanged`);
          changed++;
          const rx = cycle[i % 3];
          await setProfile(page, group, rx);
          if (rx === RX.pStepFree) leaks += await stairSteps(page);
        }
        return `${changed}/6 swaps changed the endpoints`;
      });
      await s.check('0 stair/escalator leaks under Step-free', async () => {
        if (!group) skip('no route planner');
        if (leaks) throw new Error(`${leaks} stair/escalator steps shown under Step-free`);
        return `leaks=0 (Fastest route used ${fastestStairs} stair/escalator steps, so the check has teeth)`;
      });
    },
  },
  {
    id: 'BM-05',
    name: 'Turn-by-turn nav + Demo Walk + elevator outage reroute',
    async run(s) {
      const page = await s.open();
      let navOn = false;
      await s.check('start Step-free guidance', async () => {
        await openFirstPlatform(page);
        const group = await planRouteFromDetail(page);
        await setProfile(page, group, RX.pStepFree);
        const start = await find(page.getByRole('button', { name: RX.start }), 2500);
        if (!start) skip('no Start button');
        await start.click();
        // Current builds show the progress bar; older ones a Demo walk / Pause button.
        const shown = async () => (await walkProgress(page)) || (await page.getByRole('button', { name: RX.walkControl }).count());
        let open = await shown();
        for (const t0 = Date.now(); !open && Date.now() - t0 < 4000; open = await shown()) await page.waitForTimeout(100);
        if (!open) throw new Error('guidance sheet did not open');
        navOn = true;
      });
      const reroute = async () => {
        await expandSheet(page, 'full');
        const b = await find(page.getByRole('button', { name: RX.elevatorBlocked }), 2000);
        if (!b) return false;
        await b.scrollIntoViewIfNeeded();
        await b.click();
        await nextPaint(page);
        return true;
      };
      await s.check('live elevator reroute from the step list', async () => {
        if (!navOn) skip('guidance not running');
        if (!(await reroute())) skip('route has no reroutable elevator step');
        const notice = await find(page.getByRole('status').filter({ hasText: RX.rerouted }), 3000);
        const noRoute = notice ? null : await find(page.getByText(RX.noRoute), 1000);
        if (!notice && !noRoute) throw new Error('neither a reroute notice nor a no-route card appeared');
        // The notice names station elements; report only that it appeared.
        return notice ? 'reroute notice shown' : 'went straight to no-route';
      });
      await s.check('Demo Walk runs for 3 s, then rewinds', async () => {
        // #19 auto-walk on main; a pre-#19 Demo walk button or a visible Pause on baseline builds.
        // Every path must show the traveller advancing: >= 0.25 m on a metre signal over 3 s (a 1x
        // walk covers ~4 m, less on a slow software renderer because frame dt is capped), or a step
        // advance within 15 s when only the coarse "i/n" counter is shown.
        const walk = await find(page.getByRole('button', { name: RX.demoWalk }), 1500);
        const running = walk ? null : await find(page.getByRole('button', { name: RX.pause }), 500);
        if (walk) {
          await walk.click();
          // Starting a walk may reset progress; let that reach the DOM before taking the baseline.
          await page.waitForTimeout(300);
          await nextPaint(page);
        }
        const before = await walkProgress(page);
        if (!before) skip('no walk progress shown (guidance closed)');
        if (before.end && !walk) skip(`guidance already arrived (${before.src} at the end) and no Demo walk control is shown`);
        let after = before;
        if (before.metres) {
          await page.waitForTimeout(3000);
          after = await walkProgress(page);
          if (!after || after.src !== before.src || !(after.v - before.v >= 0.25)) {
            throw new Error(`traveller did not advance over 3 s (${before.src} ${before.v} → ${after ? `${after.src} ${after.v}` : 'gone'})`);
          }
        } else {
          for (const t0 = Date.now(); Date.now() - t0 < 15000 && after && after.v <= before.v; ) {
            await page.waitForTimeout(250);
            after = await walkProgress(page);
          }
          if (!after || !(after.v > before.v)) throw new Error(`step counter did not advance in 15 s (${before.v} → ${after?.v ?? 'gone'})`);
        }
        const advanced = `${before.src} ${before.v} → ${after.v}`;
        const pause = await find(page.getByRole('button', { name: RX.pause }), 500);
        if (pause) await pause.click();
        // Tapping the first step rewinds guidance, so the remaining elevator steps can be rerouted again.
        const first = page.locator('.sn-step').first();
        if (await first.count()) {
          await expandSheet(page, 'full');
          await first.scrollIntoViewIfNeeded();
          await first.click();
          await nextPaint(page);
        }
        const how = walk ? 'walked' : running ? 'already walking' : 'auto-walk';
        return `${how} (${advanced})${pause ? ', paused' : ''}${(await first.count()) ? ', rewound' : ''}`;
      });
      await s.check('reroute until no elevator is left → NoRouteCard, never stairs', async () => {
        if (!navOn) skip('guidance not running');
        let n = 0;
        for (; n < 5; n++) {
          if (await find(page.getByText(RX.noRoute), 300)) break;
          if (!(await reroute())) break;
        }
        await expandSheet(page, 'half');
        if (!(await find(page.getByText(RX.noRoute), 4000))) throw new Error(`no NoRouteCard after ${n} more reroutes`);
        const stairs = await stairSteps(page);
        if (stairs) throw new Error(`${stairs} stair steps shown after the outage`);
        return `NoRouteCard after ${n} more reroute(s)`;
      });
    },
  },
  {
    id: 'BM-06',
    name: 'Rapid Store Page switching (×10 hops)',
    async run(s) {
      const page = await s.open();
      let storePages = 0;
      let details = 0;
      let pinHops = 0;
      await s.check('10 hops: category list ↔ Store Page ↔ map pin, with scroll', async () => {
        for (let hop = 0; hop < 10; hop++) {
          let opened = false;
          if (hop % 3 === 2) {
            await goHome(page);
            await expandSheet(page, 'peek');
            const pin = await topmostMarker(page, hop);
            if (pin) {
              await page.mouse.click(pin.x, pin.y);
              opened = true;
              pinHops++;
            }
          }
          if (!opened) {
            let rows;
            try {
              rows = await openCategory(page, RX.catCafes);
            } catch {
              rows = await openCategory(page, RX.catShops);
            }
            const n = await rows.count();
            await rows.nth(hop % Math.max(1, n)).click();
          }
          const h1 = await find(panelOf(page).locator('h1'), 3000);
          if (!h1) throw new Error(`hop ${hop + 1}: no detail sheet`);
          details++;
          if (await page.locator('.sn-store-header').count()) storePages++;
          await expandSheet(page, 'full');
          const box = await panelOf(page).boundingBox();
          if (box) {
            await page.mouse.move(box.x + box.width / 2, box.y + Math.min(box.height - 20, 260));
            for (let k = 0; k < 4; k++) await page.mouse.wheel(0, 240);
            for (let k = 0; k < 4; k++) await page.mouse.wheel(0, -240);
          }
          await page.keyboard.press('Escape');
          await nextPaint(page);
        }
        return `${details} detail sheets (${pinHops} from map pins)`;
      });
      await s.check('Store Pages present among the hops', async () => {
        if (!details) skip('no detail sheet opened');
        if (!storePages) skip('target has no Store Pages (no .sn-store-header)');
        return `${storePages}/${details} hops were Store Pages`;
      });
    },
  },
  {
    id: 'BM-07',
    name: 'Coin Locker availability & reservation + 1-tap Step-free route',
    async run(s) {
      const page = await s.open();
      let rows = null;
      await s.check('locker list + "has space" filter', async () => {
        rows = await openCategory(page, RX.catLockers);
        const before = await rows.count();
        const chip = await find(page.getByRole('group').getByRole('button', { name: RX.hasSpace }), 1500);
        if (!chip) return `${before} banks (no vacancy filter)`;
        await chip.click();
        await nextPaint(page);
        const filtered = await rows.count();
        await chip.click();
        await nextPaint(page);
        return `${before} banks, ${filtered} with space`;
      });
      let reserved = false;
      await s.check('reserve then cancel a locker size', async () => {
        if (!rows) skip('no locker list');
        const n = Math.min(await rows.count(), 4);
        for (let i = 0; i < n && !reserved; i++) {
          if (i) rows = await openCategory(page, RX.catLockers);
          await rows.nth(i).click();
          const table = await find(page.locator('.sn-locker'), 2500);
          if (!table) skip('detail has no per-size availability table');
          const btn = page.locator('.sn-locker__row button[aria-pressed="false"]:not([disabled])').first();
          if (!(await btn.count())) {
            await page.keyboard.press('Escape');
            continue;
          }
          await btn.click();
          await nextPaint(page);
          const held = page.locator('.sn-locker__row button[aria-pressed="true"]');
          if ((await held.count()) !== 1) throw new Error('reservation not shown as held');
          await held.first().click();
          await nextPaint(page);
          if (await page.locator('.sn-locker__row button[aria-pressed="true"]').count()) throw new Error('cancel did not release the hold');
          reserved = true;
        }
        if (!reserved) skip('no reservable bank with free space');
        return 'held and released';
      });
      await s.check('1-tap Step-free route from the locker', async () => {
        if (!(await page.locator('.sn-locker').count())) {
          rows = await openCategory(page, RX.catLockers);
          await rows.first().click();
        }
        const btn = await find(panelOf(page).locator('.sn-btn--stepfree'), 1500) ?? (await find(panelOf(page).getByRole('button', { name: RX.stepFreeBtn }), 1000));
        if (!btn) skip('no 1-tap Step-free button');
        await btn.click();
        const group = await find(page.getByRole('group', { name: RX.routeType }), 3000);
        if (!group) throw new Error('route planner did not open');
        const pressed = await group.getByRole('button', { name: RX.pStepFree }).first().getAttribute('aria-pressed');
        if (pressed !== 'true') throw new Error('Step-free not selected');
        const leaks = await stairSteps(page);
        if (leaks) throw new Error(`${leaks} stair steps under Step-free`);
        return 'Step-free route, 0 stair steps';
      });
    },
  },
  {
    id: 'BM-08',
    name: 'My Spots save / rename / filter / remove + Undo / reload',
    async run(s) {
      const page = await s.open();
      const ALIAS = 'BM-08 spot';
      let savedCount = 0;
      let renamed = false;
      const openMySpots = async () => {
        if (!(await goHome(page))) skip('home sheet not found');
        const chip = await find(page.getByRole('group', { name: RX.categories }).getByRole('button', { name: RX.catMySpots }), 1500);
        if (!chip) skip('no My Spots entry');
        await chip.click();
        await expandSheet(page, 'full');
        await nextPaint(page);
        return page.locator('.sn-saved-row');
      };
      await s.check('save two places', async () => {
        for (let i = 0; i < 2; i++) {
          const rows = await openCategory(page, RX.catRestrooms);
          await rows.nth(i).click();
          const save = await find(panelOf(page).getByRole('button', { name: RX.save }), 2500);
          if (!save) skip('detail has no Save control');
          await save.click();
          await nextPaint(page);
          if (!(await find(panelOf(page).getByRole('button', { name: RX.saved }), 1500))) throw new Error('Save did not toggle to Saved');
          savedCount++;
          await page.keyboard.press('Escape');
        }
        return `${savedCount} saved`;
      });
      await s.check('inline rename', async () => {
        if (savedCount < 1) skip('nothing saved');
        const rows = await openMySpots();
        if ((await rows.count()) !== savedCount) throw new Error(`My Spots shows ${await rows.count()}, expected ${savedCount}`);
        const more = await find(rows.first().getByRole('button', { name: RX.moreActions }), 1500);
        if (!more) skip('no row actions menu');
        await more.click();
        await page.getByRole('menuitem', { name: RX.rename }).click();
        const input = await find(page.locator('.sn-rename-input'), 1500);
        if (!input) throw new Error('rename field did not open');
        await input.fill(ALIAS);
        await page.keyboard.press('Enter');
        await nextPaint(page);
        if (!(await find(rows.filter({ hasText: ALIAS }), 1500))) throw new Error('alias not shown');
        renamed = true;
      });
      await s.check('filter chip on and off', async () => {
        if (savedCount < 1) skip('nothing saved');
        const chip = await find(panelOf(page).getByRole('button', { name: RX.thisFloor }), 1000);
        if (!chip) skip('no filter chip in My Spots');
        await chip.click();
        await nextPaint(page);
        const filtered = await page.locator('.sn-saved-row').count();
        await chip.click();
        await nextPaint(page);
        const all = await page.locator('.sn-saved-row').count();
        if (all !== savedCount) throw new Error(`clearing the filter shows ${all}`);
        return `${filtered}/${all} on this floor`;
      });
      await s.check('persists across reload', async () => {
        if (savedCount < 1) skip('nothing saved');
        await s.segment();
        await page.reload({ waitUntil: 'domcontentloaded' });
        await s.ready(page);
        await page.evaluate(() => window.__bench.reset());
        const rows = await openMySpots();
        const n = await rows.count();
        if (n !== savedCount) throw new Error(`after reload My Spots shows ${n}, expected ${savedCount}`);
        if (renamed && !(await rows.filter({ hasText: ALIAS }).count())) throw new Error('alias lost on reload');
        return `${n} spots${renamed ? ', alias kept' : ''}`;
      });
      await s.check('remove + Undo', async () => {
        if (savedCount < 1) skip('nothing saved');
        const rows = page.locator('.sn-saved-row');
        const more = await find(rows.first().getByRole('button', { name: RX.moreActions }), 1500);
        if (!more) skip('no row actions menu');
        await more.click();
        await page.getByRole('menuitem', { name: RX.remove }).click();
        await nextPaint(page);
        if ((await rows.count()) !== savedCount - 1) throw new Error('row not removed');
        const undo = await find(page.getByRole('button', { name: RX.undo }), 2500);
        if (!undo) throw new Error('no Undo action in the toast');
        await undo.click();
        await nextPaint(page);
        if ((await rows.count()) !== savedCount) throw new Error('Undo did not restore the spot');
        return 'removed and restored';
      });
    },
  },
  {
    id: 'BM-09',
    name: 'Rapid menu / drawer / sheet thrash (×20 ops)',
    async run(s) {
      const page = await s.open();
      const counts = {};
      const bump = (k) => (counts[k] = (counts[k] ?? 0) + 1);
      const ops = {
        async menu() {
          const m = await find(page.getByRole('button', { name: RX.menu }), 1000);
          if (!m) return skip('no menu');
          await m.click();
          const d = await find(page.getByRole('dialog'), 2000);
          if (!d) throw new Error('menu did not open');
          await d.getByRole('button', { name: RX.close }).first().click();
          await page.getByRole('dialog').first().waitFor({ state: 'hidden', timeout: 3000 });
        },
        async lang() {
          const l = await find(page.getByRole('button', { name: RX.langSwitch }), 1000);
          if (!l) return skip('no language toggle');
          const before = await page.evaluate(() => document.documentElement.lang);
          await l.click();
          await nextPaint(page);
          const after = await page.evaluate(() => document.documentElement.lang);
          if (before && after === before) throw new Error('document language did not change');
        },
        async style() {
          const m = await find(page.getByRole('button', { name: RX.menu }), 1000);
          if (!m) return skip('no menu');
          await m.click();
          const d = await find(page.getByRole('dialog'), 2000);
          const group = d && (await find(d.getByRole('group', { name: RX.iconsFonts }), 800));
          if (!group) {
            if (d) await d.getByRole('button', { name: RX.close }).first().click();
            return skip('no Evolved ↔ Reference preset');
          }
          const before = await page.evaluate(() => document.documentElement.dataset.style ?? null);
          await group.locator('button[aria-pressed="false"]').first().click();
          await nextPaint(page);
          const after = await page.evaluate(() => document.documentElement.dataset.style ?? null);
          await d.getByRole('button', { name: RX.close }).first().click();
          if (before && after === before) throw new Error('style preset did not change');
        },
        async view() {
          const now = await currentView(page);
          if (now == null) return skip('no 2D/3D toggle');
          if (!(await toggleView(page, now === '3d' ? '2d' : '3d'))) throw new Error('view toggle did not take');
        },
        async sheet() {
          const grab = page.locator('.sn-sheet__grab');
          if (!(await grab.count())) {
            const c = await find(page.getByRole('button', { name: RX.collapse }), 800);
            if (!c) return skip('no bottom sheet or collapsible sidebar');
            await c.click();
            await page.waitForTimeout(120);
            const e = await find(page.getByRole('button', { name: RX.expand }), 2000);
            if (!e) throw new Error('sidebar did not collapse');
            await e.click();
            return;
          }
          // Flick up, then grab the sheet while its spring is still moving and drag it back down.
          const box = await grab.boundingBox();
          const x = box.x + box.width / 2;
          let y = box.y + 8;
          await page.mouse.move(x, y);
          await page.mouse.down();
          for (let k = 0; k < 5; k++) await page.mouse.move(x, (y -= 45));
          await page.mouse.up();
          await page.waitForTimeout(60);
          const mid = await grab.boundingBox();
          y = mid.y + 8;
          await page.mouse.move(x, y);
          await page.mouse.down();
          for (let k = 0; k < 5; k++) await page.mouse.move(x, (y += 40));
          await page.mouse.up();
          await page.waitForTimeout(80);
        },
      };
      const order = ['menu', 'lang', 'style', 'view', 'sheet'];
      const skipped = new Map();
      await s.check('20 ops: Menu, JA↔EN, Evolved↔Reference, 2D↔3D, sheet flick + mid-flight catch', async () => {
        for (let i = 0; i < 20; i++) {
          const k = order[i % order.length];
          if (skipped.has(k)) continue;
          try {
            await ops[k]();
            bump(k);
          } catch (e) {
            if (e instanceof SkipError) skipped.set(k, e.message);
            else throw new Error(`op ${i + 1} (${k}): ${e.message.split('\n')[0]}`);
          }
        }
        await page.waitForTimeout(500);
        const detent = await page.locator('.sn-sheet').getAttribute('data-detent').catch(() => null);
        if (detent && !['peek', 'half', 'full'].includes(detent)) throw new Error(`sheet ended in detent "${detent}"`);
        return Object.entries(counts).map(([k, v]) => `${k}×${v}`).join(' ');
      });
      for (const [k, why] of skipped) s.checks.push({ label: `op ${k}`, status: 'skipped', detail: why });
    },
  },
  {
    id: 'BM-10',
    name: 'Simultaneous 3D map pan/orbit + bottom sheet drag',
    async run(s) {
      const page = await s.open();
      await toggleView(page, '3d');
      const grab = page.locator('.sn-sheet__grab');
      const hasSheet = (await grab.count()) > 0;
      await s.check('two-finger: map pan + sheet drag in the same touch frames', async () => {
        if (!hasSheet) skip('no bottom sheet in this layout');
        if (!s.contextOptions.hasTouch) skip('touch not emulated');
        const cdp = await page.context().newCDPSession(page);
        const g = await grab.boundingBox();
        const pa = await canvasPoint(page, 0.25, 0.25);
        if (!pa) throw new Error('no exposed canvas area to pan');
        const a = { ...pa, id: 1 };
        const b = { x: g.x + g.width / 2, y: g.y + 8, id: 2 };
        const tp = (p) => ({ x: p.x, y: p.y, id: p.id, radiusX: 4, radiusY: 4, force: 1 });
        const send = (type, pts) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: pts.map(tp) });
        // Map markers are DOM buttons pinned to map positions, so their screen shift is the map's.
        const markers = () =>
          page.evaluate(() => [...document.querySelectorAll('.sn-marker')].slice(0, 12).map((m) => {
            const r = m.getBoundingClientRect();
            return [r.x, r.y];
          }));
        const before = await page.locator('.sn-sheet').getAttribute('data-detent');
        await send('touchStart', [a]);
        await send('touchStart', [a, b]);
        const m0 = await markers();
        if (!m0.length) throw new Error('no map markers to track the pan');
        const ax0 = a.x;
        for (let k = 0; k < 24; k++) {
          a.x += 6;
          a.y += k % 2 ? 2 : -2;
          b.y -= 12;
          await send('touchMove', [a, b]);
        }
        // Still two fingers down: the map must have followed finger A (+144 px right).
        await page.waitForTimeout(100);
        const m1 = await markers();
        const shifts = m0.map(([x], i) => (m1[i] ? m1[i][0] - x : 0)).sort((p, q) => p - q);
        const panX = shifts[Math.floor(shifts.length / 2)];
        const fingerX = a.x - ax0;
        await send('touchEnd', [a]);
        for (let k = 0; k < 10; k++) {
          a.x -= 8;
          await send('touchMove', [a]);
        }
        await send('touchEnd', []);
        await page.waitForTimeout(500);
        const after = await page.locator('.sn-sheet').getAttribute('data-detent');
        await cdp.detach();
        if (!(panX >= 0.5 * fingerX)) throw new Error(`map moved ${Math.round(panX)} px while finger A moved ${fingerX} px with both fingers down`);
        if (before === after) throw new Error(`sheet stayed "${after}" while the map was panned`);
        return `sheet ${before} → ${after}; map panned ${Math.round(panX)} px of the finger's ${fingerX} px with both fingers down`;
      });
      await s.check('orbit drag while the sheet spring is in flight', async () => {
        if (!hasSheet) {
          const c = await find(page.getByRole('button', { name: RX.collapse }), 800);
          if (c) await c.click();
        }
        const handle = page.locator('.sn-sheet__handle[role="slider"]');
        const detent = () => page.locator('.sn-sheet').getAttribute('data-detent');
        // Every attempt starts north-up, so a rejected attempt cannot leave the compass showing. The
        // compass hides within 0.03 rad of north while the bearing still glides, and a pointerdown does
        // not stop that glide, so also wait until the needle holds still for 3 frames.
        const northUp = async () => {
          let c = await compassState(page);
          if (c.shown) {
            await page.getByRole('button', { name: RX.northUp }).first().click();
            for (const t0 = Date.now(); Date.now() - t0 < 3000 && c.shown; ) {
              await page.waitForTimeout(100);
              c = await compassState(page);
            }
            if (c.shown) throw new Error('Reset to north did not bring the map back to north-up');
          }
          const settled = await page.evaluate(() => new Promise((res) => {
            const needle = () => {
              const b = [...document.querySelectorAll('button')].find((el) => /^(Reset to north|北を上に戻す)$/.test(el.getAttribute('aria-label') ?? ''));
              return b?.querySelector('svg')?.style.transform ?? '';
            };
            let prev = needle();
            let still = 0;
            const t0 = performance.now();
            const tick = () => {
              const cur = needle();
              still = cur === prev ? still + 1 : 0;
              prev = cur;
              if (still >= 3) res(true);
              else if (performance.now() - t0 > 3000) res(false);
              else requestAnimationFrame(tick);
            };
            requestAnimationFrame(tick);
          }));
          if (!settled) throw new Error('the bearing was still gliding 3 s after Reset to north');
          return compassState(page);
        };
        // Each attempt starts a fresh sheet spring (the handle owns the detent keys) and drags at once.
        // From pointerdown to pointerup a rAF sampler records the sheet transform and compass needle
        // each frame. The spring window runs from the first to the last frame where the sheet moved;
        // the drag feeds moves at a steady rate throughout. With a sheet, the attempt counts only if
        // the drag started on the canvas (markers are DOM buttons that drift over it), the bearing
        // turned on at least 2 frames inside the spring window, and its turn rate there is at least
        // 0.7 times the rate after (about 1.0 when orbit and spring coexist).
        // Without a sheet (desktop), at least 2 frames must turn it. At most 3 attempts, each north-up.
        let ok = null;
        let last = '';
        let c0 = null;
        for (let attempt = 0; attempt < 3 && !ok; attempt++) {
          c0 = await northUp();
          const p0 = await canvasPoint(page, 0.25, 0.3);
          if (!p0) throw new Error('no exposed canvas area to orbit');
          const { x, y } = p0;
          await page.mouse.move(x, y);
          await page.evaluate(() => {
            window.__benchDown = null;
            const needle = () => {
              const b = [...document.querySelectorAll('button')].find((el) => /^(Reset to north|北を上に戻す)$/.test(el.getAttribute('aria-label') ?? ''));
              const m = b && /rotate\(([-\d.e]+)rad\)/.exec(b.querySelector('svg')?.style.transform ?? '');
              return m ? Number(m[1]) : null;
            };
            addEventListener('pointerdown', (e) => {
              const sheet = document.querySelector('.sn-sheet');
              const d = (window.__benchDown = { canvas: e.target instanceof HTMLCanvasElement, frames: [], done: false });
              let up = false;
              addEventListener('pointerup', () => (up = true), { capture: true, once: true });
              const sample = () => {
                d.frames.push({ t: sheet?.style.transform ?? '', r: needle() });
                if (up || d.frames.length > 600) d.done = true;
                else requestAnimationFrame(sample);
              };
              sample();
            }, { capture: true, once: true });
          });
          const from = hasSheet ? await detent() : null;
          const key = from === 'peek' ? 'ArrowUp' : 'ArrowDown';
          await page.keyboard.down('Shift');
          await page.mouse.down();
          // The orbit is already moving when the spring starts, and keeps moving about once per frame
          // until well after the 0.36 s spring. Focusing the handle does not end the pointer drag.
          for (let k = 1; k <= 30; k++) {
            await page.mouse.move(x + k * 6, y + Math.sin(k / 4) * 20);
            // Focus + keydown in one round trip keeps the move cadence steady as the spring starts
            // (the canvas pointerdown took focus off the handle; its onKeyDown runs as for a real key).
            if (k === 2 && hasSheet) {
              await page.evaluate((key) => {
                const h = document.querySelector('.sn-sheet__handle[role="slider"]');
                h?.focus();
                h?.dispatchEvent(new KeyboardEvent('keydown', { key, code: key, bubbles: true, cancelable: true }));
              }, key);
            }
            await page.waitForTimeout(16);
          }
          await page.mouse.up();
          await page.keyboard.up('Shift');
          await page.waitForFunction(() => !window.__benchDown || window.__benchDown.done, null, { timeout: 3000 }).catch(() => {});
          const d = await page.evaluate(() => window.__benchDown);
          const onCanvas = d?.canvas === true;
          const to = hasSheet ? await detent() : null;
          // Frame interval i (frame i-1 → i) is in the spring window from the first to the last
          // interval where the sheet moved. Turns before the spring starts are not counted.
          const f = d?.frames ?? [];
          let springStart = 0;
          let springEnd = 0;
          const turned = [];
          for (let i = 1; i < f.length; i++) {
            if (f[i].t !== f[i - 1].t) {
              springStart ||= i;
              springEnd = i;
            }
            turned[i] = f[i - 1].r != null && f[i].r != null && Math.abs(f[i].r - f[i - 1].r) > 1e-4;
          }
          const turning = turned.filter(Boolean).length;
          const springFrames = springStart ? springEnd - springStart + 1 : 0;
          const afterFrames = f.length - 1 - springEnd;
          const turnsIn = springStart ? turned.slice(springStart, springEnd + 1).filter(Boolean).length : 0;
          const turnsOut = turned.slice(springEnd + 1).filter(Boolean).length;
          const rateIn = springFrames ? turnsIn / springFrames : 0;
          const rateOut = afterFrames > 0 ? turnsOut / afterFrames : 0;
          const tally = `${turnsIn} bearing turns in ${springFrames} spring frames, ${turnsOut} in ${afterFrames} after (rate ratio ${rateOut ? (rateIn / rateOut).toFixed(2) : 'n/a'})`;
          if (!onCanvas) last = 'the drag started on an overlay, not the canvas';
          else if (hasSheet && to === from) last = `the handle key did not move the sheet (still "${to}")`;
          else if (hasSheet && (turnsIn < 2 || rateIn < 0.7 * rateOut)) last = `orbit moves did not turn the map during the sheet spring (${tally})`;
          else if (!hasSheet && turning < 2) last = `the bearing did not turn during the drag (${turning} turning frames)`;
          else ok = { from, to, tally };
        }
        if (!ok) throw new Error(`no valid orbit drag in 3 attempts: ${last}`);
        for (let k = 0; k < 4; k++) await page.mouse.wheel(0, k % 2 ? 160 : -160);
        await page.waitForTimeout(700);
        const c1 = await compassState(page);
        if (!hasSheet) {
          const e = await find(page.getByRole('button', { name: RX.expand }), 800);
          if (e) await e.click();
        }
        if (!c1.shown) throw new Error('bearing unchanged after the orbit drag (map still north-up, compass hidden)');
        const turn = c0?.rad != null && c1.rad != null ? ` (${c0.rad.toFixed(2)} → ${c1.rad.toFixed(2)} rad)` : '';
        const where = hasSheet ? `sheet ${ok.from} → ${ok.to}, ${ok.tally}` : 'sidebar collapsed';
        return `${where}; bearing changed, compass shown${turn}`;
      });
    },
  },
  {
    id: 'BM-11',
    name: 'Multi-station package switching & mid-flight cancellation',
    async run(s) {
      const dir = s.opts.bundlesDir ? path.resolve(s.opts.bundlesDir) : null;
      const bundles = dir ? fs.readdirSync(dir).filter((f) => /^[a-z0-9][a-z0-9._-]*\.knznav$/.test(f) && fs.statSync(path.join(dir, f)).isFile()).sort() : [];
      if (dir && !bundles.length) s.note(`--bundles-dir has no *.knznav files; using the synthetic fallback`);
      if (bundles.length) {
        const slugs = bundles.map((f) => f.slice(0, -7));
        slugs.forEach((slug, i) => s.secrets.push([slug, `pkg-${i + 1}`]));
        // Bundle bodies the page actually received, and the ones whose request the page aborted.
        const served = [];
        const aborted = [];
        const failed = new Set();
        // While set, the response for `hold.slug` waits on `hold.gate`, so a load stays in flight.
        let hold = null;
        // Serve the local bundles to the page without copying them: the app's own discovery endpoint.
        s.routes = async (ctx) => {
          await ctx.route('**/__demo-bundles/**', async (route) => {
            const tail = decodeURIComponent(new URL(route.request().url()).pathname.split('/__demo-bundles/')[1] ?? '');
            if (tail === 'index.json') {
              const list = bundles.map((f) => ({ file: f, slug: f.slice(0, -7), size_bytes: fs.statSync(path.join(dir, f)).size }));
              return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify({ bundles: list }) });
            }
            if (!bundles.includes(tail)) return route.fulfill({ status: 404, body: '' });
            const slug = tail.slice(0, -7);
            if (hold?.slug === slug) {
              hold.entered();
              await hold.gate;
            }
            // Fulfilling a request the page already aborted is a silent no-op, so check first.
            if (failed.has(route.request())) return route.abort().catch(() => {});
            await route.fulfill({ status: 200, contentType: 'application/octet-stream', body: fs.readFileSync(path.join(dir, tail)) });
            served.push(slug);
          });
        };
        const page = await s.open();
        page.on('requestfailed', (r) => {
          const m = /\/__demo-bundles\/([^/?#]+)\.knznav/.exec(decodeURIComponent(r.url()));
          if (!m) return;
          failed.add(r);
          aborted.push(m[1]);
        });
        const menu = await find(page.getByRole('button', { name: RX.menu }), 1500);
        // Scoped to the package list: My Spots reuses .sn-demo-bundle in the same drawer.
        const items = page.locator('.sn-demo-bundles .sn-demo-bundle');
        const itemFor = (slug) =>
          items.filter({ has: page.locator('.sn-demo-bundle__slug', { hasText: new RegExp(`^${slug.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`) }) });
        const idle = () => page.waitForFunction(() => !document.querySelector('.sn-demo-bundles .sn-demo-bundle[disabled]'), null, { timeout: 60000 });
        const openMenu = async () => {
          await page.getByRole('dialog').first().waitFor({ state: 'hidden', timeout: 5000 }).catch(() => {});
          await menu.click();
          if (!(await find(items, 3000))) skip('menu has no demo-package list');
          await idle(); // #19 auto-loads the first bundle at startup
        };
        /** The loaded package: the pressed item (#19), else the last one this check loaded. */
        let active = null;
        const activeSlug = async () => {
          const pressed = page.locator('.sn-demo-bundles .sn-demo-bundle[aria-pressed="true"]');
          if (await pressed.count()) return (await pressed.first().locator('.sn-demo-bundle__slug').innerText()).trim();
          return active;
        };
        const nextSlug = (cur, after = cur) => {
          const from = Math.max(0, slugs.indexOf(after));
          for (let k = 1; k <= slugs.length; k++) {
            const c = slugs[(from + k) % slugs.length];
            if (c !== cur) return c;
          }
          return null;
        };
        /** Loading a package closes the menu and confirms with a toast; wait for both, then interactive. */
        const awaitLoaded = async (slug, how) => {
          await page.getByRole('dialog').first().waitFor({ state: 'hidden', timeout: 60000 }).catch(() => {
            throw new Error(`${slug} via ${how}: menu still open, the load never completed`);
          });
          if (!(await find(page.getByText(RX.loaded), 5000))) throw new Error(`${slug} via ${how}: no "loaded" confirmation`);
          await waitInteractive(page, 60000);
        };

        await s.check(`3 rounds, each switching to a different package (${bundles.length} bundles)`, async () => {
          if (!menu) skip('no menu');
          if (slugs.length < 2) skip('needs at least two bundles to switch between');
          const trail = [];
          for (let round = 0; round < 3; round++) {
            await openMenu();
            const cur = await activeSlug();
            const target = nextSlug(cur, trail.at(-1) ?? cur);
            const btn = itemFor(target).first();
            if (!(await btn.count())) throw new Error(`package ${target} is not listed`);
            const n = served.filter((x) => x === target).length;
            await btn.click(); // a real, enabled click: a failure fails the check
            await awaitLoaded(target, 'menu');
            if (served.filter((x) => x === target).length !== n + 1) throw new Error(`round ${round + 1}: ${target} was never fetched`);
            active = target;
            trail.push(target);
            await page.waitForTimeout(400);
          }
          return `${trail.join(' → ')}, each fetched once and loaded`;
        });

        await s.check('supersede an in-flight package load (last request wins)', async () => {
          if (!menu) skip('no menu');
          if (slugs.length < 2) skip('needs at least two bundles');
          await openMenu();
          const cur = await activeSlug();
          const first = nextSlug(cur);
          const second = nextSlug(first);
          // Count "loaded" toasts as they mount: visible ones expire, so a snapshot would undercount.
          await page.evaluate((src) => {
            const re = new RegExp(src);
            window.__benchLoaded = 0;
            window.__benchLoadedObs?.disconnect();
            window.__benchLoadedObs = new MutationObserver((recs) => {
              for (const r of recs) for (const n of r.addedNodes) if (n.nodeType === 1 && re.test(n.textContent ?? '')) window.__benchLoaded++;
            });
            window.__benchLoadedObs.observe(document.body, { childList: true, subtree: true });
          }, RX.loaded.source);
          let release;
          const entered = new Promise((r) => (hold = { slug: first, gate: new Promise((g) => (release = g)), entered: r }));
          try {
            const servedBefore = served.length;
            await itemFor(first).first().click();
            await Promise.race([entered, page.waitForTimeout(10000).then(() => Promise.reject(new Error(`${first} was never requested`)))]);
            // The package buttons serialize taps while a load runs; the file input does not.
            const total = await items.count();
            const disabled = await page.locator('.sn-demo-bundles .sn-demo-bundle[disabled]').count();
            if (disabled !== total) throw new Error(`only ${disabled}/${total} package buttons disabled while ${first} loads`);
            await page.locator('input[type="file"]').first().setInputFiles(path.join(dir, `${second}.knznav`));
            await awaitLoaded(second, 'file input');
            release();
            await page.waitForTimeout(1500);
            if (!aborted.includes(first)) throw new Error(`the superseded ${first} request was not aborted`);
            if (served.slice(servedBefore).includes(first)) throw new Error(`the superseded ${first} body still reached the page`);
            const toasts = await page.evaluate(() => {
              window.__benchLoadedObs.disconnect();
              return window.__benchLoaded;
            });
            if (toasts !== 1) throw new Error(`${toasts} "loaded" confirmations after release; expected only ${second}'s`);
            active = second;
            return `${first} held in flight (buttons disabled ${disabled}/${total}), ${second} loaded from file and won; ${first} aborted`;
          } finally {
            hold = null;
            release?.();
          }
        });

        await s.check('back to the synthetic station', async () => {
          if (!menu) skip('no menu');
          await page.getByRole('dialog').first().waitFor({ state: 'hidden', timeout: 5000 }).catch(() => {});
          await menu.click();
          const back = await find(page.getByRole('button', { name: RX.backToSynthetic }), 3000);
          if (!back) {
            await page.keyboard.press('Escape');
            skip('no "back to synthetic" control');
          }
          await back.click();
          await page.keyboard.press('Escape');
          await waitInteractive(page, 60000);
          return 'synthetic station interactive';
        });
        await s.check('deep link ?bundle=<slug> cold load', async () => {
          await s.segment();
          const slug = bundles[0].slice(0, -7);
          await page.goto(s.url({ bundle: slug }), { waitUntil: 'domcontentloaded' });
          await s.ready(page, 60000, true);
          await page.evaluate(() => window.__bench.reset());
          return 'loaded';
        });
        return;
      }

      s.note('no local bundles: synthetic fallback (reload/navigation thrash + exported-fixture package swaps)');
      const page = await s.open();
      const reloads = [];
      await s.check('5 reloads to interactive', async () => {
        for (let i = 0; i < 5; i++) {
          await s.segment();
          const t0 = Date.now();
          await page.reload({ waitUntil: 'commit' });
          await s.ready(page);
          reloads.push(Date.now() - t0);
          await page.evaluate(() => window.__bench.reset());
        }
        return `reload→interactive ms: ${reloads.join(', ')}`;
      });
      await s.check('3 navigations cancelled mid-flight', async () => {
        for (let i = 0; i < 3; i++) {
          await s.segment();
          await page.goto(s.url({ r: `a${i}` }), { waitUntil: 'commit' });
          await page.goto(s.url({ r: `b${i}` }), { waitUntil: 'commit' });
          await s.ready(page);
          await page.evaluate(() => window.__bench.reset());
        }
        return 'each superseding load reached interactive';
      });
      await s.check('export fixture → load it twice (2nd cancels 1st) → back to synthetic', async () => {
        const menu = await find(page.getByRole('button', { name: RX.menu }), 1500);
        if (!menu) skip('no menu');
        await menu.click();
        const exp = await find(page.getByRole('button', { name: RX.exportFixture }), 2000);
        if (!exp) {
          await page.keyboard.press('Escape');
          skip('no fixture exporter');
        }
        const [download] = await Promise.all([page.waitForEvent('download', { timeout: 60000 }), exp.click()]);
        const file = path.join(os.tmpdir(), `bench-ui-${process.pid}-${Date.now()}.knznav`);
        await download.saveAs(file);
        try {
          const input = page.locator('input[type="file"]').first();
          await input.setInputFiles(file);
          await input.setInputFiles(file); // supersedes the first load while it is in flight
          const toast = await find(page.getByText(RX.loaded), 60000);
          if (!toast) throw new Error('package never finished loading');
          await page.waitForFunction(() => ![...document.querySelectorAll('button')].some((b) => b.disabled && /Loading|読み込み中/.test(b.textContent ?? '')), null, { timeout: 60000 });
          await page.waitForTimeout(500);
          const completed = await page.getByText(RX.loaded).count();
          // Loading a package closes the menu; let the drawer finish leaving before reopening it.
          await page.getByRole('dialog').first().waitFor({ state: 'hidden', timeout: 5000 }).catch(() => {});
          let back = await find(page.getByRole('button', { name: RX.backToSynthetic }), 800);
          if (!back) {
            await menu.click();
            back = await find(page.getByRole('button', { name: RX.backToSynthetic }), 3000);
          }
          if (!back) throw new Error('no "back to synthetic" after loading a package');
          await back.click();
          await page.keyboard.press('Escape');
          await waitInteractive(page);
          const race = completed > 1 ? 'both loads completed (the first finished before the second began)' : 'second load superseded the first';
          return `${Math.round(fs.statSync(file).size / 1024)} KiB package; ${race}; back to synthetic`;
        } finally {
          fs.rmSync(file, { force: true });
        }
      });
    },
  },
  {
    id: 'BM-12',
    name: 'Edge ergonomics & accessibility',
    async run(s) {
      const page = await s.open({}, { viewport: { width: 667, height: 375 } });
      await s.check('landscape 667×375: no horizontal overflow, sheet scrolls', async () => {
        if (!(await noHorizontalOverflow(page))) throw new Error('page scrolls horizontally');
        await expandSheet(page, 'full');
        const box = await panelOf(page).boundingBox();
        if (!box) throw new Error('no information panel');
        await page.mouse.move(box.x + box.width / 2, box.y + box.height * 0.6);
        for (let k = 0; k < 5; k++) await page.mouse.wheel(0, 200);
        for (let k = 0; k < 5; k++) await page.mouse.wheel(0, -200);
        const search = await find(page.getByRole('searchbox'), 1500);
        if (!search) throw new Error('search field not visible in landscape');
        return `${box.width}×${Math.round(box.height)} panel`;
      });
      await s.check('prefers-reduced-motion: reduce', async () => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        if (!(await page.evaluate(() => matchMedia('(prefers-reduced-motion: reduce)').matches))) skip('emulation unsupported');
        await expandSheet(page, 'peek');
        await toggleView(page, '3d');
        await toggleView(page, '2d');
        const m = await find(page.getByRole('button', { name: RX.menu }), 1000);
        if (m) {
          await m.click();
          await page.keyboard.press('Escape');
        }
        return 'view toggles and menu under reduced motion';
      });
      await s.check('prefers-reduced-transparency: reduce → solid materials', async () => {
        const cdp = await page.context().newCDPSession(page);
        await cdp.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-reduced-transparency', value: 'reduce' }] });
        const supported = await page.evaluate(() => matchMedia('(prefers-reduced-transparency: reduce)').matches);
        if (!supported) {
          await cdp.detach();
          skip('browser does not support prefers-reduced-transparency');
        }
        const filters = await page.evaluate(() => [...document.querySelectorAll('.sn-material')].map((e) => getComputedStyle(e).backdropFilter));
        await cdp.send('Emulation.setEmulatedMedia', { features: [] });
        await cdp.detach();
        if (!filters.length) return 'media query applied (target has no .sn-material surfaces)';
        const blurred = filters.filter((f) => f && f !== 'none').length;
        if (blurred) throw new Error(`${blurred}/${filters.length} materials still blur`);
        return `${filters.length} materials solid`;
      });
      await s.check('text scaling (default font 16 → 24 px)', async () => {
        const cdp = await page.context().newCDPSession(page);
        const before = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));
        const hadMenu = await page.getByRole('button', { name: RX.menu }).first().isVisible().catch(() => false);
        await cdp.send('Page.setFontSizes', { fontSizes: { standard: 24, fixed: 20 } });
        await page.waitForTimeout(300);
        const after = await page.evaluate(() => parseFloat(getComputedStyle(document.documentElement).fontSize));
        const overflow = !(await noHorizontalOverflow(page));
        const menuVisible = await page.getByRole('button', { name: RX.menu }).first().isVisible().catch(() => false);
        await cdp.send('Page.setFontSizes', { fontSizes: { standard: 16, fixed: 13 } });
        await cdp.detach();
        if (overflow) throw new Error('horizontal overflow at 150% text');
        if (hadMenu && !menuVisible) throw new Error('Menu button lost at 150% text');
        return after > before ? `root ${before}px → ${after}px, layout intact` : `root font fixed at ${before}px (text does not follow the user setting)`;
      });
    },
  },
];

// ──────────────────────────────────────── infrastructure ────────────────────────────────────────

function repoRoot() {
  try {
    return execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: APP_DIR, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return path.resolve(APP_DIR, '..', '..');
  }
}

function resolveTargetDir(o) {
  const candidates = o.targetDir ? [o.targetDir] : [o.target, path.join(repoRoot(), o.target)];
  for (const c of candidates) {
    const d = path.resolve(c);
    if (fs.existsSync(path.join(d, 'package.json'))) return d;
  }
  if (!o.targetDir && o.target === 'apps/web') return APP_DIR;
  throw new Error(`Cannot find an app directory for target "${o.target}". Pass --target-dir <dir> (e.g. a git worktree of that branch).`);
}

function gitSha(dir) {
  try {
    return execFileSync('git', ['rev-parse', '--short=12', 'HEAD'], { cwd: dir, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  } catch {
    return null;
  }
}

async function loadPlaywright(o, targetDir) {
  const bases = [o.playwright, process.env.PLAYWRIGHT_MODULE, process.cwd(), APP_DIR, targetDir].filter(Boolean);
  const tryImport = async (resolved) => {
    const mod = await import(pathToFileURL(resolved).href);
    const chromium = mod.chromium ?? mod.default?.chromium;
    return chromium ? { chromium, from: resolved } : null;
  };
  const fromBase = async (base) => {
    const req = createRequire(path.join(path.resolve(base), '__bench__.js'));
    for (const name of ['playwright', 'playwright-core', '@playwright/test']) {
      try {
        const hit = await tryImport(req.resolve(name));
        if (hit) return hit;
      } catch {}
    }
    // `base` may be the package directory itself
    try {
      const pkg = JSON.parse(fs.readFileSync(path.join(base, 'package.json'), 'utf8'));
      if (/^(playwright|playwright-core|@playwright\/test)$/.test(pkg.name)) return await tryImport(req.resolve(path.resolve(base)));
    } catch {}
    return null;
  };
  for (const b of bases) {
    const hit = await fromBase(b);
    if (hit) return hit;
  }
  const extra = [];
  try {
    extra.push(execSync('npm root -g', { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim());
  } catch {}
  try {
    const bin = execSync('command -v playwright', { encoding: 'utf8', shell: '/bin/sh', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
    if (bin) extra.push(path.resolve(path.dirname(fs.realpathSync(bin)), '..'));
  } catch {}
  for (const b of extra) {
    const hit = (await fromBase(b)) ?? (await fromBase(path.join(b, '..')));
    if (hit) return hit;
  }
  throw new Error(
    'Playwright not found. Either:\n' +
      '  npm i --no-save playwright && npx playwright install chromium   (in apps/web)\n' +
      '  or pass --playwright <dir containing node_modules/playwright>, or set PLAYWRIGHT_MODULE.',
  );
}

const freePort = () =>
  new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });

async function waitForHttp(url, ms, child) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (child.exitCode != null) throw new Error(`server exited with code ${child.exitCode}`);
    try {
      const r = await fetch(url, { cache: 'no-store' });
      if (r.ok) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 200));
  }
  throw new Error(`server did not answer at ${url} within ${ms} ms`);
}

async function startServer(o, dir, onSpawn) {
  const viteJs = path.join(dir, 'node_modules', 'vite', 'bin', 'vite.js');
  if (!fs.existsSync(viteJs)) throw new Error(`${dir} has no node_modules/vite — run npm install there first.`);
  if (o.server === 'preview' && (o.build || !fs.existsSync(path.join(dir, 'dist', 'index.html')))) {
    log(`building ${path.relative(process.cwd(), dir) || '.'} (vite build)…`);
    const r = spawnSync(process.execPath, [viteJs, 'build', '--logLevel', 'warn'], { cwd: dir, stdio: ['ignore', 'inherit', 'inherit'] });
    if (r.signal) {
      // Interrupted, not failed: exit like the shell would (128 + signal number).
      signalExitCode ??= 128 + (os.constants.signals[r.signal] ?? 0);
      throw new Error(`vite build terminated by ${r.signal}`);
    }
    if (r.status !== 0) throw new Error('vite build failed');
  }
  const port = await freePort();
  const args = o.server === 'preview' ? ['preview'] : [];
  args.push('--host', '127.0.0.1', '--port', String(port), '--strictPort');
  const child = spawn(process.execPath, [viteJs, ...args], { cwd: dir, detached: true, stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  child.stdout.on('data', (d) => (out = (out + d).slice(-4000)));
  child.stderr.on('data', (d) => (out = (out + d).slice(-4000)));
  const url = `http://127.0.0.1:${port}`;
  let stopped = false;
  const stop = () => {
    if (stopped || child.exitCode != null) return;
    stopped = true;
    try {
      process.kill(-child.pid, 'SIGTERM');
    } catch {
      try {
        child.kill('SIGTERM');
      } catch {}
    }
  };
  onSpawn?.(stop);
  try {
    await waitForHttp(url + '/', 60000, child);
  } catch (e) {
    stop();
    throw new Error(`${e.message}\n${out}`);
  }
  log(`vite ${o.server} on ${url} (pid ${child.pid})`);
  return { url, stop };
}

const log = (...a) => console.error('[bench-ui]', ...a);

// ─────────────────────────────────────────── scoring ───────────────────────────────────────────

function scoreScenario(s, wallMs) {
  const d = s.agg.deltas;
  const durationS = d.reduce((a, b) => a + b, 0) / 1000;
  const lat = s.agg.lat;
  const failed = s.checks.filter((c) => c.status === 'fail');
  const passed = s.checks.filter((c) => c.status === 'pass');
  let status = failed.length ? 'fail' : passed.length ? 'pass' : 'skipped';
  const notes = [
    ...s.checks.map((c) => `${c.status === 'pass' ? 'PASS' : c.status === 'fail' ? 'FAIL' : 'SKIP'} ${c.label}${c.detail ? ` — ${c.detail}` : ''}`),
    ...s.extra,
  ];
  if (s.consoleErrors.length) {
    status = 'fail';
    notes.push(...s.consoleErrors.slice(0, 5).map((e) => `console error: ${e}`));
  }
  return {
    id: s.id,
    name: s.name,
    status,
    duration_ms: round(s.durationOverride ?? wallMs, 0),
    action_p50_ms: round(quantile(lat, 0.5)),
    action_p95_ms: round(quantile(lat, 0.95)),
    frame_p50_ms: round(quantile(d, 0.5), 2),
    frame_p95_ms: round(quantile(d, 0.95), 2),
    frame_p99_ms: round(quantile(d, 0.99), 2),
    hitch_ms_per_s: durationS > 0 ? round(hitchMs(d) / durationS) : null,
    long_tasks: s.agg.longTasks,
    peak_heap_mb: s.agg.hasMemory ? round(s.agg.peakHeap / 1048576) : null,
    console_errors: s.consoleErrors.length,
    notes,
    _frames: d,
  };
}

function summarize(scenarios) {
  const all = scenarios.flatMap((s) => s._frames);
  const durationS = all.reduce((a, b) => a + b, 0) / 1000;
  return {
    passed: scenarios.filter((s) => s.status === 'pass').length,
    failed: scenarios.filter((s) => s.status === 'fail').length,
    skipped: scenarios.filter((s) => s.status === 'skipped').length,
    total_console_errors: scenarios.reduce((a, s) => a + s.console_errors, 0),
    overall_frame_p50_ms: round(quantile(all, 0.5), 2),
    overall_frame_p95_ms: round(quantile(all, 0.95), 2),
    overall_hitch_ms_per_s: durationS > 0 ? round(hitchMs(all) / durationS) : null,
  };
}

// ─────────────────────────────────────────── markdown ───────────────────────────────────────────

const fmt = (v, unit = '') => (v == null ? '—' : `${v}${unit}`);
const STATUS = { pass: 'PASS', fail: 'FAIL', skipped: 'SKIP' };

function scorecardMarkdown(card) {
  const L = [];
  L.push(`### Sta.Navi UI benchmark — \`${card.target}\` @ \`${card.git_sha ?? 'unknown'}\``);
  L.push('');
  L.push(`${card.device} · ${card.viewport.name} ${card.viewport.width}×${card.viewport.height}@${card.viewport.dpr}x · ${card.timestamp_iso}`);
  L.push('');
  const s = card.summary;
  L.push(`**${s.passed} pass · ${s.failed} fail · ${s.skipped} skip** · console errors ${s.total_console_errors} · frames p50 ${fmt(s.overall_frame_p50_ms, ' ms')} / p95 ${fmt(s.overall_frame_p95_ms, ' ms')} · hitch ${fmt(s.overall_hitch_ms_per_s, ' ms/s')}`);
  L.push('');
  L.push('| ID | Scenario | Status | Duration | Action p50 / p95 | Frame p50 / p95 / p99 | Hitch ms/s | Long tasks | Heap MB | Errors |');
  L.push('| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |');
  for (const r of card.scenarios) {
    L.push(
      `| ${r.id} | ${r.name} | ${STATUS[r.status] ?? r.status} | ${fmt(r.duration_ms, ' ms')} | ${fmt(r.action_p50_ms)} / ${fmt(r.action_p95_ms)} ms | ${fmt(r.frame_p50_ms)} / ${fmt(r.frame_p95_ms)} / ${fmt(r.frame_p99_ms)} ms | ${fmt(r.hitch_ms_per_s)} | ${r.long_tasks} | ${fmt(r.peak_heap_mb)} | ${r.console_errors} |`,
    );
  }
  const flagged = card.scenarios.flatMap((r) => r.notes.filter((n) => /^(FAIL|SKIP)|^console error/.test(n)).map((n) => `- **${r.id}** ${n}`));
  if (flagged.length) {
    L.push('', '<details><summary>Failed and skipped sub-checks</summary>', '', ...flagged, '', '</details>');
  }
  return L.join('\n');
}

function delta(a, b, lowerIsBetter = true) {
  if (a == null && b == null) return '—';
  if (a == null || b == null) return `${fmt(a)} → ${fmt(b)}`;
  const diff = b - a;
  const pct = a !== 0 ? (diff / a) * 100 : diff === 0 ? 0 : Infinity;
  let mark = '';
  if (Math.abs(pct) >= 10 && Math.abs(diff) >= 0.5) mark = (diff > 0) === lowerIsBetter ? ' 🔺' : ' 🟢';
  const p = Number.isFinite(pct) ? `${pct >= 0 ? '+' : ''}${pct.toFixed(1)}%` : 'new';
  return `${fmt(a)} → ${fmt(b)} (${p})${mark}`;
}

function compareMarkdown(A, B, nameA, nameB) {
  const L = [];
  L.push(`### Sta.Navi UI benchmark — compare`);
  L.push('');
  L.push(`- **A** \`${A.target}\` @ \`${A.git_sha ?? '?'}\` · ${A.viewport?.name ?? '?'} · ${A.timestamp_iso} (${nameA})`);
  L.push(`- **B** \`${B.target}\` @ \`${B.git_sha ?? '?'}\` · ${B.viewport?.name ?? '?'} · ${B.timestamp_iso} (${nameB})`);
  if (A.device !== B.device) L.push(`- ⚠ different devices: \`${A.device}\` vs \`${B.device}\``);
  if (A.viewport?.name !== B.viewport?.name) L.push(`- ⚠ different viewports: \`${A.viewport?.name}\` vs \`${B.viewport?.name}\``);
  L.push('');
  L.push('Cells read `A → B (Δ%)`. 🔺 regression, 🟢 improvement (≥ 10 % and ≥ 0.5 absolute). Lower is better everywhere.');
  L.push('');
  L.push('| ID | Status A → B | Frame p50 ms | Frame p95 ms | Hitch ms/s | Action p50 ms | Action p95 ms | Errors |');
  L.push('| --- | --- | --- | --- | --- | --- | --- | --- |');
  const ids = [...new Set([...A.scenarios.map((s) => s.id), ...B.scenarios.map((s) => s.id)])].sort();
  for (const id of ids) {
    const a = A.scenarios.find((s) => s.id === id) ?? {};
    const b = B.scenarios.find((s) => s.id === id) ?? {};
    const sa = STATUS[a.status] ?? '—';
    const sb = STATUS[b.status] ?? '—';
    const st = sa === sb ? sa : `${sa} → **${sb}**`;
    L.push(
      `| ${id} | ${st} | ${delta(a.frame_p50_ms, b.frame_p50_ms)} | ${delta(a.frame_p95_ms, b.frame_p95_ms)} | ${delta(a.hitch_ms_per_s, b.hitch_ms_per_s)} | ${delta(a.action_p50_ms, b.action_p50_ms)} | ${delta(a.action_p95_ms, b.action_p95_ms)} | ${delta(a.console_errors, b.console_errors)} |`,
    );
  }
  const sa = A.summary ?? {};
  const sb = B.summary ?? {};
  L.push(
    `| **All** | ${sa.passed}/${sa.failed}/${sa.skipped} → ${sb.passed}/${sb.failed}/${sb.skipped} | ${delta(sa.overall_frame_p50_ms, sb.overall_frame_p50_ms)} | ${delta(sa.overall_frame_p95_ms, sb.overall_frame_p95_ms)} | ${delta(sa.overall_hitch_ms_per_s, sb.overall_hitch_ms_per_s)} | | | ${delta(sa.total_console_errors, sb.total_console_errors)} |`,
  );
  L.push('');
  L.push('`All` status reads pass/fail/skip counts.');
  return L.join('\n');
}

// ───────────────────────────────────────────── main ─────────────────────────────────────────────

const VIEWPORTS = {
  mobile: { name: 'mobile', width: 390, height: 844, dpr: 2, touch: true },
  desktop: { name: 'desktop', width: 1440, height: 900, dpr: 1, touch: false },
};

function validateCard(c, file) {
  if (!c || c.schema_version?.split('.')[0] !== '1' || !Array.isArray(c.scenarios)) throw new Error(`${file} is not a v1 scorecard`);
  return c;
}

async function runCompare(o) {
  const [fa, fb] = o.compare;
  const A = validateCard(JSON.parse(fs.readFileSync(fa, 'utf8')), fa);
  const B = validateCard(JSON.parse(fs.readFileSync(fb, 'utf8')), fb);
  const md = compareMarkdown(A, B, path.basename(fa), path.basename(fb));
  console.log(md);
  if (o.md) writeFileMkdir(o.md, md + '\n');
}

function writeFileMkdir(file, text) {
  fs.mkdirSync(path.dirname(path.resolve(file)), { recursive: true });
  fs.writeFileSync(file, text);
}

async function runBench(o) {
  const vp = VIEWPORTS[o.viewport];
  const selected = o.scenarios ? SCENARIOS.filter((s) => o.scenarios.includes(s.id)) : SCENARIOS;
  const targetDir = o.start ? resolveTargetDir(o) : o.targetDir ? path.resolve(o.targetDir) : APP_DIR;
  const pw = await loadPlaywright(o, targetDir);
  log(`playwright: ${pw.from}`);

  // Registered by startServer right after spawn, so a signal during startup still kills vite.
  let stopServer = null;
  let browser;
  const cleanup = () => stopServer?.();
  for (const [sig, code] of [['SIGINT', 130], ['SIGTERM', 143]]) {
    process.on(sig, async () => {
      if (signalExitCode != null) return;
      // Sticky: the main flow may unwind (and try to exit) while browser.close() is pending.
      signalExitCode = code;
      await browser?.close().catch(() => {});
      cleanup();
      process.exit(code);
    });
  }
  process.on('exit', cleanup);

  let server = null;
  try {
    if (o.start) server = await startServer(o, targetDir, (stop) => (stopServer = stop));
    const baseUrl = o.url ?? server.url;
    const args = ['--enable-precise-memory-info', '--disable-renderer-backgrounding', '--disable-background-timer-throttling', '--ignore-gpu-blocklist'];
    args.push(...(o.gpu ? ['--enable-gpu-rasterization'] : ['--use-angle=swiftshader', '--enable-unsafe-swiftshader']));
    try {
      browser = await pw.chromium.launch({ headless: !o.headed, args, handleSIGINT: false, handleSIGTERM: false, handleSIGHUP: false });
    } catch (e) {
      throw new Error(`${e.message.split('\n')[0]}\nInstall the browser with: npx playwright install chromium`);
    }
    const contextOptions = {
      viewport: { width: vp.width, height: vp.height },
      deviceScaleFactor: vp.dpr,
      hasTouch: vp.touch,
      isMobile: vp.touch,
      locale: o.lang === 'ja' ? 'ja-JP' : 'en-US',
      acceptDownloads: true,
      reducedMotion: 'no-preference',
    };
    const cpu = os.cpus()[0]?.model?.replace(/\s+/g, ' ').trim() ?? 'cpu';
    const device = o.device ?? `${os.type()} ${os.arch()} · ${cpu} ×${os.cpus().length} · Chromium ${browser.version()} · ${o.gpu ? 'GPU' : 'SwiftShader'}${o.headed ? '' : ' · headless'}`;

    const results = [];
    for (const def of selected) {
      const s = new Scenario({ id: def.id, name: def.name, browser, opts: o, baseUrl, contextOptions });
      log(`${def.id} ${def.name}…`);
      const t0 = performance.now();
      try {
        await def.run(s);
      } catch (e) {
        if (e instanceof SkipError) s.checks.push({ label: 'scenario', status: 'skipped', detail: s.redact(e.message) });
        else s.checks.push({ label: 'scenario crashed', status: 'fail', detail: s.redact(String(e?.message ?? e).split('\n')[0]).slice(0, 240) });
      }
      const wall = performance.now() - t0;
      if (s.page) await s.segment();
      await s.context?.close().catch(() => {});
      const r = scoreScenario(s, wall);
      results.push(r);
      log(`  ${STATUS[r.status]} · frames p50 ${fmt(r.frame_p50_ms)} p95 ${fmt(r.frame_p95_ms)} ms · hitch ${fmt(r.hitch_ms_per_s)} ms/s · action p95 ${fmt(r.action_p95_ms)} ms · errors ${r.console_errors}`);
      for (const n of r.notes) if (!n.startsWith('PASS')) log(`    ${n}`);
    }

    const card = {
      schema_version: SCHEMA_VERSION,
      target: o.target,
      device,
      viewport: { name: vp.name, width: vp.width, height: vp.height, dpr: vp.dpr },
      git_sha: gitSha(targetDir),
      timestamp_iso: new Date().toISOString(),
      summary: summarize(results),
      scenarios: results.map(({ _frames, ...r }) => r),
    };
    const md = scorecardMarkdown(card);
    console.log(md);
    if (o.out) {
      writeFileMkdir(o.out, JSON.stringify(card, null, 2) + '\n');
      log(`scorecard → ${o.out}`);
    }
    if (o.md) writeFileMkdir(o.md, md + '\n');
    return card.summary.failed ? 1 : 0;
  } finally {
    await browser?.close().catch(() => {});
    cleanup();
  }
}

/** Set once SIGINT/SIGTERM arrives; overrides whatever exit code the unwinding main flow reaches. */
let signalExitCode = null;

async function main() {
  let o;
  try {
    o = parseArgs(process.argv.slice(2));
  } catch (e) {
    console.error(`${e.message}\n\n${HELP}`);
    return 2;
  }
  if (o.help) {
    console.log(HELP);
    return 0;
  }
  if (o.compare) {
    await runCompare(o);
    return 0;
  }
  return runBench(o);
}

main().then(
  (code) => process.exit(signalExitCode ?? code),
  (e) => {
    if (signalExitCode == null) log(e?.stack ?? String(e));
    process.exit(signalExitCode ?? 1);
  },
);
