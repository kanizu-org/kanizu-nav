/**
 * What the gateway proxy may hand the browser. The console is same-origin
 * with the proxy, so a `text/html` or `image/svg+xml` body relayed verbatim
 * would run script with the operator's session. Only data types pass; any
 * other upstream type is served as an inert download.
 */

const ALLOWED = new Set([
  'application/json',
  'application/problem+json',
  'application/vnd.kanizu.knznav+zip',
  'application/zip',
  'application/octet-stream',
  'text/plain',
  'text/csv',
]);
const JSON_SUFFIX = /^application\/[a-z0-9.-]+\+json$/;

export interface ProxiedType {
  contentType: string;
  /** True when the upstream type was refused and the body must be downloaded, not rendered. */
  attachment: boolean;
}

/** The `Content-Type` to send for an upstream one, or `null` when it sent none. */
export function proxiedContentType(upstream: string | null): ProxiedType | null {
  if (upstream === null) return null;
  const essence = (upstream.split(';', 1)[0] ?? '').trim().toLowerCase();
  if (!ALLOWED.has(essence) && !JSON_SUFFIX.test(essence)) return { contentType: 'application/octet-stream', attachment: true };
  const textual = essence.startsWith('text/') || essence.endsWith('json');
  return { contentType: textual ? `${essence}; charset=utf-8` : essence, attachment: false };
}
