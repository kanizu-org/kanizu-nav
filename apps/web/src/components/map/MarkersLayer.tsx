import { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import { ArrowDown, ArrowUp } from 'lucide-react';
import { toast } from 'sonner';
import { lockerFree } from '../../domain/format.ts';
import type { Floor, Locale, Poi } from '../../domain/types.ts';
import { CAT_COLOR, catInk, CategoryIcon, StepIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, floorShort, mapPinName, ROUTE_COLOR, useActiveRoute, useCategoryResults } from '../../state/derived.ts';
import { navState } from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';

/** What a marker says next to its dot: short, because the sheet carries the full name. */
export function markerLabel(p: Poi, locale: Locale): string {
  if (p.category === 'platform') {
    const m = locale === 'ja' ? /(\d+番線)/.exec(p.name.ja) : /(Track \d+)/.exec(p.name.en);
    if (m) return m[1];
  }
  if (p.category === 'elevator' && p.connectorId) return p.connectorId;
  if (p.category === 'restroom' || p.category === 'locker') return p.kind[locale];
  return p.name[locale].split(/[（(—]/)[0].trim();
}

/** Short architectural floor title for floating 3D slab pills (e.g. "1F コンコース"). */
function slabSubtitle(f: Floor, locale: Locale): string {
  const raw = f.name[locale];
  if (locale === 'ja') {
    const parts = raw.split(/\s+/);
    return parts.length > 1 ? parts.slice(1).join(' ') : raw;
  }
  const parts = raw.split('·');
  return (parts.length > 1 ? parts.slice(1).join('·') : raw).trim();
}

const trackNo = (p: Poi) => /(\d+)番線/.exec(p.name.ja)?.[1] ?? /Track (\d+)/.exec(p.name.en)?.[1] ?? null;

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}
const hits = (a: Box, list: Box[]) => list.some((b) => a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0);

/**
 * DOM markers + Kanizu-style floating 3D floor-slab pills over the WebGL canvas.
 * React decides *which* elements exist; the render loop positions them with direct
 * transform writes and declutters by priority every frame the camera moves.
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
  const mapPin = useApp((s) => s.mapPin);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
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
    if (routing && routeTo === 'map' && mapPin) {
      return { x: mapPin.x, y: mapPin.y, levelId: mapPin.levelId, label: mapPinName(station, mapPin.levelId)[locale], id: 'map-dest' };
    }
    return null;
  }, [pinPoi, routing, routeTo, mapPin, station, locale]);

  const originPos = useMemo(() => {
    if (!routing || !active) return null;
    if (routeFrom === 'here') return null;
    if (routeFrom === 'map' && mapPin) return { x: mapPin.x, y: mapPin.y, levelId: mapPin.levelId };
    const p = station.pois.find((x) => x.id === routeFrom);
    return p ? { x: p.x, y: p.y, levelId: p.levelId } : null;
  }, [routing, active, routeFrom, mapPin, station]);

  const markers = useMemo(() => {
    if (routing) return [];
    const source = mode === 'category' ? results : station.pois;
    const hideId = pinPoi?.id ?? null;
    return source
      .filter((p) => p.levelId === activeLevel && p.id !== hideId)
      .sort((a, b) => b.priority - a.priority);
  }, [routing, mode, results, station, activeLevel, pinPoi]);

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

  const markerEls = useRef(new Map<string, HTMLButtonElement>());
  const hopEls = useRef(new Map<string, HTMLDivElement>());
  const slabEls = useRef(new Map<string, HTMLButtonElement>());
  const labelW = useRef(new Map<string, number>());
  const pinRef = useRef<HTMLDivElement>(null);
  const puckRef = useRef<HTMLDivElement>(null);
  const coneRef = useRef<HTMLDivElement>(null);
  const originRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);

  const scene = useRef({ markers, hops, floorsDesc, pinPos, originPos, here, station, activeLevel, viewMode, explode, mode, highlight: mode === 'category' });
  scene.current = { markers, hops, floorsDesc, pinPos, originPos, here, station, activeLevel, viewMode, explode, mode, highlight: mode === 'category' };

  const update = useCallback(() => {
    const engine = engineRef.current;
    const host = hostRef.current;
    if (!engine || !host) return;
    const s = scene.current;
    const w = host.clientWidth;
    const h = host.clientHeight;
    const zOf = (levelId: string) => floorOf(s.station, levelId)?.zM ?? 0;
    const activeZ = zOf(s.activeLevel);
    const is3d = s.viewMode === '3d';
    const out = { x: 0, y: 0, visible: true };
    const taken: Box[] = [];
    const place = (el: HTMLElement | null, x: number, y: number, z: number, lift: number, show: boolean) => {
      if (!el) return false;
      engine.project(x, y, z, lift, out);
      const on = show && out.visible && out.x > -60 && out.x < w + 60 && out.y > -60 && out.y < h + 60;
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      const hidden = String(!on);
      if (el.dataset.hidden !== hidden) el.dataset.hidden = hidden;
      return on;
    };

    // Fixed furniture first — it always wins its space.
    const pin = s.pinPos;
    if (place(pinRef.current, pin?.x ?? 0, pin?.y ?? 0, pin ? zOf(pin.levelId) : 0, 2.4, !!pin && (is3d || pin.levelId === s.activeLevel)))
      taken.push({ x0: out.x - 20, y0: out.y - 48, x1: out.x + 20, y1: out.y + 4 });

    const nav = s.mode === 'nav' && navState.active && navState.placed;
    const px = nav ? navState.x : (s.here?.x ?? 0);
    const py = nav ? navState.y : (s.here?.y ?? 0);
    const pz = nav ? navState.z : (s.here?.z ?? 0);
    // In plan view the dot belongs to one floor; in 3D it shows on any floor that is not ghosted.
    const puckShown = nav || (is3d ? pz <= activeZ + 0.1 : s.here?.levelId === s.activeLevel);
    if (place(puckRef.current, px, py, pz, 1.2, !!s.here && puckShown)) {
      const ux = out.x;
      const uy = out.y;
      taken.push({ x0: ux - 14, y0: uy - 14, x1: ux + 14, y1: uy + 14 });
      const cone = coneRef.current;
      if (cone) {
        const on = nav && navState.hasHeading;
        if (on) {
          engine.project(px + Math.cos(navState.heading) * 2, py + Math.sin(navState.heading) * 2, pz, 1.2, out);
          cone.style.transform = `rotate(${Math.atan2(out.x - ux, -(out.y - uy)).toFixed(3)}rad)`;
        }
        if (cone.dataset.on !== String(on)) cone.dataset.on = String(on);
      }
    }
    const o = s.originPos;
    place(originRef.current, o?.x ?? 0, o?.y ?? 0, o ? zOf(o.levelId) : 0, 1.2, !!o && (is3d || o.levelId === s.activeLevel));

    for (const hop of s.hops) {
      const el = hopEls.current.get(hop.key) ?? null;
      if (place(el, hop.x, hop.y, hop.z, 2.2, is3d || hop.step.levelId === s.activeLevel))
        taken.push({ x0: out.x - 34, y0: out.y - 44, x1: out.x + 34, y1: out.y - 12 });
    }

    // Floating 3D floor-slab pills: shown in 3D when exploded (> 1.15x) and not zoomed tight.
    // Active floor gets first claim so the deep transit teal pill is never hidden by an inactive slab.
    const narrow = w < 820;
    const showSlabs = is3d && engine.getExplode() > 1.15 && engine.getSpan() > 42 && s.mode !== 'search' && !(narrow && (s.mode === 'route' || s.mode === 'nav'));
    const slabBoxes: Box[] = [];
    const maxSlabY = narrow ? h - 296 : h - 104;
    const orderedSlabs = [...s.floorsDesc].sort((a, b) => (a.levelId === s.activeLevel ? -1 : b.levelId === s.activeLevel ? 1 : b.zM - a.zM));
    for (const f of orderedSlabs) {
      const el = slabEls.current.get(f.levelId);
      if (!el) continue;
      if (!showSlabs) {
        if (el.dataset.hidden !== 'true') el.dataset.hidden = 'true';
        continue;
      }
      const anchor = engine.getFloorAnchor(f.levelId) ?? [-60, -24];
      engine.project(anchor[0], anchor[1], f.zM, 0.4, out);
      const pw = el.offsetWidth || 108;
      // Keep clear of top chrome, right floor rail, bottom controls, and viewport edges.
      const x = Math.max(12, Math.min(w - pw - 70, out.x - pw * 0.55));
      const y = out.y;
      const box: Box = { x0: x, y0: y - 15, x1: x + pw, y1: y + 15 };
      const inView = out.visible && y > 68 && y < maxSlabY && !hits(box, slabBoxes);
      el.style.transform = `translate3d(${x.toFixed(1)}px, ${(y - 13).toFixed(1)}px, 0)`;
      if (el.dataset.hidden !== String(!inView)) el.dataset.hidden = String(!inView);
      if (inView) {
        slabBoxes.push(box);
        taken.push(box);
      }
    }

    // POIs: highest priority claims its dot, then its label if there is room.
    for (const p of s.markers) {
      const el = markerEls.current.get(p.id);
      if (!el) continue;
      engine.project(p.x, p.y, zOf(p.levelId), p.unitId ? 3.4 : 1.4, out);
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      let hidden = !out.visible || out.x < -30 || out.x > w + 30 || out.y < -30 || out.y > h + 30;
      const dot: Box = { x0: out.x - 15, y0: out.y - 15, x1: out.x + 15, y1: out.y + 15 };
      if (!hidden && hits(dot, taken)) hidden = true;
      let label = false;
      if (!hidden) {
        taken.push(dot);
        let lw = labelW.current.get(p.id);
        if (lw == null) {
          lw = (el.lastElementChild as HTMLElement | null)?.offsetWidth ?? 80;
          labelW.current.set(p.id, lw);
        }
        const box: Box = { x0: out.x + 15, y0: out.y - 13, x1: out.x + 22 + lw, y1: out.y + 13 };
        if (box.x1 < w - 4 && !hits(box, taken)) {
          label = true;
          taken.push(box);
        }
      }
      if (el.dataset.hidden !== String(hidden)) el.dataset.hidden = String(hidden);
      if (el.dataset.label !== String(label)) el.dataset.label = String(label);
    }
  }, []);

  useEffect(() => engineRef.current?.onView(update), [update]);
  useLayoutEffect(() => {
    labelW.current.clear();
    update();
  });

  const blockedSet = useMemo(() => new Set(blocked), [blocked]);

  const onMarkerClick = (p: Poi) => {
    const pickTarget = useApp.getState().mapPick;
    selectPoi(p.id);
    if (pickTarget) {
      toast(STR[pickTarget === 'from' ? 'originSetToast' : 'destSetToast'][locale]);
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
            className="sn-slab-pill"
            data-active={isActive}
            data-hidden="true"
            aria-label={t(f.name)}
            aria-pressed={isActive}
            onClick={() => {
              if (mode === 'nav') setFollow(false);
              setActiveLevel(f.levelId);
            }}
          >
            <span className="sn-slab-pill__badge sn-num">{f.shortName}</span>
            <span className="sn-slab-pill__name">{slabSubtitle(f, locale)}</span>
          </button>
        );
      })}

      {markers.map((p) => {
        const free = lockerFree(p.locker);
        const out = p.connectorId ? blockedSet.has(p.connectorId) : false;
        const track = p.category === 'platform' ? trackNo(p) : null;
        const line = p.lineId ? station.lines.find((l) => l.id === p.lineId) : null;
        const text = markerLabel(p, locale);
        return (
          <button
            key={p.id}
            ref={(el) => {
              if (el) markerEls.current.set(p.id, el);
              else markerEls.current.delete(p.id);
            }}
            type="button"
            className="sn-marker"
            data-hidden="true"
            data-label="false"
            aria-label={`${p.name[locale]}${out ? ` — ${t('outOfService')}` : ''}`}
            onClick={() => onMarkerClick(p)}
          >
            <span
              className="sn-marker__dot"
              data-shape={track ? 'square' : undefined}
              style={{ background: out ? 'var(--sn-color-danger)' : (line?.color ?? CAT_COLOR[p.category]), color: line ? '#fff' : catInk(p.category) }}
            >
              {track ?? <CategoryIcon category={p.category} size={15} />}
              {free != null && (
                <span className="sn-marker__badge sn-num" data-tone={free === 0 ? 'danger' : undefined}>
                  {free === 0 ? t('fullShort') : free}
                </span>
              )}
              {out && (
                <span className="sn-marker__badge" data-tone="danger">
                  !
                </span>
              )}
            </span>
            <span className="sn-marker__label">{text}</span>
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
          <span className="sn-hop__body sn-num" style={{ background: active ? ROUTE_COLOR[active.tone].css : undefined }}>
            <StepIcon step={hop.step} size={14} />
            {hop.step.direction === 'up' ? <ArrowUp size={12} strokeWidth={3} aria-hidden /> : <ArrowDown size={12} strokeWidth={3} aria-hidden />}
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
            <span className="sn-pin__label">
              {pinPos.label}
              {pinPos.levelId !== activeLevel && viewMode === '3d' ? ` · ${floorShort(station, pinPos.levelId)}` : ''}
            </span>
          </>
        )}
      </div>
    </div>
  );
}
