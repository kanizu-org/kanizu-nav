/*
 * knz_ffi.h — C ABI of the Sta.Navi shared core (crate `knz-ffi`).
 *
 * Feature `c-abi` (default) provides packages, sessions and positioning.
 * Feature `render` adds the map view, knz_map_*; define KNZ_FFI_RENDER
 * before including this header when linking a library built with it.
 *
 * Conventions
 *   - Fallible functions return a KnzStatus and write UTF-8 JSON (not
 *     NUL-terminated) into `out`: the result on KNZ_OK, an error object
 *     {"code": "...", "message": "..."} otherwise. Release with knz_buffer_free.
 *     `out` may be NULL when the caller does not want the JSON.
 *   - Every out-parameter is zeroed before anything else happens. After a
 *     failure the caller holds NULL handles, zeroed structs and (unless it
 *     carries the error) a zeroed KnzBuffer: nothing stale, nothing
 *     uninitialised, and knz_buffer_free on it is always safe.
 *   - Strings passed in are NUL-terminated UTF-8.
 *   - A (pointer, length) pair may be (NULL, 0). NULL with a non-zero length
 *     is "invalid_argument". A length above the limits below is
 *     "payload_too_large"; in both cases not one byte is read.
 *   - Structs that may grow start with `struct_size`: set it to sizeof(the
 *     struct) before the call. The library reads and writes no further than
 *     the smaller of that and its own size, and refuses a struct too small
 *     for the fields of this ABI version.
 *   - KnzPackage is immutable and may be used from any thread. KnzSession
 *     serialises its own calls. KnzMap serialises its own calls on a lock of
 *     its own and never takes the session's: a route being planned on one
 *     thread cannot hold up a frame on another.
 *   - The core never reads a clock: calls that depend on overlay freshness
 *     carry "now_unix_ms" in their JSON payload, positioning inputs carry
 *     the platform's "timestamp_ms", and a frame is advanced by `dt_s`.
 *   - Non-finite floats (NaN, ±inf) never reach the model: a gesture or a
 *     time step carrying one is ignored, a viewport carrying one is refused.
 */
#ifndef KNZ_FFI_H
#define KNZ_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* 2: `struct_size` on growable structs, out-parameters zeroed on entry,
 *    (NULL, n > 0) payloads refused, knz_map_* (feature `render`).
 * 3: a frame's KnzLabelAnchor records may be host markers (KNZ_LABEL_MARKER,
 *    "map.set_markers"); they lead the buffer. Record layouts are unchanged.
 * 4: 2D-first progressive open: KnzFrameOut grows from 72 to 88 bytes with
 *    progressive load state (load_stage, active_floor_3d, ready_floors_count,
 *    total_floors_count, floors_3d_mask, floors_plan_mask, load_i).
 *    KnzLabelAnchor stays 20 bytes.
 * 5: live 3D cutaway PiP: KnzFrameOut grows from 88 to 96 bytes with PiP
 *    status (pip_flags, pip_transition_index) and `map.set_pip`.
 *    KnzLabelAnchor stays 20 bytes. */
#define KNZ_ABI_VERSION 5u

typedef int32_t KnzStatus;
#define KNZ_OK 0
#define KNZ_ERROR 1 /* `out` holds {"code", "message"} */
#define KNZ_PANIC 2 /* internal invariant broke; handles remain valid */

/* How much of the archive to hash at open time. */
#define KNZ_VERIFY_FULL 0u  /* every member: use when a file first arrives */
#define KNZ_VERIFY_INDEX 1u /* content hash + parsed entries: trusted reopen */
#define KNZ_VERIFY_NONE 2u  /* structure and CRC-32 only */

/* Largest archive knz_package_open_bytes copies (512 MiB); map anything
 * larger from disk with knz_package_open. */
#define KNZ_MAX_PACKAGE_BYTES ((size_t)512 << 20)
/* Largest JSON payload knz_session_call / knz_map_call read (16 MiB). */
#define KNZ_MAX_CALL_BYTES ((size_t)16 << 20)

typedef struct KnzPackage KnzPackage;
typedef struct KnzSession KnzSession;

/* Owned by the library; release with knz_buffer_free. */
typedef struct KnzBuffer {
  uint8_t *ptr;
  size_t len;
  size_t cap;
} KnzBuffer;

/* Borrowed view into a package's archive memory. */
typedef struct KnzSlice {
  const uint8_t *ptr;
  size_t len;
  uint64_t file_offset; /* position in the .knznav file */
  uint8_t aligned;      /* file_offset % 64 == 0 */
} KnzSlice;

uint32_t knz_abi_version(void);

/* Memory-maps `path`. On KNZ_OK, *out_package is a new handle and `out`
 * holds the package info JSON. The file must stay unmodified while open. */
KnzStatus knz_package_open(const char *path, uint32_t verify, KnzPackage **out_package, KnzBuffer *out);

/* Opens from memory; `data` is copied once and remains the caller's.
 * `len` above KNZ_MAX_PACKAGE_BYTES is refused before the copy. */
KnzStatus knz_package_open_bytes(const uint8_t *data, size_t len, uint32_t verify, KnzPackage **out_package, KnzBuffer *out);

KnzPackage *knz_package_clone(const KnzPackage *package);
void knz_package_free(KnzPackage *package);
uint64_t knz_package_generation(const KnzPackage *package);

/* `what`: "info" | "pois". */
KnzStatus knz_package_describe(const KnzPackage *package, const char *what, KnzBuffer *out);

/* Zero-copy GLB access. *out_slice stays valid until the last handle to the
 * package (and the last session or map using it) is freed. `out` is written
 * only on failure. */
KnzStatus knz_package_glb(const KnzPackage *package, const char *path, KnzSlice *out_slice, KnzBuffer *out);

/* A session pins its package: the package handle may be freed first. */
KnzSession *knz_session_new(const KnzPackage *package);
void knz_session_free(KnzSession *session);

/* Stages a newer package for `session` without disturbing the trip in
 * progress. `out` receives {"staged", "fence"}; "staged" is false when
 * `package` is not a newer load than the session already has. Swap it in
 * between trips with the "package.commit_staged" method. */
KnzStatus knz_session_stage_package(const KnzSession *session, const KnzPackage *package, KnzBuffer *out);

