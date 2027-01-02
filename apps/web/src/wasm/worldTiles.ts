/** The bundled world's twelve building tiles, in one chunk: the renderer wants them all at once. */
export const WORLD_TILES = import.meta.glob<string>('../../public/wasm/world/tiles/15/*/*.glb', {
  eager: true, query: '?url&inline', import: 'default',
});
