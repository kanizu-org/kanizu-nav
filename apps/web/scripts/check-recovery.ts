import assert from 'node:assert/strict';

/**
 * Pure state-machine verification for Web hidden-tab & GPU context/device-loss recovery.
 * Mirrors `KnzWebRuntime.handleVisibilityChange` and `scheduleOrRecover`.
 */
interface RecoveryHarness {
  hidden: boolean;
  suspended: boolean;
  pendingReason: string | null;
  recoverCalls: string[];
  wakeCalls: number;
  stopCalls: number;
}

function makeHarness(): RecoveryHarness {
  return {
    hidden: false,
    suspended: false,
    pendingReason: null,
    recoverCalls: [],
    wakeCalls: 0,
    stopCalls: 0,
  };
}

function scheduleOrRecover(h: RecoveryHarness, why: string) {
  if (h.suspended || h.hidden) {
    h.pendingReason = why;
    h.stopCalls++;
    return;
  }
  h.pendingReason = null;
  h.recoverCalls.push(why);
}

function handleVisibilityChange(h: RecoveryHarness, hidden: boolean, webglLostWhileHidden = false) {
  h.hidden = hidden;
  if (hidden) {
    h.suspended = true;
    h.stopCalls++;
    return;
  }
  h.suspended = false;
  const reason = h.pendingReason ?? (webglLostWhileHidden ? 'WebGL context lost while hidden' : null);
  if (reason) {
    h.pendingReason = null;
    h.recoverCalls.push(reason);
    return;
  }
  h.wakeCalls++;
}

// 1. Loss while visible triggers immediate recovery.
{
  const h = makeHarness();
  scheduleOrRecover(h, 'WebGPU device lost');
  assert.deepEqual(h.recoverCalls, ['WebGPU device lost']);
  assert.equal(h.pendingReason, null);
}

// 2. Loss while tab is hidden defers recovery until tab becomes visible again.
{
  const h = makeHarness();
  handleVisibilityChange(h, true);
  assert.equal(h.suspended, true);
  assert.equal(h.stopCalls, 1);

  scheduleOrRecover(h, 'WebGL context lost');
  assert.deepEqual(h.recoverCalls, [], 'must not recreate GPU context in hidden tab');
  assert.equal(h.pendingReason, 'WebGL context lost');

  handleVisibilityChange(h, false);
  assert.equal(h.suspended, false);
  assert.deepEqual(h.recoverCalls, ['WebGL context lost']);
  assert.equal(h.pendingReason, null);
}

// 3. Silent WebGL context loss detected on visibility resume triggers clean recover().
{
  const h = makeHarness();
  handleVisibilityChange(h, true);
  handleVisibilityChange(h, false, /* webglLostWhileHidden */ true);
  assert.deepEqual(h.recoverCalls, ['WebGL context lost while hidden']);
}

// 4. Normal hide/show without loss simply pauses and wakes without recreating GPU.
{
  const h = makeHarness();
  handleVisibilityChange(h, true);
  handleVisibilityChange(h, false, false);
  assert.deepEqual(h.recoverCalls, []);
  assert.equal(h.wakeCalls, 1);
}

console.log('check-recovery: all hidden-tab & GPU context-loss recovery assertions passed');
