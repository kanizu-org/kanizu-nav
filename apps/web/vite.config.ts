import fs from 'node:fs';
import type { IncomingMessage, ServerResponse } from 'node:http';
import path from 'node:path';
import { fileURLToPath, URL } from 'node:url';
import { inflateRawSync } from 'node:zlib';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type Connect, type Plugin } from 'vite';

const DEMO_STORES_PREFIX = '/__demo-stores/';
const DEMO_BUNDLES_PREFIX = '/__demo-bundles/';
const BUNDLE_FILE_RE = /^[a-z0-9][a-z0-9._-]*\.knznav$/;
const OPTIONAL_SIDECAR_JSON_RE = /^[a-z0-9][a-z0-9._-]*(?:\.lockers)?\.json$/i;
const MAX_ZIP_META_BYTES = 4 * 1024 * 1024;

const STORE_MIME: Record<string, string> = {
  '.json': 'application/json; charset=utf-8',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.png': 'image/png',
  '.webp': 'image/webp',
  '.svg': 'image/svg+xml; charset=utf-8',
  '.avif': 'image/avif',
};

function resolveContainedFile(baseDir: string, relPath: string): { filePath: string; stat: fs.Stats } | null {
  if (!fs.existsSync(baseDir)) return null;
  const normalizedBase = path.resolve(baseDir);
  const candidate = path.resolve(normalizedBase, relPath);
  if (!candidate.startsWith(normalizedBase + path.sep)) return null;
  try {
    const realBase = fs.realpathSync(normalizedBase);
    const realTarget = fs.realpathSync(candidate);
    if (!realTarget.startsWith(realBase + path.sep)) return null;
    const stat = fs.statSync(realTarget);
    if (!stat.isFile()) return null;
    return { filePath: realTarget, stat };
  } catch {
    return null;
  }
}

interface BundleManifestMeta {
  station_id: string | null;
  name: { ja: string; en: string } | null;
  floor_count: number | null;
}

interface CachedManifestMeta {
  mtimeMs: number;
  size: number;
  meta: BundleManifestMeta;
}

const manifestMetaCache = new Map<string, CachedManifestMeta>();

function normalizeZipEntryName(name: string): string {
  return name.replace(/^\.\/+/, '');
}

/** Fast central-directory read of only `manifest.json` from a `.knznav` ZIP without reading GLB payloads. */
function readManifestJsonFromZipFast(filePath: string, fileSize: number): string | null {
  if (fileSize < 22) return null;
  let fd: number | null = null;
  try {
    fd = fs.openSync(filePath, 'r');
    const tailLen = Math.min(fileSize, 65557);
    const tail = Buffer.allocUnsafe(tailLen);
    fs.readSync(fd, tail, 0, tailLen, fileSize - tailLen);

    let eocd = -1;
    for (let i = tailLen - 22; i >= 0; i--) {
      if (tail.readUInt32LE(i) === 0x06054b50 && tail.readUInt16LE(i + 20) === tailLen - (i + 22)) {
        eocd = i;
        break;
      }
    }
    if (eocd < 0) return null;

    const cdSize = tail.readUInt32LE(eocd + 12);
    const cdOffset = tail.readUInt32LE(eocd + 16);
    if (
      cdSize === 0xffffffff ||
      cdOffset === 0xffffffff ||
      cdSize > MAX_ZIP_META_BYTES ||
      cdOffset + cdSize > fileSize
    ) {
      return null;
    }

    const cd = Buffer.allocUnsafe(cdSize);
    fs.readSync(fd, cd, 0, cdSize, cdOffset);

    let pos = 0;
    while (pos + 46 <= cdSize) {
      if (cd.readUInt32LE(pos) !== 0x02014b50) break;
      const method = cd.readUInt16LE(pos + 10);
      const compSize = cd.readUInt32LE(pos + 20);
      const uncompSize = cd.readUInt32LE(pos + 24);
      const nameLen = cd.readUInt16LE(pos + 28);
      const extraLen = cd.readUInt16LE(pos + 30);
      const commentLen = cd.readUInt16LE(pos + 32);
      const localHeaderOffset = cd.readUInt32LE(pos + 42);
      const nextPos = pos + 46 + nameLen + extraLen + commentLen;
      if (nextPos > cdSize) break;
      const rawName = cd.subarray(pos + 46, pos + 46 + nameLen).toString('utf8');
      pos = nextPos;

      if (normalizeZipEntryName(rawName) !== 'manifest.json') continue;
      if (
        compSize === 0xffffffff ||
        uncompSize === 0xffffffff ||
        compSize > 2 * 1024 * 1024 ||
        uncompSize > MAX_ZIP_META_BYTES
      ) {
        return null;
      }
      if (localHeaderOffset + 30 > fileSize) return null;

      const lh = Buffer.allocUnsafe(30);
      fs.readSync(fd, lh, 0, 30, localHeaderOffset);
      if (lh.readUInt32LE(0) !== 0x04034b50) return null;
      const lhNameLen = lh.readUInt16LE(26);
      const lhExtraLen = lh.readUInt16LE(28);
      const dataOffset = localHeaderOffset + 30 + lhNameLen + lhExtraLen;
      if (dataOffset + compSize > fileSize) return null;

      const compBuf = Buffer.allocUnsafe(compSize);
      fs.readSync(fd, compBuf, 0, compSize, dataOffset);
      if (method === 0) return compBuf.toString('utf8');
      if (method === 8) return inflateRawSync(compBuf, { maxOutputLength: MAX_ZIP_META_BYTES }).toString('utf8');
      return null;
    }
    return null;
  } catch {
    return null;
  } finally {
    if (fd !== null) {
      try {
        fs.closeSync(fd);
      } catch {
        /* ignore close error */
      }
    }
  }
}

