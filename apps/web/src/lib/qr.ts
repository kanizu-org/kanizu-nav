/**
 * Minimal, zero-dependency ISO/IEC 18004 byte-mode QR code encoder (Versions 1–10, ECC Level L).
 * Used for desktop-to-phone HTTPS anchor handoff URLs (`?anchor=...&to=...`).
 */

export interface QrMatrix {
  readonly version: number;
  readonly size: number;
  /** Row-major `size * size` grid: `1` = dark module, `0` = light module. */
  readonly modules: Uint8Array;
}

interface VersionSpec {
  version: number;
  dataCodewords: number;
  ecPerBlock: number;
  blocks1: number;
  dataPerBlock1: number;
  blocks2: number;
  dataPerBlock2: number;
  align: readonly number[];
}

const VERSIONS: readonly VersionSpec[] = [
  { version: 1, dataCodewords: 19, ecPerBlock: 7, blocks1: 1, dataPerBlock1: 19, blocks2: 0, dataPerBlock2: 0, align: [] },
  { version: 2, dataCodewords: 34, ecPerBlock: 10, blocks1: 1, dataPerBlock1: 34, blocks2: 0, dataPerBlock2: 0, align: [6, 18] },
  { version: 3, dataCodewords: 55, ecPerBlock: 15, blocks1: 1, dataPerBlock1: 55, blocks2: 0, dataPerBlock2: 0, align: [6, 22] },
  { version: 4, dataCodewords: 80, ecPerBlock: 20, blocks1: 1, dataPerBlock1: 80, blocks2: 0, dataPerBlock2: 0, align: [6, 26] },
  { version: 5, dataCodewords: 108, ecPerBlock: 26, blocks1: 1, dataPerBlock1: 108, blocks2: 0, dataPerBlock2: 0, align: [6, 30] },
  { version: 6, dataCodewords: 136, ecPerBlock: 18, blocks1: 2, dataPerBlock1: 68, blocks2: 0, dataPerBlock2: 0, align: [6, 34] },
  { version: 7, dataCodewords: 156, ecPerBlock: 20, blocks1: 2, dataPerBlock1: 78, blocks2: 0, dataPerBlock2: 0, align: [6, 22, 38] },
  { version: 8, dataCodewords: 194, ecPerBlock: 24, blocks1: 2, dataPerBlock1: 97, blocks2: 0, dataPerBlock2: 0, align: [6, 24, 42] },
  { version: 9, dataCodewords: 232, ecPerBlock: 30, blocks1: 2, dataPerBlock1: 116, blocks2: 0, dataPerBlock2: 0, align: [6, 26, 46] },
  { version: 10, dataCodewords: 274, ecPerBlock: 18, blocks1: 2, dataPerBlock1: 68, blocks2: 2, dataPerBlock2: 69, align: [6, 28, 50] },
];

function gfMul(a: number, b: number): number {
  let r = 0;
  let x = a;
  let y = b;
  while (y > 0) {
    if (y & 1) r ^= x;
    x <<= 1;
    if (x & 0x100) x ^= 0x11d;
    y >>= 1;
  }
  return r;
}

function rsGenerator(degree: number): Uint8Array {
  let poly = new Uint8Array([1]);
  let root = 1;
  for (let i = 0; i < degree; i++) {
    const next = new Uint8Array(poly.length + 1);
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j];
      next[j + 1] ^= gfMul(poly[j], root);
    }
    poly = next;
    root = gfMul(root, 2);
  }
  return poly;
}

function rsRemainder(data: Uint8Array, ecCount: number): Uint8Array {
  const gen = rsGenerator(ecCount);
  const rem = new Uint8Array(ecCount);
  for (let i = 0; i < data.length; i++) {
    const factor = data[i] ^ rem[0];
    rem.copyWithin(0, 1);
    rem[ecCount - 1] = 0;
    for (let j = 0; j < ecCount; j++) {
      rem[j] ^= gfMul(gen[j + 1], factor);
    }
  }
  return rem;
}

