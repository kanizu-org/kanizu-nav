import { useEffect, useRef } from 'react';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { DESKTOP_QUERY } from '../../lib/useIsDesktop.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { buildSyntheticScene } from '../../scene/buildSynthetic.ts';
import { StationEngine, type PickResult, type RoutePt } from '../../scene/engine.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, ROUTE_COLOR, useActiveRoute, useResults } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

/** Resolve a tap on the model to the same POI id that search and the lists use. */
function handlePick(hit: PickResult | null) {
  const s = useApp.getState();
  const { station } = s;

  // Map-pick mode: resolve either a tapped place or the nearest walkable node on the tapped floor.
  if (s.mapPick) {
    const msg = STR[s.mapPick === 'from' ? 'originSet' : 'destSet'][s.locale];
    if (hit?.unitId) {
      const poi = station.pois.find((p) => p.unitId === hit.unitId || p.id === hit.unitId);
      if (poi) {
        s.selectPoi(poi.id);
        s.showToast(msg);
        return;
      }
    }
    if (hit) {
      const lvl = hit.levelId ?? s.activeLevel;
      let best = null as (typeof station.graph.nodes)[number] | null;
      let bestD = Infinity;
      for (const n of station.graph.nodes) {
        if (n.levelId !== lvl) continue;
        const d = Math.hypot(n.x - hit.x, n.y - hit.y);
        if (d < bestD) {
          bestD = d;
          best = n;
        }
      }
      if (best) {
        s.resolveMapPoint({ nodeId: best.id, levelId: best.levelId, x: best.x, y: best.y, z: best.z });
        s.showToast(msg);
      }
    }
    return;
  }

  if (hit?.unitId) {
    const poi = station.pois.find((p) => p.unitId === hit.unitId || p.id === hit.unitId);
    if (poi) return s.selectPoi(poi.id);
  }
  if (hit && station.meta.source === 'knznav') {
    // Packages without per-unit meshes: fall back to the nearest place on the tapped floor.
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
  if (s.mode === 'detail') s.closeDetail();
  else if (s.mode !== 'route' && s.detent !== 'peek') s.setDetent('peek');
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
  const resultsFor = useApp((s) => s.resultsFor);
  const route = useActiveRoute();
  const { list: results } = useResults();

  // Engine lifetime = component lifetime.
  useEffect(() => {
    const engine = new StationEngine(hostRef.current!, {
      onPick: handlePick,
      onBearing: (az) => {
        // Only re-render the compass when the heading changes visibly.
        const s = useApp.getState();
        if (Math.abs(s.bearing - az) > 0.01) s.setBearing(az);
      },
    });
    engineRef.current = engine;
    (window as unknown as { __stanavi?: unknown }).__stanavi = { store: useApp, engine };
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
    const z = floorOf(station, s.activeLevel)?.zM ?? 0;
    if (window.matchMedia(DESKTOP_QUERY).matches) {
      // A wide window has room for the whole floor.
      engine.frame3(
        [x0, x1].flatMap((x) => [n0, n1].map((y) => ({ x, y, z }))),
        { minSpan: 62, margin: 48, followLevel: true },
      );
    } else {
      // A phone opens on where you are standing.
      engine.flyTo({ x: here?.x ?? (x0 + x1) / 2, y: here?.y ?? (n0 + n1) / 2, zM: z, span: 132 });
    }
    // station/plan/packageContent always change together with sceneVersion
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sceneVersion]);

  useEffect(() => engineRef.current?.setMode(viewMode), [viewMode]);
  useEffect(() => engineRef.current?.setActiveLevel(activeLevel), [activeLevel, sceneVersion]);
  useEffect(() => engineRef.current?.setExplode(viewMode === '3d' ? explode : 1), [explode, viewMode]);
  useEffect(() => engineRef.current?.setBlocked(blocked), [blocked, sceneVersion]);

  // Selection highlight on the model.
  useEffect(() => {
    const poi = selectedPoiId && (mode === 'detail' || mode === 'route') ? station.pois.find((p) => p.id === selectedPoiId) : null;
    engineRef.current?.setSelectedUnit(poi?.unitId ?? null);
  }, [selectedPoiId, mode, station, sceneVersion]);

  // Route ribbon.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine) return;
    if (!route) return engine.setRoute(null);
    const pts: RoutePt[] = route.points.map((p, i) => {
      const hop = route.path.hops[p.hop];
      return { x: p.x, y: p.y, z: p.z, d: route.cumulative[i], la: hop.from.levelId, lb: hop.to.levelId };
    });
    engine.setRoute(pts, ROUTE_COLOR);
    engine.setRouteProgress(-1);
  }, [route, sceneVersion]);

  /* ─────────────────────────── camera direction ─────────────────────────── */

  // Detail: glide to the place.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'detail' || !selectedPoiId) return;
    const poi = station.pois.find((p) => p.id === selectedPoiId);
    if (!poi) return;
    engine.flyTo({ x: poi.x, y: poi.y, zM: floorOf(station, poi.levelId)?.zM ?? poi.z, span: Math.min(Math.max(engine.getSpan(), 46), 78) });
  }, [mode, selectedPoiId, station]);

  // Results: frame what the list shows on this floor; hop to the nearest floor that has any.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'results' || !results.length) return;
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
    // Re-frame when the question or its filters change, not on every floor switch.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, resultsFor, results]);

  // Route: the whole journey in frame, or the stretch of the step that was tapped.
  useEffect(() => {
    const engine = engineRef.current;
    if (!engine || mode !== 'route' || !route) return;
    const s = useApp.getState();
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    const step = stepIndex != null ? route.steps[Math.min(stepIndex, route.steps.length - 1)] : null;
    if (step) {
      const level = s.viewMode === '3d' && step.toLevelId && zOf(step.toLevelId) > zOf(step.levelId) ? step.toLevelId : step.levelId;
      s.setActiveLevel(level);
      const [a, b] = step.ptRange;
      const pts = route.points.slice(a, b + 1);
      if (pts.length < 2) {
        const p = route.points[b];
        engine.flyTo({ x: p.x, y: p.y, zM: s.viewMode === '3d' ? p.z : zOf(level), span: s.viewMode === '3d' ? 84 : 56 });
      } else if (s.viewMode === '3d') engine.frame3(pts, { minSpan: 90, margin: 72 });
      else
        engine.frame3(
          pts.map((p) => ({ x: p.x, y: p.y, z: zOf(level) })),
          { minSpan: 56, margin: 72 },
        );
      return;
    }
    if (s.viewMode === '3d') {
      // Focus the highest floor of the journey: floors above the focus are not drawn when
      // the stack is closed, so every floor the route touches stays on screen.
      const highest = [...route.summary.levels].sort((a, b) => zOf(b) - zOf(a))[0];
      if (highest) s.setActiveLevel(highest);
      engine.frame3(route.points, { minSpan: 60 });
    } else {
      const level = route.steps[0].levelId;
      s.setActiveLevel(level);
      const onLevel = route.points.filter((p) => {
        const hop = route.path.hops[p.hop];
        return hop.from.levelId === level || hop.to.levelId === level;
      });
      engine.frame3(
        (onLevel.length > 1 ? onLevel : route.points).map((p) => ({ x: p.x, y: p.y, z: zOf(level) })),
        { minSpan: 60 },
      );
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, route, viewMode, stepIndex]);

  return <div ref={hostRef} className="canvas" aria-label={t('mapLabel')} />;
}
