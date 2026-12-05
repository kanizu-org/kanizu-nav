/** Display formatting. Times are shown in the operator's own time zone. */

export function shortHash(hash: string, head = 10, tail = 6): string {
  return hash.length > head + tail + 1 ? `${hash.slice(0, head)}…${tail > 0 ? hash.slice(-tail) : ''}` : hash;
}

export function bytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KiB`;
  return `${(size / 1024 / 1024).toFixed(1)} MiB`;
}

function span(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds} s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return minutes % 60 === 0 ? `${hours} h` : `${hours} h ${minutes % 60} min`;
  return `${Math.floor(hours / 24)} d`;
}

export function ago(at: number | null | undefined, now: number): string {
  if (at == null) return 'never';
  return now - at < 5_000 ? 'just now' : `${span(now - at)} ago`;
}

export function until(at: number, now: number): string {
  return at <= now ? 'expired' : `in ${span(at - now)}`;
}

/** `2030-01-01 08:55:03` */
export function stamp(at: number): string {
  return new Date(at).toLocaleString('sv-SE');
}

export function clock(at: number): string {
  return new Date(at).toLocaleTimeString('sv-SE');
}

export function day(at: number): string {
  return new Date(at).toLocaleDateString('en-GB', { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
}

/** Signed metres: `+0.152`, `−0.019`. */
export function signed(value: number, digits = 3): string {
  const text = Math.abs(value).toFixed(digits);
  return `${value < 0 && Number(text) !== 0 ? '−' : '+'}${text}`;
}

const FARE_FLAGS: Record<string, string> = {
  '0': 'unpaid',
  '1': 'paid',
  '2': 'paid · operator zone',
  '3': 'paid · operator zone',
  '9': 'gate',
  '-1': 'unknown',
};

/** The upstream fare-zone flag, spelled out. */
export function fareFlag(flag: number | null): string {
  return flag === null ? 'no flag' : (FARE_FLAGS[String(flag)] ?? 'unknown');
}
