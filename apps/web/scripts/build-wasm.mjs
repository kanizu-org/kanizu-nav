#!/usr/bin/env node
/**
 * Builds (or syncs) the split Rust wasm map modules (`pkg-webgpu`, `pkg-webgl2`)
 * and synthetic station and world fixtures into `apps/web/public/wasm/`
 * (gitignored).
 *
 *   node scripts/build-wasm.mjs              # rebuild what is stale, then copy into public/wasm
 *   node scripts/build-wasm.mjs --if-missing # no-op when public/wasm matches the current sources
 *   node scripts/build-wasm.mjs --force      # always rebuild via crates/knz-ffi/web/build.sh
 *   node scripts/build-wasm.mjs --world-only # emit the offline world without wasm-bindgen
 *
 * Freshness: every output carries a `.knz-build-stamp` holding a fingerprint
 * (sha256) of the bytes of every input file: crates/ (tracked and untracked,
 * minus gitignored outputs), the workspace Cargo files, toolchain config, and
 * this script. A pkg in crates/knz-ffi/web without a matching stamp is
 * rebuilt, never copied, so a build cannot ship wasm from older sources.
 */
import { spawnSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const WEB_DIR = path.resolve(SCRIPT_DIR, '..');
const REPO_ROOT = path.resolve(WEB_DIR, '..', '..');
const FFI_WEB_DIR = path.join(REPO_ROOT, 'crates', 'knz-ffi', 'web');
const OUT_DIR = path.join(WEB_DIR, 'public', 'wasm');
const STAMP = '.knz-build-stamp';
const BACKENDS = ['webgpu', 'webgl2'];
const PKG_FILES = ['knz_ffi.js', 'knz_ffi_bg.wasm'];

// Everything that can change the wasm or the synthetic fixture.
const INPUT_PATHS = [
  'crates',
  'schemas/world-index.v1.schema.json',
  'Cargo.toml',
  'Cargo.lock',
  'rust-toolchain',
  'rust-toolchain.toml',
  '.cargo/config.toml',
  '.cargo/config',
  path.relative(REPO_ROOT, fileURLToPath(import.meta.url)),
];

const args = new Set(process.argv.slice(2));
const ifMissing = args.has('--if-missing');
const force = args.has('--force');

const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), '.cargo');
const cargoBin = path.join(cargoHome, 'bin');
const env = {
  ...process.env,
  KNZ_WEB_TRANSIT: args.has('--demo') ? 'demo' : 'on',
  PATH: fs.existsSync(cargoBin) ? `${cargoBin}${path.delimiter}${process.env.PATH ?? ''}` : process.env.PATH,
};

function git(gitArgs) {
  const res = spawnSync('git', gitArgs, { cwd: REPO_ROOT, encoding: 'utf8', maxBuffer: 64 << 20 });
  return res.status === 0 ? res.stdout : null;
}

/** Input files, repo-relative. Prefers git (honours .gitignore); falls back to a walk. */
function listInputs() {
  const listed = git(['ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', ...INPUT_PATHS])
    ?.split('\0')
    .filter(Boolean);
  // An empty listing (e.g. a tree inside a parent repo that ignores it) would hash no sources.
  if (listed?.includes('Cargo.toml')) return listed;
  const out = [];
  const walk = (rel) => {
    const abs = path.join(REPO_ROOT, rel);
    if (!fs.existsSync(abs)) return;
    if (!fs.statSync(abs).isDirectory()) return void out.push(rel);
    for (const name of fs.readdirSync(abs)) {
      if (name === 'target' || name === 'node_modules' || name.startsWith('pkg')) continue;
      walk(path.join(rel, name));
    }
  };
  INPUT_PATHS.forEach(walk);
  if (!out.includes('Cargo.toml')) throw new Error(`[build-wasm] no Cargo.toml under ${REPO_ROOT}; cannot fingerprint the sources`);
  return out;
}

function computeStamp() {
  const hash = crypto.createHash('sha256');
  hash.update(`KNZ_WEB_TRANSIT=${env.KNZ_WEB_TRANSIT}\0`);
  hash.update(`KNZ_WASM_CORE_OPT_LEVEL=${process.env.KNZ_WASM_CORE_OPT_LEVEL ?? ''}\0`);
  for (const rel of [...new Set(listInputs())].sort()) {
    const abs = path.join(REPO_ROOT, rel);
    hash.update(`${rel}\0`);
    // A tracked file deleted in the worktree still changes the hash via its absence.
    hash.update(fs.existsSync(abs) ? fs.readFileSync(abs) : '<deleted>');
    hash.update('\0');
  }
  const commit = git(['rev-parse', '--short=12', 'HEAD'])?.trim() ?? 'unknown';
  const dirty = (git(['status', '--porcelain', '--', ...INPUT_PATHS]) ?? '').trim() !== '';
  return { fingerprint: hash.digest('hex').slice(0, 16), commit, dirty, transit: env.KNZ_WEB_TRANSIT };
}

const describe = (s) => `${s.fingerprint} (commit ${s.commit}${s.dirty ? ', dirty worktree' : ''})`;

function readStamp(dir) {
  try {
    return JSON.parse(fs.readFileSync(path.join(dir, STAMP), 'utf8'));
  } catch {
    return null;
  }
}

const sha256 = (abs) => crypto.createHash('sha256').update(fs.readFileSync(abs)).digest('hex');

