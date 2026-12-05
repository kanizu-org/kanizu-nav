/**
 * Client-side verification of the signed `catalog.json`, as an app would do
 * it: canonicalise the `catalog` member, prefix the domain string, and check
 * the Ed25519 signature against a pinned public key with WebCrypto.
 *
 * Mirrors `nav-gateway::signing::verify_catalog`.
 */

const DOMAIN = 'stanavi.catalog.v1\n';

export type VerifyOutcome =
  { ok: true; stations: number } | { ok: false; reason: 'malformed' | 'unsupported_algorithm' | 'unknown_key' | 'bad_signature' | 'unsupported_browser' };

/** Sorted keys, no whitespace, integers only — RFC 8785 for float-free documents. */
export function canonicalJson(value: unknown): string {
  if (value === null || typeof value === 'boolean' || typeof value === 'string') return JSON.stringify(value);
  if (typeof value === 'number') {
    if (!Number.isSafeInteger(value)) throw new Error('the signed catalog contains a non-integer number');
    return String(value);
  }
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`;
  if (typeof value === 'object') {
    const entries = Object.entries(value as Record<string, unknown>).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
    return `{${entries.map(([key, item]) => `${JSON.stringify(key)}:${canonicalJson(item)}`).join(',')}}`;
  }
  throw new Error('the signed catalog contains an unsupported value');
}

function unhex(text: string): Uint8Array<ArrayBuffer> | null {
  if (text.length % 2 !== 0 || !/^[0-9a-fA-F]*$/.test(text)) return null;
  const bytes = new Uint8Array(new ArrayBuffer(text.length / 2));
  for (let i = 0; i < bytes.length; i++) bytes[i] = Number.parseInt(text.slice(i * 2, i * 2 + 2), 16);
  return bytes;
}

async function keyId(publicKey: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', publicKey));
  return Array.from(digest.slice(0, 8), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

/** Verifies `envelopeText` against `trustedKeyHex` (a raw 32-byte Ed25519 public key). */
export async function verifyCatalog(envelopeText: string, trustedKeyHex: string): Promise<VerifyOutcome> {
  let envelope: { catalog?: unknown; signature?: { algorithm?: string; key_id?: string; value?: string } };
  try {
    envelope = JSON.parse(envelopeText);
  } catch {
    return { ok: false, reason: 'malformed' };
  }
  const { catalog, signature } = envelope;
  const publicKey = unhex(trustedKeyHex);
  const signatureBytes = unhex(signature?.value ?? '');
  if (catalog == null || !signature || !publicKey || publicKey.length !== 32 || !signatureBytes || signatureBytes.length !== 64) {
    return { ok: false, reason: 'malformed' };
  }
  if (signature.algorithm !== 'ed25519') return { ok: false, reason: 'unsupported_algorithm' };
  if (!globalThis.crypto?.subtle) return { ok: false, reason: 'unsupported_browser' };
  if ((await keyId(publicKey)) !== signature.key_id) return { ok: false, reason: 'unknown_key' };

  let message: string;
  try {
    message = DOMAIN + canonicalJson(catalog);
  } catch {
    // A catalog with a fractional number was never signed by the gateway.
    return { ok: false, reason: 'bad_signature' };
  }
  try {
    const key = await crypto.subtle.importKey('raw', publicKey, { name: 'Ed25519' }, false, ['verify']);
    const valid = await crypto.subtle.verify({ name: 'Ed25519' }, key, signatureBytes, new TextEncoder().encode(message));
    if (!valid) return { ok: false, reason: 'bad_signature' };
  } catch {
    return { ok: false, reason: 'unsupported_browser' };
  }
  const stations = (catalog as { stations?: unknown[] }).stations;
  return { ok: true, stations: Array.isArray(stations) ? stations.length : 0 };
}
