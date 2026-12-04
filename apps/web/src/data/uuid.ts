/**
 * Deterministic UUIDs for the synthetic fixture: the same seed always yields the
 * same IMDF-style id, so saved My Spots survive reloads and tests can assert ids.
 */
function xmur3(str: string) {
  let h = 1779033703 ^ str.length;
  for (let i = 0; i < str.length; i++) {
    h = Math.imul(h ^ str.charCodeAt(i), 3432918353);
    h = (h << 13) | (h >>> 19);
  }
  return () => {
    h = Math.imul(h ^ (h >>> 16), 2246822507);
    h = Math.imul(h ^ (h >>> 13), 3266489909);
    return (h ^= h >>> 16) >>> 0;
  };
}

export function seededUuid(seed: string): string {
  const next = xmur3(`sakuramachi-central/${seed}`);
  const hex = Array.from({ length: 4 }, () => next().toString(16).padStart(8, '0')).join('');
  // Shape it as a version-5-style UUID (name-based).
  const v = `${hex.slice(0, 12)}5${hex.slice(13, 16)}${((parseInt(hex[16], 16) & 0x3) | 0x8).toString(16)}${hex.slice(17)}`;
  return `${v.slice(0, 8)}-${v.slice(8, 12)}-${v.slice(12, 16)}-${v.slice(16, 20)}-${v.slice(20, 32)}`;
}
