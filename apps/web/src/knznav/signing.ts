/** Wire format shared with nav-gateway/src/signing.rs. Never take a key from the envelope. */
const domains = {
  catalog: 'stanavi.catalog.v1\n',
  world_index: 'stanavi.world.v1\n',
  transit: 'stanavi.transit.v1\n',
};

// Rust str ordering is by UTF-8 bytes (Unicode scalar order), not UTF-16 units.
function compareKeys(a: string, b: string) {
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    const diff = a.codePointAt(i)! - b.codePointAt(i)!;
    if (diff) return diff;
  }
  return a.length - b.length;
}

export function canonicalJson(value: unknown): string {
  if (value === null || typeof value === 'boolean' || typeof value === 'string') return JSON.stringify(value);
  if (typeof value === 'number') {
    if (!Number.isSafeInteger(value)) throw new Error('Expected a safe integer');
    return String(value);
  }
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`;
  if (typeof value !== 'object') throw new Error('Unsupported JSON value');
  const object = value as Record<string, unknown>;
  return `{${Object.keys(object).sort(compareKeys).map(k => `${JSON.stringify(k)}:${canonicalJson(object[k])}`).join(',')}}`;
}

function unhex(hex: string, length: number) {
  if (typeof hex !== 'string' || hex.length !== length * 2 || !/^[0-9a-f]+$/i.test(hex)) throw new Error('Invalid Ed25519 hex');
  return Uint8Array.from(hex.match(/../g)!, byte => parseInt(byte, 16));
}

export async function sha256(bytes: BufferSource) {
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(hash, byte => byte.toString(16).padStart(2, '0')).join('');
}

export async function verifyEnvelope(member: keyof typeof domains, text: string, pins: readonly string[]): Promise<Record<string, unknown>> {
  const envelope = JSON.parse(text);
  const signature = envelope?.signature;
  const document = envelope?.[member];
  if (!signature || !document || typeof document !== 'object' || Array.isArray(document)) throw new Error('Malformed envelope');
  if (signature.algorithm !== 'ed25519') throw new Error('Unsupported signature algorithm');
  // JSON.parse alone loses the distinction between 1, 1.0, 1e0 and rounded fractions.
  // Skip quoted strings (including escapes), checking the original numeric tokens.
  for (const [token] of text.matchAll(/"(?:[^"\\]|\\.)*"|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/g)) {
    if (token[0] !== '"' && (token === '-0' || /[.eE]/.test(token))) throw new Error('Expected an integer token');
  }
  const bytes = unhex(signature.value, 64);
  for (const pin of pins) {
    const raw = unhex(pin.trim(), 32);
    if ((await sha256(raw)).slice(0, 16) !== signature.key_id) continue;
    const key = await crypto.subtle.importKey('raw', raw, 'Ed25519', false, ['verify']);
    const message = new TextEncoder().encode(domains[member] + canonicalJson(document));
    if (!await crypto.subtle.verify('Ed25519', key, bytes, message)) throw new Error('Bad signature');
    return document;
  }
  throw new Error('Unknown signing key');
}
