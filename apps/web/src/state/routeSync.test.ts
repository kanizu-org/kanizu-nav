import assert from 'node:assert/strict';
import { beforeEach, test } from 'node:test';
import { createElement } from 'react';
import { renderToString } from 'react-dom/server';
import type { GuidedRoute } from '../domain/guidance.ts';
import { knzRuntime } from '../wasm/runtime.ts';
import type { RustGuidedRoute, RustNavState } from '../wasm/types.ts';
import { useActiveRoute, useNavRouteLost, useRouteSet } from './derived.ts';
import { getRustNavState, navState } from './nav.ts';
import { routeSyncStep } from './routeSync.ts';
import { startNavTrip, useApp } from './store.ts';

/* ───────────── synthetic session: replies scripted per method, calls recorded ───────────── */

type Reply = Record<string, unknown>;
let calls: string[] = [];
let script: Record<string, Reply[]> = {};

function reply(method: string, ...replies: Reply[]) {
  (script[method] ??= []).push(...replies);
}

const runtime = knzRuntime as unknown as { session: unknown; map: unknown; running: boolean };
/** A fresh session per test: no user blocks yet, as the core opens one. */
const openSession = () => {
  runtime.session = {
    call(method: string) {
      calls.push(method);
      const next = script[method]?.shift();
      if (!next) throw new Error(`unscripted ${method}`);
      return JSON.stringify(next);
    },
  };
};
openSession();
runtime.map = {};
runtime.running = true; // no render loop in node

const guidance = (tag: number) => ({ destination: tag, points: [], steps: [] }) as unknown as RustGuidedRoute;
knzRuntime.adaptGuidance = (g) =>
  g
    ? ({
        tag: g.destination,
        points: [
          { x: 0, y: 0, z: 0, levelId: 'L1', hop: 0 },
          { x: 20, y: 0, z: 0, levelId: 'L1', hop: 0 },
        ],
        cumulative: [0, 20],
        steps: [],
      } as unknown as GuidedRoute)
    : null;
const shownRoute = () => {
  const active = useApp.getState().activeNavRoute;
  return active === 'withdrawn' ? null : (active?.route ?? null);
};
const routeTag = () => (shownRoute() as unknown as { tag: number } | null)?.tag;

const nav = (phase: RustNavState['phase'], extra: Partial<RustNavState> = {}) =>
  ({ seq: 1, phase, cues: [], progress_m: 5, step_index: 1, ...extra }) as unknown as RustNavState;
const guiding = nav({ kind: 'guiding', maneuver: 1, stage: 'cruise' } as RustNavState['phase']);
const blocked = nav({ kind: 'blocked', step_free: true }, { prompt: { kind: 'step_free_blocked' } });

/** A started trip on revision 1, walking. */
function startedTrip() {
  useApp.getState().startNav();
  reply('nav.start', { nav: guiding, route_revision: 1 });
  assert.ok(startNavTrip({ profile: 'stepfree' }));
  useApp.setState({ playing: true });
}

beforeEach(() => {
  calls = [];
  script = {};
  openSession();
  planFinds = 'route';
  useApp.setState({ mode: 'route', activeNavRoute: null, playing: false, toastMessage: null, blocked: [], rerouteNote: null });
});

/* ───────────── pure decision ───────────── */

test('routeSyncStep follows the revision the host shows', () => {
  const g = guidance(2);
  assert.deepEqual(routeSyncStep(null, { nav: guiding, route_revision: 1 }), { kind: 'record', revision: 1 });
  assert.deepEqual(routeSyncStep(1, { nav: guiding, route_revision: 1 }), { kind: 'none' });
  assert.deepEqual(routeSyncStep(1, { nav: guiding, route_revision: 2, guidance: g }), { kind: 'adopt', revision: 2, guidance: g });
  assert.deepEqual(routeSyncStep(1, { nav: blocked, route_revision: 2, guidance: null }), { kind: 'withdraw', revision: 2 });
  assert.deepEqual(routeSyncStep(1, { nav: guiding, route_revision: 3 }), { kind: 'catch_up', revision: 3 });
  // No trip in the core: a refused start or a preview's fix changes nothing.
  assert.deepEqual(routeSyncStep(null, { nav: null, route_revision: 4 }), { kind: 'none' });
  assert.deepEqual(routeSyncStep(1, { route_revision: 4, guidance: g }), { kind: 'none' });
});

