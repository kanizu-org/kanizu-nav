import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, type CSSProperties } from 'react';
import { toast } from 'sonner';
import { lockerFree } from '../../domain/format.ts';
import { capLabel, markerLabel } from '../../domain/labels.ts';
import type { Floor, Locale, Poi } from '../../domain/types.ts';
import { Picto, PictoTile, PoiTile, poiTileStyle, StepIcon, WayMark } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, floorShort, mapPinName, useActiveRoute, useCategoryResults, useHasPosition } from '../../state/derived.ts';
import { levelAtProgress, navState } from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';

/** Short architectural floor title for the floating 3D slab labels (e.g. "1F コンコース"). */
function slabSubtitle(f: Floor, locale: Locale): string {
  const raw = f.name[locale];
  if (locale === 'ja') {
    const parts = raw.split(/\s+/);
    return parts.length > 1 ? parts.slice(1).join(' ') : raw;
  }
  const parts = raw.split('·');
  return (parts.length > 1 ? parts.slice(1).join('·') : raw).trim();
}

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}
const hits = (a: Box, list: Box[]) => list.some((b) => a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0);
const around = (x: number, y: number, r: number): Box => ({ x0: x - r, y0: y - r, x1: x + r, y1: y + r });

/** A marker shows as much as its space allows: icon and name, icon only, a dot, or nothing. */
type Tier = 'label' | 'icon' | 'dot' | 'hidden';

const EDGE = 4; // px a marker must keep from every viewport edge
const ICON_R = 15; // half of a 26 px tile plus its paper ring
const DOT_R = 6;

/**
 * DOM markers and floating floor labels over the WebGL canvas.
 *
 * React decides *which* elements exist; the render loop positions them with direct
 * transform writes. Everything that can sit over the map — top chrome, the sheet or the
 * sidebar, the floor rail and controls, the destination pin, the floor-change callouts —
 * is entered into ONE collision set, in order of importance, before any place marker
 * asks for room. A marker that loses its space degrades (name → icon → dot) instead of
 * overlapping.
 */
