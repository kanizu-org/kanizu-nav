import fs from 'node:fs';
import type { IncomingMessage, ServerResponse } from 'node:http';
import path from 'node:path';
import { fileURLToPath, URL } from 'node:url';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, type Connect, type Plugin } from 'vite';

const DEMO_STORES_PREFIX = '/__demo-stores/';
const DEMO_BUNDLES_PREFIX = '/__demo-bundles/';
const BUNDLE_FILE_RE = /^[a-z0-9][a-z0-9._-]*\.knznav$/;
const OPTIONAL_SIDECAR_JSON_RE = /^[a-z0-9][a-z0-9._-]*(?:\.lockers)?\.json$/i;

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

    // /__demo-bundles/index.json — dynamic discovery of local-data/*.knznav
    const bundleTail = pathname.slice(DEMO_BUNDLES_PREFIX.length);
    if (bundleTail === 'index.json') {
      const bundles: { file: string; slug: string; size_bytes: number }[] = [];
      try {
        if (fs.existsSync(localDataDir)) {
          for (const entry of fs.readdirSync(localDataDir)) {
            if (!BUNDLE_FILE_RE.test(entry)) continue;
            const resolved = resolveContainedFile(localDataDir, entry);
            if (!resolved) continue;
            bundles.push({
              file: entry,
              slug: entry.slice(0, -'.knznav'.length),
              size_bytes: resolved.stat.size,
            });
          }
          bundles.sort((a, b) => a.slug.localeCompare(b.slug));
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
  plugins: [react(), tailwindcss(), demoSidecarPlugin()],
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  server: { host: true, port: 5183 },
  build: {
    target: 'es2022',
    // The Japanese face ships as ~120 unicode-range slices per weight; a browser fetches only the
    // few a page uses. Inlining the small ones as base64 would put them all in the stylesheet.
    assetsInlineLimit: 0,
    // three's core is ~0.7 MB minified on its own; it is isolated below so it caches independently
    chunkSizeWarningLimit: 800,
    rolldownOptions: {
      output: {
        codeSplitting: {
          // Core only: the glTF loader/exporter add-ons stay in the lazily loaded package chunks.
          groups: [{ name: 'three', test: /node_modules[\\/]three[\\/]build[\\/]/ }],
        },
      },
    },
  },
});