/*
 * Methods (payload → result), all JSON:
 *   "session.fence"            —                                   → {package_generation, overlay_revision}
 *   "session.prewarm_gpu"      {backend?: "auto" | "gles"}         → {started, backend}  spawns a one-shot
 *                                                                    background thread (at most once per backend)
 *                                                                    to pre-initialize the wgpu instance off the
 *                                                                    main thread (native `render` builds; added
 *                                                                    without an ABI bump)
 *   "package.commit_staged"    —                                   → {committed, fence}; on commit the fence moves to
 *                                                                    the new package, the active guidance ends, the
 *                                                                    position is forgotten, the traveller's own blocks
 *                                                                    carry over and the server overlay must be applied
 *                                                                    again
 *   "overlay.apply"            server overlay.json, verbatim       → apply report + fence
 *   "overlay.status"           {now_unix_ms}                       → {freshness, stale, age_ms, ...}
 *   "asset.block"              {asset_id}                          → {asset_id, blocked, fence}
 *   "asset.unblock"            {asset_id}                          → {asset_id, blocked, fence}
 *   "asset.clear_user_blocks"  —                                   → {fence}
 *                              "overlay.apply" and the three "asset.*" calls also replan an active trip
 *                              whose route crosses an asset now out of service (or one whose direction an
 *                              overlay sets) from the traveller's position, and then add
 *                              {nav, outcome, guidance? | refusal?} as "nav.set_options" does.
 *                              When no route is left the trip goes on "blocked" (see "nav.*" below) and the
 *                              reply carries "guidance": null. A change that opens a route for a blocked
 *                              trip replaces the block with it; one that does not adds nothing.
 *   "route.plan"               {from, to, profile, now_unix_ms, prefer_indoor?, min_width_m?,
 *                               fare_policy?, guidance?, labels?}
 *                              → {outcome: "route" | "step_free_blocked_by_outage" | "no_route",
 *                                 fence, stale_overlay_warning, ...}
 *                              With guidance (the default) a route becomes the active guidance: the one
 *                              tracked, scrubbed along, and drawn by every map of the session. A refusal
 *                              ends the active guidance. "guidance": false plans a preview and leaves the
 *                              trip in progress alone, whether the preview finds a route or is refused.
 *   "route.reroute_avoiding"   {asset_id | step_index, request}    → as "route.plan"
 *   "route.reverse"            {from?, to?, profile?, prefer_indoor?, min_width_m?,
 *                               fare_policy?, now_unix_ms, guidance?, labels?}
 *                              → as "route.plan" (profile-safe A* in reverse; never polyline flip; guidance defaults true)
 *   "route.warnings"           {now_unix_ms}                       → {stale_overlay_warning, width_unverified} for the
 *                                                                    active guidance: outage freshness at now_unix_ms and
 *                                                                    whether a required width is unstated on its route;
 *                                                                    no_active_route without one
 *   "route.clear"              —                                   → {fence}  ends the active guidance; its route
 *                                                                    leaves every map of the session
 *   "route.costs"              {to_each: {from, targets: [location]} | from_each: {origins: [location], to},
 *                               profile, now_unix_ms, prefer_indoor?, min_width_m?, fare_policy?}
 *                              → {fence, stale_overlay, rows: [{node_id, cost: {duration_s, distance_m} | null}]}
 *                              One row per target (to_each) or origin (from_each), in request order. Each cost
 *                              equals what "route.plan" returns for that pair; null where it returns no route.
 *                              to_each targets must share one fare zone (mixed_fare_zones otherwise).
 *                              Leaves the active guidance and trip alone.
 *   "search.query"             {text?, lang?, locale?, level_id?, category?, step_free_only?,
 *                               accessible_only?, fare_zone_id?, paid?, near?, rank_by_walking?, limit?}
 *                              → {fence, hits: [...], recovery?}
 *                              With rank_by_walking {from, profile?, prefer_indoor?, min_width_m?} each hit
 *                              carries walk_s, walk_m, outdoor_m, zone_relation ("same_zone" | "via_gate" |
 *                              "unreachable"), gate_crossings and via_gate; same-zone places rank first.
 *                              `recovery` (empty results only) never relaxes step_free_only/accessible_only.
 *                              `category` accepts a quick-chip id, canonical category or raw alias
 *                              (note: "cafe" maps to the keyword-gated Cafe quick-chip, not the broader "food" category).
 *                              `paid` is "all" | "paid" | "free" (or bool); no-op when has_zones is false.
 *                              Out-of-service lifts are demoted before `limit` applies.
 *                              `lang` is a BCP-47 UI language ("ja" | "en" | "zh-Hant" | "zh-Hans" | "ko";
 *                              zh-TW/zh-HK read as zh-Hant, other zh as zh-Hans, unknown as "en"). With it,
 *                              every hit (and staff desk) carries display: {lang, name, secondary_ja,
 *                              is_machine, is_generic, reading, short_name, category_name, level, building}.
 *                              secondary_ja is the Japanese physical-signage second line: set when the UI
 *                              is not Japanese and the shown name differs from the sign. Every `name` map
 *                              lists ja, en, zh-Hant, zh-Hans and ko already resolved, plus ja-Hira.
 *   "search.categories"        —                                   → {fence, has_zones, chips: [...], categories: [...]}
 *                              Ordered station quick-chips and full categories with {id, label: {ja, en}, icon_id, count}.
 *   "search.complete"          {text, lang?, locale?, level_id?, paid?, step_free_only?, accessible_only?,
 *                               rank_by_walking?, limit?, places?}
 *                              → {fence, completions: [{kind, id, label, icon_id, count, nearest_walk_s}], places}
 *                              Category completions above place hits.
 *   "search.nearest"           {categories, rank_by_walking?, lang?, locale?, level_id?, exact_level?, paid?,
 *                               step_free_only?, accessible_only?, limit?}
 *                              → {fence, position_known, groups: [{id, hero, count, same_zone_count,
 *                                 via_gate_count, step_free_blocked_by_outage, staff_assistance_pois, recovery?, hits}]}
 *                              Walking time from rank_by_walking.from, zone-aware; the hero is on the traveller's side of the gates.
 *   "station.info"             {lang?}                             → {fence, lang, station_id, name, levels, buildings}
 *                              Names as {text, secondary_ja, is_machine} resolved for lang (default "ja").
 *   "poi.get"                  {poi_id, lang?}                     → the POI with display (as search.query),
 *                                                                    keywords and readings
 *   "track.update"             {x, y | lon, lat, level_id?, accuracy_m?} → progress on the active guidance
 *   "track.reset"              —                                   → {}
 *   "content.load_sidecar"     {path, lang?}                       → as "content.summary"  opens a place-content
 *                              sidecar zip (stores.json + images/...) beside the package, joined by exact poi_id;
 *                              on error the sidecar loaded before stays. Dropped when a staged package commits.
 *   "content.clear_sidecar"    —                                   → {cleared}
 *   "content.summary"          {lang?, badge?}                     → {loaded, matched, unmatched, rejected_images,
 *                                                                    records: [{poi_id, summary?, description?, hours?,
 *                                                                    hero_image?, phone?, url?, badges}]}
 *   "content.image"            {poi_id}                            → {image: {path, base64} | null}  the hero photo
 *
 * A location is {node_id} | {poi_id} | {x, y, level_id} | {lon, lat, level_id}.
 * profile is "shortest" | "fastest" | "assisted" | "step_free".
 *
 * Positioning (ADR-05). Tier 0 is the traveller saying where they are; Tier 1
 * fuses barometer and step detection; Tier 2 adds radio. The engine is built
 * on the first "position.*" call.
 *   "position.pin"               {at: location, timestamp_ms}      → {estimate}  Tier 0, snapped on the chosen floor
 *   "position.quick_picks"       —                                 → {picks: [{kind: "platform" | "gate", node_id,
 *                                                                              level_id, poi_id, label_ja, label_en}]}
 *   "position.quick_pick"        {poi_id | node_id, timestamp_ms}  → {estimate}  Tier 0
 *   "position.anchors.set"       [{anchor_id, node_id?, unit_id?, poi_id?, external_codes?, level_id?,
 *                                  lon?, lat?, facing_deg?}]
 *                                → {anchors}  the number registered; replaces the registry
 *   "position.scan_anchor"       {payload | code, timestamp_ms, current_level_id?, pressure_hpa?}
 *                                → {anchor: {anchor_id, matched, node_id, level_id, facing_deg, to?}, estimate, to?}
 *                                `payload` is a QR/NFC/Universal URI verbatim; `code` is a manual sign code
 *                                (resolved against registry and POI signage/asset codes without numeric node fallback,
 *                                using `current_level_id` to disambiguate multi-floor codes). Fixes the position,
 *                                locks the floor and calibrates the barometer.
 *   "position.scrub"             {step_index | progress_m, timestamp_ms}
 *                                → {estimate}  Tier 0, along the active guidance ("no_active_route" without one)
 *   "position.sensors"           {baro?: [{timestamp_ms, pressure_hpa}],
 *                                 steps?: [{timestamp_ms, step_length_m, heading_deg, heading_accuracy_deg?,
 *                                           yaw_rel_deg?, pose_changed?, heading_true?, mag_field_ut?}],
 *                                 radio?: [{timestamp_ms, lon, lat, level_id?, floor_level?, heading_deg?, accuracy_m,
 *                                           source: "ble_beacon" | "wifi_rtt" | "apple_indoor" | "gnss_outdoor"}]}
 *                                → {estimate}  after the whole batch, applied in timestamp order
 *   "position.ble.beacons"       [{id, lon, lat, level_id, tx_power_dbm?, path_loss_exponent?}]
 *                                → {beacons}  the number placed; replaces the beacon table
 *   "position.ble.scan"          {timestamp_ms, readings: [{id, rssi_dbm}]}          → {estimate}
 *   "position.rtt.access_points" [{id, lon, lat, level_id}]                          → {access_points}
 *   "position.rtt.scan"          {timestamp_ms, ranges: [{id, range_m, range_std_m}]} → {estimate}
 *   "position.estimate"          —                                 → {estimate, stats}  the latest, and counters
 *   "position.calibration"       {} | {stride_milli}               → {stride_milli, samples}  the learned stride scale x 1000
 *                                and the radio fixes behind it. With stride_milli, seeds it first: clamped to 600..1500,
 *                                samples back to 0. Read it before "position.reset", which sets it back to 1000.
 *   "position.reset"             —                                 → {}  forgets the position and stride, keeps the registries
 *   "position.set_floor"         {level_id, timestamp_ms, pressure_hpa?} → {estimate}  locks floor at current xy
 *   "position.confirm_floor"     {level_id, via_edge_id?, timestamp_ms, pressure_hpa?} → {estimate}  1-tap arrival floor confirmation
 *   "position.confirm_zone"      {zone?: "inside"|"outside", paid?: bool, zone_id?, timestamp_ms} → {estimate}  1-tap fare-zone confirmation
 *
 * Active navigation state machine (`knz-nav::Trip`):
 *   "nav.start"                  {mode?: "live"|"step_through"|"demo", locale?, lang?, voice?, profile?, prefer_indoor?, demo_speed?, now_ms?} → {nav, outcome?, guidance? | refusal?}
 *                                A preview planned before the package or overlay last changed, or under another profile or
 *                                prefer_indoor, is planned again end to end under the trip's constraints first. Then
 *                                "outcome": "route" comes with the new "guidance", and a refusal comes with "nav": null,
 *                                "refusal" and no trip: the preview's guidance is cleared, as a refused "route.plan" clears it.
 *                                `locale` / `lang` accept any of the five BCP-47 languages ("ja" | "en" | "zh-Hant" | "zh-Hans" | "ko";
 *                                zh-TW/zh-HK → zh-Hant, other zh → zh-Hans, unknown → "en").
 *   "nav.state"                  —                                 → {nav}  compact snapshot (<= 2 KB, no step list)
 *   "nav.tick"                   {now_ms}                          → {nav}  time-driven updates & demo pacing
 *   "nav.pause"                  {now_ms?}                         → {nav}
 *   "nav.resume"                 {now_ms?}                         → {nav}
 *   "nav.end"                    {now_ms?}                         → {nav}  5 s undo_end window
 *   "nav.undo_end"               {now_ms?}                         → {nav}
 *   "nav.reroute.accept"         {now_ms?}                         → {nav, outcome?, guidance? | refusal?}
 *                                On a blocked trip it is "Try again": a route from the traveller's position replaces
 *                                the block; otherwise the trip stays blocked and the reply carries the refusal.
 *                                An offer planned before the package or overlay last changed is not taken as offered: the
 *                                reroute is planned again from the traveller's position under the trip's constraints.
 *   "nav.reroute.decline"        {now_ms?}                         → {nav}
 *   "nav.step_through.next"      {now_ms?}                         → {nav}
 *   "nav.step_through.prev"      {now_ms?}                         → {nav}
 *   "nav.confirm_floor"          {level_id, now_ms?, pressure_hpa?} → {nav, outcome?, guidance? | refusal?}
 *                                Moves the position onto the floor first ("position.set_floor"). When that fails
 *                                ("no_node_nearby", "position_unknown") the call fails with its error and the position,
 *                                the trip and the route are unchanged. Otherwise a floor off the route replans from it.
 *   "nav.guidance"               —                                 → {guidance, route_revision}  the active guidance, or null
 *   "nav.confirm_arrival"        {now_ms?}                         → {nav}
 *   "nav.set_options"            {mode?, locale?, lang?, voice?, profile?, prefer_indoor?, demo_speed?, now_ms?} → {nav, outcome?, guidance?, refusal?}
 *
 * Route revision: the session counts every replacement or clearing of the active guidance in "route_revision",
 * apart from the fence (a reroute changes neither the package nor the overlay). Every "nav.*" reply, every
 * "position.*" reply while guidance is active, and any other reply that replaced or cleared the route carry it.
 * A reply that replaced the route also carries the new "guidance"; a "position.*" reply then measures its
 * "route_progress" along the new route, and its "nav" agrees with it. A host keeps the revision of the guidance
 * it shows: when a reply names another revision without "guidance" (the replacement came in a reply the host
 * did not read, such as an overlay refresh), "nav.guidance" returns what to show.
 *
 * Blocked trips (ADR-05): when the route in force crosses an asset now out of service and no route to the
 * destination is left under the trip's constraints, the session withdraws the guidance instead of keeping
 * it. The trip stays active with phase {kind: "blocked", step_free} and prompt "step_free_blocked" (step-free
 * trips) or "no_route": no steps, strip, transition, remaining distance or route cues, and a single warning
 * cue when it blocks. The reply that blocked it carries "guidance": null and a new "route_revision";
 * "nav.guidance" returns null; the map draws no route. The trip keeps the destination and the traveller's
 * position. The first route that opens, through an overlay or asset change, a fix or "nav.confirm_floor"
 * that moves the traveller, or "nav.reroute.accept", replaces the block like any reroute. A step-free trip
 * is never moved onto steps: the host offers station staff assistance, "Try again" and "End".
 *
 * An estimate is null until a position is fixed, else
 *   {fence, seq, timestamp_ms, tier: "manual" | "anchor" | "sensor" | "radio", xyz: [east, north, up],
 *    lon_lat, level_id, floor_short_name, floor_locked, floor_confidence, node_id, edge_id, accuracy_m,
 *    heading_deg, hypotheses, zone_ambiguous, baro, radio}.
 * `zone_ambiguous` (bool, additive): the posterior straddles a fare-gate line,
 * so the host should ask "Inside / Outside gates?" and answer with
 * "position.confirm_zone". Hosts that predate it may ignore it.
 * `seq` rises strictly for the life of the session, across package swaps: drop
 * any estimate older than one already shown. An input the engine drops (out of
 * order, faulty) hands back the previous estimate with its old `seq`.
 * While guidance is active, every result that carries a fresh estimate also
 * carries "route_progress", exactly as "track.update" returns it, and while an
 * active navigation trip is running (blocked included) also carries "nav" and "route_revision".
 * Error codes: "unknown_node", "unknown_level", "unknown_poi", "unknown_anchor",
 * "no_node_nearby", "position_unknown", "step_out_of_range", "no_active_route",
 * "invalid_request".
 *
 * Safety contract (ADR-05): a "step_free" request is answered with a route
 * that contains no steps, or with "step_free_blocked_by_outage" / "no_route".
 * It is never answered with a route that uses stairs or escalators.
 */
