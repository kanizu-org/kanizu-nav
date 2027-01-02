#!/usr/bin/env node
/**
 * Cuts the web fonts down to what the app uses and writes `src/assets/fonts/*.woff2`,
 * `src/styles/fonts.css`, `fonts-kanji.css` and `fonts-ext.css`. All are committed, so a normal build needs
 * neither Python nor a network.
 *
 *   node scripts/subset-fonts.mjs          # rebuild (needs `uv`; downloads the pinned sources once)
 *   node scripts/subset-fonts.mjs --check  # no screen of the app itself needs an ext file, nor an English or Korean one a core file
 *
 * Every font is cut into `core`, every character the app itself can show (the UI strings, the sources and
 * font-core-places.txt), and `ext`, the rest of the typeface, for station packages and search text.
 *
 * In the two Japanese fonts, core is a thousand kanji. These parts come out of it, for screens that need few:
 *   latin   Latin and the language names, which the language button shows on every screen.
 *   kana    Kana and the words on station signs. English and Korean screens show the sign text under a name,
 *           always at weight 400, so that weight has its own file.
 *   gap     Noto only: symbols the app shows that M PLUS 2 lacks. The Evolved stack falls through to Noto for
 *           them, and must not fetch more of it to draw one arrow.
 *   gap-zh  The same for Chinese characters.
 *
 * The browser paints nothing until fonts.css is in, and a kanji unicode-range list is long. So fonts.css has only
 * the short ones. The kanji (`core` of the Japanese fonts, `gap-zh`) and `ext` have a stylesheet each, which
 * main.tsx loads without holding up the first paint. No font is preloaded: that delays the first paint too.
 *
 * What is kept, and why nothing looks different:
 *   - Weights 400-700 of the variable masters. app.css asks for 400, 500, 600 and 700. The old static faces
 *     drew 600 as 700, so each @font-face pins its weights instead of opening the whole range.
 *   - Only the characters the old @fontsource slices served (`limit`, `drop`). Serving more would take text
 *     away from the font that draws it today.
 *   - The features the browser applies by itself, plus the ones app.css turns on (palt, tnum, lnum), plus
 *     `halt`, which Chromium uses to close up adjacent Japanese punctuation.
 *   - Hinting, since Windows draws with it.
 */
import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const WEB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO = path.resolve(WEB, '..', '..');
const OUT = path.join(WEB, 'src', 'assets', 'fonts');
const CSS = path.join(WEB, 'src', 'styles', 'fonts.css');
const CSS_KANJI = path.join(WEB, 'src', 'styles', 'fonts-kanji.css');
const CSS_EXT = path.join(WEB, 'src', 'styles', 'fonts-ext.css');

const SOURCE = 'https://raw.githubusercontent.com/google/fonts/d50d12f162efc7bde4ce60f64b03949c56c9f317/ofl';
const TOOLS = ['--no-project', '--with', 'fonttools==4.69.1', '--with', 'brotli==1.2.0'];

const AUTOMATIC = ['ccmp', 'locl', 'rvrn', 'liga', 'kern', 'mark', 'mkmk'];
/** Unaccented text with its punctuation, kept in one file because the browser does not kern across two. */
const PLAIN = [[0x20, 0x7e], [0xa0], [0x2013, 0x2014], [0x2018, 0x201e], [0x2022], [0x2026], [0x2032, 0x2033], [0x2212]];
const LATIN = [...PLAIN, [0xa1, 0xff], [0x131], [0x152, 0x153], [0x300, 0x304], [0x308, 0x309], [0x323], [0x2039, 0x203a], [0x20ac], [0x2122]];
/** What the old Barlow file held: Google Fonts' `latin` subset. */
const BARLOW = [[0x20, 0x7e], [0xa0, 0xff], [0x131], [0x152, 0x153], [0x2bb, 0x2bc], [0x2c6], [0x2da], [0x2dc], [0x300, 0x301], [0x303, 0x304], [0x308, 0x309], [0x323], [0x2013, 0x2014], [0x2018, 0x201a], [0x201c, 0x201e], [0x2022], [0x2026], [0x2032, 0x2033], [0x2039, 0x203a], [0x2044], [0x20ac], [0x2122], [0x2212], [0x2215]];
/** Full-width punctuation stays with kana: both are spaced against each other. */
const JAPANESE = [...LATIN, [0x3000, 0x30ff], [0xff01, 0xff5e], [0xffe5]];
const LANGUAGE_NAMES = '日本語繁體中文简体';
/** The words on station signs, and the Japanese names in the English licence texts. */
const SIGNS =
  '改札央東西南北出入口番線方面行駅階段地上下新幹乗換連絡通路' +
  '手洗男女多目的案内所切符券売機精算待合室救護授乳喫煙忘物取扱窓非常店総車優先' +
  '京都交局公共協議会替';

