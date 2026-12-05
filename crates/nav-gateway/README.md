# nav-gateway

The Sta.Navi strangler gateway and CDN publisher (ADR-04). It sits in front of
the legacy `v0200` station-guide API, takes what is still worth keeping from
it, and publishes static, cacheable artifacts that the apps read from a CDN:

| Artifact | Route | `Cache-Control` |
| --- | --- | --- |
| Station package | `/cdn/packages/<sha256>.knznav` | `public, max-age=31536000, immutable` |
| Signed catalog | `/cdn/catalog.json` | `public, max-age=60, stale-while-revalidate=300, stale-if-error=86400` |
| Directory | `/cdn/stations/{id}/directory.json` | `public, max-age=300, stale-while-revalidate=600, stale-if-error=86400` |
| Overlay | `/cdn/stations/{id}/overlay.json` | `public, max-age=15, must-revalidate` |

Every artifact carries a strong `ETag` (its SHA-256) and answers
`If-None-Match` with `304`. Together with `/healthz` those are the only public
routes, and all of them are `GET`. The gateway has no endpoint that accepts a
user's position, route or telemetry; `tests/public_surface.rs` holds it to that.

Everything in this crate's code, fixtures and tests is synthetic: the stations
(`桜町中央 / Sakuramachi Central`, `青葉北 / Aoba North`), their lines and shops,
the coordinates, and the placeholder upstream at `https://api.example.invalid`.

## Run it

```bash
export CARGO_TARGET_DIR=/tmp/nav-gateway-target   # anywhere with room
NAV_GATEWAY_DEMO=1 cargo run -p nav-gateway       # http://127.0.0.1:8787
```

Demo mode starts an in-process mock of the upstream, rolls out the two
synthetic stations against it, and accepts the operator token it prints at
startup. Point the Ops Console at it (`apps/ops-console`): the console's server
holds the token and proxies the admin API, so a browser never sees it.

Outside demo mode the gateway refuses to start without admin tokens and a
signing key:

| Variable | Meaning |
| --- | --- |
| `NAV_GATEWAY_BIND` | Listen address; default `127.0.0.1:8787` |
| `NAV_GATEWAY_DATA_DIR` | Directory for published artifacts (atomic writes); unset keeps them in memory |
| `NAV_GATEWAY_DB` | `memory` (default) or `sqlite:<path>` |
| `NAV_GATEWAY_ADMIN_TOKENS` | `actor=token,actor=token`; the actor is what the audit log records |
| `NAV_GATEWAY_SIGNING_KEY` | Ed25519 seed, 64 hex digits |
| `NAV_GATEWAY_CORS_ORIGINS` | Origins allowed to call the admin API from a browser; default `localhost:3000`. The Ops Console calls from its server and does not need one |
| `NAV_GATEWAY_V0200_BASE_URL`, `NAV_GATEWAY_V0200_API_USER_ID` | Default upstream |
| `NAV_GATEWAY_STATIONS` and `…__<STATION>` variants | Per-station upstreams (`aoba-north` → `…__AOBA_NORTH`) |

## How a station is published

1. **Package.** `PUT /api/admin/stations/{id}/package` uploads the `.knznav`.
   `knz-core` opens it with full member verification; its SHA-256 becomes its
   immutable CDN name.
2. **Alignment.** The upstream draws each station in its own `EPSG:3857`
   frame. Control points pair a drawing coordinate with the package's canonical
   one, and a least-squares 2D Helmert transform `(tx, ty, scale, rotation)`
   carries one onto the other. The path is closed-form and PROJ-free:
   `EPSG:3857 → WGS84 → ECEF → local ENU` about the package anchor.
   **An alignment whose RMS residual is not under 1.0 m is refused** when it is
   saved, again when it is published, and by a `CHECK` in the schema.
3. **Publish.** `POST /api/admin/stations/{id}/publish` fetches the upstream,
   normalises it, places every record, writes `directory.json` and
   `overlay.json`, and re-signs `catalog.json`.

Records whose wire coordinate is coarse (declared to 0.5 m or worse) are
snapped to the nearest canonical unit or walking-graph node, within 25 m. The
snap is locked to the record's floor and to its fare side. It never crosses
floors; if nothing is in reach on that floor the record keeps its Helmert
position and is listed in the snap audit instead.

> `rflag` in the upstream contract is the fare-zone flag (§3.6), not a floor.
> The floor comes from the record's floor code. The snap honours both locks.

## What the gateway guarantees

