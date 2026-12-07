/**
 * Return `true` when a wheel event dispatched on `target` should zoom the map canvas.
 *
 * `<StationCanvas />` and `<MarkersLayer />` (`.sn-markers`) are siblings inside `.sn-app`,
 * so wheel events while hovering map markers, floor slabs, or edge marks bubble to `.sn-app`
 * rather than `canvasHost`. Forward events originating inside `canvasHost` or `.sn-markers`,
 * and leave sheets, sidebars, drawers, popovers, floor grids, and other chrome untouched.
 */
export function shouldForwardMapWheel(target: EventTarget | null, canvasHost: Node): boolean {
  if (!target || typeof Node === 'undefined' || !(target instanceof Node)) return false;
  if (canvasHost.contains(target)) return true;
  const el =
    typeof Element !== 'undefined' && target instanceof Element ? target : target.parentElement;
  return el !== null && el.closest('.sn-markers') !== null;
}
