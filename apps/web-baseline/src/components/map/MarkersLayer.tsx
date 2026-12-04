import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, type CSSProperties } from 'react';
import { capLabel, markerLabel } from '../../domain/labels.ts';
import type { RouteStep } from '../../domain/guidance.ts';
import { SPOT_COLOR, spotClass, spotIcon } from '../../domain/taxonomy.ts';
import type { Poi } from '../../domain/types.ts';
import { BubbleTail, Icon, type IconName } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, floorShort, mapPinName, spotName, useActiveRoute, useHasPosition, useResults } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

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
const ICON_R = 13; // half of a 24 px pin plus breathing room
const DOT_R = 5;

const HOP_ICON: Partial<Record<RouteStep['kind'], IconName>> = {
  stairs: 'stairs',
  escalator: 'escalator',
  elevator: 'elevator',
  ramp: 'slope',
  moving_walkway: 'walk',
  gate: 'cat_gate',
};

interface Hop {
  key: string;
  icon: IconName;
  x: number;
  y: number;
  z: number;
  /** Floor the mark belongs to in plan view. */
  levelId: string;
  /** Floor a tap on the callout switches to; absent on marks that only annotate the line. */
  goLevel?: string;
  dir?: 'forward' | 'back';
}

const trackNumber = (p: Poi) => /(\d+)番線/.exec(p.name.ja)?.[1] ?? /Track (\d+)/.exec(p.name.en)?.[1] ?? '';

