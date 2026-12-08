import { strict as assert } from 'node:assert';
import { createWakeLockController, type WakeLockDocumentLike, type WakeLockNavigatorLike, type WakeLockSentinelLike } from '../src/lib/useWakeLock.ts';
import { getCueAnnouncement, navState, publishCueAnnouncement, setRustNavState } from '../src/state/nav.ts';
import { ROUTE_ENDED_UNDO_DURATION_MS, useApp } from '../src/state/store.ts';
import { STR } from '../src/i18n/strings.ts';

// 1. Demo controls toggle defaults to OFF while auto-walk remains ON
{
  const s = useApp.getState();
  assert.equal(s.showDemoControls, false, 'showDemoControls must default to false for clean production-look Demo Walk UI');
  assert.equal(s.autoDemoWalk, true, 'autoDemoWalk remains enabled by default when demo scrubber is hidden');

  s.setShowDemoControls(true);
  assert.equal(useApp.getState().showDemoControls, true, 'showDemoControls toggles on');
  s.setShowDemoControls(false);
  assert.equal(useApp.getState().showDemoControls, false, 'showDemoControls toggles off');
}

// 2. Non-destructive back() in nav mode & 5 s "Route ended · Undo" restore
{
  useApp.setState({
    lang: 'en',
    mode: 'route',
    routeFrom: 'here',
    routeTo: 'poi-test-dest',
    profile: 'stepfree',
    autoDemoWalk: true,
    endedNavSnapshot: null,
    toastMessage: null,
  });

  useApp.getState().startNav();
  assert.equal(useApp.getState().mode, 'nav');
  assert.equal(useApp.getState().playing, true);

  // Open options & overview, then press back(): must step down non-destructively and NEVER end nav.
  useApp.getState().setNavOptionsOpen(true);
  useApp.getState().setNavOverview(true);
  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'nav', 'back() must not end nav when options are open');
  assert.equal(useApp.getState().navOptionsOpen, false, 'first back() closes options');
  assert.equal(useApp.getState().navOverview, true);

  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'nav', 'back() must not end nav when in overview');
  assert.equal(useApp.getState().navOverview, false, 'second back() returns from overview to follow');
  assert.equal(useApp.getState().follow, true);

  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'nav', 'third back() in active nav stays in nav (only explicit End ends the route)');

  // Advance simulated progress, then tap explicit End.
  navState.progress = 42.5;
  setRustNavState(null);
  useApp.getState().endNav();

  const afterEnd = useApp.getState();
  assert.equal(afterEnd.mode, 'route', 'explicit endNav leaves active nav');
  assert.ok(afterEnd.endedNavSnapshot != null, 'endNav captures endedNavSnapshot');
  assert.equal(afterEnd.endedNavSnapshot.progressM, 42.5, 'snapshot preserves walk progress');
  assert.equal(afterEnd.endedNavSnapshot.profile, 'stepfree', 'snapshot preserves profile');
  assert.ok(afterEnd.toastMessage != null, 'endNav shows Route ended toast');
  assert.equal(afterEnd.toastMessage.text, STR.routeEnded.en);
  assert.equal(afterEnd.toastMessage.durationMs, ROUTE_ENDED_UNDO_DURATION_MS);
  assert.equal(afterEnd.toastMessage.action?.label, STR.undo.en);

  // Tap Undo action on the toast: restores active navigation cleanly.
  afterEnd.toastMessage.action?.onAction();
  const afterUndo = useApp.getState();
  assert.equal(afterUndo.mode, 'nav', 'Undo restores active navigation mode');
  assert.equal(afterUndo.routeTo, 'poi-test-dest');
  assert.equal(afterUndo.profile, 'stepfree');
  assert.equal(afterUndo.playing, true);
  assert.equal(navState.progress, 42.5, 'Undo restores progress distance');
  assert.equal(navState.restoreProgressM, 42.5, 'Undo arms one-shot StationCanvas progress restore');
  assert.equal(afterUndo.endedNavSnapshot, null, 'Undo clears snapshot after restore');
  assert.equal(afterUndo.toastMessage, null, 'Undo clears toast');

  // Ending again then starting a new route discards the undo snapshot.
  useApp.getState().endNav();
  assert.equal(navState.restoredNavSessionId, null, 'endNav clears restoredNavSessionId');
  assert.ok(useApp.getState().endedNavSnapshot != null);
  useApp.getState().planRoute('poi-other');
  assert.equal(useApp.getState().endedNavSnapshot, null, 'planning a new route clears endedNavSnapshot');

  // Turning voice preference OFF clears any stale cue announcement so polite banner announcements stay active.
  publishCueAnnouncement('Turn left now', 'en', 'assertive');
  assert.equal(getCueAnnouncement()?.text, 'Turn left now');
  useApp.getState().setVoicePref('off');
  assert.equal(getCueAnnouncement(), null, 'setVoicePref("off") must clear stale cueAnnouncement');
}

