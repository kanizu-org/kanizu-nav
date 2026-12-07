import { useEffect, useState } from 'react';
import { heroPhotos } from '../../data/heroPhotoCache.ts';
import { resolveHeroImageUrl, type StoreProfile } from '../../data/storePages.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';

/**
 * The hero photo URL of a store: a sidecar photo through the downsampling LRU (decoded on
 * first use, re-resolved when the station or sidecar changes), else the profile's own
 * `hero_image`. `undefined` while a sidecar photo decodes, or when there is none.
 */
export function useStoreHeroSrc(store: StoreProfile | undefined): string | undefined {
  const version = useApp((s) => s.contentVersion);
  const key = store?.sidecar_hero ? store.poi_id : null;
  const tag = `${version}:${key}`;
  const [loaded, setLoaded] = useState<{ tag: string; url: string | undefined }>();
  useEffect(() => {
    if (!key) return;
    let live = true;
    void heroPhotos.load(key, () => knzRuntime.contentImage(key)).then((photo) => {
      if (live) setLoaded({ tag, url: photo?.url });
    });
    return () => {
      live = false;
    };
  }, [key, tag]);
  if (!key) return resolveHeroImageUrl(store?.hero_image);
  return loaded?.tag === tag ? loaded.url : heroPhotos.peek(key)?.url;
}
