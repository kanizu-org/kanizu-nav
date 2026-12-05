# Sta.Navi Ops Console

The operator's view of [`nav-gateway`](../../crates/nav-gateway): what the CDN
is serving, whether it can be trusted, and the few things an operator may
change. Next.js App Router and TypeScript, styled with the Sta.Navi tokens.

Everything it shows in preview mode is synthetic: `桜町中央 / Sakuramachi
Central`, `青葉北 / Aoba North`, their lines, shops and coordinates.

## Run it

```bash
cd apps/ops-console
npm install
npm run dev                      # http://localhost:3000, seeded preview
```

With no gateway configured the console runs on a snapshot captured from the
demo gateway. Every flow works and resets on reload.

Against a running gateway:

```bash
NAV_GATEWAY_DEMO=1 cargo run -p nav-gateway                          # terminal 1

NAV_GATEWAY_URL=http://127.0.0.1:8787 \
NAV_GATEWAY_ADMIN_TOKEN=stanavi-demo-ops-token npm run dev           # terminal 2
```

The demo gateway prints the token it accepts at startup. `.env.example` lists
both variables; copy it to `.env.local`.

| Command | What it does |
| --- | --- |
| `npm run dev` / `build` / `start` | Next.js; the build type-checks |
| `npm run typecheck` | `tsc --noEmit` |
| `npm run test:helmert` | Holds the TypeScript Helmert solver to the gateway's own results |
| `npm run test:logic` | Holds outage precedence, audit wording (JA + EN) and token checks to the gateway's behaviour |
| `npm run check:tokens` | Fails if `tokens.css` has drifted from `apps/web` |
| `npm run capture:seed` | Re-captures the preview snapshot from a demo gateway |

## How it reaches the gateway

The browser never calls the gateway and never holds the admin token. It calls
the console's own server, and the server calls the gateway:

```
browser ── /api/gw/api/admin/… ──▶ console server ── Authorization: Bearer … ──▶ nav-gateway
        ── /api/gw/cdn/…       ──▶                ── (no credentials)       ──▶
```

Both variables are read on the server at request time. Neither has a
`NEXT_PUBLIC_` prefix, so neither is compiled into the bundle, and one build
serves all three modes:

| `NAV_GATEWAY_URL` | `NAV_GATEWAY_ADMIN_TOKEN` | Mode |
| --- | --- | --- |
| unset | — | **Preview.** Seeded snapshot in the browser; `/api/gw/*` answers 503 |
| set | set | **Live.** The server adds the token to every admin request |
| set | unset | **Live, operator sign-in.** For development: each operator enters their own token |

`GET /api/session` tells the page which mode it is in. It returns the gateway's
host for the top bar and nothing else about the configuration.

The proxy (`src/app/api/gw/[...path]/route.ts`):

- forwards `api/admin/…` and, for `GET` only, `cdn/…`; any other path, and any
  path segment outside `[A-Za-z0-9._-]`, is a 404;
- discards an `Authorization` header sent by the browser;
- refuses a non-`GET` request that did not come from the console's own origin
  (`Sec-Fetch-Site`, or `Origin` against `Host`), so another site cannot spend
  the server's token;
- caps request bodies at 1 MiB and upstream calls at 30 s, and does not follow
  redirects. The console uploads no packages; `PUT …/package` is done against
  the gateway directly.

In operator sign-in mode the token goes once to `POST /api/session`, which
checks it against the gateway and stores it in an `HttpOnly`,
`SameSite=Strict` cookie scoped to `/api` for eight hours. Page script cannot
read it. `Sign out` appears in the top bar in this mode only.

> **Who is the operator in live mode?** With a server-side token, everyone who
> can open the console acts as that token's operator, and the audit log records
> that one name for all of them. Put the console behind your SSO or network
> boundary; it does no user authentication of its own. Give each deployment its
> own entry in the gateway's `NAV_GATEWAY_ADMIN_TOKENS` so the audit log at
> least says which console acted.

## The three screens

1. **Rollouts** (`/`). A four-cell status strip: catalog, upstream, overrides
   and audit chain. `Catalog details` discloses the gateway's self-check, the
   Ed25519 verification repeated in the browser with WebCrypto, the key id,
   ETag and cache policy. Below it, one line per station: package hash, RMS,
   upstream, overrides, last publish. `Publish` becomes the primary button only
   when a station has unpublished changes, and a station that cannot be
   published says why on its own row. While the gateway is serving
   last-known-good data a failover strip leads the page. A demo gateway also
   offers a failover drill, in a toolbar marked `MOCK`.
2. **Station** (`/stations/{id}`). On the left the residual plot, with a
   readout bar that keeps the last point you touched, then one ruled strip of
   solve parameters (RMS against the 1.0 m gate, max |r|, n, tx, ty, scale,
   rotation) and the control points. Flip a point's switch to take it out of
   the solve; `Save v{n}` stores the result, and `Publish` waits for the save.
   The gateway refuses an alignment that fails the gate, so the console does
   not offer to save one. On the right, emergency overrides: arm an outage or
   an escalator reversal, pick an expiry, give a reason, publish. It takes
   effect at once and can be undone for ten seconds. `What riders get` shows
   the published `overlay.json` as clients will read it. The snap audit below
   lists every legacy record with the floor, fare side and outcome of its snap.
3. **Audit log** (`/audit`). Every publish, alignment and override, with the
   hash chain's state in the header. Filter by station, action and operator;
   open a row for its details and both hashes.

The console is in English or Japanese (`JA | EN` in the top bar; the choice is
kept in `localStorage`). Every string is in `src/lib/strings.ts`.

| Key | Does |
| --- | --- |
| `j` / `k` | Move between rows |
| `Enter` | Open the station, or expand the row |
| `/` | Focus the audit log's operator filter |
| `Esc` | Cancel an armed override, close an expanded row, leave a field |

## Design rules

`src/styles/ops.css` holds the console's own tokens on top of the shared
`tokens.css`. The rules it keeps:

- Sunlit-paper ground, teal ink for actions, JIS Z 9103 safety colours for
  state. No shadows. Corners of 2 px. Regions are separated by hairline rules
  and space, not by boxes: at most two bordered regions on a screen, none
  nested.
- State is an 8 px square lamp and a word. A pill is reserved for two things:
  global failover and a broken audit chain.
- Barlow 600 with tabular figures for every measurement, IBM Plex Mono for
  hashes, ids and raw JSON, M PLUS 2 for prose. Four sizes: 24, 17, 14, 11.

## Layout

```
src/app/                    routes: /, /stations/[stationId], /audit
src/app/api/gw/[...path]/   the proxy to the gateway
src/app/api/session/        mode, and operator sign-in
src/lib/server/             reads the gateway environment; server only
src/components/             the screens, the residual plot, the shell
src/lib/gateway.ts          GatewayClient: the live client, through /api/gw
src/lib/preview/            the seeded in-memory client and its snapshot
src/lib/strings.ts          every string, in English and Japanese
src/lib/helmert.ts          the solver the preview uses
src/styles/                 tokens.css (identical to apps/web) and ops.css
```

The screens talk to the gateway only through `GatewayClient`. The live client
and the seeded one implement the same interface, so no screen knows which it
has.