- **The upstream stays behind the gateway.** `apiUserId` and the base URL come
  only from the environment, live in a `Secret` type that cannot be printed or
  serialised, and never reach a response, an artifact, the audit log, the
  database or a log line. HTTP-client crates are capped at `WARN` whatever
  `RUST_LOG` says, because their `TRACE` output names the host.
  `tests/secret_leak.rs` drives the whole API with sentinel values and searches
  every byte the gateway produced. A `Secret` wipes its bytes when it is
  dropped (`zeroize`), as does the signing seed while it is parsed.
- **Admin tokens are compared in constant time.** The gateway keeps only a
  SHA-256 digest of each token and compares digests with `subtle`, against
  every operator, without stopping at the first match.
- **Nothing of `v0200` reaches a client.** `directory.json` has bilingual name
  objects, package `level_id`s, structured hours and spelled-out fare areas.
  The provider is one implementation of `UpstreamProvider`; a `vNext` upstream
  is another, with no change to the artifacts.
- **The catalog is signed.** Ed25519 over a domain-separated canonical JSON of
  the catalog. `signing::verify_catalog` is the client-side check; a changed
  byte, a swapped package hash, an unknown key or a missing signature fails.
- **The overlay is `knz-core`'s own format.** `overlay.json` is the document
  `knz_core::routing::overlay` parses: outages by `asset_id`, escalator
  direction flips, crowd multipliers, train-operation banners, `generated_at`
  and `valid_until`. `tests/overlay_roundtrip.rs` fetches it over HTTP and
  applies it to a `NavSession`.
- **Upstream outages do not take the CDN down.** A failed or timed-out fetch
  marks the upstream degraded and the gateway keeps publishing from its
  last-known-good snapshot. Emergency overrides belong to the gateway, so they
  keep working throughout. A station with no good snapshot yet is not published.
- **Every change is on the record.** Publishes, alignments and overrides go to
  an append-only audit log in which each entry hashes the one before it. The
  database enforces it too: triggers on `audit_log` reject `UPDATE` and
  `DELETE` (and `TRUNCATE` on PostgreSQL, `INSERT OR REPLACE` on SQLite), so a
  bug elsewhere in the gateway cannot rewrite history. Someone with direct
  write access to the database can drop a trigger; the hash chain is what
  shows that they did.

## Admin API

`/api/admin/*`, bearer token required. Errors are
`{ "error": { "code", "message", "detail"? } }`.

| Route | Purpose |
| --- | --- |
| `GET /session` | The operator behind the token, and the catalog's public key |
| `GET /stations`, `GET /stations/{id}` | Rollout state, upstream health, levels and assets |
| `PUT /stations/{id}/package` | Upload a `.knznav` (creates the station) |
| `PUT /stations/{id}/maps` | Floor-code and fare-zone maps |
| `GET`, `PUT /stations/{id}/alignment` | Saved control points and solve; save a new version |
| `POST /stations/{id}/alignment/test` | Solve without saving |
| `GET`, `POST /stations/{id}/overrides` | Emergency overrides: outage, direction or congestion, with TTL and reason |
| `DELETE /stations/{id}/overrides/{override_id}` | Clear one |
| `POST /stations/{id}/publish` | Publish |
| `GET /catalog`, `GET /audit` | Signature status; the filterable audit log |

## Storage

`migrations/*.sql` is the PostgreSQL schema: stations, Helmert alignments,
emergency overrides, publications, the audit log, and the last overlay stamp
`(generated_at, overlay_seq)` per station, so a restarted gateway continues the
overlay sequence even onto an empty snapshot store. The crate ships two
repositories behind the `Repository` trait, an in-memory one and an embedded
SQLite one, so it runs with no infrastructure. A unit test keeps the SQLite
schema and the PostgreSQL migrations column-for-column in step. The migrations
have not been run against a PostgreSQL server here, and there is no
PostgreSQL-backed `Repository` yet.

## Tests

```bash
cargo test -p nav-gateway
```

| Suite | Holds the gateway to |
| --- | --- |
| `helmert_gate` | The solver, and the 1.0 m gate at save and at publish |
| `snap_floor_lock` | Snaps never cross a floor or a fare line |
| `publish_pipeline` | Signed catalog, tamper rejection, cache headers, directory normalisation |
| `overlay_roundtrip` | Published `overlay.json` → `knz_core::NavSession` → `StepFreeBlockedByOutage` |
| `failover` | 503, timeout and unreachable upstream: last-known-good keeps serving |
| `secret_leak` | `apiUserId` and the upstream URL appear nowhere |
| `public_surface` | Five `GET` routes, no upload endpoints, admin auth, CORS |
| `workspace_isolation` | `knz-core`, `knz-ffi`, `knz-position`, `knz-scene` and `knz-render` pull in no async runtime, HTTP, SQL or TLS crate |