function formatBitsL(mask: number): number {
  const data = (0b01 << 3) | (mask & 7);
  let rem = data << 10;
  for (let i = 4; i >= 0; i--) {
    if ((rem >> (i + 10)) & 1) rem ^= 0x537 << i;
  }
  return ((data << 10) | rem) ^ 0x5412;
}

function versionBits(version: number): number {
  let rem = version << 12;
  for (let i = 5; i >= 0; i--) {
    if ((rem >> (i + 12)) & 1) rem ^= 0x1f25 << i;
  }
  return (version << 12) | rem;
}

function encodeCodewords(bytes: Uint8Array, spec: VersionSpec): Uint8Array {
  const bits: number[] = [];
  const push = (val: number, len: number) => {
    for (let i = len - 1; i >= 0; i--) bits.push((val >> i) & 1);
  };
  push(0b0100, 4); // Byte mode
  push(bytes.length, spec.version >= 10 ? 16 : 8);
  for (const b of bytes) push(b, 8);
  const maxBits = spec.dataCodewords * 8;
  for (let i = 0; i < 4 && bits.length < maxBits; i++) bits.push(0);
  while (bits.length % 8 !== 0) bits.push(0);

  const data = new Uint8Array(spec.dataCodewords);
  let idx = 0;
  for (let i = 0; i < bits.length; i += 8) {
    let byte = 0;
    for (let k = 0; k < 8; k++) byte = (byte << 1) | bits[i + k];
    data[idx++] = byte;
  }
  for (let pad = 0; idx < spec.dataCodewords; pad++) {
    data[idx++] = pad % 2 === 0 ? 0xec : 0x11;
  }

  const blocks: { data: Uint8Array; ec: Uint8Array }[] = [];
  let offset = 0;
  const addBlocks = (count: number, len: number) => {
    for (let i = 0; i < count; i++) {
      const slice = data.subarray(offset, offset + len);
      offset += len;
      blocks.push({ data: slice, ec: rsRemainder(slice, spec.ecPerBlock) });
    }
  };
  addBlocks(spec.blocks1, spec.dataPerBlock1);
  addBlocks(spec.blocks2, spec.dataPerBlock2);

  const totalBytes = spec.dataCodewords + (spec.blocks1 + spec.blocks2) * spec.ecPerBlock;
  const out = new Uint8Array(totalBytes);
  let outIdx = 0;
  const maxDataLen = Math.max(spec.dataPerBlock1, spec.dataPerBlock2);
  for (let i = 0; i < maxDataLen; i++) {
    for (const blk of blocks) {
      if (i < blk.data.length) out[outIdx++] = blk.data[i];
    }
  }
  for (let i = 0; i < spec.ecPerBlock; i++) {
    for (const blk of blocks) out[outIdx++] = blk.ec[i];
  }
  return out;
}

