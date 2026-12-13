import type { RustRouteSyncReply } from '../wasm/types.ts';

/**
 * What a reply asks of the route a trip shows. The core counts every replacement or withdrawal of
 * the active guidance in `route_revision`; the host keeps the revision of the guidance it shows.
 *
 * - `record`: the route shown is the core's; remember its revision.
 * - `adopt`: the reply replaced the route and carries the new guidance.
 * - `withdraw`: the core withdrew the route (`"guidance": null`, a blocked trip, ADR-05).
 * - `catch_up`: the revision moved in a reply the host did not read; ask `nav.guidance`.
 */
export type RouteSyncStep =
  | { kind: 'none' }
  | { kind: 'record'; revision: number }
  | { kind: 'adopt'; revision: number; guidance: NonNullable<RustRouteSyncReply['guidance']> }
  | { kind: 'withdraw'; revision: number }
  | { kind: 'catch_up'; revision: number };

/** `shown` is null until the trip's first reply (`nav.start`) names a revision. */
export function routeSyncStep(shown: number | null, reply: RustRouteSyncReply): RouteSyncStep {
  const revision = reply.route_revision;
  // No revision, or no trip in the core (a refused `nav.start`, a preview's position fix).
  if (revision == null || !reply.nav) return { kind: 'none' };
  if (reply.guidance === null) return revision === shown ? { kind: 'none' } : { kind: 'withdraw', revision };
  if (reply.guidance !== undefined) {
    return revision === shown ? { kind: 'none' } : { kind: 'adopt', revision, guidance: reply.guidance };
  }
  if (shown === null) return { kind: 'record', revision };
  return revision === shown ? { kind: 'none' } : { kind: 'catch_up', revision };
}