// The stamp also records each output's hash, so outputs replaced behind its back
// (crates/knz-ffi/web/build.sh run directly) no longer match it.
function writeStamp(dir, stamp, files) {
  const hashes = Object.fromEntries(files.map((f) => [f, sha256(path.join(dir, f))]));
  fs.writeFileSync(path.join(dir, STAMP), `${JSON.stringify({ ...stamp, files: hashes }, null, 2)}\n`);
}

const hasAll = (dir, files) => files.every((f) => fs.existsSync(path.join(dir, f)));
function isFresh(dir, files, stamp) {
  if (!hasAll(dir, files)) return false;
  const prev = readStamp(dir);
  return prev?.fingerprint === stamp.fingerprint && files.every((f) => prev.files?.[f] === sha256(path.join(dir, f)));
}

function run(cmd, cmdArgs, cwd = REPO_ROOT) {
  const res = spawnSync(cmd, cmdArgs, { cwd, env, stdio: 'inherit' });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`${cmd} ${cmdArgs.join(' ')} exited with code ${res.status}`);
  }
}

// Computed before any build: if sources change mid-build, the next run sees a mismatch.
const stamp = computeStamp();
const fixtureArgs = ['run', '--quiet', '--locked', '-p', 'knz-scene', '--features', 'testkit', '--example', 'knz_scene_fixture', '--'];

// The generator owns the tile grid and filenames. Remember the complete list so
// even a single missing or modified tile invalidates --if-missing.
const worldDir = path.join(OUT_DIR, 'world');
let worldFiles = Object.keys(readStamp(worldDir)?.files ?? {});
if (force || !worldFiles.length || !isFresh(worldDir, worldFiles, stamp)) {
  console.log('[build-wasm] Generating synthetic world…');
  fs.rmSync(worldDir, { recursive: true, force: true });
  run('cargo', [...fixtureArgs, '--world-out', worldDir]);
  worldFiles = fs.readdirSync(worldDir, { recursive: true }).filter((f) => fs.statSync(path.join(worldDir, f)).isFile()).sort();
  writeStamp(worldDir, stamp, worldFiles);
}
if (args.has('--world-only')) process.exit(0);

const PUBLIC_FILES = [
  ...BACKENDS.flatMap((b) => PKG_FILES.map((f) => `pkg-${b}/${f}`)),
  'synthetic.knznav',
  ...worldFiles.map((f) => `world/${f}`),
];

if (ifMissing && !force && isFresh(OUT_DIR, PUBLIC_FILES, stamp)) {
  console.log(`[build-wasm] public/wasm is up to date: wasm ${describe(stamp)}`);
  process.exit(0);
}

const staleBackends = BACKENDS.filter((b) => force || !isFresh(path.join(FFI_WEB_DIR, `pkg-${b}`), PKG_FILES, stamp));
if (staleBackends.length > 0) {
  for (const b of staleBackends) {
    const pkgDir = path.join(FFI_WEB_DIR, `pkg-${b}`);
    const prev = readStamp(pkgDir);
    const why = force
      ? '--force'
      : !prev
        ? 'no build stamp'
        : prev.fingerprint === stamp.fingerprint
          ? 'outputs changed since their build stamp'
          : `built from ${describe(prev)}`;
    console.log(`[build-wasm] pkg-${b} is stale (${why}); rebuilding…`);
    // A failed build must not leave an old stamp next to half-written outputs.
    fs.rmSync(path.join(pkgDir, STAMP), { force: true });
  }
  run('sh', [path.join(FFI_WEB_DIR, 'build.sh'), ...staleBackends]);
  for (const b of staleBackends) writeStamp(path.join(FFI_WEB_DIR, `pkg-${b}`), stamp, PKG_FILES);
}

fs.mkdirSync(OUT_DIR, { recursive: true });
// Invalidate public/wasm until every output below is in place.
fs.rmSync(path.join(OUT_DIR, STAMP), { force: true });
for (const backend of BACKENDS) {
  const srcDir = path.join(FFI_WEB_DIR, `pkg-${backend}`);
  const dstDir = path.join(OUT_DIR, `pkg-${backend}`);
  fs.mkdirSync(dstDir, { recursive: true });
  for (const name of [...PKG_FILES, STAMP]) {
    fs.copyFileSync(path.join(srcDir, name), path.join(dstDir, name));
  }
  for (const stale of ['knz_ffi.d.ts', 'knz_ffi_bg.wasm.d.ts']) {
    fs.rmSync(path.join(dstDir, stale), { force: true });
  }
}

const syntheticOut = path.join(OUT_DIR, 'synthetic.knznav');
const syntheticStamp = `${syntheticOut}.stamp`;
let syntheticFresh = false;
try {
  syntheticFresh = fs.existsSync(syntheticOut) && fs.readFileSync(syntheticStamp, 'utf8').trim() === stamp.fingerprint;
} catch {}
if (force || !syntheticFresh) {
  console.log('[build-wasm] Generating synthetic.knznav fixture…');
  run('cargo', [...fixtureArgs, syntheticOut]);
  fs.writeFileSync(syntheticStamp, `${stamp.fingerprint}\n`);
}

writeStamp(OUT_DIR, stamp, PUBLIC_FILES);
console.log(`[build-wasm] Ready: ${path.relative(REPO_ROOT, OUT_DIR)} with wasm ${describe(stamp)}`);