KnzStatus knz_session_call(const KnzSession *session, const char *method, const uint8_t *payload, size_t payload_len, KnzBuffer *out);

void knz_buffer_free(KnzBuffer buffer);

#ifdef KNZ_FFI_RENDER
/*
 * The map view (feature `render`).
 *
 * A KnzMap draws one package to a surface the host owns, and mirrors one
 * session: its active route, the traveller's position, its fence. Lengths
 * and positions are logical points throughout; only KnzViewport carries
 * physical pixels. Text is not drawn by the library: each frame it reports
 * where the visible labels and the position dot go, and the platform draws
 * them with its own text stack.
 *
 * Lifecycle, with the host event each call belongs to:
 *   knz_map_new                     view model created
 *   knz_map_attach_*                surfaceCreated / layer available
 *   knz_map_set_viewport            layout, surfaceChanged, a sheet moving
 *   knz_map_render_frame            display link / Choreographer tick
 *   knz_map_set_suspended(1 / 0)    willResignActive / didBecomeActive, onPause / onResume
 *   knz_map_detach_surface          surfaceDestroyed / willMove(toWindow: nil)
 *   knz_map_free                    view model destroyed
 * knz_map_set_suspended(1) and knz_map_detach_surface return only once the
 * GPU has finished everything submitted. Return from the host callback after
 * they have, not before: iOS kills an app that draws in the background, and
 * Android frees the window the moment surfaceDestroyed returns.
 */