function readBundleManifestMeta(filePath: string, stat: fs.Stats): BundleManifestMeta {
  const cached = manifestMetaCache.get(filePath);
  if (cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size) return cached.meta;

  let meta: BundleManifestMeta = { station_id: null, name: null, floor_count: null };
  try {
    const rawJson = readManifestJsonFromZipFast(filePath, stat.size);
    if (rawJson) {
      const parsed = JSON.parse(rawJson) as Record<string, unknown>;
      const station_id = typeof parsed.station_id === 'string' && parsed.station_id.trim() ? parsed.station_id.trim() : null;
      let name: { ja: string; en: string } | null = null;
      if (typeof parsed.name === 'string' && parsed.name.trim()) {
        const s = parsed.name.trim();
        name = { ja: s, en: s };
      } else if (parsed.name && typeof parsed.name === 'object') {
        const n = parsed.name as Record<string, unknown>;
        const ja = typeof n.ja === 'string' && n.ja.trim() ? n.ja.trim() : null;
        const en = typeof n.en === 'string' && n.en.trim() ? n.en.trim() : null;
        if (ja || en) name = { ja: ja ?? en!, en: en ?? ja! };
      }
      let floor_count: number | null = null;
      if (Array.isArray(parsed.floors)) {
        const dedup = new Set<string>();
        for (const f of parsed.floors) {
          if (!f || typeof f !== 'object') continue;
          const rec = f as Record<string, unknown>;
          if (typeof rec.glb_path === 'string' && typeof rec.z_m === 'number') {
            dedup.add(`${normalizeZipEntryName(rec.glb_path)}\0${Math.round(rec.z_m * 1000)}`);
          }
        }
        floor_count = dedup.size > 0 ? dedup.size : parsed.floors.length;
      }
      meta = { station_id, name, floor_count };
    }
  } catch {
    /* invalid or unreadable manifest falls back to null metadata */
  }
  manifestMetaCache.set(filePath, { mtimeMs: stat.mtimeMs, size: stat.size, meta });
  return meta;
}

function send404(res: ServerResponse) {
  res.statusCode = 404;
  res.setHeader('Content-Type', 'text/plain; charset=utf-8');
  res.setHeader('X-Content-Type-Options', 'nosniff');
  res.setHeader('Cache-Control', 'no-store');
  res.end('Not Found');
}

