/*
 * knz_ffi.h — C ABI of the Sta.Navi shared core (crate `knz-ffi`, feature `c-abi`).
 *
 * Conventions
 *   - Fallible functions return a KnzStatus and write UTF-8 JSON (not
 *     NUL-terminated) into `out`: the result on KNZ_OK, an error object
 *     {"code": "...", "message": "..."} otherwise. Release with knz_buffer_free.
 *     `out` may be NULL when the caller does not want the JSON.
 *   - Strings passed in are NUL-terminated UTF-8.
 *   - KnzPackage is immutable and may be used from any thread. KnzSession
 *     serialises its own calls.
 *   - The core never reads a clock: calls that depend on overlay freshness
 *     carry "now_unix_ms" in their JSON payload.
 */
#ifndef KNZ_FFI_H
#define KNZ_FFI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define KNZ_ABI_VERSION 1u

typedef int32_t KnzStatus;
#define KNZ_OK 0
#define KNZ_ERROR 1 /* `out` holds {"code", "message"} */
#define KNZ_PANIC 2 /* internal invariant broke; handles remain valid */

/* How much of the archive to hash at open time. */
#define KNZ_VERIFY_FULL 0u  /* every member: use when a file first arrives */
#define KNZ_VERIFY_INDEX 1u /* content hash + parsed entries: trusted reopen */
#define KNZ_VERIFY_NONE 2u  /* structure and CRC-32 only */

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

/* Opens from memory; `data` is copied once and remains the caller's. */
KnzStatus knz_package_open_bytes(const uint8_t *data, size_t len, uint32_t verify, KnzPackage **out_package, KnzBuffer *out);

KnzPackage *knz_package_clone(const KnzPackage *package);
void knz_package_free(KnzPackage *package);
uint64_t knz_package_generation(const KnzPackage *package);

/* `what`: "info" | "pois". */
KnzStatus knz_package_describe(const KnzPackage *package, const char *what, KnzBuffer *out);

/* Zero-copy GLB access. *out_slice stays valid until the last handle to the
 * package (and the last session using it) is freed. `out` is written only
 * on failure. */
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
 *   "package.commit_staged"    —                                   → {committed, fence}; on commit the fence moves to
 *                                                                    the new package, the active guidance ends, the
 *                                                                    traveller's own blocks carry over and the server
 *                                                                    overlay must be applied again
 *   "overlay.apply"            server overlay.json, verbatim       → apply report + fence
 *   "overlay.status"           {now_unix_ms}                       → {freshness, stale, age_ms, ...}
 *   "asset.block"              {asset_id}                          → {asset_id, blocked, fence}
 *   "asset.unblock"            {asset_id}                          → {asset_id, blocked, fence}
 *   "asset.clear_user_blocks"  —                                   → {fence}
 *   "route.plan"               {from, to, profile, now_unix_ms, prefer_indoor?, min_width_m?,
 *                               fare_policy?, guidance?, labels?}
 *                              → {outcome: "route" | "step_free_blocked_by_outage" | "no_route",
 *                                 fence, stale_overlay_warning, ...}
 *   "route.reroute_avoiding"   {asset_id | step_index, request}    → as "route.plan"
 *   "search.query"             {text?, locale?, level_id?, category?, step_free_only?,
 *                               accessible_only?, fare_zone_id?, near?, rank_by_walking?, limit?}
 *                              → {fence, hits: [...]}
 *   "track.update"             {x, y | lon, lat, level_id?, accuracy_m?} → progress on the active guidance
 *   "track.reset"              —                                   → {}
 *
 * A location is {node_id} | {poi_id} | {x, y, level_id} | {lon, lat, level_id}.
 * profile is "shortest" | "fastest" | "step_free".
 *
 * Safety contract (ADR-05): a "step_free" request is answered with a route
 * that contains no steps, or with "step_free_blocked_by_outage" / "no_route".
 * It is never answered with a route that uses stairs or escalators.
 */
KnzStatus knz_session_call(const KnzSession *session, const char *method, const uint8_t *payload, size_t payload_len, KnzBuffer *out);

void knz_buffer_free(KnzBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif /* KNZ_FFI_H */