/**
 * [file suffix, axis limits, CSS font-weights] for each file of a part. 600 draws as 700, as it always has.
 * Every part lists the same weights, never a range such as `400 500` beside a `400`: the browser picks one
 * font-weight value of the family first, and then looks for the character only in the faces with that value.
 */
const ONE_FILE = [['', 'wght=400:700', ['400', '500', '700']]];
const KANA_FILES = [['-400', 'wght=400', ['400']], ['-500', 'wght=500:700', ['500', '700']]];

/**
 * `weight`: of a static font; the others are variable. `always`: kept out of `ext`
 * whether or not the app uses them. `japanese`: has the parts above. `limit`, `drop`: what the old files served, as the
 * only ranges allowed or the characters left out.
 */
const FONTS = [
  {
    name: 'm-plus-2', family: 'M PLUS 2', src: 'mplus2/MPLUS2[wght].ttf',
    sha256: '2e4f45c2391355fb03195da4854ffbe85fea49bfdff5cc51020238083af6b75c',
    features: [...AUTOMATIC, 'tnum'], always: JAPANESE, japanese: true,
    drop: [[0x2d8], [0x2db], [0x302], [0x305, 0x306], [0x30a, 0x30b], [0x30f], [0x311, 0x312], [0x31b], [0x324], [0x326, 0x328], [0x32e], [0x331], [0x2017], [0x2070], [0x2219], [0x4e6d], [0x5350], [0x26ed9]],
  },
  {
    name: 'noto-sans-jp', family: 'Noto Sans JP', src: 'notosansjp/NotoSansJP[wght].ttf',
    sha256: 'c2f3b4d463500a2ddcd3849cded1fceeb9fd6d1c32e6cbecd568453ba50fc68f',
    features: [...AUTOMATIC, 'palt', 'halt'], always: JAPANESE, japanese: true, gapOf: 'm-plus-2',
    drop: [[0x391, 0x3c9], [0x2160, 0x216b], [0x2170, 0x217b], [0x30ede], [0x3106c]],
  },
  {
    name: 'roboto', family: 'Roboto', src: 'roboto/Roboto[wdth,wght].ttf',
    sha256: 'd7598e12c5dbef095ff8272cfc55da0250bd07fbdecbac8a530b9b277872a134',
    axes: ['wdth=100'], features: [...AUTOMATIC, 'tnum', 'lnum'], always: PLAIN,
    drop: [[0x2d8, 0x2d9], [0x2db], [0x30f], [0x2000, 0x2001], [0x2003, 0x2008], [0x200a], [0x2010, 0x2011], [0x2015], [0x201b], [0x2021], [0x2025], [0x2027], [0x2030], [0x20c1], [0xee01, 0xee02], [0xf6c3], [0xfb01, 0xfb04], [0xfffc]],
  },
  {
    name: 'barlow-600', family: 'Barlow', src: 'barlow/Barlow-SemiBold.ttf',
    sha256: '86577cb32f8abe3673db53ca0f4221e6856751a4f6730c867e00f720f8bb1fc5',
    weight: '600', features: [...AUTOMATIC, 'tnum'], always: PLAIN, limit: BARLOW,
  },
  {
    name: 'barlow-700', family: 'Barlow', src: 'barlow/Barlow-Bold.ttf',
    sha256: '84e6a4d61e7c3e21f3c50ea6a4f7e5303a3467864c038be6ea3759bab8d547f9',
    weight: '700', features: [...AUTOMATIC, 'tnum'], always: PLAIN, limit: BARLOW,
  },
];

const within = (ranges) => (c) => ranges.some(([a, b = a]) => c >= a && c <= b);
const withoutComments = (code) => code.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:'"])\/\/.*$/gm, '$1');

function files(dir, test) {
  return fs.readdirSync(path.join(REPO, dir), { recursive: true, encoding: 'utf8' })
    .filter((f) => test(f)).map((f) => path.join(REPO, dir, f)).sort();
}

