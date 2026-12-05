/**
 * The console's only way to the gateway: a server-side proxy.
 *
 *   browser → /api/gw/api/admin/…  → NAV_GATEWAY_URL/api/admin/…  (+ Authorization)
 *   browser → /api/gw/cdn/…        → NAV_GATEWAY_URL/cdn/…
 *
 * `Authorization: Bearer …` is added here, from `NAV_GATEWAY_ADMIN_TOKEN`,
 * so the token is never sent to, stored in, or readable by the browser.
 */

import type { NextRequest } from 'next/server';

import { proxiedContentType } from '@/lib/server/content-type';
import { bearerFor, gatewayEnv, isSameOrigin, problem } from '@/lib/server/gateway-env';

export const dynamic = 'force-dynamic';

const SEGMENT = /^[A-Za-z0-9._-]+$/;
/** The console sends small JSON documents; packages are uploaded to the gateway directly. */
const MAX_BODY_BYTES = 1 << 20;
const TIMEOUT_MS = 30_000;

type Context = { params: Promise<{ path: string[] }> };

async function forward(request: NextRequest, context: Context): Promise<Response> {
  const env = gatewayEnv();
  if (env === null) return problem(503, 'not_configured', 'no gateway is configured for this console');
  if (env === 'invalid') return problem(500, 'misconfigured', 'NAV_GATEWAY_URL is not an http(s) URL');

  const { path } = await context.params;
  const admin = path[0] === 'api' && path[1] === 'admin' && path.length > 2;
  const cdn = path[0] === 'cdn' && path.length > 1;
  if ((!admin && !cdn) || path.some((segment) => !SEGMENT.test(segment) || segment === '.' || segment === '..')) {
    return problem(404, 'not_found', 'not a gateway path');
  }
  const reading = request.method === 'GET';
  if (cdn && !reading) return problem(405, 'method_not_allowed', 'published artifacts are read-only');
  if (!reading && !isSameOrigin(request)) return problem(403, 'cross_origin', 'this request did not come from the console');

  const headers = new Headers({ accept: 'application/json' });
  if (admin) {
    const token = bearerFor(env, request);
    if (!token) return problem(401, 'unauthorized', 'sign in first');
    headers.set('authorization', `Bearer ${token}`);
  }

  let body: ArrayBuffer | undefined;
  if (!reading) {
    if (Number(request.headers.get('content-length') ?? 0) > MAX_BODY_BYTES) return problem(413, 'too_large', 'the request body is too large');
    body = await request.arrayBuffer();
    if (body.byteLength > MAX_BODY_BYTES) return problem(413, 'too_large', 'the request body is too large');
    if (body.byteLength > 0) headers.set('content-type', 'application/json');
  }

  let upstream: Response;
  try {
    upstream = await fetch(`${env.url}/${path.join('/')}${request.nextUrl.search}`, {
      method: request.method,
      headers,
      body: body && body.byteLength > 0 ? body : undefined,
      cache: 'no-store',
      redirect: 'manual',
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
  } catch {
    return problem(502, 'unreachable', `the gateway at ${env.host} could not be reached`);
  }

  // Never render what the gateway returns: no HTML or SVG, no sniffing, no scripts.
  const out = new Headers({
    'x-content-type-options': 'nosniff',
    'content-security-policy': "default-src 'none'; frame-ancestors 'none'; sandbox",
  });
  const proxied = proxiedContentType(upstream.headers.get('content-type'));
  if (proxied) {
    out.set('content-type', proxied.contentType);
    if (proxied.attachment) out.set('content-disposition', 'attachment');
  }
  if (cdn) {
    // Shown in the console exactly as a client app receives them.
    for (const name of ['etag', 'cache-control']) {
      const value = upstream.headers.get(name);
      if (value) out.set(name, value);
    }
  } else {
    out.set('cache-control', 'no-store');
  }
  return new Response(upstream.body, { status: upstream.status, headers: out });
}

export const GET = forward;
export const POST = forward;
export const PUT = forward;
export const DELETE = forward;
