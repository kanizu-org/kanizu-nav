// Serve every byte from the actual Vite output in an offline context. No server.
import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import path from 'node:path';

const browser = await chromium.launch({
  channel: 'chrome',
  executablePath: process.env.CHROMIUM || undefined,
  args: [
    '--enable-unsafe-webgpu',
    '--enable-unsafe-swiftshader',
    '--use-angle=swiftshader',
    '--enable-features=Vulkan',
    '--use-vulkan=swiftshader',
    '--disable-vulkan-surface',
  ],
});
const A = 'synthetic-transit-a',
  B = 'synthetic-transit-b';
const mime = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.woff2': 'font/woff2',
  '.wasm': 'application/wasm',
  '.svg': 'image/svg+xml',
};

async function run(backend, prod = false) {
  const context = await browser.newContext({
    offline: true,
    locale: 'en-US',
    reducedMotion: backend === 'webgl2' ? 'reduce' : 'no-preference',
    viewport: { width: 950, height: 680 },
  });
  const root = path.resolve(prod ? 'dist' : 'dist-demo');
  await context.route('**/*', async (route) => {
    const url = new URL(route.request().url());
    const file = path.resolve(root, '.' + (url.pathname === '/' ? '/index.html' : url.pathname));
    if (url.origin !== 'https://localhost' || !file.startsWith(root + '/')) return route.abort();
    try {
      await route.fulfill({ body: await readFile(file), contentType: mime[path.extname(file)] ?? 'application/octet-stream' });
    } catch {
      await route.abort();
    }
  });
  const p = await context.newPage();
  p.setDefaultTimeout(75000);
  const errors = [];
  p.on('pageerror', (e) => {
    errors.push(String(e));
    console.error(e);
  });
  p.on('console', (m) => {
    if ((m.type() === 'error' && !m.text().includes('simulated device loss')) || process.env.VERBOSE)
      console.error(m.text().slice(0, 400));
  });
  const wait = (fn, arg) => p.waitForFunction(fn, arg);
  const button = (name) => p.getByRole('button', { name, exact: true }).first();
  const click = async (name) => button(name).click();
  const phase = (kind) => p.locator(`[data-phase="${kind}"]`).waitFor();
  const search = async (query) => {
    const input = p.locator('#sn-search-input');
    await input.fill(query);
    if (query === 'South-West') await p.locator('#sn-search-results button').filter({ hasText: 'Demo A' }).first().press('Enter');
    else await input.press('Enter');
  };
  const station = (id) => wait((id) => window.__knzWeb.world.state.station_id === id && !window.__knzWeb.world.state.flying, id);
  const advance = (seconds) => p.evaluate((ms) => window.__knzWeb.demo.advance(ms), seconds * 1000);
  const checkIdentity = async () =>
    assert.ok(
      await p.evaluate(
        () =>
          window.map0 === window.__knzWeb.world.map &&
          window.canvas0 === window.__knzWeb.canvas &&
          document.querySelectorAll('canvas').length === 1,
      ),
    );
  async function start(searchFirst = false) {
    await p.goto(`https://localhost/?demo=transit&lang=en&skipOnboarding=1&backend=${backend}`);
    await wait(() => window.__knzWeb?.canvas);
    assert.equal(await p.evaluate(() => window.__knzWeb.backend), backend);
    if (prod) {
      assert.equal(await p.locator('[data-testid=simulated]').count(), 0);
      assert.equal(await p.evaluate(() => !!window.__knzWeb.demo), false);
      for (const name of ['webgpu', 'webgl2']) {
        assert.ok(!(await readFile(`${root}/wasm/pkg-${name}/knz_ffi.js`, 'utf8')).includes('newDemo('));
        const refusal = await p.evaluate(async (name) => {
          const glue = await import(`/wasm/pkg-${name}/knz_ffi.js`);
          await glue.default();
          const engine = new glue.KnzTransit();
          try {
            return engine.call('transit.load', '{"demo":true}');
          } catch (error) {
            return error.message;
          } finally {
            engine.free();
          }
        }, name);
        assert.match(refusal, /synthetic_refused/);
      }
      return;
    }
    await p.locator('[data-testid=simulated]').waitFor();
    await p.evaluate(() => {
      const { demo, world, canvas } = window.__knzWeb;
      demo.automatic = false;
      window.map0 = world.map;
      window.canvas0 = canvas;
      if (world.state.level !== 0 || world.search('').length < 8 || !demo.displayed.world.trains.length)
        throw Error('missing offline world');
    });
    if (searchFirst) {
      await search('Demo B');
      if (backend === 'webgpu') {
        await wait(() => window.__knzWeb.world.state.flying);
        await p.evaluate(async () => {
          const { recover, world } = window.__knzWeb;
          const target = world.state.target;
          await recover('mid-flight test');
          if (!target || world.state.target !== target || world.map !== window.map0) throw Error('lost flight target');
          window.canvas0 = window.__knzWeb.canvas;
        });
        await checkIdentity();
        console.log('webgpu: mid-flight GPU recovery preserved map and target');
      }
      await station(B);
      await search('South-West');
      await station(A);
      await p.locator('[data-mode=detail]').waitFor();
      await click('Close');
    } else {
      await search('Demo A');
      await station(A);
    }
    await click('From here');
    await search('Demo B');
    await station(B);
    await click('To here');
    await phase('planning');
    assert.equal(await p.locator('[data-service=X1]').count(), 0);
    assert.ok(await p.locator('[data-service=L1]').isDisabled());
    const offer = await p.locator('[data-service=L2]').innerText();
    assert.match(offer, /Car 2/i);
    assert.match(offer, /Margin: \d+s/);
    await checkIdentity();
  }
  async function board() {
    await phase('confirm_boarding');
    await wait(() => window.__knzWeb.demo.displayed.station?.cars.some((car) => car.highlight));
    await click("I'm on");
    await phase('riding');
    await wait(() => window.__knzWeb.world.state.following_train && Math.abs(window.__knzWeb.world.state.span_m - 1200) < 1);
    await p.getByText('Next stop: Demo B').waitFor();
    await checkIdentity();
  }
  try {
    await start(true);
    if (prod) {
      console.log('production: ?demo=transit refused in JS and both WASM modules');
      return;
    }
    await p.locator('[data-service=L2]').press('Enter');
    await advance(40);
    await click('Disable ev-b at B');
    await p.getByText(/a lift at Demo B is out of service/).waitFor();
    await p.getByText('Car 6', { exact: true }).last().waitFor();
    await advance(415);
    await board();
    await advance(55);
    await p.mouse.move(750, 280);
    await p.mouse.wheel(0, 80);
    await click('Follow train');
    if (backend === 'webgpu') {
      // Force both reattachment attempts to fail after losing the device.
      await p.evaluate(async () => {
        const { world, recover } = window.__knzWeb;
        world.map.attach = async () => {
          throw Error('simulated device loss');
        };
        await recover('forced WebGPU loss');
      });
      await wait(() => window.__knzWeb.backend === 'webgl2');
      await phase('riding');
      await click("I'm on");
      await wait(() => window.__knzWeb.world.state.following_train);
      assert.equal(await p.locator('canvas.sn-canvas__surface').count(), 1);
    }
    await advance(120);
    await station(B);
    await p.getByText(/Arriving soon/).waitFor();
    await advance(95);
    await phase('confirm_alighting');
    await click("I'm off");
    await phase('walk_to_goal');
    await p.getByText(/ev-a/).first().waitFor();
    await advance(235);
    await phase('done');
    console.log(
      `${backend}: offline world, exits, Step-free L2 car 2 → 6, follow, alert, ev-a, done${backend === 'webgpu' ? ', GPU loss → WebGL2 restore' : ''}`,
    );
    await p.emulateMedia({ reducedMotion: 'reduce' });
    await start();
    await p.locator('[data-service=L2]').click();
    await advance(455);
    await board();
    await advance(55);
    await click('Disable both lifts at B');
    await phase('needs_help');
    const help = await p.locator('[data-phase]').innerText();
    assert.match(help, /Stay on the train and contact staff/);
    assert.doesNotMatch(help, /stairs/i);
    console.log(`${backend}: both lifts out → stay on, contact staff, no stairs`);
    await start();
    await click('Fastest');
    await p.locator('[data-service=L1]').click();
    await advance(20);
    await click('Pause');
    await advance(100);
    await p.getByRole('button', { name: /Take the next train.*L2/ }).click();
    await click('Resume');
    await advance(335);
    await phase('confirm_boarding');
    assert.match(await p.locator('[data-phase]').innerText(), /L2/);
    await checkIdentity();
    assert.deepEqual(errors, []);
    console.log(`${backend}: Fastest L1 → paused → L2; one map and surface per backend`);
  } catch (e) {
    console.error(e);
    console.error(
      (
        await p
          .locator('body')
          .innerText({ timeout: 2000 })
          .catch(() => '')
      ).slice(0, 1200),
    );
    console.error(await p.evaluate(() => [window.__knzWeb?.backend, window.__knzWeb?.world?.state, window.__knzWeb?.demo?.save()]));
    throw e;
  } finally {
    await context.close();
  }
}
try {
  if (process.argv[2] === 'production') await run('webgl2', true);
  else if (process.argv[2]) await run(process.argv[2]);
  else {
    await run('webgl2');
    await run('webgpu');
    await run('webgl2', true);
  }
} finally {
  await browser.close();
}