export function MarkersLayer() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const mode = useApp((s) => s.mode);
  const viewMode = useApp((s) => s.viewMode);
  const explode = useApp((s) => s.explode);
  const activeLevel = useApp((s) => s.activeLevel);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const mapPick = useApp((s) => s.mapPick);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const stepIndex = useApp((s) => s.stepIndex);
  const blocked = useApp((s) => s.blocked);
  const hasPosition = useHasPosition();
  const { selectPoi, setActiveLevel, setFollow } = useApp.getState();
  const results = useCategoryResults();
  const active = useActiveRoute();

  const routing = (mode === 'route' || mode === 'nav') && !mapPick;
  const pinPoi = useMemo(() => {
    if (routing) {
      if (!routeTo || routeTo === 'here' || routeTo === 'map') return null;
      return station.pois.find((p) => p.id === routeTo) ?? null;
    }
    if (mode === 'detail' && selectedPoiId) return station.pois.find((p) => p.id === selectedPoiId) ?? null;
    return null;
  }, [routing, routeTo, mode, selectedPoiId, station]);

  const pinPos = useMemo(() => {
    if (pinPoi) return { x: pinPoi.x, y: pinPoi.y, levelId: pinPoi.levelId, label: markerLabel(pinPoi, locale), id: pinPoi.id };
    if (routing && routeTo === 'map' && toMapPin) {
      return { x: toMapPin.x, y: toMapPin.y, levelId: toMapPin.levelId, label: mapPinName(station, toMapPin.levelId)[locale], id: 'map-dest' };
    }
    return null;
  }, [pinPoi, routing, routeTo, toMapPin, station, locale]);

  const originPos = useMemo(() => {
    if (!routing || !active) return null;
    if (routeFrom === 'here') return null;
    if (routeFrom === 'map' && fromMapPin) return { x: fromMapPin.x, y: fromMapPin.y, levelId: fromMapPin.levelId };
    const p = station.pois.find((x) => x.id === routeFrom);
    return p ? { x: p.x, y: p.y, levelId: p.levelId } : null;
  }, [routing, active, routeFrom, fromMapPin, station]);

  const markers = useMemo(() => {
    if (routing) return [];
    const source = mode === 'category' ? results : station.pois;
    const hideId = pinPoi?.id ?? null;
    return source.filter((p) => p.levelId === activeLevel && p.id !== hideId).sort((a, b) => b.priority - a.priority);
  }, [routing, mode, results, station, activeLevel, pinPoi]);

  // Always on, whatever the app is doing: where a wheelchair user can board unaided.
  const edgeMarkers = useMemo(() => (station.edgeMarkers ?? []).filter((m) => m.levelId === activeLevel), [station, activeLevel]);

  const hops = useMemo(() => {
    if (!active || !routing) return [];
    return active.route.steps
      .filter((s) => s.toLevelId)
      .map((s, i) => {
        const p = active.route.points[s.ptRange[0]];
        return { key: `${i}-${s.connectorId ?? s.kind}`, step: s, x: p.x, y: p.y, z: p.z };
      });
  }, [active, routing]);

  const here = useMemo(() => station.graph.nodes.find((n) => n.id === hereNodeId) ?? null, [station, hereNodeId]);
  const floorsDesc = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM), [station]);
  const currentStep = active ? active.route.steps[Math.min(stepIndex, active.route.steps.length - 1)] : null;

  const markerEls = useRef(new Map<string, HTMLButtonElement>());
  const edgeEls = useRef(new Map<string, HTMLButtonElement>());
  const hopEls = useRef(new Map<string, HTMLDivElement>());
  const slabEls = useRef(new Map<string, HTMLButtonElement>());
  const labelW = useRef(new Map<string, number>());
  const pinRef = useRef<HTMLDivElement>(null);
  const pinLabelRef = useRef<HTMLSpanElement>(null);
  const puckRef = useRef<HTMLDivElement>(null);
  const coneRef = useRef<HTMLDivElement>(null);
  const originRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);

  const scene = useRef({ markers, edgeMarkers, hops, floorsDesc, pinPos, originPos, here, hasPosition, station, activeLevel, viewMode, explode, mode, currentStep, active });
  scene.current = { markers, edgeMarkers, hops, floorsDesc, pinPos, originPos, here, hasPosition, station, activeLevel, viewMode, explode, mode, currentStep, active };

  const update = useCallback(() => {
    const engine = engineRef.current;
    const host = hostRef.current;
    if (!engine || !host) return;
    const s = scene.current;
    const frame = host.getBoundingClientRect();
    const w = frame.width;
    const h = frame.height;
    const zOf = (levelId: string) => floorOf(s.station, levelId)?.zM ?? 0;
    const activeZ = zOf(s.activeLevel);
    const is3d = s.viewMode === '3d';
    const out = { x: 0, y: 0, visible: true };
    const inside = (b: Box) => b.x0 >= EDGE && b.x1 <= w - EDGE && b.y0 >= EDGE && b.y1 <= h - EDGE;

    // 1 · Chrome. Whatever floats over the map claims its rectangle first.
    const taken: Box[] = [];
    let leftBound = 0;
    for (const el of document.querySelectorAll<HTMLElement>('[data-sn-obstacle]')) {
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1 || r.right <= frame.left || r.left >= frame.right) continue;
      const box: Box = { x0: r.left - frame.left - 4, y0: r.top - frame.top - 4, x1: r.right - frame.left + 4, y1: r.bottom - frame.top + 4 };
      taken.push(box);
      // a full-height panel on the left edge (the desktop sidebar) moves the usable left edge
      if (box.x0 <= 0 && r.height > h * 0.6) leftBound = Math.max(leftBound, box.x1);
    }

    const place = (el: HTMLElement | null, x: number, y: number, z: number, lift: number, show: boolean) => {
      if (!el) return false;
      engine.project(x, y, z, lift, out);
      const on = show && out.visible && out.x > -60 && out.x < w + 60 && out.y > -60 && out.y < h + 60;
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      const hidden = String(!on);
      if (el.dataset.hidden !== hidden) el.dataset.hidden = hidden;
      return on;
    };

    // 2 · The destination pin: shown whenever its floor is visible. Its name is placed after the route callouts (step 4).
    const pin = s.pinPos;
    const pinAt = place(pinRef.current, pin?.x ?? 0, pin?.y ?? 0, pin ? zOf(pin.levelId) : 0, 2.4, !!pin && engine.isLevelVisible(pin.levelId)) ? { x: out.x, y: out.y } : null;
    if (pinAt) taken.push({ x0: pinAt.x - 20, y0: pinAt.y - 48, x1: pinAt.x + 20, y1: pinAt.y + 4 });

    // 3 · You are here — only while there is a position to show.
    const nav = s.mode === 'nav' && navState.active && navState.placed;
    const ux0 = nav ? navState.x + navState.nudgeX : (s.here?.x ?? 0);
    const uy0 = nav ? navState.y + navState.nudgeY : (s.here?.y ?? 0);
    const uz0 = nav ? navState.z : (s.here?.z ?? 0);
    // In plan view the dot belongs to one floor; in 3D it shows on any visible floor at or below the cutaway.
    const navFloor2d = s.active
      ? levelAtProgress(s.active.route, navState.progress, '2d', zOf) || s.currentStep?.levelId
      : s.currentStep?.levelId;
    const puckOnFloor = is3d
      ? nav
        ? uz0 <= activeZ + 0.1
        : s.here
          ? engine.isLevelVisible(s.here.levelId)
          : uz0 <= activeZ + 0.1
      : (nav ? navFloor2d : s.here?.levelId) === s.activeLevel;
    const puckShown = (nav || s.hasPosition) && puckOnFloor;
    if (place(puckRef.current, ux0, uy0, uz0, 1.2, (nav || !!s.here) && puckShown)) {
      const ux = out.x;
      const uy = out.y;
      taken.push(around(ux, uy, 14));
      const cone = coneRef.current;
      if (cone) {
        const on = nav && navState.hasHeading;
        if (on) {
          engine.project(ux0 + Math.cos(navState.heading) * 2, uy0 + Math.sin(navState.heading) * 2, uz0, 1.2, out);
          cone.style.transform = `rotate(${Math.atan2(out.x - ux, -(out.y - uy)).toFixed(3)}rad)`;
        }
        if (cone.dataset.on !== String(on)) cone.dataset.on = String(on);
      }
    }
    const o = s.originPos;
    if (place(originRef.current, o?.x ?? 0, o?.y ?? 0, o ? zOf(o.levelId) : 0, 1.2, !!o && engine.isLevelVisible(o.levelId))) taken.push(around(out.x, out.y, 12));

    // 4 · Floor-change callouts on the route ("↑ 2F"): shown whenever their departure floor
    // is visible, above the connector unless something already stands there, then below it.
    for (const hop of s.hops) {
      const el = hopEls.current.get(hop.key) ?? null;
      if (!place(el, hop.x, hop.y, hop.z, 2.2, engine.isLevelVisible(hop.step.levelId)) || !el) continue;
      const half = ((el.firstElementChild as HTMLElement | null)?.offsetWidth || 64) / 2 + 3;
      const above: Box = { x0: out.x - half, y0: out.y - 42, x1: out.x + half, y1: out.y - 10 };
      const below: Box = { x0: out.x - half, y0: out.y + 10, x1: out.x + half, y1: out.y + 42 };
      const side = hits(above, taken) && inside(below) && !hits(below, taken) ? 'below' : 'above';
      if (el.dataset.side !== side) el.dataset.side = side;
      taken.push(side === 'below' ? below : above);
    }

    // The pin's name takes whichever side is still free.
    const pinLabel = pinLabelRef.current;
    if (pinAt && pinLabel) {
      const { x: px, y: py } = pinAt;
      const lw = pinLabel.offsetWidth || 96;
      const right: Box = { x0: px + 22, y0: py - 46, x1: px + 22 + lw, y1: py - 20 };
      const left: Box = { x0: px - 22 - lw, y0: py - 46, x1: px - 22, y1: py - 20 };
      const above: Box = { x0: px - lw / 2, y0: py - 78, x1: px + lw / 2, y1: py - 52 };
      const fits = (b: Box) => inside(b) && !hits(b, taken);
      const side = fits(right) ? 'right' : fits(left) ? 'left' : fits(above) ? 'above' : inside(right) ? 'right' : inside(left) ? 'left' : 'above';
      if (pinLabel.dataset.side !== side) pinLabel.dataset.side = side;
      taken.push(side === 'right' ? right : side === 'left' ? left : above);
    }

    // 5 · Floating floor labels: 3D only, once the stack is spread and not zoomed tight.
    // The active floor asks first, so its label is never the one that loses.
    const narrow = leftBound === 0 && w < 768;
    const showSlabs = is3d && engine.getExplode() > 1.15 && engine.getSpan() > 42 && s.mode !== 'search' && !(narrow && (s.mode === 'route' || s.mode === 'nav'));
    const orderedSlabs = [...s.floorsDesc].sort((a, b) => (a.levelId === s.activeLevel ? -1 : b.levelId === s.activeLevel ? 1 : b.zM - a.zM));
    for (const f of orderedSlabs) {
      const el = slabEls.current.get(f.levelId);
      if (!el) continue;
      if (!showSlabs || !engine.isLevelVisible(f.levelId)) {
        if (el.dataset.hidden !== 'true') el.dataset.hidden = 'true';
        continue;
      }
      const anchor = engine.getFloorAnchor(f.levelId) ?? [-60, -24];
      engine.project(anchor[0], anchor[1], f.zM, 0.4, out);
      const pw = el.offsetWidth || 108;
      const x = Math.max(leftBound + 8, Math.min(w - pw - EDGE, out.x - pw * 0.55));
      const y = out.y;
      const box: Box = { x0: x, y0: y - 15, x1: x + pw, y1: y + 15 };
      const inView = out.visible && inside(box) && !hits(box, taken);
      el.style.transform = `translate3d(${x.toFixed(1)}px, ${(y - 13).toFixed(1)}px, 0)`;
      if (el.dataset.hidden !== String(!inView)) el.dataset.hidden = String(!inView);
      if (inView) taken.push(box);
    }

    const setTier = (el: HTMLElement, tier: Tier, side?: 'left' | 'right') => {
      if (el.dataset.tier !== tier) el.dataset.tier = tier;
      if (side && el.dataset.side !== side) el.dataset.side = side;
    };

    // 6 · Boarding marks on the platform edge: small, fixed, ahead of ordinary places.
    for (const m of s.edgeMarkers) {
      const el = edgeEls.current.get(m.id);
      if (!el) continue;
      if (!engine.isLevelVisible(m.levelId)) {
        setTier(el, 'hidden');
        continue;
      }
      engine.project(m.x, m.y, zOf(m.levelId), 1.2, out);
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      const icon = around(out.x, out.y, 12);
      const dot = around(out.x, out.y, DOT_R);
      let tier: Tier = 'hidden';
      if (out.visible && !(is3d && engine.occluded(m.x, m.y, zOf(m.levelId)))) {
        if (inside(icon) && !hits(icon, taken)) tier = 'icon';
        else if (inside(dot) && !hits(dot, taken)) tier = 'dot';
      }
      if (tier !== 'hidden') taken.push(tier === 'icon' ? icon : dot);
      setTier(el, tier);
    }

    // 7 · Places, most important first. Every place claims its pictogram (or at least a dot)
    // before any name is written, so a long name never hides the place next to it.
    const withIcon: { el: HTMLElement; id: string; x: number; y: number }[] = [];
    for (const p of s.markers) {
      const el = markerEls.current.get(p.id);
      if (!el) continue;
      if (!engine.isLevelVisible(p.levelId)) {
        setTier(el, 'hidden');
        continue;
      }
      const z = zOf(p.levelId);
      engine.project(p.x, p.y, z, p.unitId ? 3.4 : 1.4, out);
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      if (!out.visible || (is3d && engine.occluded(p.x, p.y, z))) {
        setTier(el, 'hidden');
        continue;
      }
      const icon = around(out.x, out.y, ICON_R);
      const dot = around(out.x, out.y, DOT_R);
      if (inside(icon) && !hits(icon, taken)) {
        taken.push(icon);
        withIcon.push({ el, id: p.id, x: out.x, y: out.y });
      } else if (inside(dot) && !hits(dot, taken)) {
        taken.push(dot);
        setTier(el, 'dot');
      } else setTier(el, 'hidden');
    }
    // Then the names, in the same order, on whichever side is free.
    for (const m of withIcon) {
      let lw = labelW.current.get(m.id);
      if (lw == null) {
        lw = (m.el.lastElementChild as HTMLElement | null)?.offsetWidth ?? 80;
        labelW.current.set(m.id, lw);
      }
      const right: Box = { x0: m.x + ICON_R + 1, y0: m.y - 10, x1: m.x + ICON_R + 6 + lw, y1: m.y + 10 };
      const left: Box = { x0: m.x - ICON_R - 6 - lw, y0: m.y - 10, x1: m.x - ICON_R - 1, y1: m.y + 10 };
      if (inside(right) && !hits(right, taken)) {
        taken.push(right);
        setTier(m.el, 'label', 'right');
      } else if (inside(left) && !hits(left, taken)) {
        taken.push(left);
        setTier(m.el, 'label', 'left');
      } else setTier(m.el, 'icon');
    }
  }, []);

  useEffect(() => engineRef.current?.onView(update), [update]);
  useLayoutEffect(() => {
    labelW.current.clear();
    update();
  });
  // Chrome that moves without the camera moving (a panel sliding, the window resizing).
  useEffect(() => {
    let raf = 0;
    const kick = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(update);
    };
    window.addEventListener('resize', kick);
    window.addEventListener('sn:sheet-settle', kick);
    document.addEventListener('transitionend', kick);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener('resize', kick);
      window.removeEventListener('sn:sheet-settle', kick);
      document.removeEventListener('transitionend', kick);
    };
  }, [update]);

  const blockedSet = useMemo(() => new Set(blocked), [blocked]);

  const onMarkerClick = (p: Poi) => {
    const pickTarget = useApp.getState().mapPick;
    selectPoi(p.id);
    if (pickTarget) {
      toast(STR[pickTarget === 'teleport' ? 'teleportedToast' : pickTarget === 'from' ? 'originSetToast' : 'destSetToast'][locale]);
    }
  };

  return (
    <div ref={hostRef} className="sn-markers">
      {floorsDesc.map((f) => {
        const isActive = f.levelId === activeLevel;
        return (
          <button
            key={`slab-${f.levelId}`}
            ref={(el) => {
              if (el) slabEls.current.set(f.levelId, el);
              else slabEls.current.delete(f.levelId);
            }}
            type="button"
            className="sn-slab"
            data-active={isActive}
            data-hidden="true"
            aria-label={t(f.name)}
            aria-pressed={isActive}
            onClick={() => {
              if (mode === 'nav') setFollow(false);
              setActiveLevel(f.levelId);
            }}
          >
            <span className="sn-slab__badge sn-sign">{f.shortName}</span>
            <span className="sn-slab__name">{slabSubtitle(f, locale)}</span>
          </button>
        );
      })}

      {edgeMarkers.map((m) => (
        <button
          key={m.id}
          ref={(el) => {
            if (el) edgeEls.current.set(m.id, el);
            else edgeEls.current.delete(m.id);
          }}
          type="button"
          className="sn-edgemark"
          data-tier="hidden"
          aria-label={m.name[locale]}
          title={m.name[locale]}
          onClick={() => toast(m.name[locale])}
        >
          <PictoTile size={20} tone="stepfree">
            <Picto name="wheelchair-door" size={15} />
          </PictoTile>
        </button>
      ))}

      {markers.map((p) => {
        const free = lockerFree(p.locker);
        const out = p.connectorId ? blockedSet.has(p.connectorId) : false;
        const line = p.lineId ? station.lines.find((l) => l.id === p.lineId) : null;
        const style = poiTileStyle(p, { line, blocked: out, surface: 'map' });
        return (
          <button
            key={p.id}
            ref={(el) => {
              if (el) markerEls.current.set(p.id, el);
              else markerEls.current.delete(p.id);
            }}
            type="button"
            className="sn-marker"
            data-tier="hidden"
            data-side="right"
            data-tone={style.tone}
            style={style.color ? ({ '--sn-tile': style.color } as CSSProperties) : undefined}
            aria-label={`${p.name[locale]}${out ? ` — ${t('outOfService')}` : ''}`}
            onClick={() => onMarkerClick(p)}
          >
            <span className="sn-marker__dot" aria-hidden="true" />
            <span className="sn-marker__icon">
              <PoiTile poi={p} line={line} blocked={out} surface="map" size={26} />
              {free != null && (
                <span className="sn-marker__badge sn-sign" data-tone={free === 0 ? 'danger' : undefined}>
                  {free === 0 ? t('fullShort') : free}
                </span>
              )}
            </span>
            <span className="sn-marker__label">{capLabel(markerLabel(p, locale))}</span>
          </button>
        );
      })}

      {hops.map((hop) => (
        <div
          key={hop.key}
          ref={(el) => {
            if (el) hopEls.current.set(hop.key, el);
            else hopEls.current.delete(hop.key);
          }}
          className="sn-hop"
          data-hidden="true"
        >
          <span className="sn-hop__body sn-sign" data-tone={active?.tone}>
            <StepIcon step={hop.step} size={15} />
            <WayMark name="straight" size={12} style={hop.step.direction === 'down' ? { transform: 'rotate(180deg)' } : undefined} />
            {floorShort(station, hop.step.toLevelId!)}
          </span>
        </div>
      ))}

      <div ref={originRef} className="sn-origin" data-hidden="true" />

      <div ref={puckRef} className="sn-puck" data-hidden="true" role="img" aria-label={t('youAreHere')}>
        <div ref={coneRef} className="sn-puck__cone" data-on="false" />
        <div className="sn-puck__pulse" />
        <div className="sn-puck__dot" />
      </div>

      <div ref={pinRef} className="sn-pin" data-hidden="true">
        {pinPos && (
          <>
            <svg key={pinPos.id} className="sn-pin__body" viewBox="0 0 38 46" aria-hidden="true">
              <path d="M19 45C17.8 45 6 31.4 6 19.5a13 13 0 0 1 26 0C32 31.4 20.2 45 19 45Z" fill="var(--sn-color-dest)" stroke="#fff" strokeWidth="2.5" />
              <circle cx="19" cy="19" r="5" fill="#fff" />
            </svg>
            {/* a solid chip, not haloed text: the destination name has to hold over any floor */}
            <span ref={pinLabelRef} className="sn-pin__label" data-side="right">
              {capLabel(pinPos.label)}
              {pinPos.levelId !== activeLevel && viewMode === '3d' && <span className="sn-pin__floor sn-sign">{floorShort(station, pinPos.levelId)}</span>}
            </span>
          </>
        )}
      </div>
    </div>
  );
}