/**
 * DOM markers over the WebGL canvas.
 *
 * React decides *which* elements exist; the render loop positions them with direct
 * transform writes. Everything that can sit over the map — the header, the sheet or the
 * side panel, the floating controls, the selected pin, the floor-change callouts — is
 * entered into ONE collision set, in order of importance, before any place marker asks
 * for room. A marker that loses its space degrades (name → icon → dot) instead of overlapping.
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
  const blocked = useApp((s) => s.blocked);
  const savedNames = useApp((s) => s.savedNames);
  const hasPosition = useHasPosition();
  const { selectPoi, setActiveLevel } = useApp.getState();
  const { list: results } = useResults();
  const route = useActiveRoute();

  const routing = mode === 'route' && !mapPick;
  const pinPoi = useMemo(() => {
    if (routing) {
      if (!routeTo || routeTo === 'here' || routeTo === 'map') return null;
      return station.pois.find((p) => p.id === routeTo) ?? null;
    }
    if (mode === 'detail' && selectedPoiId) return station.pois.find((p) => p.id === selectedPoiId) ?? null;
    return null;
  }, [routing, routeTo, mode, selectedPoiId, station]);

  const pinPos = useMemo(() => {
    if (pinPoi) return { x: pinPoi.x, y: pinPoi.y, levelId: pinPoi.levelId, label: capLabel(spotName(pinPoi, savedNames, locale), 14), id: pinPoi.id, icon: routing ? null : spotIcon(pinPoi) };
    if (routing && routeTo === 'map' && toMapPin) return { x: toMapPin.x, y: toMapPin.y, levelId: toMapPin.levelId, label: mapPinName(station, toMapPin.levelId)[locale], id: 'map-dest', icon: null };
    return null;
  }, [pinPoi, routing, routeTo, toMapPin, station, locale, savedNames]);

  /** Where the journey starts, when that is not simply the blue dot. */
  const originPos = useMemo(() => {
    if (!routing) return null;
    if (route) {
      const p = route.points[0];
      return { x: p.x, y: p.y, levelId: route.steps[0].levelId };
    }
    if (routeFrom === 'map' && fromMapPin) return { x: fromMapPin.x, y: fromMapPin.y, levelId: fromMapPin.levelId };
    return null;
  }, [routing, route, routeFrom, fromMapPin]);

  const searched = mode === 'results';
  const markers = useMemo(() => {
    const source = searched ? results : station.pois;
    const hideId = pinPoi?.id ?? null;
    return source.filter((p) => p.levelId === activeLevel && p.id !== hideId).sort((a, b) => b.priority - a.priority);
  }, [searched, results, station, activeLevel, pinPoi]);

  const hops = useMemo<Hop[]>(() => {
    if (!route || !routing) return [];
    const out: Hop[] = [];
    route.steps.forEach((s, i) => {
      const icon = HOP_ICON[s.kind];
      if (!icon) return;
      const a = route.points[s.ptRange[0]];
      const b = route.points[s.ptRange[1]];
      if (s.toLevelId) {
        out.push({ key: `${i}f`, icon, x: a.x, y: a.y, z: a.z, levelId: s.levelId, goLevel: s.toLevelId, dir: 'forward' });
        out.push({ key: `${i}b`, icon, x: b.x, y: b.y, z: b.z, levelId: s.toLevelId, goLevel: s.levelId, dir: 'back' });
      } else out.push({ key: `${i}m`, icon, x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, z: a.z, levelId: s.levelId });
    });
    return out;
  }, [route, routing]);

  const here = useMemo(() => station.graph.nodes.find((n) => n.id === hereNodeId) ?? null, [station, hereNodeId]);
  const floorsDesc = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM), [station]);

  const markerEls = useRef(new Map<string, HTMLButtonElement>());
  const hopEls = useRef(new Map<string, HTMLDivElement>());
  const slabEls = useRef(new Map<string, HTMLButtonElement>());
  const labelW = useRef(new Map<string, number>());
  const pinRef = useRef<HTMLDivElement>(null);
  const pinLabelRef = useRef<HTMLSpanElement>(null);
  const puckRef = useRef<HTMLDivElement>(null);
  const coneRef = useRef<HTMLDivElement>(null);
  const originRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);

  const scene = useRef({ markers, hops, floorsDesc, pinPos, originPos, here, hasPosition, station, activeLevel, viewMode, explode, mode });
  scene.current = { markers, hops, floorsDesc, pinPos, originPos, here, hasPosition, station, activeLevel, viewMode, explode, mode };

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
    for (const el of document.querySelectorAll<HTMLElement>('[data-obstacle]')) {
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1 || r.right <= frame.left || r.left >= frame.right) continue;
      taken.push({ x0: r.left - frame.left - 4, y0: r.top - frame.top - 4, x1: r.right - frame.left + 4, y1: r.bottom - frame.top + 4 });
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

    // 2 · The selected / destination pin: always shown. Its name is placed after the callouts.
    const pin = s.pinPos;
    const pinAt = place(pinRef.current, pin?.x ?? 0, pin?.y ?? 0, pin ? zOf(pin.levelId) : 0, is3d ? 2.4 : 0.2, !!pin && (is3d || pin.levelId === s.activeLevel)) ? { x: out.x, y: out.y } : null;
    if (pinAt) taken.push({ x0: pinAt.x - 19, y0: pinAt.y - 46, x1: pinAt.x + 19, y1: pinAt.y + 2 });

    // 3 · You are here — only while there is a position to show.
    const u = s.here;
    // In plan view the dot belongs to one floor; in 3D it shows on any floor that is drawn.
    const puckShown = !!u && s.hasPosition && (is3d ? u.z <= activeZ + 0.1 || engine.getExplode() > 1.12 : u.levelId === s.activeLevel);
    if (place(puckRef.current, u?.x ?? 0, u?.y ?? 0, u?.z ?? 0, is3d ? 1.2 : 0.2, puckShown)) {
      taken.push(around(out.x, out.y, 12));
      // The heading cone looks north on the ground, so it turns with the map.
      if (coneRef.current) coneRef.current.style.transform = `rotate(${(-engine.getAzimuth()).toFixed(3)}rad)`;
    }
    const o = s.originPos;
    if (place(originRef.current, o?.x ?? 0, o?.y ?? 0, o ? zOf(o.levelId) : 0, is3d ? 1.2 : 0.2, !!o && (is3d || o.levelId === s.activeLevel))) taken.push(around(out.x, out.y, 14));

    // 4 · Marks on the route: the connector you take, with its "go on / go back" callout.
    for (const hop of s.hops) {
      const el = hopEls.current.get(hop.key) ?? null;
      const show = is3d ? hop.dir !== 'back' : hop.levelId === s.activeLevel;
      if (!place(el, hop.x, hop.y, is3d ? hop.z : zOf(hop.levelId), is3d ? 2.2 : 0.2, show) || !el) continue;
      taken.push(around(out.x, out.y, hop.goLevel ? 18 : 13));
      if (!hop.goLevel || is3d) continue;
      const bw = (el.lastElementChild as HTMLElement | null)?.offsetWidth || 72;
      const right: Box = { x0: out.x + 20, y0: out.y - 16, x1: out.x + 30 + bw, y1: out.y + 16 };
      const left: Box = { x0: out.x - 30 - bw, y0: out.y - 16, x1: out.x - 20, y1: out.y + 16 };
      const prefer = hop.dir === 'back' ? left : right;
      const other = hop.dir === 'back' ? right : left;
      const useOther = (!inside(prefer) || hits(prefer, taken)) && inside(other) && !hits(other, taken);
      const side = (hop.dir === 'back') !== useOther ? 'left' : 'right';
      if (el.dataset.side !== side) el.dataset.side = side;
      taken.push(side === 'left' ? left : right);
    }

    // The pin's name takes whichever side is still free.
    const pinLabel = pinLabelRef.current;
    if (pinAt && pinLabel) {
      const { x: px, y: py } = pinAt;
      const lw = pinLabel.offsetWidth || 96;
      const right: Box = { x0: px + 20, y0: py - 34, x1: px + 22 + lw, y1: py - 14 };
      const left: Box = { x0: px - 22 - lw, y0: py - 34, x1: px - 20, y1: py - 14 };
      const below: Box = { x0: px - lw / 2, y0: py + 4, x1: px + lw / 2, y1: py + 22 };
      const fits = (b: Box) => inside(b) && !hits(b, taken);
      const side = fits(right) ? 'right' : fits(left) ? 'left' : fits(below) ? 'below' : inside(right) ? 'right' : inside(left) ? 'left' : 'below';
      if (pinLabel.dataset.side !== side) pinLabel.dataset.side = side;
      taken.push(side === 'right' ? right : side === 'left' ? left : below);
    }

    // 5 · Floating floor labels: 3D only, once the stack is spread and not zoomed tight.
    const showSlabs = is3d && engine.getExplode() > 1.15 && engine.getSpan() > 42;
    const orderedSlabs = [...s.floorsDesc].sort((a, b) => (a.levelId === s.activeLevel ? -1 : b.levelId === s.activeLevel ? 1 : b.zM - a.zM));
    for (const f of orderedSlabs) {
      const el = slabEls.current.get(f.levelId);
      if (!el) continue;
      if (!showSlabs || !engine.isLevelShown(f.levelId)) {
        if (el.dataset.hidden !== 'true') el.dataset.hidden = 'true';
        continue;
      }
      const anchor = engine.getFloorAnchor(f.levelId) ?? [-60, -24];
      engine.project(anchor[0], anchor[1], f.zM, 0.4, out);
      const pw = el.offsetWidth || 48;
      const x = Math.max(EDGE, Math.min(w - pw - EDGE, out.x - pw * 0.55));
      const y = out.y;
      const box: Box = { x0: x, y0: y - 14, x1: x + pw, y1: y + 14 };
      const inView = out.visible && inside(box) && !hits(box, taken);
      el.style.transform = `translate3d(${x.toFixed(1)}px, ${(y - 12).toFixed(1)}px, 0)`;
      if (el.dataset.hidden !== String(!inView)) el.dataset.hidden = String(!inView);
      if (inView) taken.push(box);
    }

    const setTier = (el: HTMLElement, tier: Tier, side?: 'left' | 'right') => {
      if (el.dataset.tier !== tier) el.dataset.tier = tier;
      if (side && el.dataset.side !== side) el.dataset.side = side;
    };

    // 6 · Places, most important first. Every place claims its pin (or at least a dot)
    // before any name is written, so a long name never hides the place next to it.
    const withIcon: { el: HTMLElement; id: string; x: number; y: number }[] = [];
    for (const p of s.markers) {
      const el = markerEls.current.get(p.id);
      if (!el) continue;
      const z = zOf(p.levelId);
      engine.project(p.x, p.y, z, is3d ? (p.unitId ? 3.4 : 1.4) : 0.2, out);
      el.style.transform = `translate3d(${out.x.toFixed(1)}px, ${out.y.toFixed(1)}px, 0)`;
      if (!out.visible || (is3d && engine.occluded(p.x, p.y, z))) {
        setTier(el, 'hidden');
        continue;
      }
      const kind = el.dataset.kind;
      if (kind === 'platform' || kind === 'exit') {
        // Badges and exit tags are their own label: they show whole or not at all.
        const bw = (el.offsetWidth || 28) / 2 + 1;
        const box: Box = { x0: out.x - bw, y0: out.y - 11, x1: out.x + bw, y1: out.y + 11 };
        if (inside(box) && !hits(box, taken)) {
          taken.push(box);
          setTier(el, 'icon');
        } else setTier(el, 'hidden');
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
      const right: Box = { x0: m.x + ICON_R, y0: m.y - 9, x1: m.x + ICON_R + 3 + lw, y1: m.y + 9 };
      const left: Box = { x0: m.x - ICON_R - 3 - lw, y0: m.y - 9, x1: m.x - ICON_R, y1: m.y + 9 };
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
    window.addEventListener('stanavi:layout', kick);
    document.addEventListener('transitionend', kick);
    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener('resize', kick);
      window.removeEventListener('stanavi:layout', kick);
      document.removeEventListener('transitionend', kick);
    };
  }, [update]);

  const blockedSet = useMemo(() => new Set(blocked), [blocked]);

  const onMarkerClick = (p: Poi) => {
    const pickTarget = useApp.getState().mapPick;
    selectPoi(p.id);
    if (pickTarget) useApp.getState().showToast(STR[pickTarget === 'from' ? 'originSet' : 'destSet'][locale]);
  };

  return (
    <div ref={hostRef} className="markers" data-3d={viewMode === '3d'}>
      {floorsDesc.map((f) => (
        <button
          key={`slab-${f.levelId}`}
          ref={(el) => {
            if (el) slabEls.current.set(f.levelId, el);
            else slabEls.current.delete(f.levelId);
          }}
          type="button"
          className="slab num"
          data-on={f.levelId === activeLevel}
          data-hidden="true"
          aria-label={t(f.name)}
          aria-pressed={f.levelId === activeLevel}
          onClick={() => setActiveLevel(f.levelId)}
        >
          {f.shortName}
        </button>
      ))}

      {markers.map((p) => {
        const out = p.connectorId ? blockedSet.has(p.connectorId) : false;
        const label = `${p.name[locale]}${out ? ` — ${t('outOfService')}` : ''}`;
        const ref = (el: HTMLButtonElement | null) => {
          if (el) markerEls.current.set(p.id, el);
          else markerEls.current.delete(p.id);
        };
        if (p.category === 'platform' && !searched) {
          const line = station.lines.find((l) => l.id === p.lineId);
          return (
            <button key={p.id} ref={ref} type="button" className="mk mk--platform" data-kind="platform" data-tier="hidden" aria-label={label} title={label} onClick={() => onMarkerClick(p)}>
              <span className="mk__bar" style={{ background: line?.color ?? 'var(--icon-map-border)' }} />
              <span className="num">{trackNumber(p)}</span>
            </button>
          );
        }
        if (p.category === 'exit' && !searched) {
          return (
            <button key={p.id} ref={ref} type="button" className="mk mk--exit" data-kind="exit" data-tier="hidden" aria-label={label} onClick={() => onMarkerClick(p)}>
              {capLabel(markerLabel(p, locale), 8)}
            </button>
          );
        }
        const color = out ? 'var(--icon-secondary)' : searched ? 'var(--icon-map-secondary)' : SPOT_COLOR[spotClass(p)].fg;
        return (
          <button
            key={p.id}
            ref={ref}
            type="button"
            className="mk"
            data-kind={searched ? 'searched' : 'spot'}
            data-tier="hidden"
            data-side="right"
            style={{ '--mk': color } as CSSProperties}
            aria-label={label}
            onClick={() => onMarkerClick(p)}
          >
            <span className="mk__dot" aria-hidden="true" />
            {searched ? (
              <span className="mk__searched" aria-hidden="true">
                <svg width="24" height="29" viewBox="0 0 24 29">
                  <path fill="var(--mk)" stroke="#fff" strokeWidth="1.5" d="M12 .75C5.8.75.75 5.7.75 11.9c0 7.3 8.9 14.9 10.4 16.1a1.3 1.3 0 0 0 1.7 0c1.5-1.2 10.4-8.8 10.4-16.1C23.25 5.7 18.2.75 12 .75z" />
                </svg>
                <Icon name={spotIcon(p)} size={14} />
              </span>
            ) : (
              <span className="mk__pin" aria-hidden="true">
                <Icon name={spotIcon(p)} size={16} />
              </span>
            )}
            <span className="mk__label">{capLabel(markerLabel(p, locale))}</span>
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
          className="hop"
          data-hidden="true"
          data-side={hop.dir === 'back' ? 'left' : 'right'}
          data-minor={!hop.goLevel}
        >
          <span className="hop__circle" aria-hidden="true">
            <Icon name={hop.icon} size={hop.goLevel ? 20 : 16} />
          </span>
          {hop.goLevel && (
            <button type="button" className="hop__bubble" onClick={() => setActiveLevel(hop.goLevel!)} aria-label={`${t(hop.dir === 'back' ? 'goBack' : 'goOn')} — ${floorShort(station, hop.goLevel)}`}>
              <span className="hop__tail">
                <BubbleTail side={hop.dir === 'back' ? 'right' : 'left'} />
              </span>
              {hop.dir === 'back' && <Icon name="arrow_back" size={16} />}
              <span>{t(hop.dir === 'back' ? 'goBack' : 'goOn')}</span>
              {hop.dir !== 'back' && <Icon name="arrow_forward" size={16} />}
            </button>
          )}
        </div>
      ))}

      <div ref={originRef} className="origin" data-hidden="true" />

      <div ref={puckRef} className="puck" data-hidden="true" role="img" aria-label={t('youAreHere')}>
        <div ref={coneRef} className="puck__cone" />
        <div className="puck__dot" />
      </div>

      <div ref={pinRef} className="pin" data-hidden="true">
        {pinPos && (
          <>
            <svg key={pinPos.id} className="pin__body" width="36" height="44" viewBox="0 0 36 44" aria-hidden="true">
              <path fill="var(--icon-map-secondary)" stroke="#fff" strokeWidth="2" d="M18 1C8.6 1 1 8.6 1 18c0 11 13.2 22.6 15.4 24.4a2.5 2.5 0 0 0 3.2 0C21.8 40.6 35 29 35 18 35 8.6 27.4 1 18 1z" />
              {!pinPos.icon && <circle cx="18" cy="18" r="7" fill="#fff" />}
            </svg>
            {pinPos.icon && (
              <span className="pin__icon" aria-hidden="true">
                <Icon name={pinPos.icon} size={22} />
              </span>
            )}
            <span ref={pinLabelRef} className="pin__label" data-side="right">
              {pinPos.label}
              {pinPos.levelId !== activeLevel && viewMode === '3d' && <span className="num"> {floorShort(station, pinPos.levelId)}</span>}
            </span>
          </>
        )}
      </div>
    </div>
  );
}