typedef struct KnzMap KnzMap;

/* Most records the `labels` buffer of knz_map_render_frame may hold: KNZ_MAX_CALL_BYTES of them. */
#define KNZ_MAX_LABELS (KNZ_MAX_CALL_BYTES / 20)

/* KnzFrameOut.pacing: how soon to call knz_map_render_frame again. */
#define KNZ_PACING_IDLE 0 /* nothing moves: pause the display link until the next input */
#define KNZ_PACING_SLOW 1 /* route chevrons flow, or a frame is still owed: 30 fps */
#define KNZ_PACING_FULL 2 /* camera or storeys animating: every refresh */

/* KnzFrameOut.surface_status */
#define KNZ_SURFACE_PRESENTED 0
#define KNZ_SURFACE_SKIPPED 1 /* no surface, zero-sized, suspended, occluded: not an error */
#define KNZ_SURFACE_LOST 2    /* detach, then attach a new surface */

/* KnzFrameOut.view_mode */
#define KNZ_VIEW_PLAN_2D 0
#define KNZ_VIEW_OBLIQUE_3D 1

/* KnzFrameOut.load_stage: progressive 2D-first load phase (ABI 4). */
#define KNZ_LOAD_STAGE_0_2D_ACTIVE 0 /* Stage 0: active storey 2D plan ready, 0 GLBs read */
#define KNZ_LOAD_STAGE_1_2D_PLANS 1  /* Stage 1: remaining 2D floor plans scanning/uploading */
#define KNZ_LOAD_STAGE_2_3D_MESHES 2 /* Stage 2: priority-queued 3D floor GLBs decoding */
#define KNZ_LOAD_STAGE_3_COMPLETE 3  /* Stage 3: all 2D plans and 3D floors resident */

