import { useEffect, useLayoutEffect, useRef } from 'react';
import { toast } from 'sonner';
import { buildSyntheticScene } from '../../scene/buildSynthetic.ts';
import { StationEngine, type PickResult, type RoutePt } from '../../scene/engine.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, ROUTE_COLOR, useActiveRoute, useCategoryResults } from '../../state/derived.ts';
import {
  demoWalkSpeedMps,
  emitNavProgress,
  headingToCameraAzimuth,
  levelAtProgress,
  navState,
  pointAt,
  stepIndexAtProgress,
} from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';

const WIDE = '(min-width: 768px)';

/** Resolve a tap on the model to the same POI id that search and the lists use. */
function handlePick(hit: PickResult | null) {
  const s = useApp.getState();
  if (s.mode === 'nav') return;
  const { station } = s;

  // Map-pick mode: resolve either a tapped POI or the nearest walkable node on the tapped floor.
  if (s.mapPick) {
    const target = s.mapPick;
    const msg = STR[target === 'from' ? 'originSetToast' : 'destSetToast'][s.locale];
    if (hit?.unitId) {
      const poi = station.pois.find((p) => p.unitId === hit.unitId || p.id === hit.unitId);
      if (poi) {
        s.selectPoi(poi.id);
        toast(msg);
        return;
      }
    }
    if (hit) {
      const lvl = hit.levelId ?? s.activeLevel;
      let bestNode = station.graph.nodes.find((n) => n.levelId === lvl) ?? station.graph.nodes[0];
      let bestD = Infinity;
      for (const n of station.graph.nodes) {
        if (n.levelId !== lvl) continue;
        const d = Math.hypot(n.x - hit.x, n.y - hit.y);
        if (d < bestD) {
          bestD = d;
          bestNode = n;
        }
      }
      if (bestNode) {
        s.resolveMapPoint({ nodeId: bestNode.id, levelId: bestNode.levelId, x: bestNode.x, y: bestNode.y, z: bestNode.z });
        toast(msg);
        return;
      }
    }
    return;
  }

  if (hit?.unitId) {
    const poi = station.pois.find((p) => p.unitId === hit.unitId || p.id === hit.unitId);
    if (poi) return s.selectPoi(poi.id);
  }
  if (hit && station.meta.source === 'knznav') {
    // Packages without per-unit meshes: fall back to the nearest POI on the tapped floor.
    let best: { id: string; d: number } | null = null;
    for (const p of station.pois) {
      if (hit.levelId && p.levelId !== hit.levelId) continue;
      const d = Math.hypot(p.x - hit.x, p.y - hit.y);
      if (d < 6 && (!best || d < best.d)) best = { id: p.id, d };
    }
    if (best) return s.selectPoi(best.id);
  }
  if (hit?.levelId && hit.levelId !== s.activeLevel && s.viewMode === '3d') return s.setActiveLevel(hit.levelId);
  // Tapping empty floor steps back out of whatever was open.
  if (s.opsOpen) s.setOpsOpen(false);
  else if (s.mode === 'detail' || s.mode === 'search') s.back();
  else if (s.mode === 'home' && s.detent !== 'peek') s.setDetent('peek');
}

