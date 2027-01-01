/** Navigation, position and overlays use the corrected wall time. Transit
 * accepts the raw sample and applies the measured offset itself. */
let virtual: number | null = null;
let offset = 0;
let uncertainty: number | undefined;
let sampled: number | undefined;
export const clock = {
  now: () => virtual ?? Date.now() + offset,
  time: () => ({
    now_unix_ms: virtual ?? Date.now(),
    clock_offset_ms: offset,
    clock_uncertainty_ms: uncertainty,
    clock_sampled_at_unix_ms: sampled,
  }),
  live(offsetMs = 0, uncertaintyMs?: number) {
    virtual = null;
    offset = offsetMs;
    uncertainty = uncertaintyMs;
    sampled = uncertaintyMs === undefined ? undefined : Date.now();
  },
  demo(start: number) {
    virtual = start;
    offset = uncertainty = 0;
    sampled = undefined;
  },
  advance(ms: number) {
    if (virtual !== null) virtual += ms;
  },
};