/* KnzFrameOut.pip_flags: live 3D cutaway Picture-in-Picture status (ABI 5). */
#define KNZ_PIP_ACTIVE     0x01u       /* PiP enabled with an active vertical transition */
#define KNZ_PIP_READY      0x02u       /* required storeys & circulation are GPU-resident */
#define KNZ_PIP_ELEVATOR   0x04u       /* active transition is an elevator */
#define KNZ_PIP_CACHED_HIT 0x08u       /* Pass 1 skipped; cached resolve texture reused */
#define KNZ_PIP_NONE       0xffffffffu /* pip_transition_index when no transition is active */

/* KnzLabelAnchor.flags */
#define KNZ_LABEL_SELECTED 0x01  /* the POI last selected by "map.pick" / "map.focus_poi", until "map.clear_selection" */
#define KNZ_LABEL_FLOOR_TAG 0x02 /* a storey's name tag, not a POI */
#define KNZ_LABEL_MARKER 0x04    /* a host marker ("map.set_markers"), not a catalog label: label_id is the
                                    marker's id, tier its class (KNZ_MARKER_*) */

/* 4-level degradation cascade (flags bits 3-4): Full > Name > Icon > Dot */
#define KNZ_LABEL_DEGRADE_MASK  0x18
#define KNZ_LABEL_DEGRADE_SHIFT 3
#define KNZ_LABEL_DEGRADE_FULL  (0u << 3) /* icon + name + sub/code */
#define KNZ_LABEL_DEGRADE_NAME  (1u << 3) /* compact name only */
#define KNZ_LABEL_DEGRADE_ICON  (2u << 3) /* icon pill only */
#define KNZ_LABEL_DEGRADE_DOT   (3u << 3) /* non-blue category dot */

#define KNZ_LABEL_LEAVING     0x20 /* smooth fade-out when leaving the viewport or zoom band */
#define KNZ_LABEL_ROUTE_FLOOR 0x40 /* floor-tag ring on 3D floor tags touched by the active route */

/* 4 sticky placement sides (tier bits 6-7) */
#define KNZ_LABEL_SIDE_MASK   0xC0
#define KNZ_LABEL_SIDE_SHIFT  6
#define KNZ_LABEL_SIDE_RIGHT  (0u << 6)
#define KNZ_LABEL_SIDE_LEFT   (1u << 6)
#define KNZ_LABEL_SIDE_TOP    (2u << 6)
#define KNZ_LABEL_SIDE_BOTTOM (3u << 6)

/* KnzLabelAnchor.tier of a KNZ_LABEL_MARKER record: the marker's class. Values never change; new
 * classes take new ones, so a host draws a class it does not know as a plain pin or not at all. */
#define KNZ_MARKER_DESIGNATED_POINT 0 /* "designated_point": a spot picked on the floor */
#define KNZ_MARKER_TRANSITION_NEXT 1  /* "transition_next": where the route leaves this storey */
#define KNZ_MARKER_TRANSITION_BACK 2  /* "transition_back": where it arrived on it */
#define KNZ_MARKER_RESULT_PIN 3       /* "result_pin": a search or category result */
#define KNZ_MARKER_SAVED_SPOT 4       /* "saved_spot": a place the traveller saved */
#define KNZ_MAX_MARKERS 64            /* "map.set_markers" refuses more */

/* KnzPositionAnchor.flags */
#define KNZ_POSITION_PRESENT 0x01      /* there is an estimate; the other fields are meaningful */
#define KNZ_POSITION_FLOOR_SHOWN 0x02  /* its storey is on show: draw the dot solid, else dimmed */
#define KNZ_POSITION_HAS_HEADING 0x04  /* heading_screen_rad is meaningful */
#define KNZ_POSITION_FLOOR_LOCKED 0x08 /* the engine is committed to the storey */
#define KNZ_POSITION_ON_SCREEN 0x10    /* inside the viewport */
#define KNZ_POSITION_STALE 0x20        /* estimate is stale or degraded: draw muted and dim/hide heading cone */
#define KNZ_FLOOR_NONE 0xff            /* KnzPositionAnchor.floor: the storey has no mesh */

/* The view: 32 bytes. */
typedef struct KnzViewport {
  uint32_t struct_size; /* sizeof(KnzViewport) */
  uint32_t width_px;    /* drawable size in physical pixels */
  uint32_t height_px;
  float scale_factor; /* pixels per point: UIScreen.scale, DisplayMetrics.density */
  float pad_top_pt;   /* points covered by other UI at each edge: */
  float pad_right_pt; /* status bar, bottom sheet, side rail. Framing */
  float pad_bottom_pt; /* fits content into what is left. */
  float pad_left_pt;
} KnzViewport;

/* One label or marker to draw: exactly 20 bytes. Written by the library only. */
typedef struct KnzLabelAnchor {
  uint16_t struct_size; /* 20 */
  uint8_t tier;         /* 0 landmark, 1 facility, 2 tenant, 3-4 building name; with KNZ_LABEL_MARKER, KNZ_MARKER_* */
  uint8_t flags;        /* KNZ_LABEL_* */
  uint32_t label_id;    /* index into the "map.labels_catalog" array; with KNZ_LABEL_MARKER, the marker's id */
  float x_pt;           /* points from the left edge of the view */
  float y_pt;           /* points from the top edge */
  float depth;          /* normalised depth, for ordering against the position dot */
} KnzLabelAnchor;

/* The traveller's position for one frame: 40 bytes. */
typedef struct KnzPositionAnchor {
  uint32_t struct_size;
  uint8_t flags; /* KNZ_POSITION_*; 0 when the session has no estimate */
  uint8_t tier;  /* 0 manual, 1 anchor, 2 sensor, 3 radio */
  uint8_t floor; /* index of its storey, or KNZ_FLOOR_NONE */
  uint8_t reserved;
  float x_pt;
  float y_pt;
  float accuracy_radius_pt; /* radius of the accuracy disc on screen; 0 whenever the map draws the
                               GPU ground halo itself around the raw estimate (active nav & Explore) */
  float heading_screen_rad; /* radians clockwise from straight up */
  float accuracy_m;         /* 1-sigma horizontal uncertainty */
  uint32_t reserved2;
  uint64_t seq; /* of the estimate: unchanged means only the camera moved */
} KnzPositionAnchor;