/** Encodes a UTF-8 string into an ISO/IEC 18004 QR matrix (Versions 1–10, ECC L). */
export function encodeQr(text: string): QrMatrix {
  const bytes = new TextEncoder().encode(text);
  const spec = VERSIONS.find((v) => {
    const headerBits = 4 + (v.version >= 10 ? 16 : 8);
    return headerBits + bytes.length * 8 <= v.dataCodewords * 8;
  });
  if (!spec) {
    throw new Error(`QR payload too long (${bytes.length} bytes; max 271 bytes)`);
  }

  const size = 17 + spec.version * 4;
  const modules = new Uint8Array(size * size);
  const fn = new Uint8Array(size * size);
  const setFn = (x: number, y: number, dark: boolean) => {
    if (x < 0 || y < 0 || x >= size || y >= size) return;
    const p = y * size + x;
    fn[p] = 1;
    modules[p] = dark ? 1 : 0;
  };

  // Finder patterns + separators
  const placeFinder = (cx: number, cy: number) => {
    for (let dy = -4; dy <= 4; dy++) {
      for (let dx = -4; dx <= 4; dx++) {
        const d = Math.max(Math.abs(dx), Math.abs(dy));
        setFn(cx + dx, cy + dy, d !== 2 && d !== 4);
      }
    }
  };
  placeFinder(3, 3);
  placeFinder(size - 4, 3);
  placeFinder(3, size - 4);

  // Timing patterns
  for (let i = 8; i < size - 8; i++) {
    setFn(i, 6, i % 2 === 0);
    setFn(6, i, i % 2 === 0);
  }

  // Alignment patterns
  const last = spec.align.length - 1;
  for (let i = 0; i < spec.align.length; i++) {
    for (let j = 0; j < spec.align.length; j++) {
      if ((i === 0 && j === 0) || (i === 0 && j === last) || (i === last && j === 0)) continue;
      const cy = spec.align[i];
      const cx = spec.align[j];
      for (let dy = -2; dy <= 2; dy++) {
        for (let dx = -2; dx <= 2; dx++) {
          setFn(cx + dx, cy + dy, Math.max(Math.abs(dx), Math.abs(dy)) !== 1);
        }
      }
    }
  }

  // Reserve format info + dark module
  for (let i = 0; i <= 8; i++) {
    if (i !== 6) {
      setFn(8, i, false);
      setFn(i, 8, false);
    }
  }
  for (let i = 0; i < 8; i++) {
    setFn(size - 1 - i, 8, false);
    setFn(8, size - 1 - i, false);
  }
  setFn(8, size - 8, true);

  // Version info (V7+)
  if (spec.version >= 7) {
    const vb = versionBits(spec.version);
    for (let i = 0; i < 18; i++) {
      const bit = ((vb >> i) & 1) === 1;
      const a = size - 11 + (i % 3);
      const b = Math.floor(i / 3);
      setFn(a, b, bit);
      setFn(b, a, bit);
    }
  }

  // Place data bits in upward/downward 2-column zigzag
  const codewords = encodeCodewords(bytes, spec);
  let bitIdx = 0;
  let upward = true;
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5;
    for (let v = 0; v < size; v++) {
      const y = upward ? size - 1 - v : v;
      for (let dx = 0; dx < 2; dx++) {
        const x = right - dx;
        const p = y * size + x;
        if (fn[p]) continue;
        const dark = bitIdx < codewords.length * 8 ? ((codewords[bitIdx >> 3] >> (7 - (bitIdx & 7))) & 1) === 1 : false;
        // Apply Mask 0 (`(x + y) % 2 === 0`) directly for deterministic compact output.
        modules[p] = dark !== ((x + y) % 2 === 0) ? 1 : 0;
        bitIdx++;
      }
    }
    upward = !upward;
  }

  // Write format info for ECC L + Mask 0
  const fmt = formatBitsL(0);
  for (let i = 0; i <= 5; i++) setFn(8, i, ((fmt >> i) & 1) === 1);
  setFn(8, 7, ((fmt >> 6) & 1) === 1);
  setFn(8, 8, ((fmt >> 7) & 1) === 1);
  setFn(7, 8, ((fmt >> 8) & 1) === 1);
  for (let i = 9; i < 15; i++) setFn(14 - i, 8, ((fmt >> i) & 1) === 1);
  for (let i = 0; i < 8; i++) setFn(size - 1 - i, 8, ((fmt >> i) & 1) === 1);
  for (let i = 8; i < 15; i++) setFn(8, size - 15 + i, ((fmt >> i) & 1) === 1);
  setFn(8, size - 8, true);

  return { version: spec.version, size, modules };
}

/** Converts a QR matrix into a single SVG `<path d="...">` string with quiet zone `quiet` modules. */
export function qrToSvgPath(matrix: QrMatrix, quiet = 2): string {
  const parts: string[] = [];
  const { size, modules } = matrix;
  for (let y = 0; y < size; y++) {
    let x = 0;
    while (x < size) {
      if (!modules[y * size + x]) {
        x++;
        continue;
      }
      const start = x;
      while (x < size && modules[y * size + x]) x++;
      const run = x - start;
      parts.push(`M${start + quiet},${y + quiet}h${run}v1h-${run}z`);
    }
  }
  return parts.join('');
}
