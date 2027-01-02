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
| Signed world index | `/cdn/world/index.json` | `public, max-age=300, must-revalidate` |
| Rail index | `/cdn/transit/index.json` | `public, max-age=300` |
| Signed timetables | `/cdn/transit/network/{railway}/{date}.json` | `public, max-age=3600` |
| Live trains | `/cdn/transit/live/{railway}.json` | `public, max-age=10, must-revalidate` |
| Signed platform calibration | `/cdn/transit/calibration/<package sha256>.json` | `public, max-age=300, must-revalidate` |
| World base map, building tiles | `/cdn/world/base/<sha256>`, `/cdn/world/tiles/<sha256>` | `public, max-age=31536000, immutable` |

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
| `NAV_GATEWAY_DATA_DIR` | Directory for published artifacts (atomic writes); unset keeps them in memory. Do not sync or serve its `private/`, and do not delete it: see [Trains](#trains) and [Platform calibrations](#platform-calibrations) |
| `NAV_GATEWAY_DB` | `memory` (default) or `sqlite:<path>` |
| `NAV_GATEWAY_ADMIN_TOKENS` | `actor=token,actor=token`; the actor is what the audit log records |
| `NAV_GATEWAY_SIGNING_KEY` | Ed25519 seed, 64 hex digits |
| `NAV_GATEWAY_CORS_ORIGINS` | Origins allowed to call the admin API from a browser; default `localhost:3000`. The Ops Console calls from its server and does not need one |
| `NAV_GATEWAY_V0200_BASE_URL`, `NAV_GATEWAY_V0200_API_USER_ID` | Default upstream |
| `NAV_GATEWAY_STATIONS` and `…__<STATION>` variants | Per-station upstreams (`aoba-north` → `…__AOBA_NORTH`) |
| `NAV_GATEWAY_WORLD_CONFIG` | JSON file with the world map's railway lines and non-indoor stations; see [The world index](#the-world-index) |
| `NAV_GATEWAY_TRANSIT_CONFIG` | JSON file with the rail feed and its entitlements; unset publishes no trains. See [Trains](#trains) |
| `NAV_GATEWAY_ODPT_KEY` | Consumer key of a registered or challenge feed. A public feed has none, and the file may not hold one |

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
   `overlay.json`, and re-signs `catalog.json` and `world/index.json`.
   `POST /api/admin/stations/{id}/withdraw` takes the station off both again.

Records whose wire coordinate is coarse (declared to 0.5 m or worse) are
snapped to the nearest canonical unit or walking-graph node, within 25 m. The
snap is locked to the record's floor and to its fare side. It never crosses
floors; if nothing is in reach on that floor the record keeps its Helmert
position and is listed in the snap audit instead.

> `rflag` in the upstream contract is the fare-zone flag (§3.6), not a floor.
> The floor comes from the record's floor code. The snap honours both locks.

## The world index

`world/index.json` is the [`world-index.v1`](../../schemas/world-index.v1.schema.json)
document behind the world map and its search. It is built from the same
packages as the catalog, in the same step, and carries the catalog's
`generated_at`. The envelope is the catalog's, `{ "world_index": …, "signature":
… }`, signed in the domain `"stanavi.world.v1\n"`. `artifacts::world_index::verify`
is the client-side check, and refuses an index older than the newest accepted.

| Field | Source |
| --- | --- |
| `footprint_e7` | `imdf/venue.geojson`, simplified from 1 m up until it has at most 64 points; the catalog bounds without one |
| `shell` | Lowest floor to ground, and ground to the top of the highest floor, in the package's height frame |
| `exits` | Exit POIs, or the graph's entrance nodes when the package names no exit |
| `facilities` | At most 80 POIs: lifts, toilets, information and ticket offices first |
| `lines`, `aliases`, `line_ids`, `station_codes` | `NAV_GATEWAY_WORLD_CONFIG` |
| `car_advice` | `true` while the published package has a published calibration that lets a client name a car; see [Platform calibrations](#platform-calibrations) |

An entry over 4,000 compressed bytes loses its least important facilities, then
outline detail down to 16 points, and only then lifts, toilets, information and
ticket offices; the publish report says so. Exits are never cut, and a station
that still does not fit is refused. So is an index over 400,000 compressed bytes.

`NAV_GATEWAY_WORLD_CONFIG` adds what the packages cannot know. It is read at
startup and takes effect at the next publish or withdrawal:

```json
{ "lines": [{ "line_id": "demo", "railway": "odpt.Railway:Synthetic.Demo", "name": { "ja": "架空線" }, "code": "X",
              "color_rgb": [0, 121, 194], "path_e7": [[[1500100000, 300000000], [1500255500, 300000000]]], "path_kind": "n02" }],
  "stations": [{ "station_id": "demo-b", "aliases": ["かくうびー"], "line_ids": ["demo"], "station_codes": ["X03"], "terrain_elev_m": 3.5,
                 "dot": { "name": { "ja": "架空B" }, "center_e7": [1500255500, 300000000] } }] }
```

`dot` shows the station, without an indoor map, for as long as it has no
publication; its entry may take 300 bytes. `terrain_elev_m` is compared with the
package's ground floor, and a difference over 2 m is a publish warning.

## Trains

`NAV_GATEWAY_TRANSIT_CONFIG` names one operator on one ODPT host, with a
redistribution review for each of the six datasets the gateway reads:

```json
{ "entitlements": [{ "id": "toei-train", "tier": "public", "operator": "odpt.Operator:Toei", "dataset": "train",
                     "licence": "CC-BY-4.0", "attribution_id": "toei", "may_redistribute_normalized": true, "checked_on": "2027-01-01" }],
  "gtfs_path": "/var/lib/nav-gateway/toei-gtfs.zip", "calendar_ids": { "0": "odpt.Calendar:Weekday" }, "rollover_s": 10800 }
```

The datasets are `railway`, `station`, `train_timetable`, `gtfs`, `train` and
`train_information` (the example lists one). If one is missing or may not be
redistributed, the feed is off: the gateway starts without trains and removes
the rail files of an earlier run. Station files and calibrations stay. An
unreadable file, or a key that does not fit the tier, stops the start.

The index, timetables and live trains are served only when they come from the
operator, host and credit configured now. Anything else is a 404, also when its
file could not be removed.

Two jobs run on their own timers, apart from the overlay refresh:

- **Timetables**, at startup and when a service day ends. One
  [`transit-network.v1`](../../schemas/transit-network.v1.schema.json) per
  railway for yesterday, today and tomorrow, signed in the domain
  `"stanavi.transit.v1\n"`. A failed run is repeated after 1 minute, and up to
  an hour later each time.
- **Live trains**, every 20 s ± 10 %. One request covers all railways, and
  clients never cause one. After a failed poll the wait doubles, up to 5 minutes.

`transit/index.json` is `{ "schema": "transit-index.v1", "railways": [{ "slug",
"railway", "service_dates", "attribution_id" }] }`. `slug` is the name in the
paths (`odpt.Railway:Toei.Asakusa` → `toei-asakusa`). `service_dates` leaves out
service days that are over.

A [`transit-live.v1`](../../schemas/transit-live.v1.schema.json) document is not
signed. When it cannot be renewed it keeps its trains and their `observed_at`:
with `upstream: "down"` after a failed poll, and `"degraded"` when more than half
of the railway's trains were unusable. `live_seq` and `generated_at_unix_ms`
always rise, also across restarts and while a feed is off. Only a
demo gateway without a database or a data directory starts again from 1.

Trains name stations by position, and a client may hold a timetable for as long
as its service day lasts. So a railway's station list only grows at the end: a
station the operator removes keeps its place, and one it adds goes last.
`private/transit/{railway}.json` in the store records that list and the last
`live_seq`. It is written before the files that depend on it, never served, and
kept when the feed is off. The database holds the same list, so either one is
enough after a restart. Outside demo mode the gateway refuses to start with a
rail feed and neither of them.

A feed is one operator, host tier and credit. Another feed continues the
`live_seq` of a railway and takes over none of its data. The list then starts
again with the new feed's stations, and until the old timetables expire, trains
at a position that used to mean another station are left out.

The feed that started last owns the rail files. A gateway still running with
another one, or with one that was switched off since, notices at its next write,
writes nothing, and serves no rail files until it is restarted.
One that could not write when it started takes over later only if no other feed
did in the meantime. Trains seen before a feed was switched off are not shown
again when it returns, also when their file could not be removed.

Gateways that share a data directory take turns writing rail files, through a
lock on `private/transit/.lock`, so none replaces a newer live document with an
older one. The file system must support `flock` between them.

## Platform calibrations

A [`transit-calibration.v1`](../../schemas/transit-calibration.v1.schema.json)
document says where the trains stop along a platform. It belongs to one package,
by the SHA-256 of its bytes, so a new export of a station starts without one.

1. **Upload.** `POST /api/admin/stations/{id}/calibrations` takes the document
   and runs the load-time checks of `knz-transit` against the stored package it
   names, which need not be published yet. One bad face refuses the upload, and
   `detail.rejected` names the face and the fault. So do a fraction, an unknown
   field, and, outside demo mode, synthetic evidence. Nothing is public yet.
2. **Review.** `GET …/calibrations/{package_sha256}/{calibration_seq}` returns
   the document, the tier of each face and formation, and what clients will not
   be able to say. The reviewer may be the operator who uploaded it; the audit
   log names both.
3. **Publish.** `POST …/publish` checks it again, signs `{ "transit": …,
   "signature": … }` in the domain `"stanavi.transit.v1\n"`, and writes
   `transit/calibration/{package_sha256}.json`. The same release sets
   `car_advice` in the world index, if the station is published with that package.
   A calibration whose trains all stop at unknown positions is published without it.
4. **Withdraw.** `POST …/withdraw` removes the file and clears `car_advice`.
   A client that already holds the file keeps it for up to 5 minutes.

`calibration_seq` only rises for a package. An upload needs a higher one than
every upload before it, and once a seq is published the lower ones never can be.
To go back to an older survey, upload it again under a new seq. A withdrawn
calibration may be published again until a later one has been.

`private/calibration/{package_sha256}.json` in the store records the calibration
released last for a package, also when it is withdrawn. It is never served. The
gateway signs it in the domain `"stanavi.calibration-record.v1\n"`, so an edited
record counts as one that cannot be read. One that another key signed counts as
gone: after a change of keys the database says what was released. A database
that is behind it, because it started empty or came from a backup, catches up
before the next release, upload or refresh, and the audit log says
`calibration.restored`. So neither loses a seq that clients have seen. A seq
that the store has as withdrawn stays withdrawn, whatever a database says and
whatever the clocks of two gateways say, until somebody publishes it again. For
the same reason, such a publish has to be repeated if it is interrupted before
it gets to the record. A calibration can be published or withdrawn only once the
last change to its package is on that record.

If the record cannot be read or is gone, the signed public file counts: what it
says is published, also if a database has that seq as withdrawn, and the record
is written again. The file counts as well if it has another document than the
record under the same seq, so clients never get two. It does not say when it was
published or by whom. The new record is therefore a publication by `nav-gateway`
at the time of the repair, later than every release before it, and each database
takes it over; the audit log keeps who published it first. A damaged record
without such a file leaves no telling which seqs are spent, as after a
withdrawal: the files of that package are then left as they are, and its
uploads, publishes and withdrawals fail with 500 until somebody restores the
record, or deletes it to start over. Other packages are not held up.

Gateways that share a data directory take turns with releases, through a lock on
`private/calibration/.lock`, and read what is on record only once they have it.
Startup and every refresh compare the store with the record: a calibration file
that is missing or not the published one is written again, and a withdrawn one
is removed, whatever state other stations are in. The packages to compare come
from the store as well as the database, so an empty database does this too.

Outside demo mode a calibration with synthetic evidence is never served, also
when a demo published it into the same database and store with the same key. The
route answers 404 at once, and the first refresh removes the file and clears
`car_advice`.

| Code | Status | Meaning |
| --- | --- | --- |
| `calibration_refused` | 422 | Not the format, another station's, or a face failed a check |
| `unknown_package` | 422 | The package is not in the store, or not this station's |
| `calibration_stale` | 409 | The seq is not newer than the package's last one |
| `calibration_not_published` | 409 | There is nothing to withdraw |
| `unknown_calibration` | 404 | No such package and seq on record |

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
- **The catalog, the world index, timetables and calibrations are signed.**
  Ed25519 over a domain-separated canonical JSON of the document, so a signature
  for the catalog never passes for the index or for a rail document.
  `signing::verify_catalog` is the client-side check; a changed byte, a swapped
  package hash, an unknown key or a missing signature fails.
- **A release happens whole or not at all.** A publish or a withdrawal, of a
  station or of a calibration, changes the signed files, the record of it and
  the audit log together. The files are staged first, the database commits, and
  only then can clients read them, so nobody sees a release that is not on
  record. If the process stops or the store fails after the commit, the request
  fails but the change stands: the gateway finishes the release at startup and
  at every refresh, from the directory it recorded with the publication, which
  goes out before the catalog that lists it. Each release is built from what
  every station last published, never from an upload still waiting for its
  publish, and is newer than all before it even when the clock steps back.
- **The newest signed release in the store counts.** The database only adds a
  change to a station that follows what the store has of it. Each publication
  and withdrawal has a revision, a hash over the one before it and a random
  number, so no two are the same, and the database keeps them all. So no clocks
  are compared. A database from a backup, an empty one or another gateway's
  cannot bring back an older package or drop a station. A change that was
  recorded and then interrupted is finished even if another gateway made a
  release in between, but not once that gateway has published or withdrawn the
  same station. `private/release.json` is the signed catalog together with the
  revision of every station. It goes out first and is never served; from it a
  gateway with an empty database can finish a release that was interrupted.
  Should it be lost, a station that is not in the catalog counts as withdrawn up
  to the time of that catalog.
- **An upgrade finishes what the earlier version did not.** Before there were
  revisions, a store had no `private/release.json`. If the catalog there still
  has the very publication that the database has as withdrawn, the station goes
  off the catalog and the map. If it has an earlier one than the database, the
  last change in the database is released.
- **Startup and every refresh repair the catalog and the world index** if one is
  missing or they belong to different releases, with any number of published
  stations. A station whose archive was lost is off the map, or only its
  configured dot, until the archive is there again. Only releases signed with the
  gateway's own key count.
- **A publish never undoes a newer one.** If the station was published,
  withdrawn, uploaded or aligned again while the upstream was being fetched,
  even if it then looks as it did before, the publish is refused with 409
  `publish_overtaken` and no file changes. So is a publish of a package that was
  uploaded before the station's last publication or withdrawal, when the
  database does not know of that one, as after a backup. Upload the package
  again if it is meant. A withdrawal is refused in the same way if the station
  was published or withdrawn since by another database: publish it from there
  first. Until then, the admin API of such a database shows its own older
  publication; the catalog is right.
- **Only a package that clients can download is published.** The archive is read
  and hashed once more after the upstream fetch. If it is gone the publish is
  refused with 422 `unknown_package`, if it is damaged with `package_refused`,
  and the last release stands. Uploading the package again replaces the file.
- **The overlay is `knz-core`'s own format.** `overlay.json` is the document
  `knz_core::routing::overlay` parses: outages by `asset_id`, escalator
  direction flips, crowd multipliers, train-operation banners, `generated_at`
  and `valid_until`. `tests/overlay_roundtrip.rs` fetches it over HTTP and
  applies it to a `NavSession`.
- **Upstream outages do not take the CDN down.** A failed or timed-out fetch
  marks the upstream degraded and the gateway keeps publishing from its
  last-known-good snapshot. Emergency overrides belong to the gateway, so they
  keep working throughout. A station with no good snapshot yet is not published.
- **Every change is on the record.** Publishes, alignments, calibrations and
  overrides go to an append-only audit log in which each entry hashes the one
  before it. The database enforces it too: triggers on `audit_log` reject
  `UPDATE` and `DELETE` (and `TRUNCATE` on PostgreSQL, `INSERT OR REPLACE` on
  SQLite), so a bug elsewhere in the gateway cannot rewrite history. Someone
  with direct write access to the database can drop a trigger; the hash chain is
  what shows that they did.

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
| `POST /stations/{id}/withdraw` | Take the station off the catalog and the world map |
| `GET`, `POST /stations/{id}/calibrations` | Every calibration and its status; upload one for review |
| `GET /stations/{id}/calibrations/{package_sha256}/{calibration_seq}` | Review one: the document, its tiers and its gaps |
| `POST /stations/{id}/calibrations/{package_sha256}/{calibration_seq}/publish` | Sign and publish it |
| `POST /stations/{id}/calibrations/{package_sha256}/{calibration_seq}/withdraw` | Take it away from clients |
| `GET /catalog`, `GET /audit` | Signature status; the filterable audit log |

## Storage

`migrations/*.sql` is the PostgreSQL schema: stations, Helmert alignments,
emergency overrides, publications and their directories, calibrations, the audit
log, and the last overlay stamp `(generated_at, overlay_seq)` per station, so a
restarted gateway continues the overlay sequence even onto an empty snapshot
store. The last live stamp per railway and the last release timestamp are kept
for the same reason. The crate ships two repositories behind the `Repository`
trait, an in-memory one and an embedded SQLite one, so it runs with no
infrastructure. A unit test keeps the SQLite schema and the PostgreSQL
migrations column-for-column in step. The migrations `0001` to `0010` apply in
order on PostgreSQL 17, which was checked by hand and is not part of the tests.
There is no PostgreSQL-backed `Repository` yet.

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
| `secret_leak` | `apiUserId`, the upstream URL and the ODPT key appear nowhere |
| `public_surface` | Twelve `GET` routes and their cache headers, no upload endpoints, admin auth, CORS |
| `world_index` | World index against its schema, `knz-core` and the packages; signing domain, withdrawal, rollback, size limits |
| `release_consistency` | Failed writes, failed audit entries, interruptions and clock steps never leave the files, publications and audit log apart |
| `calibration` | Upload, review, signature and `car_advice`; every load-time check, `calibration_seq`, new packages, withdrawal, interrupted releases, two gateways, overtaken publishes, backups, empty databases, damaged records, lost files, a demo's leftovers |
| `transit` | ODPT rows → network and live documents: calendars, midnight, train numbers, entitlements |
| `transit_live` | Poll rate and back-off, `live_seq`, two gateways, station lists, refused documents, slow feeds, signatures, half-written and read-only stores, lost records, switching a feed, its tier or its operator |
| `workspace_isolation` | `knz-core`, `knz-ffi`, `knz-position`, `knz-scene` and `knz-render` pull in no async runtime, HTTP, SQL or TLS crate |
