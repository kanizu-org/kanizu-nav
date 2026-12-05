/**
 * How this console is connected, and operator sign-in for a console that
 * has no token of its own.
 *
 * - `GET` tells the browser which of the three modes it is in. It names the
 *   gateway's host and nothing else.
 * - `POST { token }` checks an operator's token with the gateway and keeps
 *   it in an HttpOnly cookie, out of reach of page scripts. It is refused
 *   when `NAV_GATEWAY_ADMIN_TOKEN` is set: that console never takes a token
 *   from a browser.
 * - `DELETE` signs the operator out.
 */

import type { NextRequest } from 'next/server';

import { gatewayEnv, isSameOrigin, problem, TOKEN_COOKIE } from '@/lib/server/gateway-env';
import type { ConsoleConnection } from '@/lib/types';

export const dynamic = 'force-dynamic';

const COOKIE_MAX_AGE_S = 8 * 3600;

function cookie(request: NextRequest, value: string, maxAge: number): string {
  const secure = request.nextUrl.protocol === 'https:' || request.headers.get('x-forwarded-proto') === 'https';
  return `${TOKEN_COOKIE}=${value}; Path=/api; HttpOnly; SameSite=Strict; Max-Age=${maxAge}${secure ? '; Secure' : ''}`;
}

export function GET(request: NextRequest): Response {
  const env = gatewayEnv();
  if (env === 'invalid') return problem(500, 'misconfigured', 'NAV_GATEWAY_URL is not an http(s) URL');
  const connection: ConsoleConnection =
    env === null
      ? { mode: 'preview' }
      : { mode: 'live', gateway: env.host, auth: env.token ? 'server' : 'operator', signed_in: Boolean(env.token ?? request.cookies.get(TOKEN_COOKIE)?.value) };
  return Response.json(connection, { headers: { 'cache-control': 'no-store' } });
}

export async function POST(request: NextRequest): Promise<Response> {
  const env = gatewayEnv();
  if (env === null || env === 'invalid') return problem(503, 'not_configured', 'no gateway is configured for this console');
  if (env.token) return problem(409, 'server_token', 'this console signs in with its own server-side token');
  if (!isSameOrigin(request)) return problem(403, 'cross_origin', 'this request did not come from the console');

  const body = (await request.json().catch(() => null)) as { token?: unknown } | null;
  const token = typeof body?.token === 'string' ? body.token.trim() : '';
  // The cookie value is sent back verbatim, so it has to be a plain token.
  if (!/^[\x21-\x7e]{1,512}$/.test(token) || /[;,"\\]/.test(token)) return problem(401, 'unauthorized', 'that operator token was not accepted');

  let check: Response;
  try {
    check = await fetch(`${env.url}/api/admin/session`, {
      headers: { authorization: `Bearer ${token}` },
      cache: 'no-store',
      signal: AbortSignal.timeout(10_000),
    });
  } catch {
    return problem(502, 'unreachable', `the gateway at ${env.host} could not be reached`);
  }
  if (check.status === 401) return problem(401, 'unauthorized', 'that operator token was not accepted');
  if (!check.ok) return problem(502, 'http_error', `the gateway answered ${check.status}`);
  return Response.json({ ok: true }, { headers: { 'cache-control': 'no-store', 'set-cookie': cookie(request, token, COOKIE_MAX_AGE_S) } });
}

export function DELETE(request: NextRequest): Response {
  if (!isSameOrigin(request)) return problem(403, 'cross_origin', 'this request did not come from the console');
  return Response.json({ ok: true }, { headers: { 'cache-control': 'no-store', 'set-cookie': cookie(request, '', 0) } });
}