/* What a frame did and found: 96 bytes (ABI 5). */
typedef struct KnzFrameOut {
  uint32_t struct_size; /* in: sizeof(KnzFrameOut); out: bytes written */
  uint8_t pacing;       /* KNZ_PACING_* */
  uint8_t active_floor; /* index of the active storey, bottom-up */
  uint8_t view_mode;    /* KNZ_VIEW_* */
  uint8_t surface_status; /* KNZ_SURFACE_* */
  uint32_t visible_labels; /* records written to `labels` */
  uint32_t labels_total;   /* labels on show before `labels_max` cut them off */
  uint64_t package_generation; /* the session's fence. A generation other than */
  uint64_t overlay_revision;   /* the map's package: build a map of the new one. */
  KnzPositionAnchor position;
  /* ABI 4: progressive 2D-first load state. */
  uint8_t load_stage;         /* KNZ_LOAD_STAGE_* */
  uint8_t active_floor_3d;    /* 1 when active_floor's 3D mesh is resident, else 0 */
  uint8_t ready_floors_count; /* storeys with 3D meshes resident on GPU */
  uint8_t total_floors_count; /* total storeys in the station */
  uint32_t floors_3d_mask;    /* bit i set when floor i (i < 32) has 3D geometry resident */
  uint32_t floors_plan_mask;  /* bit i set when floor i (i < 32) has its 2D plan resident */
  float load_i;               /* 0.0..=1.0 progressive 3D load ease for active_floor */
  /* ABI 5: live 3D cutaway Picture-in-Picture status. */
  uint32_t pip_flags;            /* KNZ_PIP_* */
  uint32_t pip_transition_index; /* index into GuidedRoute.transitions, or KNZ_PIP_NONE */
} KnzFrameOut;

/* Creates a map of `package`. `session` may be NULL: the map then shows no
 * route and no position. Opens in Stage 0 (active storey 2D plan + shell,
 * zero GLB bytes read); remaining 2D plans (Stage 1) and priority-queued 3D
 * floor GLBs (Stage 2) decode and upload after a surface is attached. Nothing
 * touches a GPU before a surface is attached. `out` receives
 * {"package_generation", "label_count", "view", "load"}. The map keeps the
 * package alive; the handles passed in may be freed independently. */
KnzStatus knz_map_new(const KnzPackage *package, const KnzSession *session, KnzMap **out_map, KnzBuffer *out);

/* Detaches a surface still attached (as knz_map_detach_surface), then
 * destroys the map. */
void knz_map_free(KnzMap *map);

/* Attaches a CAMetalLayer* (iOS, macOS) and adopts `viewport`. The device,
 * pipelines and meshes are created on a map's first attach and kept across
 * detaches; the meshes are decoded and uploaded on a library thread after
 * this returns (see knz_map_render_frame). A surface attached before is
 * detached first (as
 * knz_map_detach_surface), before anything else of the call is looked at.
 * `out` receives the same JSON as knz_map_new. "invalid_argument" for a NULL
 * layer or viewport, or a viewport knz_map_set_viewport would refuse;
 * "unsupported_platform" off Apple platforms; "gpu_unavailable",
 * "gpu_device_failed" or "surface_unusable" when the surface cannot be
 * drawn to. On any failure the map has no surface — neither the new one nor
 * the one attached before — and keeps the viewport it had. The layer must
 * stay alive until knz_map_detach_surface or knz_map_free returns. */
KnzStatus knz_map_attach_metal_layer(KnzMap *map, void *ca_metal_layer, const KnzViewport *viewport, KnzBuffer *out);

/* As knz_map_attach_metal_layer for an ANativeWindow* (Android);
 * "unsupported_platform" elsewhere. The library does not acquire the window:
 * hold the reference from ANativeWindow_fromSurface until the surface is
 * detached, and release it after. */
KnzStatus knz_map_attach_android_window(KnzMap *map, void *a_native_window, const KnzViewport *viewport, KnzBuffer *out);

/* Adopts a new size, density or padding and resizes the swapchain. The view
 * stays where it is, but for the station's framing (the first viewport's or
 * "map.frame_station"'s) and a place's ("map.focus_poi"'s), which follow the
 * padding until a gesture, the floor rail or another camera command moves the
 * view; a padding leaving less than 30% of the height free keeps the
 * station's framing as it is (a place is centred again). A followed
 * traveller ("map.fly_to" with follow) eases to the centre of the area the
 * padding leaves free: the projection is shifted off-centre, so every point,
 * label and tap the map reports is in that shifted view. Report controls that
 * float over the map (a floor rail) with "map.set_obstacles", not as padding.
 * "map.frame_route" re-fits a route. Padding that leaves no width
 * or no height counts as none across that axis. A
 * zero width or height parks the surface until a viewport with an area
 * arrives. Refused with "invalid_argument", changing nothing: a scale_factor
 * outside 0.05 to 64 (a NaN included), a width or height above 65536 points
 * (width_px / scale_factor), a padding that is not from 0 to 65536 points.
 * `out` is written only on failure. */
KnzStatus knz_map_set_viewport(KnzMap *map, const KnzViewport *viewport, KnzBuffer *out);

/* Non-zero stops drawing and waits for the GPU to go idle; zero resumes.
 * While suspended, knz_map_render_frame skips and reports KNZ_PACING_IDLE. */
void knz_map_set_suspended(KnzMap *map, uint8_t suspended);

/* Waits for the GPU to go idle, then destroys the swapchain. The host may
 * release its layer or window as soon as this returns. Safe with nothing
 * attached, any number of times. */
void knz_map_detach_surface(KnzMap *map);

/* One step of a touch gesture: drag by (pan_dx_pt, pan_dy_pt), pinch by
 * zoom_factor about the centroid (cx_pt, cy_pt) (> 1 zooms in, 1 leaves the
 * zoom alone), twist by d_azimuth_rad, tilt by d_tilt_rad. A step is ignored
 * whole when any value is not finite, when zoom_factor is outside 1e-4 to
 * 1e4, or when it would move the view to a position that is not finite.
 * No JSON, no allocation: call it at the touch rate. */
void knz_map_gesture(KnzMap *map, float cx_pt, float cy_pt, float pan_dx_pt, float pan_dy_pt, float zoom_factor, float d_azimuth_rad, float d_tilt_rad);

