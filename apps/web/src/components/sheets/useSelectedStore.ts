import { useMemo } from 'react';
import { matchStoreProfile, type StoreProfile } from '../../data/storePages.ts';
import type { Poi } from '../../domain/types.ts';
import { useApp } from '../../state/store.ts';

export function useSelected(): Poi | undefined {
  return useApp((s) => (s.selectedPoiId ? s.station.pois.find((p) => p.id === s.selectedPoiId) : undefined));
}

export function useMatchedStore(poi: Poi | undefined): StoreProfile | undefined {
  const storeProfiles = useApp((s) => s.storeProfiles);
  return useMemo(() => (poi ? matchStoreProfile(poi, storeProfiles) : undefined), [poi, storeProfiles]);
}

export function useSelectedStoreProfile(): StoreProfile | undefined {
  return useMatchedStore(useSelected());
}