/* ───────────── the store through the runtime ───────────── */

test('a refused nav.start starts nothing and returns to the preview', () => {
  useApp.getState().startNav();
  reply('nav.start', { nav: null, outcome: 'step_free_blocked_by_outage', refusal: { blocking_asset_ids: ['ev-a'] }, route_revision: 2 });
  assert.equal(startNavTrip({ profile: 'stepfree' }), null);
  const s = useApp.getState();
  assert.equal(s.mode, 'route');
  assert.equal(s.playing, false);
  assert.equal(s.activeNavRoute, null);
  assert.equal(navState.active, false);
  assert.equal(getRustNavState(), null);
  assert.deepEqual(calls, ['nav.start'], 'no scrub, pause or tick follows a refusal');
});

test('nav.start that replanned a stale preview shows the new route', () => {
  useApp.getState().startNav();
  reply('nav.start', { nav: guiding, outcome: 'route', guidance: guidance(7), route_revision: 3 });
  assert.ok(startNavTrip({ profile: 'stepfree' }));
  assert.equal(routeTag(), 7);
  assert.equal(navState.route, shownRoute());
});

test('a withdrawn route drops the steps, the walk and the ribbon but keeps the trip', () => {
  startedTrip();
  reply('nav.tick', { nav: blocked, route_revision: 2, guidance: null });
  knzRuntime.navTick();
  const s = useApp.getState();
  assert.equal(s.mode, 'nav');
  assert.equal(s.activeNavRoute, 'withdrawn');
  assert.equal(s.playing, false);
  assert.equal(navState.route, null);
  assert.equal(getRustNavState()?.phase.kind, 'blocked');
  // Nothing to walk until a route replaces the block.
  s.setPlaying(true);
  assert.equal(useApp.getState().playing, false);
});

test('a revision moved by a reply nobody read is caught up through nav.guidance', () => {
  startedTrip();
  reply('asset.block', { asset_id: 'ev-b', blocked: true, nav: guiding, route_revision: 2 });
  reply('nav.guidance', { guidance: guidance(9), route_revision: 2 });
  knzRuntime.sessionCall('asset.block', { asset_id: 'ev-b' });
  assert.deepEqual(calls.slice(-2), ['asset.block', 'nav.guidance']);
  assert.equal(routeTag(), 9);

  reply('position.scrub', { estimate: null, nav: blocked, route_revision: 3 });
  reply('nav.guidance', { guidance: null, route_revision: 3 });
  knzRuntime.scrubPosition({ progress_m: 6 });
  assert.equal(useApp.getState().activeNavRoute, 'withdrawn');
});

test('"Try again" that finds a route replaces the block', () => {
  startedTrip();
  reply('nav.tick', { nav: blocked, route_revision: 2, guidance: null });
  knzRuntime.navTick();
  reply('nav.reroute.accept', { nav: guiding, outcome: 'route', guidance: guidance(11), route_revision: 3 });
  useApp.getState().acceptNavReroute();
  assert.equal(routeTag(), 11);
  assert.equal(navState.route, shownRoute());
});

test('"Try again" that finds nothing keeps the trip blocked and says so', () => {
  startedTrip();
  reply('nav.tick', { nav: blocked, route_revision: 2, guidance: null });
  knzRuntime.navTick();
  // A repeated refusal adds nothing to the reply: no revision change, no guidance.
  reply('nav.reroute.accept', { nav: blocked, outcome: 'step_free_blocked_by_outage', refusal: { blocking_asset_ids: ['ev-a'] }, route_revision: 2 });
  useApp.getState().acceptNavReroute();
  const s = useApp.getState();
  assert.equal(s.activeNavRoute, 'withdrawn');
  assert.ok(s.toastMessage, 'the refusal is told');
  assert.ok(!calls.includes('nav.guidance'));
});