/* Advances the map by dt_s seconds (non-finite counts as zero), applies what
 * the session published since the last frame, and draws to the surface.
 *
 * `labels` receives up to `labels_max` records, most important first: the
 * markers on show (KNZ_LABEL_MARKER, highest priority first), then the labels
 * (landmarks, then by priority): a buffer smaller than the set on show keeps
 * the head of that order. A marker's point is the anchor its pin or bubble
 * stands on; it is on show when its storey is, when its box (64 × 36 pt,
 * standing on the anchor) is clear of the top and bottom padding, of every
 * control given to "map.set_obstacles" and of the markers placed before it,
 * and when no slab of a storey above hides it. Markers claim their room
 * before any label, so a label under one is left out. A POI label whose box reaches into the top or the
 * bottom padding (a search bar, a sheet), or whose name (taken as 80 pt
 * wide) reaches under a control given to "map.set_obstacles", is left out,
 * but for the selected one; so is a floor tag under such a control. The side padding does not hide labels. The whole buffer is zeroed first; it need not be
 * aligned. `labels` may be NULL when `labels_max` is 0. A `labels_max` above
 * KNZ_MAX_LABELS is refused with "invalid_argument" and `labels` is not
 * written. Set out_frame->struct_size before the call.
 *
 * Without a surface, with a zero-sized one, or while suspended, the frame is
 * KNZ_SURFACE_SKIPPED and labels, position and fence are reported all the
 * same. `out_err` is written only on failure. No JSON, and no allocation in
 * steady state.
 *
 * Stage 0 uploads the active storey's 2D plan immediately on attach so frame 1
 * renders interactively with labels, picking and route ribbon while Stage 1
 * (remaining 2D plans) and Stage 2 (priority-queued 3D floor GLBs) run in the
 * background. If background decoding or uploading fails, the next call fails
 * once with "map_build_failed" and the map draws nothing until a surface is
 * attached again. */
KnzStatus knz_map_render_frame(KnzMap *map, float dt_s, KnzLabelAnchor *labels, size_t labels_max, KnzFrameOut *out_frame, KnzBuffer *out_err);

