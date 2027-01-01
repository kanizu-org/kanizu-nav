// Optional Chromium smoke against a running Vite dev build and fresh wasm:
// node scripts/check-world-phone.mjs http://127.0.0.1:5173 (agent-browser on PATH)
import { execFileSync } from 'node:child_process';
import assert from 'node:assert/strict';

const url = new URL('/?skipOnboarding=1&lang=en&backend=webgl2', process.argv[2]);
const browser = (...args) => execFileSync('agent-browser', ['--session', `world-phone-${process.pid}`, ...args], { encoding: 'utf8' });
const search = query => {
  browser('fill', '#sn-search-input', query);
  browser('press', 'Enter');
};

// Executed in the page. Drive the real sheet buttons and wheel listener; read
// the session and camera, not a guessed CSS zoom or the cached goal alone.
async function checkPhone() {
  // Use Vite's loaded module URLs, including any HMR timestamps.
  const loaded = path => performance.getEntriesByType('resource').find(entry => new URL(entry.name).pathname === path)?.name ?? path;
  const { knzRuntime: runtime } = await import(loaded('/src/wasm/runtime.ts'));
  const { useApp } = await import(loaded('/src/state/store.ts'));
  const world = runtime.world;
  const frames = async (n = 1) => {
    for (let i = 0; i < n; ++i) await new Promise(requestAnimationFrame);
  };
  const wait = async predicate => {
    for (let i = 0; i < 200; i++) {
      if (predicate()) return;
      await frames();
    }
    throw new Error(`${useApp.getState().mode}: ${JSON.stringify(world.state)}`);
  };
  const click = pattern => [...document.querySelectorAll('button')].find(b => pattern.test(b.innerText.trim())).click();
  const wheel = span => document.querySelector('.sn-canvas__surface').dispatchEvent(new WheelEvent('wheel', {
    clientX: 150, clientY: 240, deltaY: Math.log(span / world.state.span_m) / 0.002, bubbles: true, cancelable: true,
  }));
  const atB = () => world.state.station_id === 'synthetic-transit-b';
  await frames(45); // let the detail sheet settle before tapping the route action
  click(/^(Route here|Directions)/);
  await wait(() => useApp.getState().mode === 'route');
  await frames(45);
  const route = world.state.span_m;
  if (!(route < 900 && atB() && useApp.getState().mode === 'route')) throw new Error(`Route evicted at ${route} m`);
  click(/^Start$/);
  await wait(() => useApp.getState().mode === 'nav');
  await frames(45);
  const session = useApp.getState().navSessionId;
  const epoch = runtime.getRouteEpoch();
  const verify = () => {
    if (useApp.getState().mode !== 'nav' || useApp.getState().navSessionId !== session || runtime.getRouteEpoch() !== epoch ||
        runtime.navState()?.nav?.phase.kind !== 'guiding') throw new Error('Walking guidance was lost or restarted');
  };
  const start = world.state.span_m;
  wheel(1100);
  await wait(() => !world.state.station_id && world.state.span_m > 1020);
  const out = world.state.span_m;
  verify();
  wheel(start);
  await wait(atB);
  verify();
  const back = world.state.span_m;
  wheel(1100);
  await wait(() => !world.state.station_id);
  document.querySelector('button[aria-label="Re-centre"]').click();
  await wait(() => atB() && !world.state.flying && useApp.getState().follow);
  await frames(35);
  verify();
  return { width: innerWidth, height: innerHeight, route, out, back, recentered: world.state.span_m };
}

try {
  browser('--args', '--enable-unsafe-swiftshader', 'open', 'about:blank');
  for (const [width, height] of [[375, 812], [390, 700], [390, 664], [375, 667]]) {
    browser('set', 'viewport', String(width), String(height));
    browser('open', url.href);
    browser('wait', '.sn-canvas__surface');
    search('Demo B');
    browser('wait', 'button[aria-pressed]');
    search('Cafe Sora');
    browser('wait', '.sn-app[data-mode=detail]');
    const result = JSON.parse(browser('eval', `(${checkPhone})()`));
    assert.deepEqual([result.width, result.height], [width, height]);
    console.log(JSON.stringify(result));
  }
} finally {
  browser('close');
}
