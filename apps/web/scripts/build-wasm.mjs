#!/usr/bin/env node
/**
 * Builds (or syncs) the split Rust wasm map modules (`pkg-webgpu`, `pkg-webgl2`)
 * and the synthetic 3D `.knznav` station fixture into `apps/web/public/wasm/`
 * (gitignored).
 *
 *   node scripts/build-wasm.mjs             # build/sync if crates/ outputs missing or copy fresh
 *   node scripts/build-wasm.mjs --if-missing # no-op when public/wasm/* already exists
 *   node scripts/build-wasm.mjs --force      # always rebuild via crates/knz-ffi/web/build.sh
 */
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const WEB_DIR = path.resolve(SCRIPT_DIR, '..');
const REPO_ROOT = path.resolve(WEB_DIR, '..', '..');
const FFI_WEB_DIR = path.join(REPO_ROOT, 'crates', 'knz-ffi', 'web');
const OUT_DIR = path.join(WEB_DIR, 'public', 'wasm');

const args = new Set(process.argv.slice(2));
const ifMissing = args.has('--if-missing');
const force = args.has('--force');

const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), '.cargo');
const cargoBin = path.join(cargoHome, 'bin');
const env = {
  ...process.env,
  PATH: fs.existsSync(cargoBin) ? `${cargoBin}${path.delimiter}${process.env.PATH ?? ''}` : process.env.PATH,
};

const REQUIRED_PUBLIC = [
  path.join(OUT_DIR, 'pkg-webgpu', 'knz_ffi.js'),
  path.join(OUT_DIR, 'pkg-webgpu', 'knz_ffi_bg.wasm'),
  path.join(OUT_DIR, 'pkg-webgl2', 'knz_ffi.js'),
  path.join(OUT_DIR, 'pkg-webgl2', 'knz_ffi_bg.wasm'),
  path.join(OUT_DIR, 'synthetic.knznav'),
];

const hasAll = (files) => files.every((f) => fs.existsSync(f));

if (ifMissing && !force && hasAll(REQUIRED_PUBLIC)) {
  process.exit(0);
}

function run(cmd, cmdArgs, cwd = REPO_ROOT) {
  const res = spawnSync(cmd, cmdArgs, { cwd, env, stdio: 'inherit' });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`${cmd} ${cmdArgs.join(' ')} exited with code ${res.status}`);
  }
}

const FFI_PKGS = [
  path.join(FFI_WEB_DIR, 'pkg-webgpu', 'knz_ffi.js'),
  path.join(FFI_WEB_DIR, 'pkg-webgpu', 'knz_ffi_bg.wasm'),
  path.join(FFI_WEB_DIR, 'pkg-webgl2', 'knz_ffi.js'),
  path.join(FFI_WEB_DIR, 'pkg-webgl2', 'knz_ffi_bg.wasm'),
];

if (force || !hasAll(FFI_PKGS)) {
  console.log('[build-wasm] Building split wasm modules (webgpu & webgl2)…');
  run('sh', [path.join(FFI_WEB_DIR, 'build.sh')]);
}

fs.mkdirSync(OUT_DIR, { recursive: true });
for (const backend of ['webgpu', 'webgl2']) {
  const srcDir = path.join(FFI_WEB_DIR, `pkg-${backend}`);
  const dstDir = path.join(OUT_DIR, `pkg-${backend}`);
  fs.mkdirSync(dstDir, { recursive: true });
  for (const name of ['knz_ffi.js', 'knz_ffi_bg.wasm']) {
    const src = path.join(srcDir, name);
    if (fs.existsSync(src)) {
      fs.copyFileSync(src, path.join(dstDir, name));
    }
  }
  for (const stale of ['knz_ffi.d.ts', 'knz_ffi_bg.wasm.d.ts']) {
    fs.rmSync(path.join(dstDir, stale), { force: true });
  }
}

const syntheticOut = path.join(OUT_DIR, 'synthetic.knznav');
if (force || !fs.existsSync(syntheticOut)) {
  console.log('[build-wasm] Generating synthetic.knznav fixture…');
  run('cargo', ['run', '--quiet', '-p', 'knz-scene', '--features', 'testkit', '--example', 'knz_scene_fixture', '--', syntheticOut]);
}

console.log('[build-wasm] Ready:', path.relative(REPO_ROOT, OUT_DIR));
