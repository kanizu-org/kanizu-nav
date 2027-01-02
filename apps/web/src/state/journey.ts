import { create } from 'zustand';
import type { L10n } from '../domain/types.ts';

export type Side = 'a' | 'b';
export type Profile = 'step_free' | 'fastest';
export type Service = { railway: string; service_date: string; train_number: string };
export type CarLabel = { number: number } | { from_front: { nth: number; of: number } };
interface Advice {
  one?: { label: CarLabel; wait_node: number; alight_node: number };
}
export interface Offer {
  key: Service;
  car: { advice: Advice };
  estimated_departure_a: number;
  live: string;
  catch: { catchable: boolean; slack_ms: number };
}
export interface Message {
  kind: string;
  text: L10n;
  reason?: string;
  service?: Service;
  car?: CarLabel;
  at?: Side | 'train';
}
export interface Snapshot {
  plan: { profile: Profile };
  car?: { label: CarLabel };
  saved_at_unix_ms: number;
}
export interface JourneyState {
  revision: number;
  phase: { kind: string; reason?: string; offer?: Service; service?: Service };
  offers?: { offers: Offer[]; too_tight: Offer[] };
  advice?: Advice;
  prompt?: Message;
  unconfirmed_lifts: Side[];
  snapshot: Snapshot;
}
export interface Train {
  railway: string;
  train_number: string;
  status: string;
  observed_at_unix_ms?: number;
  highlight: boolean;
  lon_e7: number;
  lat_e7: number;
}
interface Mirror {
  enabled: boolean;
  simulated: boolean;
  needsStationClockCheck: boolean;
  attributionId?: string;
  state: JourneyState | null;
  notice?: Message;
  trains: Train[];
  via: string[];
  instruction?: L10n;
  paused: boolean;
  error: boolean;
  busy: boolean;
}
export const useJourney = create<Mirror>(() => ({
  enabled: false,
  simulated: false,
  needsStationClockCheck: false,
  state: null,
  trains: [],
  via: [],
  paused: false,
  error: false,
  busy: false,
}));
