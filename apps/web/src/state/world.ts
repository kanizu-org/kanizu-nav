import { create } from 'zustand';
import type { WorldState } from '../wasm/world.ts';

/** Snapshot from Rust, plus whether the browser provided a drawing surface. */
export const useWorld = create<{ snapshot: WorldState | null; flat: boolean }>(() => ({ snapshot: null, flat: false }));

/** UI choices only. Journey planning consumes these in Slice 0.10. */
export const useStationPair = create<{ from: string | null; to: string | null }>(() => ({ from: null, to: null }));
