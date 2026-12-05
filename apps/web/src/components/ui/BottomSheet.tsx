import { useCallback, useEffect, useLayoutEffect, useRef, type KeyboardEvent, type ReactNode } from 'react';
import { project, rubberband, Spring, SPRING, VelocityTracker } from '../../lib/spring.ts';
import { prefersReducedMotion } from '../../lib/useReducedMotion.ts';

export type Detent = 'peek' | 'half' | 'full';
const ORDER: Detent[] = ['peek', 'half', 'full'];

export interface SheetMetrics {
  /** Visible height (px) at each detent. */
  peek: number;
  half: number;
  full: number;
  viewport: number;
}

export interface BottomSheetProps {
  detent: Detent;
  onDetentChange(d: Detent): void;
  /** Distance from the top of the viewport that stays clear at "full" (the search bar lives there). */
  topInset: number;
  /** Always visible. Its natural height *is* the peek detent, so peek never clips content. */
  header: ReactNode;
  children: ReactNode;
  /** Float only the drag handle over the top of the scroll viewport (used when a rich hero header scrolls with the body). */
  overlayGrab?: boolean;
  /** Changes when the content is replaced — scroll position resets. */
  contentKey: string;
  label: string;
  handleLabel: string;
  /** What a screen reader says for each height — in the UI language, never the internal detent id. */
  detentLabels: Record<Detent, string>;
  /** Every frame the sheet moves: drive linked UI (floating controls) from the same value. */
  onMove?(visible: number, m: SheetMetrics): void;
  /** Where the sheet is heading — the map pads its camera to this without waiting for the spring. */
  onTarget?(visible: number, m: SheetMetrics): void;
  /** Called once the sheet spring comes to rest at its target detent. */
  onSettle?(): void;
}

/**
 * Persistent, non-modal, three-detent sheet.
 *
 *  track    while a finger is down the sheet is written straight to `transform` from the
 *           pointer event — no React state, no transition, so it stays glued 1:1.
 *  release  the finger's velocity seeds a spring; the resting detent is chosen from the
 *           *projected* landing point, so a short flick travels as far as it feels it should.
 *  catch    pointer-down stops the spring where it is; a sheet in flight can always be grabbed.
 *  edges    past the first/last detent the sheet rubber-bands instead of stopping dead.
 *  scroll   at "full" the body scrolls natively; a downward pull from scrollTop 0 hands the
 *           gesture back to the sheet. Below "full" the body never scrolls — it drags.
 */
