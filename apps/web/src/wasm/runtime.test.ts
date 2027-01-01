import assert from 'node:assert/strict';
import { test } from 'node:test';
import { LOAD_STAGE, PACING, SURFACE, type KnzMap, type KnzWasmGlue, type WasmModules } from '../../../../crates/knz-ffi/web/knz-web.js';
import { KnzWebRuntime } from './runtime.ts';

interface FakeCanvas {
  width: number;
  height: number;
  className: string;
  style: Record<string, string>;
  parentElement: null;
  removed: boolean;
  addEventListener: () => void;
  remove: () => void;
}

interface FakeMapBehavior {
  loadStage?: number;
  pacing?: number;
  surfaceStatus?: number;
  buildError?: string | null;
  failMount?: boolean;
  /** Outcomes for `attach()` calls AFTER the initial open attach (`'ok'`, `'cancelled'`, or an error message). */
  recoveryAttachOutcomes?: Array<'ok' | 'cancelled' | { error: string }>;
  onAttach?: (attempt: number) => Promise<void> | void;
}

/**
 * Installs minimal DOM / rAF globals so the real `KnzWebRuntime` runs deterministically in Node
 * without duplicating any of its state machine logic.
 */
function installEnv() {
  const prevDoc = (globalThis as { document?: unknown }).document;
  const prevRaf = (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
  const prevCancelRaf = (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame;

  let hidden = false;
  let nextRafId = 1;
  const rafQueue = new Map<number, (now: number) => void>();
  let totalRafScheduled = 0;

  const fakeDoc = {
    get hidden() {
      return hidden;
    },
    createElement(tag: string): FakeCanvas {
      assert.equal(tag, 'canvas');
      const canvas: FakeCanvas = {
        width: 0,
        height: 0,
        className: '',
        style: {},
        parentElement: null,
        removed: false,
        addEventListener() {},
        remove() {
          canvas.removed = true;
        },
      };
      return canvas;
    },
  };

  (globalThis as { document?: unknown }).document = fakeDoc;
  (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame = (cb: (now: number) => void) => {
    const id = nextRafId++;
    totalRafScheduled++;
    rafQueue.set(id, cb);
    return id;
  };
  (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame = (id: number) => {
    rafQueue.delete(id);
  };

  const drainRaf = (maxTicks = 20) => {
    let ticks = 0;
    while (rafQueue.size > 0 && ticks < maxTicks) {
      const entries = Array.from(rafQueue.entries());
      rafQueue.clear();
      for (const [, cb] of entries) {
        ticks++;
        cb(performance.now());
      }
    }
    return ticks;
  };

  const restore = () => {
    rafQueue.clear();
    if (prevDoc === undefined) delete (globalThis as { document?: unknown }).document;
    else (globalThis as { document?: unknown }).document = prevDoc;
    if (prevRaf === undefined) delete (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
    else (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame = prevRaf;
    if (prevCancelRaf === undefined) delete (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame;
    else (globalThis as { cancelAnimationFrame?: unknown }).cancelAnimationFrame = prevCancelRaf;
  };

  return {
    setHidden(next: boolean) {
      hidden = next;
    },
    pendingRafCount: () => rafQueue.size,
    totalRafScheduled: () => totalRafScheduled,
    drainRaf,
    restore,
  };
}

function makeFakeModules(behavior: FakeMapBehavior) {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const framePtr = 64;
  const labelsPtr = 256;

  let loadStage = behavior.loadStage ?? LOAD_STAGE.COMPLETE;
  let pacing = behavior.pacing ?? PACING.IDLE;
  let surfaceStatus = behavior.surfaceStatus ?? SURFACE.PRESENTED;
  let pendingBuildError = behavior.buildError ?? null;
  let attachCount = 0;
  const lifecycle: string[] = [];
  let stepLoadCalls = 0;
  let takeBuildErrorCalls = 0;
  let resetGpuCalls = 0;

  const writeFrameOut = () => {
    const view = new DataView(memory.buffer, framePtr, 96);
    view.setBigUint64(0, 1n, true); // packageGeneration
    view.setUint8(10, 0); // activeFloor
    view.setUint8(11, surfaceStatus);
    view.setUint8(12, pacing);
    view.setUint8(13, 0); // viewMode
    view.setUint8(14, loadStage);
    view.setUint8(15, 1); // totalFloorsCount
    view.setUint8(16, 0); // readyFloorsCount
  };

  const describePayload = JSON.stringify({
    package_generation: 1,
    label_count: 0,
    view: {
      mode: 'plan_2d',
      active_floor: 0,
      azimuth_rad: 0,
      tilt_rad: 0,
      span_m: 100,
      explode_factor: 1,
      cutaway_mode: 'all',
    },
  });

  const fakeMap: KnzMap = {
    free() { lifecycle.push('free'); },
    mount() {
      if (behavior.failMount) throw new Error('mount rejected');
      return lifecycle.push('mount');
    },
    mountRequested() { throw new Error('unexpected request'); },
    setRailFrame() { return false; },
    worldBase() {},
    worldTile() {},
    unmount() { lifecycle.push('unmount'); return true; },
    worldState: () => '{}',
    describe: () => describePayload,
    async attach() {
      attachCount++;
      await behavior.onAttach?.(attachCount);
      if (attachCount === 1) {
        return describePayload;
      }
      const outcome = behavior.recoveryAttachOutcomes?.[attachCount - 2] ?? 'ok';
      if (outcome === 'cancelled') return JSON.stringify({ cancelled: true });
      if (outcome === 'ok') return describePayload;
      throw new Error(outcome.error);
    },
    detach() {},
    resetGpu() {
      resetGpuCalls++;
    },
    onGpuLost() {},
    takeGpuError: () => undefined,
    takeBuildError() {
      takeBuildErrorCalls++;
      const err = pendingBuildError;
      pendingBuildError = null;
      return err ?? undefined;
    },
    gpuDescription: () => 'FakeGPU',
    setViewport() {},
    setSuspended() {},
    gesture() {},
    renderFrame() {
      writeFrameOut();
      return 0;
    },
    framePtr: () => framePtr,
    labelsPtr: () => labelsPtr,
    labelCapacity: () => 16,
    cameraAzimuthRad: () => 0,
    cameraSpanM: () => 100,
    stepLoad() {
      stepLoadCalls++;
      return loadStage;
    },
    setMaxResident3dFloors() {},
    call(method: string) {
      if (method === 'map.labels_catalog') return JSON.stringify({ labels: [] });
      return describePayload;
    },
  };

  const infoJson = JSON.stringify({
    generation: 1,
    schema_version: '1.1',
    station_id: 'fake-station',
    name: { ja: '模擬駅', en: 'Fake Station' },
    generated_at: '2026-01-01T00:00:00Z',
    content_hash: null,
    levels: [{ level_id: 'level-1f', short_name: '1F', name: { ja: '1F', en: '1F' }, ordinal: 0, z_m: 0, floor: 0, in_manifest: true }],
    floors: [{ canonical_level_id: 'level-1f', short_name: '1F', z_m: 0, level_ids: ['level-1f'], glb: null }],
    assets: [],
    fare_zones: [],
    counts: { nodes: 1, edges: 0, pois: 0 },
    warnings: [],
  });

  class FakePackageBuilder {
    free() {}
    append() {}
    filled() {
      return 4;
    }
    finish() {
      return {
        free() {},
        infoJson: () => infoJson,
        poisJson: () => '[]',
        verificationJson: () => '{}',
        alignmentJson: () => '{}',
        warningsJson: () => '[]',
        readText: () => '',
      };
    }
  }

  class FakeSession {
    free() {}
    call(method: string) {
      if (method === 'position.quick_picks') return JSON.stringify({ picks: [] });
      if (method === 'search.categories') return JSON.stringify({ categories: [] });
      return JSON.stringify({});
    }
    stagePackage() {
      return false;
    }
    loadSidecar() {}
    contentImage() {
      return new Uint8Array(0);
    }
  }

  const glue = {
    default: async () => {},
    KnzPackage: class {},
    KnzPackageBuilder: FakePackageBuilder,
    KnzSession: FakeSession,
    KnzMap: {
      world() { lifecycle.push('world'); return fakeMap; },
      compiledBackends: () => ['webgl2'],
    },
    knzMemory: () => memory,
    knzAbiVersion: () => 5,
  } as unknown as KnzWasmGlue;

  const modules: WasmModules = {
    webgpu: async () => glue,
    webgl2: async () => glue,
  };

  return {
    modules,
    lifecycle,
    counts: () => ({ attachCount, stepLoadCalls, takeBuildErrorCalls, resetGpuCalls }),
    setState(next: { loadStage?: number; pacing?: number; surfaceStatus?: number }) {
      if (next.loadStage !== undefined) loadStage = next.loadStage;
      if (next.pacing !== undefined) pacing = next.pacing;
      if (next.surfaceStatus !== undefined) surfaceStatus = next.surfaceStatus;
    },
  };
}

test('switches and superseded opens keep one map and one canvas', async () => {
  const env = installEnv();
  const fake = makeFakeModules({});
  const runtime = new KnzWebRuntime({ modules: fake.modules });
  const open = () => runtime.openBlob(new Blob(['fixture']), { source: 'synthetic' });
  try {
    assert.ok(await open());
    const superseded = open();
    assert.ok(await open());
    assert.equal(await superseded, null);
    assert.equal(fake.counts().attachCount, 1);
    assert.deepEqual(fake.lifecycle, ['world', 'mount', 'mount']);
  } finally {
    runtime.dispose();
    env.restore();
  }
  assert.deepEqual(fake.lifecycle.slice(-2), ['unmount', 'free']);
});

test('rejected Rust mount keeps the previous station and route generation', async () => {
  const env = installEnv();
  const behavior: FakeMapBehavior = {};
  const fake = makeFakeModules(behavior);
  const runtime = new KnzWebRuntime({ modules: fake.modules });
  try {
    const original = new Blob(['original']);
    await runtime.openBlob(original, { source: 'synthetic' });
    const epoch = runtime.getRouteEpoch();
    behavior.failMount = true;
    await assert.rejects(runtime.openBlob(new Blob(['broken']), { source: 'knznav' }), /mount rejected/);
    assert.equal(runtime.getCurrentBlob(), original);
    assert.equal(runtime.hasSession(), true);
    assert.equal(runtime.getRouteEpoch(), epoch);
    assert.deepEqual(fake.lifecycle, ['world', 'mount']);
  } finally {
    runtime.dispose();
    env.restore();
  }
});

test('KnzWebRuntime stops loading, reports build error, and does not loop endlessly', async () => {
  const env = installEnv();
  const fake = makeFakeModules({
    loadStage: LOAD_STAGE.STAGE_2_MESHES,
    pacing: PACING.IDLE,
    buildError: 'map_build_failed: corrupted 3d floor mesh',
  });
  const runtime = new KnzWebRuntime({ modules: fake.modules, recoveryRetryDelayMs: 5 });
  const observed: Array<ReturnType<KnzWebRuntime['getMapError']>> = [];
  runtime.subscribeMapError((err) => observed.push(err));

  try {
    const opened = await runtime.openBlob(new Blob([new Uint8Array([1, 2, 3, 4])]), { source: 'synthetic', verify: 'none' });
    assert.ok(opened, 'fake station must open');

    const ticks = env.drainRaf(10);
    assert.equal(ticks, 1, 'tick loop must stop after reading build error');
    assert.equal(env.pendingRafCount(), 0, 'no endless rAF scheduled after build error');
    assert.equal(fake.counts().stepLoadCalls, 1, 'stepLoad must run once and then stop');
    assert.equal(fake.counts().takeBuildErrorCalls, 1, 'takeBuildError must be read once');
    assert.deepEqual(runtime.getMapError(), { kind: 'build', detail: 'map_build_failed: corrupted 3d floor mesh' });
    assert.deepEqual(observed, [{ kind: 'build', detail: 'map_build_failed: corrupted 3d floor mesh' }]);

    // Subsequent wake() must not call stepLoad again or loop.
    runtime.wake();
    const extraTicks = env.drainRaf(10);
    assert.equal(extraTicks, 1);
    assert.equal(env.pendingRafCount(), 0);
    assert.equal(fake.counts().stepLoadCalls, 1, 'buildFailed must prevent further stepLoad calls');
  } finally {
    runtime.dispose();
    env.restore();
  }
});

test('KnzWebRuntime retries GPU recovery once after a failure and clears error on success', async () => {
  const env = installEnv();
  const fake = makeFakeModules({
    loadStage: LOAD_STAGE.COMPLETE,
    pacing: PACING.IDLE,
    recoveryAttachOutcomes: [{ error: 'gpu_unavailable: transient loss' }, 'ok'],
  });
  const runtime = new KnzWebRuntime({ modules: fake.modules, recoveryRetryDelayMs: 10 });

  try {
    await runtime.openBlob(new Blob([new Uint8Array([1, 2, 3, 4])]), { source: 'synthetic', verify: 'none' });
    env.drainRaf(10);

    await runtime.recover('WebGPU device lost');
    assert.equal(fake.counts().attachCount, 3, 'initial open + failed attempt 1 + succeeding retry attempt 2');
    assert.equal(runtime.getMapError(), null, 'successful retry must leave no error message');
    assert.equal(env.drainRaf(10), 1, 'recovered loop settles cleanly without endless loop');
    assert.equal(env.pendingRafCount(), 0);
  } finally {
    runtime.dispose();
    env.restore();
  }
});

test('KnzWebRuntime reports GPU stop error after two failed recovery attempts with no endless loop', async () => {
  const env = installEnv();
  const fake = makeFakeModules({
    loadStage: LOAD_STAGE.COMPLETE,
    pacing: PACING.IDLE,
    recoveryAttachOutcomes: [{ error: 'gpu_unavailable: first failure' }, { error: 'gpu_unavailable: second failure' }],
  });
  const runtime = new KnzWebRuntime({ modules: fake.modules, recoveryRetryDelayMs: 10 });

  try {
    await runtime.openBlob(new Blob([new Uint8Array([1, 2, 3, 4])]), { source: 'synthetic', verify: 'none' });
    env.drainRaf(10);

    await runtime.recover('WebGPU device lost');
    assert.equal(fake.counts().attachCount, 3, 'initial open + exactly two failed recovery attempts');
    assert.deepEqual(runtime.getMapError(), { kind: 'gpu', detail: 'gpu_unavailable: second failure' });
    assert.equal(env.pendingRafCount(), 0, 'loop must stop after recovery gives up');

    runtime.wake();
    assert.equal(env.pendingRafCount(), 0, 'wake() must stay stopped while GPU error is active');

    // Opening another station retries the missing surface, not a new map.
    await runtime.openBlob(new Blob(['next']), { source: 'synthetic' });
    assert.equal(fake.counts().attachCount, 4);
    assert.equal(runtime.getMapError(), null);
    assert.deepEqual(fake.lifecycle, ['world', 'mount', 'mount']);
  } finally {
    runtime.dispose();
    env.restore();
  }
});

test('KnzWebRuntime still recovers when a tab hides during recovery and is shown again', async () => {
  const env = installEnv();
  let resolveHideCheck!: () => void;
  const firstRecoveryStarted = new Promise<void>((resolve) => {
    resolveHideCheck = resolve;
  });
  const fake = makeFakeModules({
    loadStage: LOAD_STAGE.COMPLETE,
    pacing: PACING.IDLE,
    recoveryAttachOutcomes: [{ error: 'gpu_unavailable: lost while hiding' }, 'ok'],
    onAttach(attempt) {
      if (attempt === 2) resolveHideCheck();
    },
  });
  const runtime = new KnzWebRuntime({ modules: fake.modules, recoveryRetryDelayMs: 50 });

  try {
    await runtime.openBlob(new Blob([new Uint8Array([1, 2, 3, 4])]), { source: 'synthetic', verify: 'none' });
    env.drainRaf(10);

    const firstRecover = runtime.recover('WebGPU device lost');
    await firstRecoveryStarted;
    // Tab becomes hidden while the first recovery attempt is failing / waiting to retry.
    env.setHidden(true);
    runtime.handleVisibilityChange(true);
    await firstRecover;

    assert.equal(runtime.getMapError(), null, 'hiding during recovery must defer rather than fail permanently');
    assert.equal(fake.counts().attachCount, 2, 'must not run retry while hidden');

    // Tab becomes visible again: pending recovery runs and succeeds cleanly.
    env.setHidden(false);
    runtime.handleVisibilityChange(false);
    await new Promise((r) => setTimeout(r, 20));

    assert.equal(fake.counts().attachCount, 3, 'showing the tab must run deferred recovery');
    assert.equal(runtime.getMapError(), null, 'recovery after tab resumes must clear any error');
    assert.equal(env.drainRaf(10), 1);
    assert.equal(env.pendingRafCount(), 0);
  } finally {
    runtime.dispose();
    env.restore();
  }
});