/** Code points the app itself can put on screen, whatever station is loaded. */
function wantedCharacters() {
  const text = [
    ...['i18n/strings.json', 'i18n/licences.json'].map((f) => fs.readFileSync(path.join(REPO, f), 'utf8')),
    ...files('apps/web/src', (f) => /\.(tsx?|json)$/.test(f) && !f.includes('.test.')).map((f) => withoutComments(fs.readFileSync(f, 'utf8'))),
    fs.readFileSync(path.join(WEB, 'scripts', 'font-core-places.txt'), 'utf8').replace(/^#.*$/gm, ''),
    // The Rust core writes guidance text. Only its kanji: its search tables list jamo and half-width kana nobody is shown.
    ...files('crates', (f) => /^knz-[a-z]+\/src\/.*\.rs$/.test(f) && !/tests?\.rs$/.test(f))
      .map((f) => withoutComments(fs.readFileSync(f, 'utf8').split('#[cfg(test)]')[0]).replace(/\P{Script=Han}/gu, '')),
  ].join('');
  return new Set([...text].map((c) => c.codePointAt(0)).filter((c) => c >= 0x20));
}

/** Code points of the English and Korean UI strings and of the language names every screen can show. */
function latinUiCharacters() {
  const { strings } = JSON.parse(fs.readFileSync(path.join(REPO, 'i18n', 'strings.json'), 'utf8'));
  const names = fs.readFileSync(path.join(WEB, 'src', 'i18n', 'lang.ts'), 'utf8').match(/AUTONYM[^{]*\{([^}]*)\}/)[1];
  return new Set([...names, ...JSON.stringify(strings, (key, value) => (['ja', 'zh-Hant', 'zh-Hans'].includes(key) ? undefined : value))].map((c) => c.codePointAt(0)));
}

// ── CSS ranges ─────────────────────────────────────────────────────────────

function unicodeRange(codes) {
  const out = [];
  for (const c of [...codes].sort((a, b) => a - b)) {
    const last = out.at(-1);
    if (last && last[1] === c - 1) last[1] = c;
    else out.push([c, c]);
  }
  const hex = (n) => n.toString(16).toUpperCase();
  return out.map(([a, b]) => `U+${hex(a)}${a === b ? '' : `-${hex(b)}`}`).join(',');
}

function parseCss(css) {
  const parts = {};
  for (const [, file, range] of css.matchAll(/fonts\/([a-z0-9.-]+)\.woff2[^}]*unicode-range: ([^;]+);/g)) {
    parts[file] = within(range.split(',').map((r) => r.trim().slice(2).split('-').map((h) => parseInt(h, 16))));
  }
  return parts;
}

// ── --check ────────────────────────────────────────────────────────────────

function check() {
  const css = [CSS, CSS_KANJI, CSS_EXT].map((f) => fs.readFileSync(f, 'utf8')).join('');
  const has = parseCss(css);
  const inFile = (file, c) => Boolean(has[file]?.(c));
  const latinUi = latinUiCharacters();
  const wrong = [];
  const weights = {};
  for (const [, family, weight, range] of css.matchAll(/font-family: '([^']+)';[^}]*font-weight: ([^;]+);[^}]*unicode-range: ([^;]+);/g)) {
    ((weights[family] ??= {})[weight] ??= []).push(range);
  }
  for (const [family, ranges] of Object.entries(weights)) {
    if (new Set(Object.values(ranges).map((list) => list.sort().join(';'))).size > 1) wrong.push(`${family}: its font-weights (${Object.keys(ranges).join(', ')}) do not all have the same characters`);
  }
  for (const c of wantedCharacters()) {
    const say = (why) => wrong.push(`${String.fromCodePoint(c)} U+${c.toString(16).toUpperCase()}: ${why}`);
    for (const { name, japanese, gapOf } of FONTS) {
      const core = inFile(`${name}.core`, c);
      if (inFile(`${name}.ext`, c)) say(`only in ${name}.ext`);
      if (japanese && core && latinUi.has(c)) say(`on English or Korean screens, so it belongs in ${name}.kana (add it to SIGNS)`);
      if (gapOf && ['latin', 'kana-400', 'core'].some((part) => inFile(`${name}.${part}`, c)) && !['latin', 'kana-400', 'core', 'ext'].some((part) => inFile(`${gapOf}.${part}`, c))) say(`not in ${gapOf}, so it belongs in ${name}.gap`);
    }
  }
  if (wrong.length) {
    console.error(`The web fonts do not fit what the app shows:\n  ${wrong.join('\n  ')}\nRun: node scripts/subset-fonts.mjs`);
    process.exit(1);
  }
  console.log('fonts: app text needs no ext file, and English and Korean text no core file');
}

// ── Build ──────────────────────────────────────────────────────────────────

function fonttools(...args) {
  return execFileSync('uv', ['run', ...TOOLS, 'fonttools', ...args], { encoding: 'utf8', maxBuffer: 256 << 20, stdio: ['ignore', 'pipe', 'inherit'] });
}

