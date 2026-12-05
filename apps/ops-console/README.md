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
NEXT_PUBLIC_GATEWAY_URL=http://127.0.0.1:8787 npm run dev            # terminal 2
```

The console asks for an operator token and keeps it in `sessionStorage` for
that tab. It is never part of the bundle. The demo gateway prints the token it
accepts at startup. If the console is served from an origin other than
`localhost:3000`, add that origin to the gateway's `NAV_GATEWAY_CORS_ORIGINS`.

| Command | What it does |
| --- | --- |
| `npm run dev` / `build` / `start` | Next.js; the build type-checks |
| `npm run typecheck` | `tsc --noEmit` |
| `npm run test:helmert` | Holds the TypeScript Helmert solver to the gateway's own results |
| `npm run check:tokens` | Fails if `tokens.css` has drifted from `apps/web` |
| `npm run capture:seed` | Re-captures the preview snapshot from a demo gateway |

## The four views

1. **Station rollouts** (`/`). The signed catalog with its key id, ETag and
   cache policy; the signature is checked by the gateway and again in the
   browser with WebCrypto, against the key from the operator session. Upstream
   `v0200` health, with a banner while the gateway is serving last-known-good
   data. Each station's immutable `<sha256>.knznav`, alignment RMS, and a
   publish button. A demo gateway also offers a failover drill that makes its
   mock upstream fail.
2. **Helmert alignment inspector** (`/stations/{id}`). Solved
   `(tx, ty, scale, rotation_deg)`, the RMS residual against the 1.0 m gate,
   and two plots: residual vectors in plan view, exaggerated, and every residual
   from one origin at true scale against the gate ring. Click a point, or flip
   its switch in the table, to take it out of the solve and see the result. The
   gateway refuses to save an alignment that fails the gate, so the console
   does not offer to. Below it, the snap audit lists every legacy record that
   was not placed by the transform alone.
3. **Emergency overrides** (same page). One click takes an elevator or
   escalator out of service, with a TTL and a reason. The published
   `overlay.json` is shown beside it and refetched the way an app polls it, so
   the change is visible as clients will see it, next to its audit entry.
4. **Audit log** (`/audit`). Every publish, alignment and override, filterable
   by station, action and operator, with the hash chain's integrity.

## Layout

```
src/app/            routes: /, /stations/[stationId], /audit
src/components/     the views, the residual plot, the shell
src/lib/gateway.ts  GatewayClient: the live HTTP client
src/lib/preview/    the seeded in-memory client and its snapshot
src/lib/helmert.ts  the solver the preview uses
src/styles/         tokens.css (identical to apps/web) and ops.css
```

The console talks to the gateway only through `GatewayClient`. The live client
and the seeded one implement the same interface, so no view knows which it has.
