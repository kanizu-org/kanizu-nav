import { useEffect, useLayoutEffect, useRef } from 'react';
import { toast } from 'sonner';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { useWorld } from '../../state/world.ts';
import { resolveVoiceMode } from '../../state/cueDispatcher.ts';
import { floorOf, useActiveRoute, useCategoryResults, useSavedSpots } from '../../state/derived.ts';
import { buildMapMarkers, MARKER_TRANSITION_BACK_ID, MARKER_TRANSITION_NEXT_ID } from '../../state/mySpots.ts';
import {
  demoWalkSpeedMps,
  emitNavProgress,
  getRustNavState,
  headingToCameraAzimuth,
  levelAtProgress,
  navState,
  nextNavNowMs,
  pointAt,
  resetCueDispatcher,
  setRustNavState,
} from '../../state/nav.ts';
import { startNavTrip, useApp } from '../../state/store.ts';
import { knzRuntime, type ObstacleRect } from '../../wasm/runtime.ts';
import type { RustMarkerInput, RustPickHit } from '../../wasm/types.ts';
import { shouldForwardMapWheel } from './wheelTarget.ts';

export { shouldForwardMapWheel };

const SLOP = 8;
const TILT_PER_PT = 0.006;
const wrapAngle = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));

function measureObstacles(host: HTMLElement): ObstacleRect[] {
  const frame = host.getBoundingClientRect();
  if (frame.width < 1 || frame.height < 1) return [];
  const rects: ObstacleRect[] = [];
  for (const el of document.querySelectorAll<HTMLElement>('[data-sn-obstacle]')) {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1 || r.right <= frame.left || r.left >= frame.right) continue;
    const x = Math.max(0, r.left - frame.left);
    const y = Math.max(0, r.top - frame.top);
    const w = Math.min(frame.width - x, r.right - frame.left - x);
    const h = Math.min(frame.height - y, r.bottom - frame.top - y);
    if (w >= 1 && h >= 1) rects.push({ x, y, w, h });
    if (rects.length >= 8) break;
  }
  return rects;
}

/** Resolve a tap picked by `KnzMap` (`map.pick`) to the app's selection or map-pick action. */
function handlePick(hit: RustPickHit | null) {
  const s = useApp.getState();
  if (s.mode === 'nav' && !s.mapPick) return;
  const { station } = s;

  if (s.mapPick) {
    const target = s.mapPick;
    const msg = STR[target === 'teleport' ? 'teleportedToast' : target === 'from' ? 'originSetToast' : 'destSetToast'][s.lang];
    if (hit?.poi_id) {
      const poi = station.pois.find((p) => p.id === hit.poi_id);
      if (poi) {
        s.selectPoi(poi.id);
        toast(msg);
        return;
      }
    }
    if (hit) {
      const canonLevel = station.levelAlias[hit.level_id] ?? hit.level_id;
      const [x, y, z] = hit.enu;
      if (target === 'teleport') {
        const pinned = knzRuntime.pinPosition({ x, y, level_id: hit.level_id });
        const nodeId = pinned?.estimate?.node_id;
        if (nodeId != null) {
          const est = pinned!.estimate!;
          s.applyPositionEstimate(est);
          s.teleportHere(nodeId, {
            id: nodeId,
            x: est.xyz[0],
            y: est.xyz[1],
            z: est.xyz[2],
            levelId: station.levelAlias[est.level_id] ?? est.level_id,
          });
          s.showToast(msg);
          return;
        }
      }
      // Route endpoint map pin: Rust `route.plan` snaps `{ x, y, level_id }` directly to the walkable graph.
      s.resolveMapPoint({
        levelId: canonLevel,
        x,
        y,
        z,
      });
      toast(msg);
      return;
    }
    return;
  }

  if (hit?.poi_id) {
    const poi = station.pois.find((p) => p.id === hit.poi_id);
    if (poi) {
      s.selectPoi(poi.id);
      return;
    }
  }

  if (hit?.level_id && s.viewMode === '3d') {
    const canonLevel = station.levelAlias[hit.level_id] ?? hit.level_id;
    if (canonLevel && canonLevel !== s.activeLevel) {
      s.setActiveLevel(canonLevel);
      return;
    }
  }

  // Tapping an empty stretch of floor in browse mode drops a map pin so the user can inspect, route, or save it.
  if (hit?.level_id && hit.enu && s.mode === 'home' && !s.opsOpen) {
    const canonLevel = station.levelAlias[hit.level_id] ?? hit.level_id;
    const [x, y, z] = hit.enu;
    s.selectMapPoint({ levelId: canonLevel, x, y, z });
    return;
  }

  // Tapping off-station or while another sheet is open steps back cleanly.
  if (s.opsOpen) s.setOpsOpen(false);
  else if (s.mode === 'detail' || s.mode === 'search') s.back();
  else if (s.mode === 'home' && s.detent !== 'peek') s.setDetent('peek');
}