function createDemoSidecarMiddleware(): Connect.NextHandleFunction {
  const localDataDir = path.resolve(fileURLToPath(new URL('../../local-data', import.meta.url)));
  const demoStoresDir = path.resolve(localDataDir, 'demo-stores');

  return (req: IncomingMessage, res: ServerResponse, next: Connect.NextFunction) => {
    const rawUrl = req.url ?? '';
    const pathname = rawUrl.split('?')[0];

    const isStores = pathname.startsWith(DEMO_STORES_PREFIX);
    const isBundles = pathname.startsWith(DEMO_BUNDLES_PREFIX);
    if (!isStores && !isBundles) return next();

    const method = (req.method ?? 'GET').toUpperCase();
    if (method !== 'GET' && method !== 'HEAD') {
      res.statusCode = 405;
      res.end('Method Not Allowed');
      return;
    }

    if (isStores) {
      let relPath: string;
      try {
        relPath = decodeURIComponent(pathname.slice(DEMO_STORES_PREFIX.length));
      } catch {
        res.statusCode = 400;
        res.end('Bad Request');
        return;
      }
      if (!relPath || relPath.includes('\0') || relPath.includes('\\') || relPath.startsWith('/')) {
        return send404(res);
      }
      const ext = path.extname(relPath).toLowerCase();
      const mime = STORE_MIME[ext];
      if (!mime) return send404(res);

      const resolved = resolveContainedFile(demoStoresDir, relPath);
      if (!resolved) {
        if (OPTIONAL_SIDECAR_JSON_RE.test(relPath)) {
          res.statusCode = 204;
          res.setHeader('X-Content-Type-Options', 'nosniff');
          res.setHeader('Cache-Control', 'no-store');
          res.end();
          return;
        }
        return send404(res);
      }

      res.statusCode = 200;
      res.setHeader('Content-Type', mime);
      res.setHeader('Content-Length', String(resolved.stat.size));
      res.setHeader('X-Content-Type-Options', 'nosniff');
      if (ext === '.svg') {
        res.setHeader('Content-Security-Policy', "default-src 'none'; style-src 'unsafe-inline'; sandbox");
      }
      res.setHeader('Cache-Control', 'no-store');
      if (method === 'HEAD') {
        res.end();
        return;
      }
      const stream = fs.createReadStream(resolved.filePath);
      res.on('close', () => stream.destroy());
      stream.on('error', () => {
        if (!res.headersSent) send404(res);
        else res.end();
      });
      stream.pipe(res);
      return;
    }

    // /__demo-bundles/index.json — dynamic discovery of local-data/*.knznav (with cached manifest.json metadata)
    const bundleTail = pathname.slice(DEMO_BUNDLES_PREFIX.length);
    if (bundleTail === 'index.json') {
      const bundles: ({ file: string; slug: string; size_bytes: number } & BundleManifestMeta)[] = [];
      const seenPaths = new Set<string>();
      try {
        if (fs.existsSync(localDataDir)) {
          for (const entry of fs.readdirSync(localDataDir)) {
            if (!BUNDLE_FILE_RE.test(entry)) continue;
            const resolved = resolveContainedFile(localDataDir, entry);
            if (!resolved) continue;
            seenPaths.add(resolved.filePath);
            const meta = readBundleManifestMeta(resolved.filePath, resolved.stat);
            bundles.push({
              file: entry,
              slug: entry.slice(0, -'.knznav'.length),
              size_bytes: resolved.stat.size,
              ...meta,
            });
          }
          bundles.sort((a, b) => (b.floor_count ?? 0) - (a.floor_count ?? 0) || a.slug.localeCompare(b.slug));
        }
        for (const cachedPath of manifestMetaCache.keys()) {
          if (!seenPaths.has(cachedPath)) manifestMetaCache.delete(cachedPath);
        }
      } catch {
        /* missing or unreadable local-data/ yields an empty list */
      }
      const body = JSON.stringify({ bundles });
      res.statusCode = 200;
      res.setHeader('Content-Type', 'application/json; charset=utf-8');
      res.setHeader('Content-Length', String(Buffer.byteLength(body)));
      res.setHeader('X-Content-Type-Options', 'nosniff');
      res.setHeader('Cache-Control', 'no-store');
      res.end(method === 'HEAD' ? undefined : body);
      return;
    }

    // /__demo-bundles/<file>.knznav — strict filename validation & streaming
    if (!BUNDLE_FILE_RE.test(bundleTail)) return send404(res);
    const resolved = resolveContainedFile(localDataDir, bundleTail);
    if (!resolved) return send404(res);

    res.statusCode = 200;
    res.setHeader('Content-Type', 'application/octet-stream');
    res.setHeader('Content-Length', String(resolved.stat.size));
    res.setHeader('X-Content-Type-Options', 'nosniff');
    res.setHeader('Cache-Control', 'no-store');
    if (method === 'HEAD') {
      res.end();
      return;
    }
    const stream = fs.createReadStream(resolved.filePath);
    res.on('close', () => stream.destroy());
    stream.on('error', () => {
      if (!res.headersSent) send404(res);
      else res.end();
    });
    stream.pipe(res);
  };
}

/** Dev/preview-only middleware for optional local-data sidecars and `.knznav` demo bundles. */
function demoSidecarPlugin(): Plugin {
  const middleware = createDemoSidecarMiddleware();
  return {
    name: 'kanizu-demo-sidecar',
    configureServer(server) {
      server.middlewares.use(middleware);
    },
    configurePreviewServer(server) {
      server.middlewares.use(middleware);
    },
  };
}

export default defineConfig({
  plugins: [react(), tailwindcss(), demoSidecarPlugin(), {
    name: 'require-matching-transit-build',
    apply: 'build',
    configResolved(config) {
      // Even a direct `vite build` must never copy a stale dev WASM module.
      for (const backend of ['webgpu', 'webgl2']) {
        const file = path.join(config.publicDir, 'wasm', `pkg-${backend}`, 'knz_ffi.js');
        if (fs.readFileSync(file,'utf8').includes('newDemo(') !== (config.mode === 'demo')) {
          throw new Error('Transit build mismatch. Use npm run build or npm run build:demo.');
        }
      }
    },
  }],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  server: {
    host: true,
    port: 5183,
    fs: { allow: [fileURLToPath(new URL('../..', import.meta.url))] },
  },
  build: {
    target: 'es2022',
    // The Japanese face ships as ~120 unicode-range slices per weight; a browser fetches only the
    // few a page uses. Inlining the small ones as base64 would put them all in the stylesheet.
    assetsInlineLimit: 0,
    chunkSizeWarningLimit: 800,
  },
});
