import { Star } from 'lucide-react';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import { toast } from 'sonner';
import { capLabel, markerLabel } from '../../domain/labels.ts';
import type { Floor, Lang, Poi } from '../../domain/types.ts';
import { PoiTile, poiTileStyle } from '../../icons/index.tsx';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { pickL10n, useT } from '../../i18n/index.ts';
import { STR } from '../../i18n/strings.ts';
import { floorShort, mapPinName, useCategoryResults, useHasPosition, useSavedSpots } from '../../state/derived.ts';
import { MARKER_SAVED_SPOT_BASE, MARKER_TRANSITION_BACK_ID, MARKER_TRANSITION_NEXT_ID } from '../../state/mySpots.ts';
import { useApp } from '../../state/store.ts';
import {
  DEGRADE,
  knzRuntime,
  LABEL_DEGRADE_MASK,
  LABEL_DEGRADE_SHIFT,
  LABEL_FLOOR_TAG,
  LABEL_LEAVING,
  LABEL_MARKER,
  LABEL_ROUTE_FLOOR,
  LABEL_SELECTED,
  LABEL_SIDE_MASK,
  LABEL_SIDE_SHIFT,
  LABEL_TIER_MASK,
  MARKER,
  SIDE,
  type FrameSnapshot,
} from '../../wasm/runtime.ts';
import { buildingLabelText, labelLogo, renderBuildingLabelBitmap, type LabelLogoReply } from './buildingLabels.ts';
import { dotColor, LabelBitmapCache, renderHaloLabelBitmap } from './labelCache.ts';
import { POS_FLOOR_SHOWN, POS_HAS_HEADING, POS_ON_SCREEN, POS_PRESENT, POS_STALE } from '../../wasm/types.ts';

/** Short architectural floor title for the floating 3D slab labels. */
function slabSubtitle(f: Floor, lang: Lang): string {
  const raw = pickL10n(f.name, lang);
  if (raw === f.shortName) return '';
  if (lang === 'ja') {
    const parts = raw.split(/\s+/);
    return parts.length > 1 ? parts.slice(1).join(' ') : raw;
  }
  const parts = raw.split('·');
  return (parts.length > 1 ? parts.slice(1).join('·') : raw).trim();
}

/**
 * DOM markers, floating floor tags, selected pin, and traveller puck over the Rust wasm canvas.
 *
 * All 3D projection, slab occlusion, obstacle avoidance, and priority decluttering run in Rust
 * (`KnzMap`); `FrameReader` hands this layer the exact 20-byte `KnzLabelAnchor` records and
 * `KnzPositionAnchor` each frame. Only currently visible markers are mounted in the DOM, and
 * every frame writes transforms directly without React re-renders while the visible set is steady.
 */