export function StationCanvas() {
  const hostRef = useRef<HTMLDivElement>(null);
  const { t } = useT();
  const reduced = useReducedMotion();

  const station = useApp((s) => s.station);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const mountedId = useWorld(s => s.snapshot?.station_id);
  const viewMode = useApp((s) => s.viewMode);
  const activeLevel = useApp((s) => s.activeLevel);
  const explode = useApp((s) => s.explode);
  const cutawayMode = useApp((s) => s.cutawayMode);
  const mode = useApp((s) => s.mode);
  const returnMode = useApp((s) => s.returnMode);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const selectedMapPoint = useApp((s) => s.selectedMapPoint);
  const stepIndex = useApp((s) => s.stepIndex);
  const playing = useApp((s) => s.playing);
  const follow = useApp((s) => s.follow);
  const headingUp = useApp((s) => s.headingUp);
  const navOverview = useApp((s) => s.navOverview);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const category = useApp((s) => s.category);
  const resultQuery = useApp((s) => s.resultQuery);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const previewFloors = useApp((s) => s.previewFloors);
  const previewLeg = useApp((s) => s.previewLeg);
  const navSessionId = useApp((s) => s.navSessionId);
  const active = useActiveRoute();
  const hasActiveRoute = active != null;
  // A blocked trip (ADR-05) runs on without a route to walk until one replaces the block.
  const navRouteWithdrawn = useApp((s) => s.activeNavRoute === 'withdrawn');
  const navRunning = mode === 'nav' && (hasActiveRoute || navRouteWithdrawn);
  const activeRef = useRef(active);
  activeRef.current = active;
  const reducedRef = useRef(reduced);
  reducedRef.current = reduced;
  const results = useCategoryResults();
  const savedSpots = useSavedSpots();
  const prevNavCam = useRef({ follow: false, navOverview: false, viewMode: '2d' as '2d' | '3d', headingUp: false });

  // Attach host container, gestures, resize / DPR observer, and visibility lifecycle.
  useLayoutEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    knzRuntime.attachContainer(host);
    knzRuntime.setBearingListener((az) => {
      const s = useApp.getState();
      if (Math.abs(s.bearing - az) > 1e-4) s.setBearing(az);
    });

    // ---- pointer / touch / wheel gestures (mirrors crates/knz-ffi/web/harness.js) ----
    const pointers = new Map<number, { x: number; y: number; button: number; shift: boolean }>();
    let two: {
      mode: 'undecided' | 'transform' | 'tilt';
      startCx: number;
      startCy: number;
      startDist: number;
      startAngle: number;
      cx: number;
      cy: number;
      dist: number;
      angle: number;
      sideBySide: boolean;
    } | null = null;
    let tap: { x: number; y: number; t: number } | null = null;
    let tilted = false;

    const local = (e: PointerEvent | WheelEvent) => {
      const r = host.getBoundingClientRect();
      return { x: e.clientX - r.left, y: e.clientY - r.top };
    };

    const twoFingerState = () => {
      const [a, b] = [...pointers.values()];
      return {
        cx: (a.x + b.x) / 2,
        cy: (a.y + b.y) / 2,
        dist: Math.max(1, Math.hypot(b.x - a.x, b.y - a.y)),
        angle: Math.atan2(b.y - a.y, b.x - a.x),
        sideBySide: Math.abs(b.y - a.y) < Math.abs(b.x - a.x),
      };
    };

    const notifyUserMove = () => {
      const s = useApp.getState();
      if (s.follow && s.mode === 'nav') s.setFollow(false);
    };

    const onPointerDown = (e: PointerEvent) => {
      try {
        host.setPointerCapture(e.pointerId);
      } catch {
        /* synthetic event without active pointer */
      }
      const p = local(e);
      pointers.set(e.pointerId, { ...p, button: e.button, shift: e.shiftKey });
      tap = pointers.size === 1 ? { ...p, t: performance.now() } : null;
      if (pointers.size === 2) {
        const s = twoFingerState();
        two = { mode: 'undecided', startCx: s.cx, startCy: s.cy, startDist: s.dist, startAngle: s.angle, ...s };
      }
    };

    const onPointerMove = (e: PointerEvent) => {
      const prev = pointers.get(e.pointerId);
      if (!prev) return;
      const p = local(e);
      const shift = prev.shift || e.shiftKey;
      pointers.set(e.pointerId, { ...prev, ...p, shift });
      if (tap && Math.hypot(p.x - tap.x, p.y - tap.y) > SLOP) tap = null;

      if (pointers.size === 1) {
        const dx = p.x - prev.x;
        const dy = p.y - prev.y;
        if (dx === 0 && dy === 0) return;
        notifyUserMove();
        if (prev.button === 2 || shift) {
          if (dy !== 0) tilted = true;
          knzRuntime.gesture(p.x, p.y, 0, 0, 1, dx * 0.008, -dy * TILT_PER_PT);
        } else {
          knzRuntime.gesture(p.x, p.y, dx, dy, 1, 0, 0);
        }
      } else if (pointers.size === 2 && two) {
        const s = twoFingerState();
        if (two.mode === 'undecided') {
          const dx = s.cx - two.startCx;
          const dy = s.cy - two.startCy;
          const pinched = Math.abs(Math.log(s.dist / two.startDist)) > 0.08;
          const twisted = Math.abs(wrapAngle(s.angle - two.startAngle)) > 0.12;
          if (Math.abs(dy) > SLOP && Math.abs(dy) > 2 * Math.abs(dx) && !pinched && !twisted && s.sideBySide) {
            two.mode = 'tilt';
          } else if (pinched || twisted || Math.hypot(dx, dy) > SLOP) {
            two.mode = 'transform';
          }
        }
        if (two.mode === 'transform') {
          notifyUserMove();
          knzRuntime.gesture(
            s.cx,
            s.cy,
            s.cx - two.cx,
            s.cy - two.cy,
            Math.min(2, Math.max(0.5, s.dist / two.dist)),
            wrapAngle(s.angle - two.angle),
            0,
          );
        } else if (two.mode === 'tilt') {
          notifyUserMove();
          if (s.cy !== two.cy) tilted = true;
          knzRuntime.gesture(s.cx, s.cy, 0, 0, 1, 0, -(s.cy - two.cy) * TILT_PER_PT);
        }
        Object.assign(two, s);
      }
    };

    const onPointerLift = (e: PointerEvent) => {
      if (!pointers.has(e.pointerId)) return;
      const wasTwoTilt = two?.mode === 'tilt';
      pointers.delete(e.pointerId);
      if (pointers.size < 2) two = null;
      if (tilted && (pointers.size === 0 || (wasTwoTilt && pointers.size < 2))) {
        tilted = false;
        const view = knzRuntime.gestureEnd();
        if (view) {
          const nextMode = view.mode === 'oblique_3d' ? '3d' : '2d';
          const s = useApp.getState();
          if (s.viewMode !== nextMode) s.setViewMode(nextMode);
        }
      }
      if (tap && e.type === 'pointerup' && performance.now() - tap.t < 350) {
        const s = useApp.getState();
        if (!knzRuntime.hasMountedStation()) {
          knzRuntime.world?.pick(tap.x, tap.y);
        } else if (s.mode !== 'nav' || s.mapPick) {
          const hit = knzRuntime.pick(tap.x, tap.y, s.mode !== 'nav' && !s.mapPick);
          handlePick(hit);
        }
      }
      tap = null;
    };

    const onContextMenu = (e: MouseEvent) => e.preventDefault();

    const onWheel = (e: WheelEvent) => {
      if (!shouldForwardMapWheel(e.target, host)) return;
      e.preventDefault();
      notifyUserMove();
      const p = local(e);
      knzRuntime.gesture(p.x, p.y, 0, 0, Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.002)), 0, 0);
    };

    const wheelTarget = host.parentElement ?? host;
    host.addEventListener('pointerdown', onPointerDown);
    host.addEventListener('pointermove', onPointerMove);
    host.addEventListener('pointerup', onPointerLift);
    host.addEventListener('pointercancel', onPointerLift);
    host.addEventListener('contextmenu', onContextMenu);
    wheelTarget.addEventListener('wheel', onWheel, { passive: false });

    // Viewport resize + DPR watch + obstacle sync
    const syncLayout = () => {
      knzRuntime.applyViewport();
      knzRuntime.setObstacles(measureObstacles(host));
    };
    const ro = new ResizeObserver(syncLayout);
    ro.observe(host);

    let dprAbort = new AbortController();
    const watchDpr = () => {
      dprAbort.abort();
      dprAbort = new AbortController();
      matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`).addEventListener(
        'change',
        () => {
          syncLayout();
          watchDpr();
        },
        { once: true, signal: dprAbort.signal },
      );
    };
    watchDpr();

    const onVisibility = () => knzRuntime.handleVisibilityChange(document.hidden);
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('sn:sheet-settle', syncLayout);

    return () => {
      host.removeEventListener('pointerdown', onPointerDown);
      host.removeEventListener('pointermove', onPointerMove);
      host.removeEventListener('pointerup', onPointerLift);
      host.removeEventListener('pointercancel', onPointerLift);
      host.removeEventListener('contextmenu', onContextMenu);
      wheelTarget.removeEventListener('wheel', onWheel);
      ro.disconnect();
      dprAbort.abort();
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('sn:sheet-settle', syncLayout);
      knzRuntime.setBearingListener(null);
      knzRuntime.detachContainer(host);
    };
  }, []);

  // Re-sync floating chrome obstacles whenever UI mode or package changes.
  useEffect(() => {
    const host = hostRef.current;
    if (!host || !knzRuntime.hasSession()) return;
    const id = requestAnimationFrame(() => {
      knzRuntime.setObstacles(measureObstacles(host));
    });
    return () => cancelAnimationFrame(id);
  }, [mode, sceneVersion, viewMode]);

  useEffect(() => {
    knzRuntime.setReducedMotion(reduced);
  }, [reduced, sceneVersion]);

  useLayoutEffect(() => {
    if (!knzRuntime.hasMountedStation()) return;
    knzRuntime.setMode(viewMode);
    knzRuntime.setCutawayMode(cutawayMode);
    knzRuntime.setExplode(viewMode === '3d' ? explode : 1);
    if (activeLevel) knzRuntime.setFloor(activeLevel);
  }, [viewMode, explode, cutawayMode, activeLevel, sceneVersion, mountedId]);

  // Keep Rust PositionEngine in sync with positionAvailable and hereNodeId when not actively walking.
  useEffect(() => {
    if (!knzRuntime.hasSession() || mode === 'nav') return;
    if (!positionAvailable) {
      knzRuntime.resetPosition();
    } else if (hereNodeId) {
      const pinned = knzRuntime.pinPosition({ node_id: hereNodeId });
      if (pinned?.estimate) useApp.getState().applyPositionEstimate(pinned.estimate);
    }
  }, [positionAvailable, hereNodeId, mode, sceneVersion]);

  // Selection highlight & focus on the map.
  useEffect(() => {
    if (!knzRuntime.hasSession()) return;
    if (mode === 'detail' && selectedPoiId) {
      knzRuntime.focusPoi(selectedPoiId, true);
    } else if (mode === 'detail' && selectedMapPoint) {
      knzRuntime.clearSelection();
      knzRuntime.flyTo({ east: selectedMapPoint.x, north: selectedMapPoint.y });
    } else if (mode === 'route' && selectedPoiId) {
      // Keep destination highlighted without overriding route framing.
      const poi = station.pois.find((p) => p.id === selectedPoiId);
      if (!poi) knzRuntime.clearSelection();
    } else {
      knzRuntime.clearSelection();
    }
  }, [selectedPoiId, selectedMapPoint, mode, station, sceneVersion]);

  // Result-set pins on the map (`map.set_result_set`): stay active while inspecting a detail opened from results.
  useEffect(() => {
    if (!knzRuntime.hasSession()) return;
    const showingResults = mode === 'category' || (mode === 'detail' && returnMode === 'category');
    knzRuntime.setResultSet(showingResults ? results.map((p) => p.id) : []);
  }, [mode, returnMode, results, sceneVersion]);

  // Query route floor legs (`map.route_floors`) when previewing a route so both 2D and 3D show transition bubbles.
  useEffect(() => {
    if (!knzRuntime.hasSession() || mode !== 'route' || !active) {
      if (useApp.getState().previewFloors.length > 0 || useApp.getState().previewLeg !== null) {
        useApp.getState().setPreviewFloors([]);
        useApp.getState().setPreviewLeg(null);
      }
      return;
    }
    const floors = knzRuntime.routeFloors();
    useApp.getState().setPreviewFloors(floors);
    useApp.getState().setPreviewLeg(floors.length > 1 ? 0 : null);
  }, [mode, active, sceneVersion]);

  // Map-picked pins + saved spot star pins (`saved_spot`) + route transition bubbles projected via `map.set_markers`.
  useEffect(() => {
    if (!knzRuntime.hasMountedStation()) return;
    const transitionMarkers: RustMarkerInput[] = [];
    if (mode === 'route' && previewFloors.length > 1) {
      const activeFloorLeg =
        (previewLeg != null && previewLeg >= 0 && previewLeg < previewFloors.length
          ? previewFloors[previewLeg]
          : undefined) ??
        previewFloors.find((f) => (station.levelAlias[f.level_id] ?? f.level_id) === activeLevel) ??
        previewFloors[0];
      if (activeFloorLeg) {
        if (activeFloorLeg.next_anchor && activeFloorLeg.leg_index + 1 < previewFloors.length) {
          transitionMarkers.push({
            id: MARKER_TRANSITION_NEXT_ID,
            class: 'transition_next',
            level_id: activeFloorLeg.level_id,
            east_m: activeFloorLeg.next_anchor.east_m,
            north_m: activeFloorLeg.next_anchor.north_m,
          });
        }
        if (activeFloorLeg.prev_anchor && activeFloorLeg.leg_index > 0) {
          transitionMarkers.push({
            id: MARKER_TRANSITION_BACK_ID,
            class: 'transition_back',
            level_id: activeFloorLeg.level_id,
            east_m: activeFloorLeg.prev_anchor.east_m,
            north_m: activeFloorLeg.prev_anchor.north_m,
          });
        }
      }
    }
    const markers = buildMapMarkers({
      mode,
      routeFrom,
      routeTo,
      fromMapPin,
      toMapPin,
      selectedMapPoint,
      savedSpots,
      transitionMarkers,
    });
    knzRuntime.setMarkers(markers);
  }, [mode, routeFrom, routeTo, fromMapPin, toMapPin, selectedMapPoint, savedSpots, previewFloors, previewLeg, activeLevel, station, sceneVersion, mountedId]);

  // Category: jump to a floor that has results and frame the station so results are visible.
  useEffect(() => {
    if (!knzRuntime.hasSession() || mode !== 'category' || !results.length) return;
    const s = useApp.getState();
    let level = s.activeLevel;
    if (!results.some((p) => p.levelId === level)) {
      level = results[0].levelId;
      s.setActiveLevel(level);
    }
    const onLevel = results.filter((p) => p.levelId === level);
    if (onLevel.length === 1) {
      knzRuntime.focusPoi(onLevel[0].id, false);
    } else if (onLevel.length > 1) {
      const xs = onLevel.map((p) => p.x);
      const ys = onLevel.map((p) => p.y);
      const cx = (Math.min(...xs) + Math.max(...xs)) / 2;
      const cy = (Math.min(...ys) + Math.max(...ys)) / 2;
      const span = Math.max(70, Math.max(Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)) * 1.4);
      knzRuntime.flyTo({ east: cx, north: cy, span_m: span });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, category, resultQuery, results]);

  // Route overview: frame the active route in Rust `KnzMap` (`map.frame_route`).
  useEffect(() => {
    if (!knzRuntime.hasSession() || !active || !(mode === 'route' || (mode === 'nav' && navOverview))) return;
    const s = useApp.getState();
    const { route } = active;
    const levels = route.summary.levels;
    if (s.viewMode === '3d') {
      const highest = [...levels].sort((a, b) => (floorOf(station, b)?.zM ?? 0) - (floorOf(station, a)?.zM ?? 0))[0];
      if (highest && highest !== s.activeLevel) s.setActiveLevel(highest);
    } else {
      const level =
        mode === 'nav' && navState.placed
          ? levelAtProgress(route, navState.progress, '2d', (id) => floorOf(station, id)?.zM ?? 0)
          : route.steps[0]?.levelId;
      if (level && level !== s.activeLevel) s.setActiveLevel(level);
    }
    if (mode === 'nav') knzRuntime.resetNorth(s.viewMode);
    knzRuntime.frameRoute();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, navOverview, active, viewMode, sceneVersion]);

  // Clear Rust route synchronously when leaving route/nav mode so `routeEpoch` bumps
  // before any subsequent re-entry can read `routeMemo`.
  useLayoutEffect(() => {
    if (!knzRuntime.hasSession()) return;
    if (mode !== 'route' && mode !== 'nav') {
      knzRuntime.clearRoute();
    }
  }, [mode, sceneVersion]);

  // Guidance runtime: drives active navigation via Rust `nav.start` + smooth 60 Hz `position.scrub`
  // + 4 Hz `nav.tick` heartbeat, keeping Rust `NavState` as the single source of truth for banner,
  // HUD, phases, transitions, prompts, and step tracking.
  // Mid-trip `nav.*` replans (`nav.set_options`, `nav.reroute.accept`, `nav.confirm_floor`) swap
  // `activeRef.current` and rebase `navState.progress` in-place without restarting `nav.start`.
  useEffect(() => {
    const initActive = activeRef.current;
    if (!navRunning || !initActive || !knzRuntime.hasSession()) {
      navState.active = false;
      navState.route = null;
      navState.easeTarget = null;
      navState.nudgeX = 0;
      navState.nudgeY = 0;
      setRustNavState(null);
      emitNavProgress();
      return;
    }

    const initRoute = initActive.route;
    const initTotal = initRoute.cumulative[initRoute.cumulative.length - 1] ?? 0;
    const startProgress = Math.min(initTotal, Math.max(0, navState.restoreProgressM ?? 0));
    navState.restoreProgressM = null;
    navState.route = initRoute;
    navState.total = initTotal;
    Object.assign(navState, {
      active: true,
      progress: startProgress,
      hasHeading: false,
      placed: false,
      easeTarget: null,
      nudgeX: 0,
      nudgeY: 0,
    });
    pointAt(initRoute, startProgress, navState);
    navState.placed = true;

    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    const initState = useApp.getState();
    const alreadyRestored = navState.restoredNavSessionId === navSessionId;
    if (alreadyRestored) {
      navState.restoredNavSessionId = null;
    }
    let estLevel0: string | null | undefined;
    let startRoute = initRoute;
    if (!alreadyRestored) {
      resetCueDispatcher();
      // The profile of the route shown: a stairs preview starts on stairs, not on the step-free profile.
      const started = startNavTrip({
        mode: 'live',
        locale: initState.lang,
        voice: resolveVoiceMode(initState.voicePref),
        profile: initActive.profile,
        demoSpeed: initState.demoSpeed,
        nowMs: nextNavNowMs(),
      });
      // Refused: the store is back in the preview; nothing to place, scrub or walk.
      if (!started) return;
      // A stale preview the core planned again: walk the route it replaced it with.
      if (navState.route && navState.route !== initRoute) startRoute = navState.route;
      const scrubbed0 = knzRuntime.scrubPosition({ progress_m: startRoute === initRoute ? startProgress : navState.progress });
      let initialNav = scrubbed0?.nav ?? started.nav;
      if (!initState.playing && initialNav && initialNav.phase.kind !== 'arrived') {
        const paused = knzRuntime.navPause(nextNavNowMs());
        if (paused?.nav) initialNav = paused.nav;
      }
      if (initialNav) {
        setRustNavState(initialNav);
        if (initialNav.step_index !== initState.stepIndex) {
          useApp.setState({ stepIndex: initialNav.step_index });
        }
      }
      estLevel0 = scrubbed0?.estimate?.level_id;
    } else {
      const existingNav = getRustNavState();
      if (existingNav && existingNav.step_index !== initState.stepIndex) {
        useApp.setState({ stepIndex: existingNav.step_index });
      }
    }

    const startLevel =
      (estLevel0 ? station.levelAlias[estLevel0] ?? estLevel0 : null) ??
      levelAtProgress(startRoute, navState.progress, initState.viewMode, zOf);
    if (startLevel && startLevel !== initState.activeLevel) {
      initState.setActiveLevel(startLevel);
    }
    if (initState.follow && !initState.navOverview) {
      const useHeadingAz = initState.viewMode === '3d' && initState.headingUp && navState.hasHeading && !reducedRef.current;
      // Heading-up, the core's nav camera director leads the view (`Rig.shift_y`): follow the traveller itself.
      knzRuntime.flyTo({
        east: navState.x,
        north: navState.y,
        span_m: initState.viewMode === '3d' ? 62 : 50,
        ...(useHeadingAz ? { azimuth_rad: headingToCameraAzimuth(navState.heading) } : {}),
        follow: true,
      });
    }
    emitNavProgress();

    let raf = 0;
    let last = performance.now();
    let lastEmit = last;
    let lastNavTick = last;

    const navChangedSignificantly = (
      prev: import('../../wasm/types.ts').RustNavState | null,
      next: import('../../wasm/types.ts').RustNavState,
    ) =>
      !prev ||
      prev.step_index !== next.step_index ||
      prev.phase.kind !== next.phase.kind ||
      prev.banner.primary.text !== next.banner.primary.text ||
      prev.banner.countdown_m !== next.banner.countdown_m ||
      prev.banner.tone !== next.banner.tone ||
      prev.banner.glyph !== next.banner.glyph ||
      prev.prompt?.kind !== next.prompt?.kind ||
      prev.transition?.stage !== next.transition?.stage;

    const tick = (now: number) => {
      raf = requestAnimationFrame(tick);
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      if (!knzRuntime.hasSession()) return;
      const curRoute = activeRef.current?.route;
      if (!curRoute) {
        // Withdrawn: nothing to walk or scrub. The heartbeat still hears a route that replaces the block.
        if (useApp.getState().activeNavRoute === 'withdrawn' && now - lastNavTick >= 250) {
          lastNavTick = now;
          const ticked = knzRuntime.navTick(nextNavNowMs());
          if (ticked?.nav && navChangedSignificantly(getRustNavState(), ticked.nav)) {
            setRustNavState(ticked.nav);
          }
        }
        return;
      }
      navState.route = curRoute;
      const total = curRoute.cumulative[curRoute.cumulative.length - 1] ?? 0;
      navState.total = total;
      const isReduced = reducedRef.current;
      const s = useApp.getState();
      const before = navState.progress;
      let forceEmit = false;

      if (s.playing) {
        navState.easeTarget = null;
        const speedMps = demoWalkSpeedMps(s.demoSpeed);
        navState.progress = Math.min(total, navState.progress + speedMps * dt);
        if (navState.progress >= total) {
          useApp.setState({ playing: false });
          forceEmit = true;
        }
      } else if (navState.easeTarget != null) {
        const target = Math.min(total, Math.max(0, navState.easeTarget));
        const d = target - navState.progress;
        if (Math.abs(d) < 0.05 || isReduced) {
          navState.progress = target;
          navState.easeTarget = null;
          forceEmit = true;
        } else {
          navState.progress += d * (1 - Math.exp(-dt * 7));
        }
      }

      const moved = navState.progress !== before || !navState.placed || forceEmit;
      if (!moved) {
        // 4 Hz heartbeat for time-driven Rust Trip stages (Orient timeout, elevator wait, etc.).
        if (now - lastNavTick >= 250) {
          lastNavTick = now;
          const ticked = knzRuntime.navTick(nextNavNowMs());
          if (ticked?.nav && navChangedSignificantly(getRustNavState(), ticked.nav)) {
            setRustNavState(ticked.nav);
          }
        }
        return;
      }

      pointAt(curRoute, navState.progress, navState);
      navState.placed = true;

      // Smooth 60 Hz position update into Rust KnzSession (no 50 ms throttle!) — updates both
      // the live map dot (MapBridge.estimate) and Rust Trip NavState in a single call.
      const scrubbed = knzRuntime.scrubPosition({ progress_m: navState.progress });
      lastNavTick = now;

      const est = scrubbed?.estimate;
      if (
        est &&
        (est.relocated ||
          Boolean(est.zone_ambiguous) !== s.zoneAmbiguous ||
          (est.suggested_level_id ?? null) !== s.suggestedLevelId ||
          est.floor_locked !== s.floorLocked)
      ) {
        s.applyPositionEstimate(est);
      }

      if (scrubbed?.nav) {
        const nextNav = scrubbed.nav;
        const prevNav = getRustNavState();
        if (nextNav.step_index !== s.stepIndex) {
          useApp.setState({ stepIndex: nextNav.step_index });
          forceEmit = true;
        }
        if (nextNav.phase.kind === 'arrived' && s.playing) {
          useApp.setState({ playing: false });
          forceEmit = true;
        }
        if (forceEmit || navChangedSignificantly(prevNav, nextNav) || now - lastEmit >= 200) {
          setRustNavState(nextNav);
        }
      }

      if (s.follow && !s.manualPeek && !s.navOverview) {
        const estLevel = scrubbed?.estimate?.level_id;
        const nextLevel =
          s.viewMode === '3d'
            ? levelAtProgress(curRoute, navState.progress, '3d', zOf)
            : (estLevel ? station.levelAlias[estLevel] ?? estLevel : null) ??
              levelAtProgress(curRoute, navState.progress, '2d', zOf);
        if (nextLevel && nextLevel !== s.activeLevel) s.setActiveLevel(nextLevel);
      }

      if (forceEmit || now - lastEmit >= 200) {
        lastEmit = now;
        emitNavProgress();
      }

      if (s.playing && s.follow && !s.manualPeek && !s.navOverview) {
        if (s.viewMode === '3d' && s.headingUp && navState.hasHeading && !isReduced) {
          // The core's nav camera director leads the view (`Rig.shift_y`): follow the traveller itself.
          knzRuntime.flyTo({
            east: navState.x,
            north: navState.y,
            azimuth_rad: headingToCameraAzimuth(navState.heading),
            follow: true,
          });
        } else {
          knzRuntime.flyTo({ east: navState.x, north: navState.y, follow: true });
        }
      }
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [navRunning, navSessionId, station]);

  // Guidance re-centre / Overview exit / Heading-up toggle.
  useEffect(() => {
    const prev = prevNavCam.current;
    prevNavCam.current = { follow, navOverview, viewMode, headingUp };
    if (!knzRuntime.hasSession() || mode !== 'nav' || !active || !follow || navOverview) return;
    if (!navState.active || !navState.placed || navState.easeTarget != null) return;
    // Turning heading-up off sends a north-up follow, which lets the core release the bearing and the lead.
    if (prev.follow && !prev.navOverview && !headingUp && !prev.headingUp && prev.viewMode === viewMode) return;
    const s = useApp.getState();
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    const progressLevel = levelAtProgress(active.route, navState.progress, s.viewMode, zOf);
    if (progressLevel && progressLevel !== s.activeLevel) {
      s.setActiveLevel(progressLevel);
    }
    const useHeadingAz = s.viewMode === '3d' && headingUp && navState.hasHeading && !reduced;
    // Heading-up, the core's nav camera director leads the view (`Rig.shift_y`): follow the traveller itself.
    knzRuntime.flyTo({
      east: navState.x,
      north: navState.y,
      span_m: s.viewMode === '3d' ? 62 : 50,
      ...(useHeadingAz ? { azimuth_rad: headingToCameraAzimuth(navState.heading) } : {}),
      follow: true,
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, active, follow, headingUp, navOverview, viewMode, reduced]);

  // Step-list jump while paused: focus the selected step's floor and fly to it.
  useEffect(() => {
    if (!knzRuntime.hasSession() || mode !== 'nav' || !active || playing || navOverview || navState.easeTarget == null) return;
    const s = useApp.getState();
    const { route } = active;
    const step = route.steps[Math.min(stepIndex, route.steps.length - 1)];
    if (!step) return;
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    let level = step.levelId;
    if (s.viewMode === '3d' && step.toLevelId && zOf(step.toLevelId) > zOf(level)) level = step.toLevelId;
    s.setActiveLevel(level);
    if (!follow) return;
    const [a, b] = step.ptRange;
    const pts = route.points.slice(a, b + 1);
    if (pts.length > 0) {
      const xs = pts.map((p) => p.x);
      const ys = pts.map((p) => p.y);
      const cx = (Math.min(...xs) + Math.max(...xs)) / 2;
      const cy = (Math.min(...ys) + Math.max(...ys)) / 2;
      const span = Math.max(s.viewMode === '3d' ? 68 : 52, Math.max(Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)) * 1.5);
      knzRuntime.flyTo({ east: cx, north: cy, span_m: span });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, active, stepIndex, follow, playing, navOverview, viewMode, reduced]);

  return <div ref={hostRef} className="sn-canvas" aria-label={t('mapLabel')} />;
}