test('ending a blocked trip clears the core route and offers no undo', () => {
  startedTrip();
  reply('nav.tick', { nav: blocked, route_revision: 2, guidance: null });
  knzRuntime.navTick();
  reply('nav.end', { nav: nav({ kind: 'ended' }), route_revision: 2 });
  reply('route.clear', { fence: {} });
  useApp.getState().endNav();
  const s = useApp.getState();
  assert.ok(calls.includes('route.clear'), 'the preview is planned again');
  assert.equal(s.mode, 'route');
  assert.equal(s.activeNavRoute, null);
  assert.equal(s.endedNavSnapshot, null);
});

/* ───────────── closures while navigating (ADR-05) ───────────── */

/** Renders `hook` as the app renders it, on the store's live state (the server snapshot is its initial state). */
function render<T>(hook: () => T): T {
  Object.assign(useApp.getInitialState(), useApp.getState());
  let out: T | undefined;
  renderToString(createElement(() => ((out = hook()), null)));
  return out as T;
}

/** The preview's planner: a route on every profile (or none), guided for the one the map shows (tag 1). */
let planFinds: 'route' | 'no_route' = 'route';
knzRuntime.planRoute = (opts) => {
  calls.push('route.plan');
  if (planFinds === 'no_route') {
    return { outcome: { outcome: 'no_route', origin_node_id: 1, destination_node_id: 2 }, guided: null } as unknown as ReturnType<typeof knzRuntime.planRoute>;
  }
  const outcome = { outcome: 'route', origin_node_id: 1, destination_node_id: 2, distance_m: 20, duration_s: 15, hops: [] };
  const guided = opts.guidance ? ({ ...knzRuntime.adaptGuidance(guidance(1))!, path: { edgeIds: [], costM: 20, lengthM: 20, seconds: 15 } } as GuidedRoute) : null;
  return { outcome, guided } as unknown as ReturnType<typeof knzRuntime.planRoute>;
};
/** A trip started from a planned preview, from map pin node 1 (not the traveller's later position). */
function tripFromPreview() {
  useApp.setState({
    routeFrom: 'map',
    fromMapPin: { nodeId: 1, levelId: 'L1', x: 0, y: 0, z: 0 },
    routeTo: 'map',
    toMapPin: { nodeId: 2, levelId: 'L1', x: 20, y: 0, z: 0 },
    hereNodeId: 1,
    profile: 'stepfree',
  });
  render(useRouteSet);
  startedTrip();
  assert.equal((render(useActiveRoute)?.route as unknown as { tag: number }).tag, 1, 'the trip walks the planned route');
  calls = [];
}

const tripKept = (before: ReturnType<typeof useApp.getState>) => {
  const s = useApp.getState();
  assert.equal(s.mode, 'nav');
  assert.equal(s.navSessionId, before.navSessionId, 'the trip is not started again');
  assert.equal(s.routeFrom, before.routeFrom, 'the origin stays');
  assert.equal(s.hereNodeId, before.hereNodeId, 'the position stays');
  assert.equal(s.profile, before.profile);
  assert.equal(render(useNavRouteLost), false, 'the app stays in navigation');
};

test('a blocked trip stays in navigation with its prompt and no route', () => {
  tripFromPreview();
  reply('nav.tick', { nav: blocked, route_revision: 2, guidance: null });
  knzRuntime.navTick();
  assert.equal(render(useActiveRoute), null, 'no route is shown');
  assert.equal(render(useNavRouteLost), false);
  assert.equal(getRustNavState()?.prompt?.kind, 'step_free_blocked');
  assert.ok(!calls.includes('route.plan'), 'the preview is not planned over the trip');
});