async function download({ src, sha256 }) {
  const cache = path.join(WEB, 'node_modules', '.cache', 'font-sources');
  const file = path.join(cache, `${sha256}.ttf`);
  if (!fs.existsSync(file)) {
    const reply = await fetch(`${SOURCE}/${encodeURI(src)}`);
    if (!reply.ok) throw new Error(`${src}: HTTP ${reply.status}`);
    const bytes = Buffer.from(await reply.arrayBuffer());
    const got = crypto.createHash('sha256').update(bytes).digest('hex');
    if (got !== sha256) throw new Error(`${src}: sha256 ${got}, expected ${sha256}`);
    fs.mkdirSync(cache, { recursive: true });
    fs.writeFileSync(file, bytes);
  }
  return file;
}

async function build() {
  const wanted = wantedCharacters();
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'kanizu-fonts-'));
  fs.rmSync(OUT, { recursive: true, force: true });
  fs.mkdirSync(OUT, { recursive: true });
  const served = {};
  const faces = { first: [], kanji: [], ext: [] };
  try {
    for (const font of FONTS) {
      const source = await download(font);
      const inFont = new Set([...fonttools('ttx', '-q', '-t', 'cmap', '-o', '-', source).matchAll(/<map code="0x([0-9a-f]+)"/g)].map((m) => parseInt(m[1], 16)));
      const allowed = within(font.limit ?? [[0x20, 0x10ffff]]);
      const dropped = within(font.drop ?? []);
      const codes = [...inFont].filter((c) => allowed(c) && !dropped(c));
      served[font.name] = new Set(codes);

      const always = within(font.always);
      const isLatin = within(LATIN);
      const partOf = (c) => {
        const text = String.fromCodePoint(c);
        const sign = font.japanese && (LANGUAGE_NAMES + SIGNS).includes(text);
        if (!wanted.has(c) && !always(c) && !sign) return 'ext';
        if (font.gapOf && wanted.has(c) && !served[font.gapOf].has(c)) return /\p{Script=Han}/u.test(text) ? 'gap-zh' : 'gap';
        if (font.japanese && (isLatin(c) || LANGUAGE_NAMES.includes(text))) return 'latin';
        return font.japanese && (always(c) || sign) ? 'kana' : 'core';
      };

      for (const [part, chars] of Map.groupBy(codes, partOf)) {
        const list = path.join(tmp, 'characters.txt');
        const cut = path.join(tmp, 'cut.ttf');
        fs.writeFileSync(list, chars.map((c) => c.toString(16)).join('\n'));
        fonttools('subset', source, `--unicodes-file=${list}`, `--output-file=${cut}`, `--layout-features=${font.features.join(',')}`,
          '--notdef-outline', '--name-IDs=0,1,2,5,6,13,14', '--drop-tables+=BASE,DSIG,STAT,VVAR,vhea,vmtx');
        const range = unicodeRange(chars);
        const sheet = part === 'ext' ? 'ext' : part === 'gap-zh' || (font.japanese && part === 'core') ? 'kanji' : 'first';
        for (const [suffix, limit, weights] of font.weight ? [['', null, [font.weight]]] : part === 'kana' ? KANA_FILES : ONE_FILE) {
          const id = `${font.name}.${part}${suffix}`;
          const out = path.join(OUT, `${id}.woff2`);
          let file = cut;
          if (limit) {
            file = path.join(tmp, `${id}.ttf`);
            fonttools('varLib.instancer', '-q', '--no-overlap-flag', '--no-recalc-timestamp', cut, limit, ...(font.axes ?? []), '-o', file);
          }
          fonttools('ttLib.woff2', 'compress', file, '-o', out);
          console.log(`${id.padEnd(22)} ${String(chars.length).padStart(6)} chars ${String(fs.statSync(out).size).padStart(8)} B`);
          for (const weight of weights) {
            faces[sheet].push(`@font-face {
  font-family: '${font.family}';
  font-style: normal;
  font-display: swap;
  font-weight: ${weight};
  src: url('../assets/fonts/${id}.woff2') format('woff2');
  unicode-range: ${range};
}`);
          }
        }
      }
      const licence = await fetch(`${SOURCE}/${path.dirname(font.src)}/OFL.txt`);
      if (!licence.ok) throw new Error(`${font.src} licence: HTTP ${licence.status}`);
      fs.writeFileSync(path.join(OUT, `OFL-${path.dirname(font.src)}.txt`), (await licence.text()).replace(/[ \t]+$/gm, ''));
    }
    const note = '/* Written by scripts/subset-fonts.mjs. Do not edit. */';
    fs.writeFileSync(CSS, `${note}\n${faces.first.join('\n')}\n`);
    fs.writeFileSync(CSS_KANJI, `${note}\n${faces.kanji.join('\n')}\n`);
    fs.writeFileSync(CSS_EXT, `${note}\n${faces.ext.join('\n')}\n`);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv.includes('--check')) check();
else await build();