export function MarkersLayer() {
  const { t, locale, lang } = useT();
  const station = useApp((s) => s.station);
  const mode = useApp((s) => s.mode);
  const viewMode = useApp((s) => s.viewMode);
  const activeLevel = useApp((s) => s.activeLevel);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const selectedMapPoint = useApp((s) => s.selectedMapPoint);
  const routeTo = useApp((s) => s.routeTo);
  const mapPick = useApp((s) => s.mapPick);
  const toMapPin = useApp((s) => s.toMapPin);
  const blocked = useApp((s) => s.blocked);
  const relocatedSeq = useApp((s) => s.relocatedSeq);
  const previewFloors = useApp((s) => s.previewFloors);
  const previewLeg = useApp((s) => s.previewLeg);
  const hasPosition = useHasPosition();
  const { selectPoi, openSavedSpot, setActiveLevel, peekFloor, setPreviewLeg } = useApp.getState();
  const results = useCategoryResults();
  const savedSpots = useSavedSpots();

  const routing = (mode === 'route' || mode === 'nav') && !mapPick;

  const poiById = useMemo(() => new Map(station.pois.map((p) => [p.id, p])), [station]);

  const pinPoi = useMemo(() => {
    if (routing) {
      if (!routeTo || routeTo === 'here' || routeTo === 'map') return null;
      return poiById.get(routeTo) ?? null;
    }
    if (mode === 'detail' && selectedPoiId) return poiById.get(selectedPoiId) ?? null;
    return null;
  }, [routing, routeTo, mode, selectedPoiId, poiById]);

  const pinPos = useMemo(() => {
    if (pinPoi) return { id: pinPoi.id, levelId: pinPoi.levelId, label: markerLabel(pinPoi, lang) };
    if (routing && routeTo === 'map' && toMapPin) {
      return { id: 'map-dest', levelId: toMapPin.levelId, label: pickL10n(mapPinName(station, toMapPin.levelId, toMapPin.name), lang) };
    }
    if (mode === 'detail' && selectedMapPoint) {
      return {
        id: 'map-selected',
        levelId: selectedMapPoint.levelId,
        label: pickL10n(mapPinName(station, selectedMapPoint.levelId, selectedMapPoint.name), lang),
      };
    }
    return null;
  }, [pinPoi, routing, routeTo, toMapPin, mode, selectedMapPoint, station, lang]);

  const returnMode = useApp((s) => s.returnMode);
  const categoryIds = useMemo(
    () => (mode === 'category' || (mode === 'detail' && returnMode === 'category') ? new Set(results.map((p) => p.id)) : null),
    [mode, returnMode, results],
  );

  const floorsDesc = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM || b.ordinal - a.ordinal), [station]);

  const [visiblePoiIds, setVisiblePoiIds] = useState<string[]>([]);
  const visibleKeyRef = useRef('');
  const lastSnapRef = useRef<FrameSnapshot | null>(null);

  const markerEls = useRef(new Map<string, HTMLButtonElement>());
  const starEls = useRef(new Map<string, HTMLButtonElement>());
  const slabEls = useRef(new Map<string, HTMLButtonElement>());
  const slabWidthsRef = useRef(new Map<string, number>());
  const hostWidthRef = useRef(typeof window !== 'undefined' ? window.innerWidth : 390);
  const hostHeightRef = useRef(typeof window !== 'undefined' ? window.innerHeight : 844);
  const labelCanvasRef = useRef<HTMLCanvasElement>(null);
  const labelCacheRef = useRef<LabelBitmapCache | null>(null);
  const pendingBitmapsRef = useRef(new Set<string>());
  const pinRef = useRef<HTMLDivElement>(null);
  const pinLabelRef = useRef<HTMLSpanElement>(null);
  const nextBubbleRef = useRef<HTMLButtonElement>(null);
  const backBubbleRef = useRef<HTMLButtonElement>(null);
  const puckRef = useRef<HTMLDivElement>(null);
  const haloRef = useRef<HTMLDivElement>(null);
  const coneRef = useRef<HTMLDivElement>(null);
  const hostRef = useRef<HTMLDivElement>(null);
  const [relocating, setRelocating] = useState(false);

  useEffect(() => {
    if (relocatedSeq === 0) return;
    setRelocating(true);
    const timer = window.setTimeout(() => setRelocating(false), 380);
    return () => window.clearTimeout(timer);
  }, [relocatedSeq]);

  const stateRef = useRef({
    station,
    poiById,
    savedSpots,
    mode,
    viewMode,
    activeLevel,
    routing,
    pinPos,
    categoryIds,
    hasPosition,
    locale,
    lang,
  });
  stateRef.current = {
    station,
    poiById,
    savedSpots,
    mode,
    viewMode,
    activeLevel,
    routing,
    pinPos,
    categoryIds,
    hasPosition,
    locale,
    lang,
  };

  useEffect(() => {
    const cache = new LabelBitmapCache();
    labelCacheRef.current = cache;
    const pending = pendingBitmapsRef.current;
    return () => {
      pending.clear();
      cache.clear();
      labelCacheRef.current = null;
    };
  }, []);

  const applyFrame = useCallback((snap: FrameSnapshot) => {
    lastSnapRef.current = snap;
    const host = hostRef.current;
    if (!host) return;
    const s = stateRef.current;
    const w = hostWidthRef.current || 390;
    const h = hostHeightRef.current || 844;
    const narrow = w < 768;
    const dpr = typeof window !== 'undefined' ? Math.max(1, Math.min(window.devicePixelRatio || 1, 3)) : 1;
    const dark =
      typeof document !== 'undefined' &&
      (document.documentElement.dataset.theme === 'dark' ||
        (document.documentElement.dataset.theme !== 'light' &&
          typeof window !== 'undefined' &&
          Boolean(window.matchMedia?.('(prefers-color-scheme: dark)').matches)));

    const cache = labelCacheRef.current;
    if (cache) {
      cache.invalidateIfNeeded(snap.frameOut.packageGeneration, dark ? 'dark' : 'light', s.locale, Math.round(dpr * 100));
    }
    const labelCanvas = labelCanvasRef.current;
    let labelCtx: CanvasRenderingContext2D | null = null;
    if (labelCanvas) {
      const targetW = Math.max(1, Math.round(w * dpr));
      const targetH = Math.max(1, Math.round(h * dpr));
      if (labelCanvas.width !== targetW || labelCanvas.height !== targetH) {
        labelCanvas.width = targetW;
        labelCanvas.height = targetH;
      }
      labelCtx = labelCanvas.getContext('2d');
      if (labelCtx) {
        labelCtx.setTransform(dpr, 0, 0, dpr, 0, 0);
        labelCtx.clearRect(0, 0, w, h);
      }
    }

    const nextVisibleIds: string[] = [];
    const shownMarkers = new Set<string>();
    const shownStars = new Set<string>();
    const shownSlabs = new Set<string>();
    let pinPlaced = false;
    let nextBubblePlaced = false;
    let backBubblePlaced = false;

    const showSlabs = s.viewMode === '3d' && s.mode !== 'search' && !(narrow && (s.mode === 'route' || s.mode === 'nav'));

    for (let i = 0; i < snap.labelCount; i++) {
      const rec = snap.labels[i];
      const stickyTier = rec.tier & LABEL_TIER_MASK;
      if ((rec.flags & LABEL_MARKER) !== 0) {
        if (stickyTier === MARKER.DESIGNATED_POINT) {
          const isDestPin = s.pinPos && s.pinPos.id === 'map-dest' && rec.labelId === 2;
          const isSelectedPin = s.pinPos && s.pinPos.id === 'map-selected' && rec.labelId === 3;
          if (isDestPin || isSelectedPin) {
            const pinEl = pinRef.current;
            if (pinEl) {
              pinEl.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
              if (pinEl.dataset.hidden !== 'false') pinEl.dataset.hidden = 'false';
              const lbl = pinLabelRef.current;
              if (lbl) {
                const side = rec.x > w - 140 ? 'left' : 'right';
                if (lbl.dataset.side !== side) lbl.dataset.side = side;
              }
              pinPlaced = true;
            }
          }
          continue;
        }
        if (stickyTier === MARKER.SAVED_SPOT) {
          const idx = rec.labelId - MARKER_SAVED_SPOT_BASE;
          const resolved = idx >= 0 && idx < s.savedSpots.length ? s.savedSpots[idx] : undefined;
          if (resolved) {
            const el = starEls.current.get(resolved.spot.id);
            if (el) {
              el.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
              if (el.dataset.hidden !== 'false') el.dataset.hidden = 'false';
              shownStars.add(resolved.spot.id);
            }
          }
          continue;
        }
        if (stickyTier === MARKER.TRANSITION_NEXT && rec.labelId === MARKER_TRANSITION_NEXT_ID) {
          const el = nextBubbleRef.current;
          if (el) {
            el.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
            if (el.dataset.hidden !== 'false') el.dataset.hidden = 'false';
            nextBubblePlaced = true;
          }
          continue;
        }
        if (stickyTier === MARKER.TRANSITION_BACK && rec.labelId === MARKER_TRANSITION_BACK_ID) {
          const el = backBubbleRef.current;
          if (el) {
            el.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
            if (el.dataset.hidden !== 'false') el.dataset.hidden = 'false';
            backBubblePlaced = true;
          }
          continue;
        }
        if (stickyTier !== MARKER.RESULT_PIN) continue;
        // ResultPin carries the POI's catalog index in `labelId`.
        const entry = snap.catalog[rec.labelId];
        if (!entry || entry.kind !== 'poi' || !entry.poi_id) continue;
        const poiId = entry.poi_id;
        if (s.pinPos && s.pinPos.id === poiId) {
          const pinEl = pinRef.current;
          if (pinEl) {
            pinEl.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
            if (pinEl.dataset.hidden !== 'false') pinEl.dataset.hidden = 'false';
            const lbl = pinLabelRef.current;
            if (lbl) {
              const side = rec.x > w - 140 ? 'left' : 'right';
              if (lbl.dataset.side !== side) lbl.dataset.side = side;
            }
            pinPlaced = true;
          }
          continue;
        }
        if (s.routing || !s.poiById.has(poiId)) continue;
        nextVisibleIds.push(poiId);
        const el = markerEls.current.get(poiId);
        if (el) {
          el.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
          const tier = (rec.flags & LABEL_SELECTED) || !narrow ? 'label' : 'icon';
          const side = rec.x > w - 130 ? 'left' : 'right';
          if (el.dataset.tier !== tier) el.dataset.tier = tier;
          if (el.dataset.side !== side) el.dataset.side = side;
          if (el.dataset.cached) delete el.dataset.cached;
          if (el.dataset.leaving) delete el.dataset.leaving;
          shownMarkers.add(poiId);
        }
        continue;
      }
      const entry = snap.catalog[rec.labelId];
      if (!entry) continue;

      // A building's name: background context, centred on its point (Rust placed it so).
      if (entry.kind === 'building') {
        if (!cache || !labelCtx) continue;
        const cacheKey = `building:${s.lang}:${rec.labelId}`;
        const cached = cache.getEntry(cacheKey);
        if (cached) {
          labelCtx.drawImage(cached.bitmap, rec.x - cached.widthPt * 0.5, rec.y - cached.heightPt * 0.5, cached.widthPt, cached.heightPt);
          continue;
        }
        const text = buildingLabelText(entry, s.lang);
        if (!text || pendingBitmapsRef.current.has(cacheKey)) continue;
        pendingBitmapsRef.current.add(cacheKey);
        const gen = snap.frameOut.packageGeneration;
        const themeKey = dark ? 'dark' : 'light';
        const loc = s.locale;
        const dprKey = Math.round(dpr * 100);
        let shouldWake = false;
        void labelLogo(gen, entry, (labelId) => knzRuntime.mapCall<LabelLogoReply>('map.label_logo', { label_id: labelId }))
          .then((logo) => renderBuildingLabelBitmap({ text, logo, station: entry.building_kind === 'station', dpr, dark }))
          .then((rendered) => {
            if (!rendered) return;
            const activeCache = labelCacheRef.current;
            if (!activeCache || !activeCache.matchesContext(gen, themeKey, loc, dprKey)) {
              rendered.bitmap.close();
              shouldWake = true;
              return;
            }
            activeCache.set(cacheKey, rendered.bitmap, rendered.bytes, rendered.widthPt, rendered.heightPt);
            shouldWake = true;
          })
          .catch(() => {})
          .finally(() => {
            pendingBitmapsRef.current.delete(cacheKey);
            if (shouldWake) knzRuntime.wake();
          });
        continue;
      }

      if (rec.flags & LABEL_FLOOR_TAG) {
        if (!showSlabs) continue;
        const rawLevel = entry.level_id ?? snap.levelIdsByFloor[entry.floor];
        const levelId = rawLevel ? (s.station.levelAlias[rawLevel] ?? rawLevel) : '';
        const el = slabEls.current.get(levelId);
        if (!el) continue;
        const slabW = slabWidthsRef.current.get(levelId) ?? 64;
        el.style.transform = `translate3d(${(rec.x - slabW * 0.5).toFixed(1)}px, ${(rec.y - 13).toFixed(1)}px, 0)`;
        if (el.dataset.hidden !== 'false') el.dataset.hidden = 'false';
        if (rec.flags & LABEL_ROUTE_FLOOR) {
          if (el.dataset.routefloor !== 'true') el.dataset.routefloor = 'true';
        } else if (el.dataset.routefloor) {
          delete el.dataset.routefloor;
        }
        shownSlabs.add(levelId);
        continue;
      }

      if (entry.kind !== 'poi' || !entry.poi_id) continue;
      const poiId = entry.poi_id;

      // Selected / destination pin
      if (s.pinPos && s.pinPos.id === poiId) {
        const pinEl = pinRef.current;
        if (pinEl) {
          pinEl.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
          if (pinEl.dataset.hidden !== 'false') pinEl.dataset.hidden = 'false';
          const lbl = pinLabelRef.current;
          if (lbl) {
            const side = rec.x > w - 140 ? 'left' : 'right';
            if (lbl.dataset.side !== side) lbl.dataset.side = side;
          }
          pinPlaced = true;
        }
        continue;
      }

      if (s.routing) continue;
      if (s.categoryIds && !s.categoryIds.has(poiId)) continue;
      const poi = s.poiById.get(poiId);
      if (!poi) continue;

      nextVisibleIds.push(poiId);
      const el = markerEls.current.get(poiId);
      if (el) {
        el.style.transform = `translate3d(${rec.x.toFixed(1)}px, ${rec.y.toFixed(1)}px, 0)`;
        const selected = (rec.flags & LABEL_SELECTED) !== 0;
        const leaving = (rec.flags & LABEL_LEAVING) !== 0;
        const degrade = (rec.flags & LABEL_DEGRADE_MASK) >> LABEL_DEGRADE_SHIFT;
        const tier = selected
          ? 'label'
          : degrade >= DEGRADE.DOT
            ? 'dot'
            : degrade === DEGRADE.ICON
              ? 'icon'
              : degrade === DEGRADE.NAME
                ? 'name'
                : stickyTier <= 1 || !narrow
                  ? 'label'
                  : 'icon';

        const stickySide = (rec.tier & LABEL_SIDE_MASK) >> LABEL_SIDE_SHIFT;
        const side =
          stickySide === SIDE.LEFT
            ? 'left'
            : stickySide === SIDE.TOP
              ? 'top'
              : stickySide === SIDE.BOTTOM
                ? 'bottom'
                : rec.x > w - 130
                  ? 'left'
                  : 'right';

        if (el.dataset.tier !== tier) el.dataset.tier = tier;
        if (el.dataset.side !== side) el.dataset.side = side;
        if (leaving) {
          if (el.dataset.leaving !== 'true') el.dataset.leaving = 'true';
        } else if (el.dataset.leaving) {
          delete el.dataset.leaving;
        }

        if (tier === 'dot') {
          const color = dotColor(entry.category ?? undefined);
          if (el.style.getPropertyValue('--sn-dot') !== color) el.style.setProperty('--sn-dot', color);
        }

        // Blit haloed text from the <= 4 MiB LabelBitmapCache onto the non-interactive canvas overlay.
        let drewCached = false;
        if ((tier === 'label' || tier === 'name') && cache && labelCtx) {
          const labelText = capLabel(markerLabel(poi, s.lang));
          const cacheKey = `${rec.labelId}:${degrade}:${selected ? 1 : 0}:${stickyTier}`;
          const cached = cache.getEntry(cacheKey);
          if (cached) {
            const dx =
              side === 'left'
                ? -(tier === 'label' ? 19 : 6) - cached.widthPt
                : side === 'top' || side === 'bottom'
                  ? -cached.widthPt * 0.5
                  : tier === 'label'
                    ? 15
                    : 2;
            const dy =
              side === 'top'
                ? -(tier === 'label' ? 17 : 10) - cached.heightPt
                : side === 'bottom'
                  ? tier === 'label'
                    ? 15
                    : 8
                  : -cached.heightPt * 0.5;
            labelCtx.save();
            labelCtx.globalAlpha = leaving ? 0.45 : 1;
            labelCtx.drawImage(cached.bitmap, rec.x + dx, rec.y + dy, cached.widthPt, cached.heightPt);
            labelCtx.restore();
            drewCached = true;
          } else if (labelText && !pendingBitmapsRef.current.has(cacheKey)) {
            pendingBitmapsRef.current.add(cacheKey);
            const gen = snap.frameOut.packageGeneration;
            const themeKey = dark ? 'dark' : 'light';
            const loc = s.locale;
            const dprKey = Math.round(dpr * 100);
            void renderHaloLabelBitmap({ text: labelText, dpr, selected, tier: stickyTier, dark }).then((rendered) => {
              pendingBitmapsRef.current.delete(cacheKey);
              if (!rendered) return;
              const activeCache = labelCacheRef.current;
              if (!activeCache || !activeCache.matchesContext(gen, themeKey, loc, dprKey)) {
                rendered.bitmap.close();
                return;
              }
              activeCache.set(cacheKey, rendered.bitmap, rendered.bytes, rendered.widthPt, rendered.heightPt);
              knzRuntime.wake();
            });
          }
        }
        if (drewCached) {
          if (el.dataset.cached !== 'true') el.dataset.cached = 'true';
        } else if (el.dataset.cached) {
          delete el.dataset.cached;
        }
        shownMarkers.add(poiId);
      }
    }

    const nextKey = nextVisibleIds.join('\0');
    if (nextKey !== visibleKeyRef.current) {
      visibleKeyRef.current = nextKey;
      setVisiblePoiIds(nextVisibleIds);
    }

    for (const [id, el] of markerEls.current) {
      if (!shownMarkers.has(id) && el.dataset.tier !== 'hidden') {
        el.dataset.tier = 'hidden';
      }
    }
    for (const [id, el] of starEls.current) {
      if (!shownStars.has(id) && el.dataset.hidden !== 'true') {
        el.dataset.hidden = 'true';
      }
    }
    for (const [lvl, el] of slabEls.current) {
      if (!shownSlabs.has(lvl) && el.dataset.hidden !== 'true') {
        el.dataset.hidden = 'true';
      }
    }
    if (pinRef.current && !pinPlaced && pinRef.current.dataset.hidden !== 'true') {
      pinRef.current.dataset.hidden = 'true';
    }
    if (nextBubbleRef.current && !nextBubblePlaced && nextBubbleRef.current.dataset.hidden !== 'true') {
      nextBubbleRef.current.dataset.hidden = 'true';
    }
    if (backBubbleRef.current && !backBubblePlaced && backBubbleRef.current.dataset.hidden !== 'true') {
      backBubbleRef.current.dataset.hidden = 'true';
    }

    // Traveller position puck from `KnzFrameOut.position`.
    const puck = puckRef.current;
    if (puck) {
      const pos = snap.frameOut.position;
      const present = Boolean(pos.flags & POS_PRESENT);
      const onScreen = Boolean(pos.flags & POS_ON_SCREEN);
      const floorShown = Boolean(pos.flags & POS_FLOOR_SHOWN);
      const stale = Boolean(pos.flags & POS_STALE);
      const showPuck = present && onScreen && (s.hasPosition || s.mode === 'nav') && (s.viewMode === '3d' || floorShown);
      if (showPuck) {
        puck.style.transform = `translate3d(${pos.x.toFixed(1)}px, ${pos.y.toFixed(1)}px, 0)`;
        puck.style.opacity = floorShown ? '' : '0.45';
        if (puck.dataset.hidden !== 'false') puck.dataset.hidden = 'false';
        const staleAttr = stale ? 'true' : 'false';
        if (puck.dataset.stale !== staleAttr) puck.dataset.stale = staleAttr;
        const puckAria = stale ? STR.youAreHereStale[s.lang] : STR.youAreHere[s.lang];
        if (puck.getAttribute('aria-label') !== puckAria) puck.setAttribute('aria-label', puckAria);
        const cone = coneRef.current;
        if (cone) {
          const hasHeading = !stale && s.mode === 'nav' && Boolean(pos.flags & POS_HAS_HEADING);
          if (hasHeading) {
            cone.style.transform = `rotate(${pos.heading.toFixed(3)}rad)`;
          }
          if (cone.dataset.on !== String(hasHeading)) cone.dataset.on = String(hasHeading);
        }
        const halo = haloRef.current;
        if (halo) {
          const r = Math.min(pos.accuracyRadius, Math.max(w, h));
          if (r > 14) {
            const d = (r * 2).toFixed(1);
            halo.style.width = `${d}px`;
            halo.style.height = `${d}px`;
            if (halo.dataset.on !== 'true') halo.dataset.on = 'true';
          } else if (halo.dataset.on !== 'false') {
            halo.dataset.on = 'false';
          }
        }
      } else if (puck.dataset.hidden !== 'true') {
        puck.dataset.hidden = 'true';
      }
    }
  }, []);

  useEffect(() => knzRuntime.subscribeFrame(applyFrame), [applyFrame]);

  // Cache host width and floating floor-tag widths via ResizeObserver so
  // `applyFrame` performs zero synchronous DOM layout reads per frame.
  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const elToLevel = new Map<Element, string>();
    const measureInitial = () => {
      if (host.clientWidth > 0) hostWidthRef.current = host.clientWidth;
      if (host.clientHeight > 0) hostHeightRef.current = host.clientHeight;
      for (const [levelId, el] of slabEls.current) {
        elToLevel.set(el, levelId);
        if (el.offsetWidth > 0) slabWidthsRef.current.set(levelId, el.offsetWidth);
      }
    };
    measureInitial();
    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver((entries) => {
      let changed = false;
      for (const entry of entries) {
        const boxW = entry.borderBoxSize?.[0]?.inlineSize ?? entry.contentRect.width;
        const boxH = entry.borderBoxSize?.[0]?.blockSize ?? entry.contentRect.height;
        if (boxW <= 0) continue;
        if (entry.target === host) {
          if (hostWidthRef.current !== boxW || (boxH > 0 && hostHeightRef.current !== boxH)) {
            hostWidthRef.current = boxW;
            if (boxH > 0) hostHeightRef.current = boxH;
            changed = true;
          }
        } else {
          const levelId = elToLevel.get(entry.target);
          if (levelId && slabWidthsRef.current.get(levelId) !== boxW) {
            slabWidthsRef.current.set(levelId, boxW);
            changed = true;
          }
        }
      }
      if (changed && lastSnapRef.current) applyFrame(lastSnapRef.current);
    });
    ro.observe(host);
    for (const el of slabEls.current.values()) ro.observe(el);
    return () => ro.disconnect();
  }, [floorsDesc, locale, applyFrame]);

  // Immediately position newly mounted marker buttons from the latest frame before paint.
  useLayoutEffect(() => {
    if (lastSnapRef.current) applyFrame(lastSnapRef.current);
  }, [visiblePoiIds, applyFrame]);

  // Re-apply latest frame whenever React filter/routing/mode state updates.
  useEffect(() => {
    if (lastSnapRef.current) applyFrame(lastSnapRef.current);
    knzRuntime.wake();
  }, [mode, viewMode, activeLevel, selectedPoiId, selectedMapPoint, savedSpots, routeTo, mapPick, categoryIds, hasPosition, locale, applyFrame]);

  const blockedSet = useMemo(() => new Set(blocked), [blocked]);

  const visiblePois = useMemo(
    () => visiblePoiIds.map((id) => poiById.get(id)).filter((p): p is Poi => Boolean(p)),
    [visiblePoiIds, poiById],
  );

  const onMarkerClick = (p: Poi) => {
    const pickTarget = useApp.getState().mapPick;
    selectPoi(p.id);
    if (pickTarget) {
      toast(STR[pickTarget === 'teleport' ? 'teleportedToast' : pickTarget === 'from' ? 'originSetToast' : 'destSetToast'][lang]);
    }
  };

  const activePreviewLeg = useMemo(() => {
    if (mode !== 'route' || previewFloors.length <= 1) return null;
    return (
      (previewLeg != null && previewLeg >= 0 && previewLeg < previewFloors.length
        ? previewFloors[previewLeg]
        : undefined) ??
      previewFloors.find((f) => (station.levelAlias[f.level_id] ?? f.level_id) === activeLevel) ??
      previewFloors[0]
    );
  }, [mode, previewFloors, previewLeg, activeLevel, station]);

  const jumpToPreviewLeg = (legIndex: number) => {
    const target = previewFloors[legIndex];
    if (!target) return;
    const canon = station.levelAlias[target.level_id] ?? target.level_id;
    setPreviewLeg(legIndex);
    setActiveLevel(canon);
    knzRuntime.showRouteFloor(legIndex);
  };

  const nextLegTarget = activePreviewLeg && activePreviewLeg.leg_index + 1 < previewFloors.length
    ? previewFloors[activePreviewLeg.leg_index + 1]
    : null;
  const backLegTarget = activePreviewLeg && activePreviewLeg.leg_index > 0
    ? previewFloors[activePreviewLeg.leg_index - 1]
    : null;

  return (
    <div ref={hostRef} className="sn-markers">
      <canvas ref={labelCanvasRef} className="sn-markers__canvas" aria-hidden="true" />
      {floorsDesc.map((f) => {
        const isActive = f.levelId === activeLevel;
        const subtitle = slabSubtitle(f, lang);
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
              if (mode === 'route' && previewFloors.length > 0) {
                const legIdx = previewFloors.findIndex((pf) => (station.levelAlias[pf.level_id] ?? pf.level_id) === f.levelId);
                if (legIdx >= 0) {
                  jumpToPreviewLeg(legIdx);
                  return;
                }
              }
              peekFloor(f.levelId);
            }}
          >
            <span className="sn-slab__badge sn-sign">{f.shortName}</span>
            {subtitle && <span className="sn-slab__name">{subtitle}</span>}
          </button>
        );
      })}

      {visiblePois.map((p) => {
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
            aria-label={`${pickL10n(p.name, lang)}${out ? ` — ${t('outOfService')}` : ''}`}
            onClick={() => onMarkerClick(p)}
          >
            <span className="sn-marker__dot" aria-hidden="true" />
            <span className="sn-marker__icon">
              {p.stanaviIcon && p.category !== 'platform' && !out ? (
                <StaNaviIcon iconId={p.stanaviIcon} category={p.category} size={28} />
              ) : (
                <PoiTile poi={p} line={line} blocked={out} surface="map" size={26} />
              )}
            </span>
            <span className="sn-marker__label">{capLabel(markerLabel(p, lang))}</span>
          </button>
        );
      })}

      {savedSpots.map((r) => (
        <button
          key={`star-${r.spot.id}`}
          ref={(el) => {
            if (el) starEls.current.set(r.spot.id, el);
            else starEls.current.delete(r.spot.id);
          }}
          type="button"
          className="sn-star-pin"
          data-hidden="true"
          aria-label={r.spot.name}
          onClick={() => {
            const pickTarget = useApp.getState().mapPick;
            const applied = openSavedSpot(r.spot.id);
            if (pickTarget && applied) {
              toast(STR[pickTarget === 'teleport' ? 'teleportedToast' : pickTarget === 'from' ? 'originSetToast' : 'destSetToast'][lang]);
            }
          }}
        >
          <span className="sn-star-pin__badge" aria-hidden="true">
            <Star size={14} strokeWidth={2.2} fill="currentColor" />
          </span>
        </button>
      ))}

      <div
        ref={puckRef}
        className="sn-puck"
        data-hidden="true"
        data-relocated={relocating ? 'true' : undefined}
        role="img"
        aria-label={t('youAreHere')}
      >
        <div ref={haloRef} className="sn-puck__halo" data-on="false" />
        <div ref={coneRef} className="sn-puck__cone" data-on="false" />
        <div className="sn-puck__pulse" />
        <div className="sn-puck__dot" />
      </div>

      <button
        ref={nextBubbleRef}
        type="button"
        className="sn-floor-bubble sn-sign"
        data-hidden="true"
        data-testid="transition-bubble-next"
        aria-label={nextLegTarget ? `${t('next')}: ${nextLegTarget.short_name || floorShort(station, nextLegTarget.level_id)}` : t('next')}
        onClick={() => {
          if (nextLegTarget) jumpToPreviewLeg(nextLegTarget.leg_index);
        }}
      >
        {nextLegTarget ? `→ ${nextLegTarget.short_name || floorShort(station, nextLegTarget.level_id)}` : ''}
      </button>
      <button
        ref={backBubbleRef}
        type="button"
        className="sn-floor-bubble sn-floor-bubble--back sn-sign"
        data-hidden="true"
        data-testid="transition-bubble-back"
        aria-label={backLegTarget ? `${t('prev')}: ${backLegTarget.short_name || floorShort(station, backLegTarget.level_id)}` : t('prev')}
        onClick={() => {
          if (backLegTarget) jumpToPreviewLeg(backLegTarget.leg_index);
        }}
      >
        {backLegTarget ? `← ${backLegTarget.short_name || floorShort(station, backLegTarget.level_id)}` : ''}
      </button>

      <div ref={pinRef} className="sn-pin" data-hidden="true">
        {pinPos && (
          <>
            <svg key={pinPos.id} className="sn-pin__body" viewBox="0 0 38 46" aria-hidden="true">
              <path
                d="M19 45C17.8 45 6 31.4 6 19.5a13 13 0 0 1 26 0C32 31.4 20.2 45 19 45Z"
                fill="var(--sn-color-dest)"
                stroke="#fff"
                strokeWidth="2.5"
              />
              <circle cx="19" cy="19" r="5" fill="#fff" />
            </svg>
            <span ref={pinLabelRef} className="sn-pin__label" data-side="right">
              {capLabel(pinPos.label)}
              {pinPos.levelId !== activeLevel && viewMode === '3d' && (
                <span className="sn-pin__floor sn-sign">{floorShort(station, pinPos.levelId)}</span>
              )}
            </span>
          </>
        )}
      </div>
    </div>
  );
}