export function StationCanvas() {
  const hostRef = useRef<HTMLDivElement>(null);
  const { t } = useT();
  const reduced = useReducedMotion();

  const station = useApp((s) => s.station);
  const plan = useApp((s) => s.plan);
  const packageContent = useApp((s) => s.packageContent);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const viewMode = useApp((s) => s.viewMode);
  const activeLevel = useApp((s) => s.activeLevel);
  const explode = useApp((s) => s.explode);
  const blocked = useApp((s) => s.blocked);
  const mode = useApp((s) => s.mode);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const stepIndex = useApp((s) => s.stepIndex);
  const playing = useApp((s) => s.playing);
  const follow = useApp((s) => s.follow);
  const headingUp = useApp((s) => s.headingUp);
  const category = useApp((s) => s.category);
  const active = useActiveRoute();
  const results = useCategoryResults();

  // Engine lifetime = component lifetime.
  useEffect(() => {
    const engine = new StationEngine(hostRef.current!, {
      onPick: handlePick,
      onUserMove: () => {
        const s = useApp.getState();
        if (s.follow && s.mode === 'nav') s.setFollow(false);
      },
      onBearing: (az) => {
        // Only re-render the compass when the heading changes visibly.
        const s = useApp.getState();
        if (Math.abs(s.bearing - az) > 0.01) s.setBearing(az);
      },
    });
    engineRef.current = engine;
    if (import.meta.env.DEV) (window as unknown as { __sn: unknown }).__sn = { store: useApp, engine };
    return () => {
      engineRef.current = null;
      engine.dispose();
    };
  }, []);

  useEffect(() => engineRef.current?.setReducedMotion(reduced), [reduced]);

  // Geometry: the synthetic builder or a loaded package — same contract either way.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    const s = useApp.getState();
    const content = packageContent ?? (plan ? buildSyntheticScene(station, plan) : null);
    if (!content) return;
    engine.setContent(content, station.floors, s.activeLevel);
    const here = station.graph.nodes.find((n) => n.id === station.hereNodeId);
    const [x0, n0, x1, n1] = content.bounds;
    if (window.matchMedia(WIDE).matches) {
      // A wide window has room for the whole station: frame it, and keep it framed through
      // 2D/3D switches and sidebar changes until the traveller moves the map themselves.
      const zs = station.floors.map((f) => f.zM);
      const corners = [Math.min(...zs), Math.max(...zs)].flatMap((z) => [x0, x1].flatMap((x) => [n0, n1].map((y) => ({ x, y, z }))));
      engine.frame3(corners, { minSpan: 62, margin: 40, followLevel: true });
    } else {
      // A phone opens on where you are standing.
      engine.flyTo({
        x: here?.x ?? (x0 + x1) / 2,
        y: here?.y ?? (n0 + n1) / 2,
        zM: floorOf(station, s.activeLevel)?.zM ?? 0,
        span: Math.min(150, Math.max(x1 - x0, n1 - n0) * 1.2),
      });
    }
    // station/plan/packageContent always change together with sceneVersion
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sceneVersion]);

  useLayoutEffect(() => {
    engineRef.current?.setMode(viewMode);
    engineRef.current?.setExplode(viewMode === '3d' ? explode : 1);
    engineRef.current?.setActiveLevel(activeLevel);
  }, [viewMode, explode, activeLevel]);
  useEffect(() => engineRef.current?.setMode(viewMode), [viewMode]);
  useEffect(() => engineRef.current?.setActiveLevel(activeLevel), [activeLevel, sceneVersion]);
  useEffect(() => engineRef.current?.setExplode(viewMode === '3d' ? explode : 1), [explode, viewMode]);
  useEffect(() => engineRef.current?.setBlocked(blocked), [blocked, sceneVersion]);

  // Restrict visible 3D floors to the route's traversed stack during Route Overview,
  // unless the user manually inspects a floor outside the route; clear in all other modes.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    if (mode === 'route' && viewMode === '3d' && active) {
      const levels = active.route.summary.levels;
      if (levels.length > 0 && levels.includes(activeLevel)) {
        engine.setVisibleFloors(levels);
        return;
      }
    }
    engine.setVisibleFloors(null);
  }, [mode, viewMode, active, activeLevel, sceneVersion]);

  // Selection highlight on the model.
  useEffect(() => {
    const poi = selectedPoiId && (mode === 'detail' || mode === 'route') ? station.pois.find((p) => p.id === selectedPoiId) : null;
    engineRef.current?.setSelectedUnit(poi?.unitId ?? null);
  }, [selectedPoiId, mode, station, sceneVersion]);

  // Route ribbon.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    if (!active) {
      engine.setRoute(null);
      navState.active = false;
      return;
    }
    const { route, tone } = active;
    const pts: RoutePt[] = route.points.map((p, i) => {
      const hop = route.path.hops[p.hop];
      return { x: p.x, y: p.y, z: p.z, d: route.cumulative[i], la: hop.from.levelId, lb: hop.to.levelId };
    });
    engine.setRoute(pts, ROUTE_COLOR[tone]);
    engine.setRouteProgress(-1);
  }, [active, sceneVersion]);

  /* ─────────────────────────── camera direction ─────────────────────────── */

  // Detail: glide to the place.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'detail' || !selectedPoiId) return;
    const poi = station.pois.find((p) => p.id === selectedPoiId);
    if (!poi) return;
    engine.flyTo({ x: poi.x, y: poi.y, zM: floorOf(station, poi.levelId)?.zM ?? poi.z, span: Math.min(Math.max(engine.getSpan(), 46), 78) });
  }, [mode, selectedPoiId, station]);

  // Category: frame what the list shows on this floor; hop to the nearest floor that has any.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'category' || !results.length) return;
    const s = useApp.getState();
    let level = s.activeLevel;
    if (!results.some((p) => p.levelId === level)) {
      level = results[0].levelId;
      s.setActiveLevel(level);
    }
    const z = floorOf(station, level)?.zM ?? 0;
    engine.frame3(
      results.filter((p) => p.levelId === level).map((p) => ({ x: p.x, y: p.y, z })),
      { minSpan: 70, margin: 64 },
    );
    // Re-frame when the category or its filters change, not on every floor switch.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, category, results]);

  // Route overview: whole journey in frame (3D exploded full-route stack or 2D plan).
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'route' || !active) return;
    const s = useApp.getState();
    const { route } = active;
    const levels = route.summary.levels;
    if (s.viewMode === '3d') {
      // Show every floor the route traverses and focus its highest floor so the full 3D ribbon climbs cleanly.
      const highest = [...levels].sort((a, b) => (floorOf(station, b)?.zM ?? 0) - (floorOf(station, a)?.zM ?? 0))[0];
      if (highest) s.setActiveLevel(highest);
      engine.setVisibleFloors(levels);
      engine.fitRoute(route.points, { minSpan: 56, margin: 48 });
    } else {
      const level = route.steps[0].levelId;
      s.setActiveLevel(level);
      engine.setVisibleFloors(null);
      const z = floorOf(station, level)?.zM ?? 0;
      engine.fitRoute(
        route.points.map((p) => ({ x: p.x, y: p.y, z })),
        { minSpan: 60, margin: 48 },
      );
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, active, viewMode]);

  // Guidance: focus the active step's floor and smoothly fly down to the blue dot / active stretch.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'nav' || !active) return;
    const s = useApp.getState();
    const { route } = active;
    const step = route.steps[Math.min(stepIndex, route.steps.length - 1)];
    if (!step) return;
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    if (!playing) {
      let level = step.levelId;
      if (s.viewMode === '3d' && step.toLevelId && zOf(step.toLevelId) > zOf(level)) level = step.toLevelId;
      if (navState.easeTarget != null || !navState.placed) {
        s.setActiveLevel(level);
      }
    }
    if (!follow || playing) return;
    // When paused mid-step (or scrubbed), recenter directly on the blue dot instead of jumping back to step start.
    if (navState.placed && navState.easeTarget == null && navState.progress > 0.05) {
      const useHeadingAz = s.viewMode === '3d' && headingUp && navState.hasHeading && !reduced;
      const lookAhead = useHeadingAz ? 6 : 0;
      engine.flyTo({
        x: navState.x + Math.cos(navState.heading) * lookAhead,
        y: navState.y + Math.sin(navState.heading) * lookAhead,
        zM: navState.z,
        span: s.viewMode === '3d' ? 62 : 50,
        ...(useHeadingAz ? { az: headingToCameraAzimuth(navState.heading) } : {}),
      });
      return;
    }
    const [a, b] = step.ptRange;
    const pts = route.points.slice(a, b + 1);
    const startPt = pts[0] ?? route.points[0];
    if (step.kind === 'arrive' || pts.length < 2) {
      const p = route.points[b] ?? startPt;
      if (p) engine.flyTo({ x: p.x, y: p.y, zM: p.z, span: s.viewMode === '3d' ? 68 : 52 });
    } else if (stepIndex <= 1 && navState.progress < 0.1 && startPt) {
      // Entering active nav from 3D route overview: smoothly fly down to the starting floor & blue dot.
      const init = pointAt(route, 0);
      const useHeadingAz = s.viewMode === '3d' && headingUp && init.hasHeading && !reduced;
      const lookAhead = useHeadingAz ? 5 : 0;
      engine.flyTo({
        x: init.x + Math.cos(init.heading) * lookAhead,
        y: init.y + Math.sin(init.heading) * lookAhead,
        zM: init.z,
        span: s.viewMode === '3d' ? 62 : 50,
        ...(useHeadingAz ? { az: headingToCameraAzimuth(init.heading) } : {}),
      });
    } else if (s.viewMode === '3d') {
      engine.frame3(pts, { minSpan: 76, margin: 72 });
    } else {
      engine.frame3(
        pts.map((p) => ({ x: p.x, y: p.y, z: zOf(step.levelId) })),
        { minSpan: 60, margin: 72 },
      );
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, active, stepIndex, follow, playing, viewMode, headingUp, reduced]);

  // Guidance runtime: advances Demo Walk at 1×/2×/4×, auto-switches floors, steers 3D Heading-Up camera,
  // and emits ~4 Hz progress updates for the live remaining metres / ETA / scrubber.
  useEffect(() => {
    if (mode !== 'nav' || !active) {
      navState.active = false;
      navState.easeTarget = null;
      navState.nudgeX = 0;
      navState.nudgeY = 0;
      engineRef.current?.setRouteProgress(-1);
      emitNavProgress();
      return;
    }
    const { route } = active;
    const total = route.cumulative[route.cumulative.length - 1] ?? 0;
    navState.total = total;
    // A new route (first start or a reroute) always begins where the traveller stands.
    Object.assign(navState, {
      active: true,
      progress: 0,
      hasHeading: false,
      placed: false,
      easeTarget: null,
      nudgeX: 0,
      nudgeY: 0,
    });
    pointAt(route, 0, navState);
    navState.placed = true;
    engineRef.current?.setRouteProgress(0);
    emitNavProgress();

    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    let raf = 0;
    let last = performance.now();
    let lastEmit = last;
    const tick = (now: number) => {
      raf = requestAnimationFrame(tick);
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      const s = useApp.getState();
      const engine = engineRef.current;
      if (!engine) return;
      const before = navState.progress;
      let forceEmit = false;

      if (s.playing) {
        navState.easeTarget = null;
        const speedMps = demoWalkSpeedMps(s.demoSpeed);
        navState.progress = Math.min(total, navState.progress + speedMps * dt);
        const nextStep = stepIndexAtProgress(route, navState.progress);
        if (nextStep !== s.stepIndex) {
          useApp.setState({ stepIndex: nextStep });
          forceEmit = true;
        }
        if (s.follow) {
          const nextLevel = levelAtProgress(route, navState.progress, s.viewMode, zOf);
          if (nextLevel && nextLevel !== s.activeLevel) s.setActiveLevel(nextLevel);
        }
        if (navState.progress >= total) {
          useApp.setState({ playing: false, stepIndex: route.steps.length - 1 });
          forceEmit = true;
        }
      } else if (navState.easeTarget != null) {
        const target = navState.easeTarget;
        const d = target - navState.progress;
        if (Math.abs(d) < 0.05 || reduced) {
          navState.progress = target;
          navState.easeTarget = null;
          forceEmit = true;
        } else {
          navState.progress += d * (1 - Math.exp(-dt * 7));
        }
      }

      if (navState.progress === before && navState.placed && !forceEmit) return;
      pointAt(route, navState.progress, navState);
      navState.placed = true;
      engine.setRouteProgress(navState.progress);

      if (forceEmit || now - lastEmit >= 240) {
        lastEmit = now;
        emitNavProgress();
      }

      if (s.playing && s.follow) {
        if (s.viewMode === '3d' && s.headingUp && navState.hasHeading && !reduced) {
          const lookAhead = 6;
          engine.flyTo({
            x: navState.x + Math.cos(navState.heading) * lookAhead,
            y: navState.y + Math.sin(navState.heading) * lookAhead,
            zM: navState.z,
            az: headingToCameraAzimuth(navState.heading),
          });
        } else {
          engine.flyTo({ x: navState.x, y: navState.y, zM: navState.z });
        }
      }
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [mode, active, reduced, station]);

  return <div ref={hostRef} className="sn-canvas" aria-label={t('mapLabel')} />;
}