export function BottomSheet({ detent, onDetentChange, topInset, header, children, overlayGrab = false, contentKey, label, handleLabel, detentLabels, onMove, onTarget, onSettle }: BottomSheetProps) {
  const sheetRef = useRef<HTMLDivElement>(null);
  const grabRef = useRef<HTMLDivElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);
  const probeRef = useRef<HTMLDivElement>(null);
  const topProbeRef = useRef<HTMLDivElement>(null);

  const metrics = useRef<SheetMetrics>({ peek: 160, half: 340, full: 600, viewport: 800 });
  const detentRef = useRef(detent);
  const cb = useRef({ onMove, onTarget, onDetentChange, onSettle });
  cb.current = { onMove, onTarget, onDetentChange, onSettle };
  const release = useRef<{ velocity: number } | null>(null);
  const first = useRef(true);

  const spring = useRef<Spring | null>(null);
  if (!spring.current) {
    spring.current = new Spring(metrics.current.peek, (visible) => {
      const el = sheetRef.current;
      if (!el) return;
      const m = metrics.current;
      el.style.transform = `translate3d(0, ${(m.full - visible).toFixed(2)}px, 0)`;
      cb.current.onMove?.(visible, m);
    });
  }

  /** Animate to the current detent, carrying any release velocity. */
  const settle = useCallback(() => {
    const s = spring.current!;
    const m = metrics.current;
    const target = m[detentRef.current];
    cb.current.onTarget?.(target, m);
    const rel = release.current;
    release.current = null;
    if (first.current) {
      first.current = false;
      s.set(target);
      cb.current.onSettle?.();
      return;
    }
    if (Math.abs(s.value - target) < 0.5 && !rel) {
      s.set(target);
      cb.current.onSettle?.();
      return;
    }
    const config = prefersReducedMotion() ? SPRING.reduced : rel && Math.abs(rel.velocity) > 500 ? SPRING.flick : SPRING.settle;
    s.to(target, { velocity: rel?.velocity ?? 0, config, onRest: () => cb.current.onSettle?.() });
  }, []);

  const isAtFull = useCallback(() => {
    const m = metrics.current;
    return detentRef.current === 'full' || m[detentRef.current] >= m.full - 1;
  }, []);

  const syncScrollable = useCallback(() => {
    const el = sheetRef.current;
    if (!el) return;
    const scrollable = isAtFull();
    el.dataset.scrollable = String(scrollable);
    if (!scrollable && scrollRef.current) {
      scrollRef.current.scrollTop = 0;
      el.dataset.scrolled = 'false';
      el.dataset.scrolledDeep = 'false';
    }
  }, [isAtFull]);

  const measure = useCallback(() => {
    const el = sheetRef.current;
    const grab = grabRef.current;
    if (!el || !grab) return false;
    const viewport = (el.offsetParent as HTMLElement | null)?.clientHeight ?? window.innerHeight;
    const safe = probeRef.current?.offsetHeight ?? 0;
    const full = Math.max(240, viewport - topInset - (topProbeRef.current?.offsetHeight ?? 0));
    const peek = overlayGrab
      ? Math.min(full, Math.min(210, Math.round(full * 0.45)) + safe)
      : Math.min(full, grab.offsetHeight + safe);
    const half = overlayGrab
      ? full <= 380
        ? full
        : Math.min(full, Math.max(peek + 96, Math.round(viewport * 0.62)))
      : Math.min(full, Math.max(peek + 96, Math.min(Math.round(viewport * 0.47), viewport - 372)));
    const prev = metrics.current;
    const changed = prev.peek !== peek || prev.half !== half || prev.full !== full || prev.viewport !== viewport;
    if (changed) {
      metrics.current = { peek, half, full, viewport };
      el.style.height = `${full}px`;
    }
    syncScrollable();
    return changed;
  }, [topInset, overlayGrab, syncScrollable]);

  // Geometry: header height, viewport, top inset.
  useLayoutEffect(() => {
    if (measure() || first.current) settle();
    const ro = new ResizeObserver(() => {
      if (measure() && !drag.current?.active) settle();
    });
    if (grabRef.current) ro.observe(grabRef.current);
    const parent = sheetRef.current?.offsetParent;
    if (parent) ro.observe(parent);
    return () => ro.disconnect();
  }, [measure, settle]);

  useLayoutEffect(() => {
    detentRef.current = detent;
    const el = sheetRef.current;
    if (el) el.dataset.detent = detent;
    syncScrollable();
    settle();
  }, [detent, settle, syncScrollable]);

  useLayoutEffect(() => {
    const sc = scrollRef.current;
    if (sc) sc.scrollTop = 0;
    if (sheetRef.current) {
      sheetRef.current.dataset.scrolled = 'false';
      sheetRef.current.dataset.scrolledDeep = 'false';
    }
  }, [contentKey]);

  /* ───────────────────────────── dragging ───────────────────────────── */

  const drag = useRef<{ startY: number; startVisible: number; active: boolean; id: number; from: Detent } | null>(null);
  const tracker = useRef(new VelocityTracker());

  const begin = (y: number) => {
    const s = spring.current!;
    s.stop(); // catch a sheet in flight exactly where it is
    drag.current!.startY = y;
    drag.current!.startVisible = s.value;
    drag.current!.active = true;
    tracker.current.reset();
    tracker.current.add(y);
    sheetRef.current!.dataset.dragging = 'true';
  };

  const move = (y: number) => {
    const d = drag.current!;
    const m = metrics.current;
    const raw = d.startVisible - (y - d.startY);
    const band = m.viewport * 0.22;
    const visible = raw > m.full ? m.full + rubberband(raw - m.full, band) : raw < m.peek ? m.peek - rubberband(m.peek - raw, band) : raw;
    spring.current!.set(visible);
    tracker.current.add(y);
  };

  const end = (cancelled = false) => {
    const d = drag.current;
    drag.current = null;
    if (!d?.active) return;
    sheetRef.current!.dataset.dragging = 'false';
    const m = metrics.current;
    const s = spring.current!;
    // Screen y grows downward; "visible" grows upward.
    const velocity = cancelled ? 0 : -tracker.current.get();
    const landing = s.value + project(velocity);
    let best: Detent = detentRef.current;
    let bestDist = Infinity;
    for (const name of ORDER) {
      const dist = Math.abs(m[name] - landing);
      if (dist < bestDist) {
        bestDist = dist;
        best = name;
      }
    }
    // An ordinary swipe moves one stop; only a hard fling may skip the middle one.
    const from = ORDER.indexOf(d.from);
    const to = ORDER.indexOf(best);
    const hasMiddle = m.half > m.peek + 1 && m.half < m.full - 1;
    if (hasMiddle && Math.abs(to - from) > 1 && Math.abs(velocity) < 1700) best = ORDER[from + Math.sign(to - from)];
    release.current = { velocity };
    if (best !== detentRef.current) cb.current.onDetentChange(best);
    else settle();
  };

  const swallowClick = () => {
    const stop = (e: Event) => {
      e.stopPropagation();
      e.preventDefault();
    };
    window.addEventListener('click', stop, { capture: true, once: true });
    setTimeout(() => window.removeEventListener('click', stop, { capture: true }), 60);
  };

  const capture = (id: number) => {
    try {
      sheetRef.current!.setPointerCapture(id);
    } catch {
      /* the pointer already ended (or is synthetic): the drag simply finishes on the next event */
    }
  };

  // Pointer path: the grab area always; the body too while it is not scrollable.
  const onPointerDown = (e: React.PointerEvent) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    const target = e.target as HTMLElement;
    if (target.closest('[data-sheet-ignore]')) return;
    const inGrab = grabRef.current!.contains(target);
    if (!inGrab && isAtFull()) return; // native scroll / touch hand-off owns this
    drag.current = { startY: e.clientY, startVisible: spring.current!.value, active: false, id: e.pointerId, from: detentRef.current };
    if (spring.current!.animating) {
      begin(e.clientY);
      capture(e.pointerId);
    }
  };
  const onPointerMove = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    if (!d.active) {
      if (Math.abs(e.clientY - d.startY) < 6) return; // still a tap
      begin(e.clientY);
      capture(e.pointerId);
    }
    move(e.clientY);
  };
  const onPointerUp = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    if (d.active && e.type === 'pointerup') swallowClick();
    end(e.type === 'pointercancel');
  };

  // Touch path: scroll ↔ sheet hand-off while the body is scrollable.
  useEffect(() => {
    const sc = scrollRef.current;
    const el = sheetRef.current;
    if (!sc || !el) return;
    let t0: { x: number; y: number; decided: 'sheet' | 'scroll' | null } | null = null;
    const start = (e: TouchEvent) => {
      t0 = null;
      if (!isAtFull() || e.touches.length !== 1) return;
      if ((e.target as HTMLElement).closest('[data-sheet-ignore]')) return;
      t0 = { x: e.touches[0].clientX, y: e.touches[0].clientY, decided: null };
    };
    const moveTouch = (e: TouchEvent) => {
      if (!t0) return;
      const t = e.touches[0];
      const dy = t.clientY - t0.y;
      const dx = t.clientX - t0.x;
      if (t0.decided == null) {
        if (Math.abs(dy) < 5 && Math.abs(dx) < 5) return;
        // Decide once, on the first real movement, and never switch mid-gesture.
        t0.decided = sc.scrollTop <= 0 && dy > 0 && Math.abs(dy) > Math.abs(dx) ? 'sheet' : 'scroll';
        if (t0.decided === 'sheet') {
          drag.current = { startY: t.clientY, startVisible: spring.current!.value, active: false, id: -1, from: detentRef.current };
          begin(t.clientY);
        }
      }
      if (t0.decided === 'sheet') {
        if (e.cancelable) e.preventDefault();
        move(t.clientY);
      }
    };
    const endTouch = (e: TouchEvent) => {
      if (t0?.decided === 'sheet') end(e.type === 'touchcancel');
      t0 = null;
    };
    const onScroll = () => {
      el.dataset.scrolled = String(sc.scrollTop > 2);
      el.dataset.scrolledDeep = String(sc.scrollTop > 160);
    };
    // Desktop: the wheel opens a part-open sheet before it scrolls it.
    const onWheel = (e: WheelEvent) => {
      if (isAtFull() || e.deltaY < 12) return;
      cb.current.onDetentChange('full');
    };
    sc.addEventListener('touchstart', start, { passive: true });
    sc.addEventListener('touchmove', moveTouch, { passive: false });
    sc.addEventListener('touchend', endTouch);
    sc.addEventListener('touchcancel', endTouch);
    sc.addEventListener('scroll', onScroll, { passive: true });
    el.addEventListener('wheel', onWheel, { passive: true });
    return () => {
      sc.removeEventListener('touchstart', start);
      sc.removeEventListener('touchmove', moveTouch);
      sc.removeEventListener('touchend', endTouch);
      sc.removeEventListener('touchcancel', endTouch);
      sc.removeEventListener('scroll', onScroll);
      el.removeEventListener('wheel', onWheel);
    };
  }, [isAtFull]);

  useEffect(() => () => spring.current?.stop(), []);

  const onHandleKey = (e: KeyboardEvent) => {
    const i = ORDER.indexOf(detentRef.current);
    const hasMiddle = metrics.current.half > metrics.current.peek + 1 && metrics.current.half < metrics.current.full - 1;
    if (e.key === 'ArrowUp' && i < 2) onDetentChange(!hasMiddle && i === 0 ? 'full' : ORDER[i + 1]);
    else if (e.key === 'ArrowDown' && i > 0) onDetentChange(!hasMiddle && i === 2 ? 'peek' : ORDER[i - 1]);
    else if (e.key === 'Enter' || e.key === ' ') onDetentChange(!hasMiddle ? (detentRef.current === 'peek' ? 'full' : 'peek') : ORDER[(i + 1) % 3]);
    else return;
    e.preventDefault();
  };

  return (
    <section
      ref={sheetRef}
      className="sn-sheet"
      data-sn-obstacle
      aria-label={label}
      data-detent={detent}
      data-overlay-grab={overlayGrab || undefined}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerUp}
    >
      <div ref={grabRef} className="sn-sheet__grab">
        <div
          className="sn-sheet__handle"
          role="slider"
          tabIndex={0}
          aria-label={handleLabel}
          aria-orientation="vertical"
          aria-valuemin={0}
          aria-valuemax={2}
          aria-valuenow={ORDER.indexOf(detent)}
          aria-valuetext={detentLabels[detent]}
          onKeyDown={onHandleKey}
        />
        {header}
      </div>
      <div className="sn-sheet__edge" aria-hidden="true" />
      <div ref={scrollRef} className="sn-sheet__scroll">
        {children}
      </div>
      {/* safe-area insets are CSS-only values; these zero-width probes let layout maths read them */}
      <div ref={probeRef} aria-hidden="true" style={{ position: 'absolute', height: 'var(--sn-safe-bottom)', width: 1, visibility: 'hidden' }} />
      <div ref={topProbeRef} aria-hidden="true" style={{ position: 'absolute', height: 'var(--sn-safe-top)', width: 1, visibility: 'hidden' }} />
    </section>
  );
}