// 3. Screen Wake Lock controller lifecycle (acquire, release, visibility re-acquire, unsupported fallback)
async function testWakeLock() {
  let requests = 0;
  let releases = 0;
  const listeners = new Set<() => void>();
  let visibility = 'visible';

  const doc: WakeLockDocumentLike = {
    get visibilityState() {
      return visibility;
    },
    addEventListener(_type, fn) {
      listeners.add(fn);
    },
    removeEventListener(_type, fn) {
      listeners.delete(fn);
    },
  };

  const nav: WakeLockNavigatorLike = {
    wakeLock: {
      async request(type) {
        assert.equal(type, 'screen');
        requests++;
        const s: WakeLockSentinelLike = {
          released: false,
          async release() {
            if (!s.released) {
              s.released = true;
              releases++;
            }
          },
        };
        return s;
      },
    },
  };

  const ctrl = createWakeLockController(nav, doc);
  ctrl.setActive(true);
  await Promise.resolve();
  assert.equal(requests, 1, 'acquires wake lock when navigating');
  assert.equal(releases, 0);

  // Tab hidden -> releases lock
  visibility = 'hidden';
  listeners.forEach((fn) => fn());
  await Promise.resolve();
  assert.equal(releases, 1, 'releases wake lock when tab becomes hidden');

  // Tab visible again while navigating -> re-acquires lock
  visibility = 'visible';
  listeners.forEach((fn) => fn());
  await Promise.resolve();
  assert.equal(requests, 2, 're-acquires wake lock on visibilitychange to visible');

  // Deactivate (arrival or End) -> releases lock
  ctrl.setActive(false);
  await Promise.resolve();
  assert.equal(releases, 2, 'releases wake lock on arrival/End');

  // Visibility change while inactive does NOT acquire
  listeners.forEach((fn) => fn());
  await Promise.resolve();
  assert.equal(requests, 2, 'does not acquire wake lock when inactive');

  ctrl.dispose();
  assert.equal(listeners.size, 0, 'dispose removes visibilitychange listener');

  // Unsupported browser -> no throw
  const unsupported = createWakeLockController({}, doc);
  unsupported.setActive(true);
  unsupported.setActive(false);
  unsupported.dispose();

  // In-flight request resolved after dispose -> immediately released
  let resolveSlow!: (s: WakeLockSentinelLike) => void;
  let slowReleased = false;
  const slowNav: WakeLockNavigatorLike = {
    wakeLock: {
      request() {
        return new Promise<WakeLockSentinelLike>((resolve) => {
          resolveSlow = resolve;
        });
      },
    },
  };
  const slowCtrl = createWakeLockController(slowNav, doc);
  slowCtrl.setActive(true);
  slowCtrl.dispose();
  resolveSlow({
    async release() {
      slowReleased = true;
    },
  });
  await Promise.resolve();
  assert.equal(slowReleased, true, 'in-flight wake lock resolved after dispose is immediately released');
}

await testWakeLock();
console.log('OK: all Web UX1 tests passed');
