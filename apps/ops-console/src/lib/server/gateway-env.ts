/**
 * Where the gateway is and how the console authenticates to it. Read on the
 * server only, at request time: neither variable has the `NEXT_PUBLIC_`
 * prefix, so Next.js never inlines them into a browser bundle.
 */

import type { NextRequest } from 'next/server';

export interface GatewayEnv {
  /** Base URL, no trailing slash. */
  url: string;
  /** `host:port`, the only part of the URL the browser is told. */
  host: string;
  /** The console's own admin token; `null` asks each operator for theirs. */
  token: string | null;
}

/** The HttpOnly cookie that holds an operator's token when the server has none. */
export const TOKEN_COOKIE = 'stanavi_ops_token';

/** `null` with no gateway configured (seeded preview); `'invalid'` when the URL does not parse. */
export function gatewayEnv(): GatewayEnv | 'invalid' | null {
  const raw = process.env.NAV_GATEWAY_URL?.trim();
  if (!raw) return null;
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    return 'invalid';
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return 'invalid';
  return { url: raw.replace(/\/+$/, ''), host: parsed.host, token: process.env.NAV_GATEWAY_ADMIN_TOKEN?.trim() || null };
}

/**
 * Whether `token` can be stored in a cookie and sent in an `Authorization`
 * header as it is: printable ASCII, no whitespace, no cookie delimiters.
 * Anything else makes `Headers.set` throw, and no gateway token looks like that.
 */
export function isPlainToken(token: string): boolean {
  return /^[\x21-\x7e]{1,512}$/.test(token) && !/[;,"\\]/.test(token);
}

/**
 * The bearer token for this request: the server's own, or else the
 * operator's cookie. A token the browser sends in a header is never used,
 * and a cookie that is not a plain token counts as no cookie at all.
 */
export function bearerFor(env: GatewayEnv, request: NextRequest): string | null {
  if (env.token) return env.token;
  const cookie = request.cookies.get(TOKEN_COOKIE)?.value;
  return cookie !== undefined && isPlainToken(cookie) ? cookie : null;
}

/**
 * Whether a state-changing request was made by the console's own pages.
 * The proxy holds the credential, so a page on another origin must not be
 * able to spend it by pointing a form or a `fetch` here.
 */
export function isSameOrigin(request: NextRequest): boolean {
  const site = request.headers.get('sec-fetch-site');
  if (site) return site === 'same-origin';
  const origin = request.headers.get('origin');
  if (!origin) return true; // Not a browser: there is no ambient session to borrow.
  try {
    return new URL(origin).host === request.headers.get('host');
  } catch {
    return false;
  }
}

export function problem(status: number, code: string, message: string): Response {
  return Response.json({ error: { code, message } }, { status, headers: { 'cache-control': 'no-store' } });
}
