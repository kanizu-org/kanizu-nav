/** Navigation, position and overlays use corrected wall time. Transit accepts
 * raw device time and applies the offset itself (including after expiry). */
let virtual: number | null = null;
let offset = 0;
let uncertainty = 0;
let sampled: number | undefined;

function missing(now: number) {
  return virtual === null && (sampled === undefined || now < sampled || now - sampled > 3_600_000);
}

export const clock = {
  now: () => virtual ?? Date.now() + offset,
  get needsStationClockCheck() { return missing(Date.now()); },
  time() {
    const now = virtual ?? Date.now();
    return {
      now_unix_ms: now,
      clock_offset_ms: offset,
      clock_uncertainty_ms: missing(now) ? 120_000 : uncertainty,
      // An omitted timestamp with an explicit uncertainty means "sampled now"
      // to KnzTransit. Epoch marks an unsampled device; the demo is exact.
      clock_sampled_at_unix_ms: virtual === null ? sampled ?? 0 : now,
    };
  },
  sample(date: string | null, requestMs: number, responseMs: number) {
    if (virtual !== null || !date || responseMs < requestMs) return;
    const server = Date.parse(date);
    if (!Number.isFinite(server) || server < 0 || new Date(server).toUTCString() !== date) return;
    // The wire format is integer milliseconds. Round uncertainty outwards.
    const half = (responseMs - requestMs) / 2;
    offset = server + 500 - Math.floor(requestMs + half);
    uncertainty = Math.ceil(half) + 500;
    sampled = responseMs;
  },
  live(offsetMs = 0, uncertaintyMs?: number) {
    virtual = null;
    offset = offsetMs;
    uncertainty = uncertaintyMs ?? 0;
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

/** Only the configured gateway is a time source. Measure to receipt of
 * headers, not the end of a potentially large timetable download. */
export async function gatewayText(url: string, signal?: AbortSignal) {
  const requestMs = Date.now();
  const response = await fetch(url, { signal, cache: 'no-store', redirect: 'error' });
  const responseMs = Date.now();
  signal?.throwIfAborted();
  if (!response.ok) throw new Error(`Gateway unavailable (${response.status})`);
  // A cached response's Date may describe the origin request minutes ago.
  if (Number(response.headers.get('Age')) === 0) clock.sample(response.headers.get('Date'), requestMs, responseMs);
  return new TextDecoder('utf-8', { fatal: true }).decode(await response.arrayBuffer());
}