/*
 * Low-frequency control (payload → result), all JSON:
 *   "map.pick"               {x_pt, y_pt, select?, hit_radius_pt?}
 *                            → {hit: null | {floor, level_id, unit_id, poi_id, enu: [east, north, up]}}
 *                            `poi_id` is the nearest visible POI label within hit_radius_pt (default 22, half a
 *                            44 pt touch target), else the POI that names the unit under the tap. When a
 *                            label is hit, `unit_id` is that POI's own unit — null for a point POI (a gate,
 *                            an exit) — never the unit that happens to lie under the finger. With
 *                            "select": true the POI's unit is highlighted (none for a point POI) and its
 *                            label flagged KNZ_LABEL_SELECTED; without a POI the unit under the tap is
 *                            highlighted; a miss clears the selection. A tap on a drawn floor tag
 *                            (KNZ_LABEL_FLOOR_TAG) is a miss: neither the POI label nor the unit under it.
 *   "map.set_floor"          {level_id | floor}                    → view
 *   "map.set_mode"           {mode: "plan_2d" | "oblique_3d"}      → view
 *   "map.set_cutaway_mode"   {mode: "single_floor" | "stack" | "stack_ghost" | "cutaway"}  → view   which storeys 3D
 *                            shows: "single_floor" (the default) the active storey, its same-ordinal siblings and
 *                            the circulation touching it; "stack" ("All floors"; "cutaway" is an alias) the active
 *                            storey over up to four below, receded by rank; "stack_ghost" a stack with the storeys
 *                            above ghosted. Added without an ABI bump: an older core answers "unknown_method".
 *   "map.set_cutaway"        {mode: "cutaway" | "ghost"}           → view   the stack modes by their older names
 *   "map.set_explode"        {factor}                              → view   vertical spread, clamped to 1–4 and kept as
 *                            explode_requested; the view eases to it within explode_max (1 for a single floor,
 *                            2.2 for two storeys down to 1.15 for nine or more)
 *   "map.set_reduced_motion" {reduced}                             → view   snap instead of easing; chevrons stand still
 *   "map.set_theme"          {scheme: "light" | "dark"}            → view   light daylight or dark remapped map theme
 *                            Added without an ABI bump: an older core answers "unknown_method".
 *   "map.frame_station"      —                                     → view   fit the station into the unpadded area,
 *                            and again whenever the padding changes until the view is moved
 *   "map.frame_route"        —                                     → {framed}  false without an active route
 *   "map.focus_poi"          {poi_id, select?}                     → {focused}  switches storey and centres the POI,
 *                            and again whenever the padding changes until the view is moved or the storey changed
 *   "map.clear_selection"    —                                     → view   no unit highlighted, no label selected
 *   "map.fly_to"             {east?, north?, span_m?, azimuth_rad?, tilt_rad?, follow?}
 *                            → view   eases the camera towards any subset of its goal: the focus point
 *                            (station metres east and north), the metres shown across the view's
 *                            height, the bearing (0 looks north; heading h degrees clockwise from north
 *                            is straight up at azimuth_rad = -h·π/180) and the tilt (3D). For a host
 *                            that follows the traveller, heading-up or north-up: pass follow: true with
 *                            each position fix, and the point and bearing glide after it at a steady pace
 *                            (whether fixes come every frame or once a second) instead of starting a
 *                            fresh 650 ms eased move per fix. The traveller is kept at the centre of
 *                            the area the padding leaves free, as the padding changes too. A traveller
 *                            far from the view (at the edge of that area or past it, or on another storey: the first fix after Start, a
 *                            re-centre, a jump) is reached by one 650 ms move of the whole view that
 *                            hands over to the glide as it lands. Optional, default false. A core
 *                            older than this field rejects it with invalid_request (unknown field):
 *                            send it only to a core built with it; the ABI version does not change.
 *                            While a session trip is under way ("nav.start"), the core's camera director
 *                            shapes a followed view (PR-G4): heading-up, the traveller shows 19% of the
 *                            free height below its centre (the lower third, the way ahead open); right
 *                            after a lift, escalator or stair it turns the route's exit axis up; when the
 *                            storey changes the floor settles first, then the focus pans, then the
 *                            bearing turns. It never changes the mode, tilt or span. Send the
 *                            traveller's own position: no look-ahead offset of your own.
 *   "map.set_obstacles"      {rects: [{x, y, w, h}]}               → view   the controls floating over the map (a
 *                            floor rail, a 2D/3D or re-centre button), in the viewport's points like the
 *                            padding, at most 8; each call replaces the last set and [] clears it. No label
 *                            whose name (80 pt wide) reaches under one is drawn but the selected one; it
 *                            keeps its room, so its neighbours do not pop in. Framing ("map.frame_station",
 *                            "map.focus_poi", "map.frame_route") keeps clear of a control within 24 pt of an edge of the
 *                            free area, keeping to whichever side of it (beside it, above or below it)
 *                            shows the content largest; a control further in is left to the labels. New
 *                            controls frame the station or a focused place again, as a new padding does.
 *                            Added without an ABI bump: an older core answers "unknown_method".
 *   "map.labels_catalog"     —                                     → {package_generation, labels: [{label_id,
 *                                                                     kind: "poi" | "floor" | "building", floor,
 *                                                                     level_id, tier, name: {ja, en}, poi_id?,
 *                                                                     category?, icon_id?, accessible?,
 *                                                                     building_kind?, logo?, height_m?}]}
 *                            Fetch once per map: `labels` is indexed by KnzLabelAnchor.label_id and does not
 *                            change for the life of the package. A "building" label is a building's name
 *                            around the station (tier 3, or 4 over the station's own storeys): draw it
 *                            centred on its anchor, in `name[lang]` (each language already falls back to
 *                            the other), with its logo to the left of the name when `logo` is set.
 *   "map.label_logo"         {label_id}                            → {logo: null | {path, mime, base64}}  a
 *                            building label's logo (PNG or SVG), checked against the package checksum.
 *   "map.set_markers"        {markers: [{id, class, level_id | floor, east_m, north_m, priority?}]}
 *                            → {markers}  replaces the host's markers; [] clears them. `class` is
 *                            "designated_point", "transition_next", "transition_back", "result_pin" or
 *                            "saved_spot" (KNZ_MARKER_*); `id` is the host's own and comes back as the
 *                            record's label_id; `priority` defaults by class (designated point 100, next 90,
 *                            back 80, result 50, saved 40) and decides between markers that meet. More than
 *                            KNZ_MAX_MARKERS, a repeated id, an unknown class, level or floor, or a value that
 *                            is not finite is refused ("invalid_request" / "unknown_level"), changing nothing.
 *   "map.set_result_set"     {poi_ids: [...]}                      → {count, active}  replaces the active
 *                            search/category result set; [] clears it. Matching POIs project on the marker
 *                            channel (KNZ_LABEL_MARKER, tier KNZ_MARKER_RESULT_PIN, label_id = catalog index,
 *                            up to KNZ_MAX_MARKERS visible per frame) while non-matching regular POI labels
 *                            go quiet so the map highlights results.
 *   "map.route_floors"       —                                     → {floors: [{leg_index, level_id, floor_index,
 *                                                                     short_name, next_anchor?, prev_anchor?}]}
 *                            The levels the active route is walked on, in order; [] without a route. A level the
 *                            route only rides or climbs through is no leg of its own. next_anchor is where the
 *                            leg leaves for the next one, prev_anchor where it arrived from the previous one,
 *                            each {east_m, north_m, to_level_id, to_floor_index, connector} (connector:
 *                            "stairs" | "escalator" | "elevator" | "ramp" | "moving_walkway" | "other" | null).
 *   "map.show_route_floor"   {leg_index | floor}                   → {shown, leg_index, view}  makes the leg's storey
 *                            (by floor: the first leg on it) the active one; in plan frames that leg in the free
 *                            area, keeping clear of the padding and the obstacles; in 3D frames the whole route
 *                            as "map.frame_route" does. shown is false, changing nothing, without a route or
 *                            for a leg it does not have.
 *   "map.set_pip"            {enabled, rect_pt?: [x0, y0, x1, y1], corner_radius_pt?, expanded?, transition_index?}
 *                            → {active, ready, kind, from_level, to_level, stops, board_door_deg, exit_door_deg}
 *                            Configures the live 3D cutaway Picture-in-Picture pass composited at rect_pt (ABI 5).
 *   "map.gesture_end"        —                                     → view   finalises a tilt gesture: snaps pitch < 8 deg
 *                            cleanly back to exact 0.0 2D ortho ("plan_2d") while preserving the current bearing.
 *                            Added without an ABI bump.
 *   "map.reset_north"        —                                     → {}   smoothly resets camera azimuth to north-up
 *                            (0.0 in 2D, AZIMUTH_3D in 3D). Added without an ABI bump.
 *   "map.set_thermal_tier"   {tier: 0 | 1 | 2 | 3}                 → {tier, name, scale_cap, pip_hz, pause_chevrons, view}
 *                            4-tier fixed-MSAA OS thermal ladder (0 Nominal, 1 Fair, 2 Serious, 3 Critical); never
 *                            toggles MSAA at runtime. Added without an ABI bump.
 *   "map.recover"            {backend?: "auto" | "gles"}           → {recovered, gpu_epoch, prefer_gles, view}
 *                            Drops a lost GPU/swapchain while preserving camera, floor, mode, route, theme and thermal
 *                            tier; host then re-attaches a surface. Added without an ABI bump.
 *   "map.set_backend"        {backend: "auto" | "gles"}            → {prefer_gles, gpu_epoch}
 *                            Selects preferred GPU backend before attach (sticky Android Vulkan->GLES fallback).
 *                            Added without an ABI bump.
 *   "map.set_pipeline_cache_dir" {dir}                             → {configured, dir}
 *                            Configures the native directory used to persist Vulkan VkPipelineCache blobs
 *                            keyed by shader/layout fingerprint + adapter vendor/device ID with atomic
 *                            tmp + fsync + rename writes. Added without an ABI bump.
 *   "map.trim_memory"        {level: "background" | "critical"}    → {evicted_floors, freed_bytes, released_offscreen}
 *                            "background" releases offscreen PiP targets and transient MSAA/depth buffers
 *                            when suspended; "critical" additionally evicts non-active resident 3D floor
 *                            meshes in LRU order, re-decoding from mmap on demand if revisited. Added
 *                            without an ABI bump.
 *   "map.prewarm_gpu"        {backend?: "auto" | "gles"}           → {started, backend}
 *                            Spawns a one-shot background thread (at most once per backend) to initialize
 *                            the wgpu instance off the main thread. Added without an ABI bump.
 * view is {active_floor, level_id, mode, cutaway, cutaway_mode, explode, explode_requested, explode_max,
 * reduced_motion, azimuth_rad, tilt_rad, span_m}; cutaway is "single_floor" | "cutaway" | "ghost" | "route_stack";
 * cutaway_mode is "single_floor" | "stack" | "stack_ghost" | "route_stack";
 * the last three are where the camera is headed, in map.fly_to's units.
 * Error codes: "invalid_request", "unknown_method", "unknown_level", "unknown_poi".
 */
KnzStatus knz_map_call(KnzMap *map, const char *method, const uint8_t *payload, size_t payload_len, KnzBuffer *out);
#endif /* KNZ_FFI_RENDER */

#ifdef __cplusplus
}
#endif

#endif /* KNZ_FFI_H */