test('a trip restarted where no route is left leaves navigation for the planner', () => {
  tripFromPreview();
  planFinds = 'no_route';
  useApp.getState().rerouteFromNode(1, { id: 1, levelId: 'L1', x: 0, y: 0, z: 0 });
  assert.equal(render(useActiveRoute), null);
  assert.ok(calls.includes('route.plan'), 'a restart plans from the new origin');
  assert.equal(render(useNavRouteLost), true);
});

test('closing a lift from the guidance leaves the core to withdraw the route, and reopening it from the outage panel restores one', () => {
  tripFromPreview();
  const before = useApp.getState();
  reply('asset.block', { asset_id: 'ev-b', blocked: true, nav: blocked, outcome: 'step_free_blocked_by_outage', guidance: null, route_revision: 2 });
  useApp.getState().rerouteAround('ev-b', ['ev-b']);
  assert.deepEqual(calls, ['asset.block'], 'one block, no reopen of the others, no replanned preview');
  tripKept(before);
  const s = useApp.getState();
  assert.equal(s.activeNavRoute, 'withdrawn');
  assert.deepEqual(s.blocked, ['ev-b']);
  assert.deepEqual(s.rerouteNote, { blockedId: 'ev-b', prevElevators: ['ev-b'] });
  render(useRouteSet);
  assert.ok(!calls.includes('route.plan'));

  calls = [];
  reply('asset.unblock', { asset_id: 'ev-b', blocked: false, nav: guiding, outcome: 'route', guidance: guidance(5), route_revision: 3 });
  useApp.getState().toggleBlocked('ev-b');
  render(useRouteSet);
  assert.deepEqual(calls, ['asset.unblock']);
  tripKept(before);
  assert.equal(routeTag(), 5, 'the core\'s recovered route is shown');
  assert.equal(navState.route, shownRoute());
});

test('closures from the outage panel during a trip block one asset at a time and never replan the preview', () => {
  tripFromPreview();
  const before = useApp.getState();
  // Off the route: the core keeps the trip as it is.
  reply('asset.block', { asset_id: 'esc-1', blocked: true, fence: {} });
  useApp.getState().toggleBlocked('esc-1');
  render(useRouteSet);
  assert.deepEqual(calls, ['asset.block']);
  tripKept(before);
  assert.equal(useApp.getState().activeNavRoute, null, 'still the planned route');

  // On the route: the core detours.
  calls = [];
  reply('asset.block', { asset_id: 'ev-b', blocked: true, nav: guiding, outcome: 'route', guidance: guidance(3), route_revision: 2 });
  useApp.getState().toggleBlocked('ev-b');
  render(useRouteSet);
  assert.deepEqual(calls, ['asset.block']);
  assert.equal(routeTag(), 3);

  // The last lift, from the guidance: blocked, without reopening the escalator or the first lift on the way.
  calls = [];
  reply('asset.block', { asset_id: 'ev-a', blocked: true, nav: blocked, outcome: 'step_free_blocked_by_outage', guidance: null, route_revision: 3 });
  useApp.getState().rerouteAround('ev-a', ['ev-a']);
  render(useRouteSet);
  assert.deepEqual(calls, ['asset.block']);
  tripKept(before);
  assert.equal(useApp.getState().activeNavRoute, 'withdrawn');
  assert.deepEqual(useApp.getState().blocked, ['esc-1', 'ev-b', 'ev-a']);

  // Reopened from the outage panel: the core finds the lift route again.
  calls = [];
  reply('asset.unblock', { asset_id: 'ev-a', blocked: false, nav: guiding, outcome: 'route', guidance: guidance(4), route_revision: 4 });
  useApp.getState().toggleBlocked('ev-a');
  render(useRouteSet);
  assert.deepEqual(calls, ['asset.unblock']);
  tripKept(before);
  assert.equal(routeTag(), 4);
});
