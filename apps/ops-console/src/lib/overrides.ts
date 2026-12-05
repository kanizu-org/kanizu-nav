/** Which overrides are in force, by the rules the gateway's overlay builder uses. */

import type { EmergencyOverride } from './types.ts';

export type OutageOverride = Extract<EmergencyOverride, { kind: 'outage' }>;

export const isActive = (item: EmergencyOverride, now: number) => item.cleared_at_ms === null && item.expires_at_ms > now;

/**
 * Every active override holding `assetId` out of service, newest first.
 *
 * Any one of them keeps the asset out, even under a newer `operational`
 * override: the safest state wins, as in `nav-gateway`'s `overlay::build`.
 * The first is the one the overlay publishes; restoring the asset means
 * clearing them all.
 */
export function activeOutages(overrides: readonly EmergencyOverride[], assetId: string, now: number): OutageOverride[] {
  return overrides
    .filter((item): item is OutageOverride => item.kind === 'outage' && item.asset_id === assetId && item.status === 'out_of_service' && isActive(item, now))
    .sort((a, b) => b.created_at_ms - a.created_at_ms || (a.id < b.id ? 1 : a.id > b.id ? -1 : 0));
}
