import type { StationEngine } from './engine.ts';

/** The live engine, for imperative camera work from UI event handlers. */
export const engineRef: { current: StationEngine | null } = { current: null };
