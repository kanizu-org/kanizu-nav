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

async function run(backend, prod = false, phone) {
  const context = await browser.newContext({
    offline: true,
    locale: 'en-US',
    reducedMotion: backend === 'webgl2' ? 'reduce' : 'no-preference',
    viewport: phone?.viewport ?? { width: 950, height: 680 },
    hasTouch: !!phone,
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
  async function remountWalk(id) {
    const indoor = () =>
      p.evaluate(() => {
        const { map, state } = window.__knzWeb.world;
        return {
          id: state.station_id,
          generation: state.mount_generation,
          pkg: state.package_generation,
          level: JSON.parse(map.describe()).view.level_id,
          route: JSON.parse(map.call('map.route_floors', '{}')).floors,
          door: window.doors.at(-1),
          updates: window.doors.length,
        };
      });
    const before = await indoor();
    assert.equal(before.id, id);
    assert.ok(before.route.length && before.level && before.door?.class === 'designated_point');
    const zoom = async (span) => {
      const current = await p.evaluate(() => window.__knzWeb.world.map.cameraSpanM());
      await p.mouse.move(phone.viewport.width / 2, 190);
      await p.mouse.wheel(0, Math.log(span / current) / 0.002);
    };
    await zoom(1200);
    await wait((id) => {
      const { state } = window.__knzWeb.world;
      return !state.station_id && state.span_m > 900 && state.request?.station_id === id && !state.request.can_mount;
    }, id);
    await zoom(150);
    await station(id);
    assert.deepEqual(await indoor(), { ...before, generation: before.generation + 1, updates: before.updates + 1 });
    await checkIdentity();
  }

  async function phoneWalk() {
    const { interrupt, viewport } = phone;
    // The door may be on a different floor. Record only marker writes accepted
    // by the real map rather than relying on the visibility of the DOM label.
    if (!interrupt)
      await p.evaluate(() => {
        const { map } = window.__knzWeb.world;
        const call = map.call.bind(map);
        window.doors = [];
        map.call = (method, payload) => {
          const reply = call(method, payload);
          if (method === 'map.set_markers') window.doors.push(...JSON.parse(payload).markers.filter((m) => m.id === 2));
          return reply;
        };
      });
    await p.locator('[data-service=L2]').press('Enter');
    await phase('walk_to_train');
    await advance(20);
    if (!interrupt) await remountWalk(A);
    await advance(435);
    await board();
    const generation = await p.evaluate(() => window.__knzWeb.world.state.mount_generation);
    if (interrupt) {
      // Keep the clock command pending while touch gestures cancel both
      // descents. The final fly_to should still open B, without another tick.
      await p.evaluate(() => {
        window.arrival = window.__knzWeb.demo.advance(175000);
      });
      for (let i = 0; i < 2; i++) {
        await wait((id) => {
          const { state } = window.__knzWeb.world;
          return state.flying && state.target === id && state.span_m > 600;
        }, B);
        await p.evaluate(() => {
          const { canvas, world } = window.__knzWeb;
          for (const [type, x] of [
            ['pointerdown', 180],
            ['pointermove', 185],
            ['pointercancel', 185],
          ]) {
            canvas.dispatchEvent(
              new PointerEvent(type, { bubbles: true, pointerType: 'touch', pointerId: 2, clientX: x, clientY: 180 }),
            );
          }
          world.sync();
          if (world.state.flying || world.state.station_id) throw Error('descent not interrupted');
        });
      }
      await p.evaluate(() => window.arrival);
    } else await advance(175);
    await station(B);
    const arrived = await p.evaluate(() => window.__knzWeb.world.state);
    assert.equal(arrived.mount_generation, generation + 1);
    assert.equal(arrived.request, null);
    assert.ok(Math.abs(arrived.span_m - 120) < 1);
    await advance(95);
    await phase('confirm_alighting');
    await button("I'm off").press('Enter');
    await phase('walk_to_goal');
    await advance(10);
    if (!interrupt) await remountWalk(B);
    await advance(225);
    await phase('done');
    await checkIdentity();
    assert.deepEqual(errors, []);
    const result = interrupt ? 'two interrupted descents → B mounted' : 'A and B remounted with route, floor and door';
    console.log(`${backend} ${viewport.width}×${viewport.height}: ${result} → done`);
  }
  try {
    await start(!phone);
    if (phone) return await phoneWalk();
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
async function phones() {
  await run('webgl2', false, { viewport: { width: 390, height: 844 }, interrupt: false });
  await run('webgpu', false, { viewport: { width: 375, height: 812 }, interrupt: true });
}
try {
  if (process.argv[2] === 'phones') await phones();
  else if (process.argv[2] === 'production') await run('webgl2', true);
  else if (process.argv[2]) await run(process.argv[2]);
  else {
    await run('webgl2');
    await run('webgpu');
    await phones();
    await run('webgl2', true);
  }
} finally {
  await browser.close();
}
