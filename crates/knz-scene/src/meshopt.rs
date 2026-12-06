//! `EXT_meshopt_compression` buffer-view decoder, in safe Rust with no
//! dependencies.
//!
//! `.knznav` v1.2 Layer C ships floor and context GLBs with their vertex and
//! index buffer views compressed. A view is one of three streams, optionally
//! followed by a filter that expands a compact vertex encoding in place:
//!
//! | `mode` | Stream | Element |
//! |---|---|---|
//! | `ATTRIBUTES` | delta coded vertex blocks (version 0, and the newer version 1) | `byteStride` bytes, a multiple of 4 up to 256 |
//! | `TRIANGLES` | triangle list coded against recent edges and vertices (version 1) | `u16` / `u32` index |
//! | `INDICES` | delta coded index sequence (version 1) | `u16` / `u32` index |
//!
//! | `filter` | Input | Output |
//! |---|---|---|
//! | `OCTAHEDRAL` | octahedral `i8 × 4` / `i16 × 4` | unit normal, signed normalised |
//! | `QUATERNION` | `i16 × 4`, largest component dropped | unit quaternion, signed normalised |
//! | `EXPONENTIAL` | 24-bit mantissa, 8-bit exponent | `f32` |
//!
//! The input is untrusted. Every read is bounds-checked, the output size is
//! checked against [`MAX_DECODED_BYTES`] and against the smallest stream that
//! could describe it *before* anything is allocated, and a stream that ends
//! early, runs long or carries an unknown code is an error rather than a
//! best-effort mesh. Nothing here panics on any input.

use std::fmt;

/// Upper bound on the decoded size of one buffer view, and on the views of
/// one GLB together: several times the largest floor the format's 16-bit
/// chunking produces, and small enough that a hostile `count` cannot exhaust
/// memory.
pub const MAX_DECODED_BYTES: usize = 128 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Attributes,
    Triangles,
    Indices,
}

impl Mode {
    pub fn parse(name: &str) -> Result<Self> {
        match name {
            "ATTRIBUTES" => Ok(Self::Attributes),
            "TRIANGLES" => Ok(Self::Triangles),
            "INDICES" => Ok(Self::Indices),
            _ => Err(MeshoptError::Layout("unknown mode")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    None,
    Octahedral,
    Quaternion,
    Exponential,
}

impl Filter {
    /// An absent `filter` is `NONE`.
    pub fn parse(name: Option<&str>) -> Result<Self> {
        match name {
            None | Some("NONE") => Ok(Self::None),
            Some("OCTAHEDRAL") => Ok(Self::Octahedral),
            Some("QUATERNION") => Ok(Self::Quaternion),
            Some("EXPONENTIAL") => Ok(Self::Exponential),
            Some(_) => Err(MeshoptError::Layout("unknown filter")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeshoptError {
    /// `count`, `byteStride`, `mode` and `filter` do not fit together.
    Layout(&'static str),
    /// The stream opens with a header byte this decoder does not know.
    Header(u8),
    /// The stream ends before the data it promises.
    Truncated,
    /// The stream is longer than its content, or holds an invalid code.
    Corrupt,
    /// The decoded view would exceed [`MAX_DECODED_BYTES`].
    TooLarge,
}

impl fmt::Display for MeshoptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Layout(why) => write!(f, "meshopt: {why}"),
            Self::Header(byte) => write!(f, "meshopt: unsupported stream header 0x{byte:02x}"),
            Self::Truncated => f.write_str("meshopt: stream is truncated"),
            Self::Corrupt => f.write_str("meshopt: stream is corrupt"),
            Self::TooLarge => write!(f, "meshopt: decoded view exceeds {} MiB", MAX_DECODED_BYTES >> 20),
        }
    }
}

impl std::error::Error for MeshoptError {}

type Result<T> = std::result::Result<T, MeshoptError>;

/// Decodes one compressed buffer view into `count * stride` bytes.
pub fn decode(src: &[u8], count: usize, stride: usize, mode: Mode, filter: Filter) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let buffer = &mut out;
    decode_with(src, count, stride, mode, filter, move |len| {
        buffer.resize(len, 0);
        buffer.as_mut_slice()
    })?;
    Ok(out)
}

/// [`decode`] into `out`, which holds `out.len() / stride` elements: for a
/// caller that decodes straight into the buffer the data ends up in.
pub fn decode_into(src: &[u8], stride: usize, mode: Mode, filter: Filter, out: &mut [u8]) -> Result<()> {
    if stride == 0 || out.len() % stride != 0 {
        return Err(MeshoptError::Layout("the output is not a whole number of elements"));
    }
    decode_with(src, out.len() / stride, stride, mode, filter, |_| out)
}

/// Checks, without decoding or allocating, that `src` could describe
/// `count` elements of `stride` bytes: the bound [`decode`] applies before it
/// allocates, for a caller that allocates the output itself. Cheap: it reads
/// the stream's header and tail and compares lengths.
pub fn check(src: &[u8], count: usize, stride: usize, mode: Mode, filter: Filter) -> Result<()> {
    if filter != Filter::None && mode != Mode::Attributes {
        return Err(MeshoptError::Layout("filters apply to ATTRIBUTES only"));
    }
    match count.checked_mul(stride) {
        Some(bytes) if bytes <= MAX_DECODED_BYTES => {}
        _ => return Err(MeshoptError::TooLarge),
    }
    match mode {
        Mode::Attributes => vertex_stream(src, count, stride).map(drop),
        Mode::Triangles => triangle_stream(src, count, stride).map(drop),
        Mode::Indices => sequence_stream(src, count, stride).map(drop),
    }
}

/// Decodes into the buffer `out` hands over once the stream has been
/// checked against `count`: nothing is allocated for a stream that could
/// not describe `count` elements.
fn decode_with<'o>(src: &[u8], count: usize, stride: usize, mode: Mode, filter: Filter, out: impl FnOnce(usize) -> &'o mut [u8]) -> Result<()> {
    check(src, count, stride, mode, filter)?;
    match mode {
        Mode::Attributes => {
            let out = decode_vertices(src, count, stride, out)?;
            apply_filter(out, stride, filter)
        }
        Mode::Triangles => decode_triangles(src, count, stride, out),
        Mode::Indices => decode_sequence(src, count, stride, out),
    }
}

/// A forward reader whose slices outlive it, so a header can stay borrowed
/// while the bytes behind it are consumed.
struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(len).ok_or(MeshoptError::Truncated)?;
        let bytes = self.data.get(self.at..end).ok_or(MeshoptError::Truncated)?;
        self.at = end;
        Ok(bytes)
    }

    fn byte(&mut self) -> Result<u8> {
        let byte = *self.data.get(self.at).ok_or(MeshoptError::Truncated)?;
        self.at += 1;
        Ok(byte)
    }

    /// LEB128, at most five bytes; the fifth ends the value whatever its top bit.
    fn varint(&mut self) -> Result<u32> {
        let mut value = 0u32;
        for shift in [0, 7, 14, 21, 28] {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                break;
            }
        }
        Ok(value)
    }
}

fn unzigzag8(v: u8) -> u8 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

fn unzigzag16(v: u16) -> u16 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

fn unzigzag32(v: u32) -> u32 {
    (v >> 1) ^ (v & 1).wrapping_neg()
}

// ---------------------------------------------------------------------------
// ATTRIBUTES
// ---------------------------------------------------------------------------

const VERTEX_HEADER: u8 = 0xa0;
/// Deltas are coded in groups of this many.
const GROUP: usize = 16;
/// A block holds as many vertices as fit this many bytes, in whole groups...
const BLOCK_BYTES: usize = 8192;
/// ...but never more than this.
const BLOCK_MAX: usize = 256;
const MAX_STRIDE: usize = 256;

/// Bits per delta for each 2-bit group header: version 0, then version 1
/// under lane control 0 and 1.
const WIDTHS_V0: [usize; 4] = [0, 2, 4, 8];
const WIDTHS_V1: [[usize; 4]; 2] = [[0, 1, 2, 4], [1, 2, 4, 8]];

fn block_capacity(stride: usize) -> usize {
    ((BLOCK_BYTES / stride) & !(GROUP - 1)).min(BLOCK_MAX)
}

/// Bytes of group headers one lane of an `n`-vertex block needs.
fn group_header_len(n: usize) -> usize {
    n.div_ceil(GROUP).div_ceil(4)
}

/// Reads one lane (the deltas of one byte position across a block). `lane`
/// is a whole number of groups long.
fn read_groups(cursor: &mut Cursor<'_>, lane: &mut [u8], widths: [usize; 4]) -> Result<()> {
    let header = cursor.take((lane.len() / GROUP).div_ceil(4))?;
    for (g, group) in lane.chunks_exact_mut(GROUP).enumerate() {
        let bits = widths[usize::from(header[g / 4] >> ((g % 4) * 2)) & 3];
        match bits {
            0 => group.fill(0),
            8 => group.copy_from_slice(cursor.take(GROUP)?),
            _ => {
                // Fixed-width codes, then one literal byte for every code that is all ones.
                let packed = cursor.take(GROUP * bits / 8)?;
                let per_byte = 8 / bits;
                let sentinel = (1u8 << bits) - 1;
                for (m, delta) in group.iter_mut().enumerate() {
                    let slot = m % per_byte;
                    // One-bit codes fill a byte from its low bit, wider ones from its high bits.
                    let shift = if bits == 1 { slot } else { 8 - bits - slot * bits };
                    let code = (packed[m / per_byte] >> shift) & sentinel;
                    *delta = if code == sentinel { cursor.byte()? } else { code };
                }
            }
        }
    }
    Ok(())
}

/// An `ATTRIBUTES` stream checked against `count`: whether it is version 1,
/// its block data, and its tail (the first vertex, then in version 1 the
/// channel bytes).
fn vertex_stream(src: &[u8], count: usize, stride: usize) -> Result<(bool, &[u8], &[u8])> {
    if stride == 0 || stride > MAX_STRIDE || stride % 4 != 0 {
        return Err(MeshoptError::Layout("ATTRIBUTES byteStride must be a multiple of 4, at most 256"));
    }
    let (&header, body) = src.split_first().ok_or(MeshoptError::Truncated)?;
    let version = header & 0x0f;
    if header & 0xf0 != VERTEX_HEADER || version > 1 {
        return Err(MeshoptError::Header(header));
    }
    let v1 = version == 1;

    // The stream ends with the vertex the first deltas are relative to (and,
    // in version 1, one channel byte per four lanes), zero-padded in front.
    let tail_len = if v1 { stride + stride / 4 } else { stride };
    let tail_padded = tail_len.max(if v1 { 24 } else { 32 });
    let split = body.len().checked_sub(tail_padded).ok_or(MeshoptError::Truncated)?;
    let (data, tail) = body.split_at(split);
    let tail = &tail[tail_padded - tail_len..];
    if tail[stride..].iter().any(|c| c & 3 == 3) {
        return Err(MeshoptError::Corrupt);
    }

    // The cheapest valid stream still spends bytes on every block: refuse a
    // `count` the stream cannot possibly describe before allocating for it.
    let capacity = block_capacity(stride);
    let floor = if v1 {
        count.div_ceil(capacity).saturating_mul(stride / 4)
    } else {
        let lanes = |n: usize| stride * group_header_len(n);
        (count / capacity).saturating_mul(lanes(capacity)).saturating_add(lanes(count % capacity))
    };
    if data.len() < floor {
        return Err(MeshoptError::Truncated);
    }
    Ok((v1, data, tail))
}

fn decode_vertices<'o>(src: &[u8], count: usize, stride: usize, out: impl FnOnce(usize) -> &'o mut [u8]) -> Result<&'o mut [u8]> {
    let (v1, data, tail) = vertex_stream(src, count, stride)?;
    let mut last = [0u8; MAX_STRIDE];
    last[..stride].copy_from_slice(&tail[..stride]);
    let channels = &tail[stride..];
    let capacity = block_capacity(stride);

    let out = out(count * stride);
    let mut deltas = vec![0u8; stride * capacity];
    let mut cursor = Cursor { data, at: 0 };
    for block in out.chunks_mut(capacity * stride) {
        let n = block.len() / stride;
        let padded = n.div_ceil(GROUP) * GROUP;
        let control = cursor.take(if v1 { stride / 4 } else { 0 })?;
        for (k, lane) in deltas.chunks_exact_mut(capacity).enumerate() {
            if !v1 {
                read_groups(&mut cursor, &mut lane[..padded], WIDTHS_V0)?;
                continue;
            }
            match (control[k / 4] >> ((k % 4) * 2)) & 3 {
                2 => lane[..n].fill(0),
                3 => lane[..n].copy_from_slice(cursor.take(n)?),
                mode => read_groups(&mut cursor, &mut lane[..padded], WIDTHS_V1[usize::from(mode)])?,
            }
        }
        for (i, vertex) in block.chunks_exact_mut(stride).enumerate() {
            let delta = |k: usize| deltas[k * capacity + i];
            for k in (0..stride).step_by(4) {
                let channel = channels.get(k / 4).copied().unwrap_or(0);
                let value = &mut last[k..k + 4];
                match channel & 3 {
                    // Byte deltas.
                    0 => {
                        for (b, v) in value.iter_mut().enumerate() {
                            *v = v.wrapping_add(unzigzag8(delta(k + b)));
                        }
                    }
                    // 16-bit deltas.
                    1 => {
                        for b in [0, 2] {
                            let d = u16::from_le_bytes([delta(k + b), delta(k + b + 1)]);
                            let v = u16::from_le_bytes([value[b], value[b + 1]]).wrapping_add(unzigzag16(d));
                            value[b..b + 2].copy_from_slice(&v.to_le_bytes());
                        }
                    }
                    // 32-bit XOR deltas, rotated so the bits that change share bytes.
                    _ => {
                        let d = u32::from_le_bytes([delta(k), delta(k + 1), delta(k + 2), delta(k + 3)]);
                        let v = u32::from_le_bytes([value[0], value[1], value[2], value[3]]) ^ d.rotate_right(u32::from(channel >> 4));
                        value.copy_from_slice(&v.to_le_bytes());
                    }
                }
            }
            vertex.copy_from_slice(&last[..stride]);
        }
    }
    if cursor.at != data.len() {
        return Err(MeshoptError::Corrupt);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// TRIANGLES and INDICES
// ---------------------------------------------------------------------------

/// Both index streams exist in one version under this extension.
const TRIANGLE_HEADER: u8 = 0xe1;
const SEQUENCE_HEADER: u8 = 0xd1;
/// Third-vertex codes below this read the vertex history; 13 and 14 step the last index.
const HISTORY_CODES: usize = 13;
/// Size of the table of common new-triangle codes that closes a triangle stream.
const AUX_TABLE: usize = 16;
/// Zero padding that closes an index sequence.
const SEQUENCE_TAIL: usize = 4;

/// The sixteen most recent entries of a triangle stream's edge or vertex history.
struct Fifo<T> {
    slots: [T; 16],
    next: usize,
}

impl<T: Copy> Fifo<T> {
    fn new(fill: T) -> Self {
        Self { slots: [fill; 16], next: 0 }
    }

    fn push(&mut self, value: T) {
        self.slots[self.next] = value;
        self.next = (self.next + 1) & 15;
    }

    /// The entry pushed `age` pushes ago; `0` is the most recent.
    fn recent(&self, age: usize) -> T {
        self.slots[self.next.wrapping_sub(1 + age) & 15]
    }
}

fn index_size(stride: usize) -> Result<()> {
    if stride == 2 || stride == 4 {
        Ok(())
    } else {
        Err(MeshoptError::Layout("index byteStride must be 2 or 4"))
    }
}

fn index_header(src: &[u8], expected: u8) -> Result<()> {
    match src.first() {
        Some(&header) if header == expected => Ok(()),
        Some(&header) => Err(MeshoptError::Header(header)),
        None => Err(MeshoptError::Truncated),
    }
}

/// Writes index number `at` of `out`.
fn put_index(out: &mut [u8], at: usize, index: u32, stride: usize) {
    if stride == 2 {
        out[at * 2..at * 2 + 2].copy_from_slice(&(index as u16).to_le_bytes());
    } else {
        out[at * 4..at * 4 + 4].copy_from_slice(&index.to_le_bytes());
    }
}

/// A `TRIANGLES` stream checked against `count`: where its data starts and ends.
fn triangle_stream(src: &[u8], count: usize, stride: usize) -> Result<(usize, usize)> {
    index_size(stride)?;
    if count % 3 != 0 {
        return Err(MeshoptError::Layout("TRIANGLES count must be a multiple of 3"));
    }
    // A header, one code byte per triangle and the code table: also the
    // check that bounds the allocation by the stream's length.
    let data_start = 1 + count / 3;
    let data_end = src.len().checked_sub(AUX_TABLE).filter(|&end| end >= data_start).ok_or(MeshoptError::Truncated)?;
    index_header(src, TRIANGLE_HEADER)?;
    Ok((data_start, data_end))
}

fn decode_triangles<'o>(src: &[u8], count: usize, stride: usize, out: impl FnOnce(usize) -> &'o mut [u8]) -> Result<()> {
    let (data_start, data_end) = triangle_stream(src, count, stride)?;
    let (codes, aux_table) = (&src[1..data_start], &src[data_end..]);

    let mut edges = Fifo::new([u32::MAX; 2]);
    let mut vertices = Fifo::new(u32::MAX);
    // `next` numbers vertices in order of first use; `last` is the base of explicit deltas.
    let (mut next, mut last) = (0u32, 0u32);
    let take_next = |next: &mut u32| {
        let index = *next;
        *next = next.wrapping_add(1);
        index
    };
    // An explicit index may be read up to the end of `src`: a triangle reads
    // at most 16 bytes and starts no later than the code table.
    let mut data = Cursor { data: src, at: data_start };
    let out = out(count * stride);
    let mut written = 0;
    for &code in codes {
        if data.at > data_end {
            return Err(MeshoptError::Truncated);
        }
        let (high, low) = (usize::from(code >> 4), usize::from(code & 15));
        let (a, b, c);
        if high < 15 {
            // Shares the edge coded `high` edges ago; `low` says where the third vertex comes from.
            [a, b] = edges.recent(high);
            if low == 0 {
                c = take_next(&mut next);
                vertices.push(c);
            } else if low < HISTORY_CODES {
                c = vertices.recent(low);
            } else {
                c = match low {
                    13 => last.wrapping_sub(1),
                    14 => last.wrapping_add(1),
                    _ => last.wrapping_add(unzigzag32(data.varint()?)),
                };
                last = c;
                vertices.push(c);
            }
            edges.push([c, b]);
            edges.push([a, c]);
        } else {
            // A triangle with no shared edge. `0` takes the next new vertex,
            // `15` an explicit delta, anything else the vertex history.
            let (first, aux) = if low < 14 {
                (0, aux_table[low])
            } else {
                let aux = data.byte()?;
                if aux == 0 {
                    next = 0;
                }
                (if low == 14 { 0 } else { 15 }, aux)
            };
            let corner = |source: usize, next: &mut u32| match source {
                0 => take_next(next),
                15 if low >= 14 => 0,
                _ => vertices.recent(source - 1),
            };
            let (second, third) = (usize::from(aux >> 4), usize::from(aux & 15));
            let mut abc = [corner(first, &mut next), corner(second, &mut next), corner(third, &mut next)];
            // Corners resolve before any explicit index is read.
            let explicit = low >= 14;
            for (index, source) in abc.iter_mut().zip([first, second, third]) {
                if explicit && source == 15 {
                    last = last.wrapping_add(unzigzag32(data.varint()?));
                    *index = last;
                }
            }
            [a, b, c] = abc;
            vertices.push(a);
            for (index, source) in [(b, second), (c, third)] {
                if source == 0 || (explicit && source == 15) {
                    vertices.push(index);
                }
            }
            edges.push([b, a]);
            edges.push([c, b]);
            edges.push([a, c]);
        }
        for index in [a, b, c] {
            put_index(out, written, index, stride);
            written += 1;
        }
    }
    if data.at != data_end {
        return Err(MeshoptError::Corrupt);
    }
    Ok(())
}

/// An `INDICES` stream checked against `count`: where its data ends.
fn sequence_stream(src: &[u8], count: usize, stride: usize) -> Result<usize> {
    index_size(stride)?;
    // A header, at least one byte per index and the tail: also the check
    // that bounds the allocation by the stream's length.
    let data_end = src.len().checked_sub(SEQUENCE_TAIL).filter(|&end| end > count).ok_or(MeshoptError::Truncated)?;
    index_header(src, SEQUENCE_HEADER)?;
    Ok(data_end)
}

fn decode_sequence<'o>(src: &[u8], count: usize, stride: usize, out: impl FnOnce(usize) -> &'o mut [u8]) -> Result<()> {
    let data_end = sequence_stream(src, count, stride)?;
    // Each index is a delta against one of two running baselines.
    let mut last = [0u32; 2];
    let mut data = Cursor { data: src, at: 1 };
    let out = out(count * stride);
    for at in 0..count {
        if data.at >= data_end {
            return Err(MeshoptError::Truncated);
        }
        let value = data.varint()?;
        let baseline = &mut last[(value & 1) as usize];
        *baseline = baseline.wrapping_add(unzigzag32(value >> 1));
        put_index(out, at, *baseline, stride);
    }
    if data.at != data_end {
        return Err(MeshoptError::Corrupt);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Filters
// ---------------------------------------------------------------------------

/// Rounds half away from zero. Non-finite input (a degenerate element)
/// becomes a finite integer, as every `as` cast from a float does.
fn round(v: f32) -> i32 {
    (v + if v >= 0.0 { 0.5 } else { -0.5 }) as i32
}

fn apply_filter(data: &mut [u8], stride: usize, filter: Filter) -> Result<()> {
    match filter {
        Filter::None => Ok(()),
        Filter::Octahedral => match stride {
            4 => {
                for e in data.chunks_exact_mut(4) {
                    let [x, y, z] = octahedral(f32::from(e[0] as i8), f32::from(e[1] as i8), f32::from(e[2] as i8), 127.0);
                    e[..3].copy_from_slice(&[x as i8 as u8, y as i8 as u8, z as i8 as u8]);
                }
                Ok(())
            }
            8 => {
                for e in data.chunks_exact_mut(8) {
                    let read = |k: usize| f32::from(i16::from_le_bytes([e[k], e[k + 1]]));
                    let unit = octahedral(read(0), read(2), read(4), 32_767.0);
                    for (k, v) in unit.into_iter().enumerate() {
                        e[k * 2..k * 2 + 2].copy_from_slice(&(v as i16).to_le_bytes());
                    }
                }
                Ok(())
            }
            _ => Err(MeshoptError::Layout("OCTAHEDRAL byteStride must be 4 or 8")),
        },
        Filter::Quaternion => {
            if stride != 8 {
                return Err(MeshoptError::Layout("QUATERNION byteStride must be 8"));
            }
            for e in data.chunks_exact_mut(8) {
                let read = |k: usize| i16::from_le_bytes([e[k * 2], e[k * 2 + 1]]);
                // The last lane holds the scale, with the index of the dropped component in its low bits.
                let packed = read(3);
                let scale = std::f32::consts::FRAC_1_SQRT_2 / f32::from(packed | 3);
                let (x, y, z) = (f32::from(read(0)) * scale, f32::from(read(1)) * scale, f32::from(read(2)) * scale);
                let w = (1.0 - x * x - y * y - z * z).max(0.0).sqrt();
                let dropped = (packed & 3) as usize;
                for (offset, v) in [w, x, y, z].into_iter().enumerate() {
                    let k = (dropped + offset) & 3;
                    e[k * 2..k * 2 + 2].copy_from_slice(&(round(v * 32_767.0) as i16).to_le_bytes());
                }
            }
            Ok(())
        }
        Filter::Exponential => {
            // `stride` is a multiple of 4 already: every word is a float on its own.
            for e in data.chunks_exact_mut(4) {
                let word = i32::from_le_bytes([e[0], e[1], e[2], e[3]]);
                let (exponent, mantissa) = (word >> 24, (word << 8) >> 8);
                let value = (f64::from(mantissa) * 2f64.powi(exponent)) as f32;
                e.copy_from_slice(&value.to_le_bytes());
            }
            Ok(())
        }
    }
}

/// Octahedral `(x, y)` with `one` as the encoding of 1 → a unit vector scaled to `max`.
fn octahedral(x: f32, y: f32, one: f32, max: f32) -> [i32; 3] {
    let z = one - x.abs() - y.abs();
    // The lower hemisphere is folded over the upper one.
    let fold = z.min(0.0);
    let x = x + if x >= 0.0 { fold } else { -fold };
    let y = y + if y >= 0.0 { fold } else { -fold };
    let scale = max / (x * x + y * y + z * z).sqrt();
    [round(x * scale), round(y * scale), round(z * scale)]
}

// ---------------------------------------------------------------------------
// Fixture encoder
// ---------------------------------------------------------------------------

/// A small encoder for synthetic fixtures and round-trip tests. Its streams
/// are valid — the reference decoder reads them — but it makes no attempt to
/// compress as well as a production encoder.
#[cfg(any(test, feature = "testkit"))]
pub mod encode {
    use super::{block_capacity, GROUP, SEQUENCE_HEADER, SEQUENCE_TAIL, TRIANGLE_HEADER, VERTEX_HEADER, WIDTHS_V0, WIDTHS_V1};

    fn zigzag8(v: u8) -> u8 {
        (v << 1) ^ ((v as i8) >> 7) as u8
    }

    fn zigzag16(v: u16) -> u16 {
        (v << 1) ^ ((v as i16) >> 15) as u16
    }

    fn zigzag32(v: u32) -> u32 {
        (v << 1) ^ ((v as i32) >> 31) as u32
    }

    fn varint(out: &mut Vec<u8>, mut v: u32) {
        while v >= 0x80 {
            out.push(v as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    /// Bytes one group costs at `bits` per delta.
    fn group_cost(group: &[u8], bits: usize) -> usize {
        match bits {
            0 if group.iter().all(|&d| d == 0) => 0,
            0 => usize::MAX,
            8 => GROUP,
            _ => GROUP * bits / 8 + group.iter().filter(|&&d| usize::from(d) >= (1 << bits) - 1).count(),
        }
    }

    /// The cheapest of the four header choices for every group, and their total size.
    fn plan_groups(lane: &[u8], widths: [usize; 4]) -> (Vec<usize>, usize) {
        let picks: Vec<usize> = lane.chunks_exact(GROUP).map(|group| (0..4).min_by_key(|&c| group_cost(group, widths[c])).expect("four choices")).collect();
        let size = picks.len().div_ceil(4) + lane.chunks_exact(GROUP).zip(&picks).map(|(group, &c)| group_cost(group, widths[c])).sum::<usize>();
        (picks, size)
    }

    fn write_groups(out: &mut Vec<u8>, lane: &[u8], widths: [usize; 4]) {
        let (picks, _) = plan_groups(lane, widths);
        let header = out.len();
        out.resize(header + picks.len().div_ceil(4), 0);
        for (g, (group, &pick)) in lane.chunks_exact(GROUP).zip(&picks).enumerate() {
            out[header + g / 4] |= (pick as u8) << ((g % 4) * 2);
            let bits = widths[pick];
            match bits {
                0 => {}
                8 => out.extend_from_slice(group),
                _ => {
                    let (per_byte, sentinel) = (8 / bits, (1u8 << bits) - 1);
                    let packed = out.len();
                    out.resize(packed + GROUP * bits / 8, 0);
                    for (m, &delta) in group.iter().enumerate() {
                        let slot = m % per_byte;
                        let shift = if bits == 1 { slot } else { 8 - bits - slot * bits };
                        out[packed + m / per_byte] |= delta.min(sentinel) << shift;
                    }
                    out.extend(group.iter().filter(|&&d| d >= sentinel));
                }
            }
        }
    }

    /// `ATTRIBUTES`, codec version 0: byte deltas only.
    pub fn attributes(raw: &[u8], stride: usize) -> Vec<u8> {
        vertices(raw, stride, None)
    }

    /// `ATTRIBUTES`, codec version 1. `channels` has one byte per four lanes:
    /// `0` byte deltas, `1` 16-bit deltas, `2 | rotation << 4` 32-bit XOR.
    pub fn attributes_v1(raw: &[u8], stride: usize, channels: &[u8]) -> Vec<u8> {
        assert_eq!(channels.len(), stride / 4);
        vertices(raw, stride, Some(channels))
    }

    fn vertices(raw: &[u8], stride: usize, channels: Option<&[u8]>) -> Vec<u8> {
        assert!(stride > 0 && stride <= 256 && stride % 4 == 0 && raw.len() % stride == 0);
        let capacity = block_capacity(stride);
        let mut out = vec![VERTEX_HEADER | u8::from(channels.is_some())];
        let first = raw.get(..stride).map_or_else(|| vec![0; stride], <[u8]>::to_vec);
        let mut last = first.clone();
        let mut deltas = vec![0u8; stride * capacity];
        for block in raw.chunks(capacity * stride) {
            let n = block.len() / stride;
            let padded = n.div_ceil(GROUP) * GROUP;
            deltas.fill(0);
            for (i, vertex) in block.chunks_exact(stride).enumerate() {
                for k in (0..stride).step_by(4) {
                    let channel = channels.map_or(0, |c| c[k / 4]);
                    let (now, was) = (&vertex[k..k + 4], &last[k..k + 4]);
                    let coded: [u8; 4] = match channel & 3 {
                        0 => std::array::from_fn(|b| zigzag8(now[b].wrapping_sub(was[b]))),
                        1 => {
                            let pair = |b: usize| zigzag16(u16::from_le_bytes([now[b], now[b + 1]]).wrapping_sub(u16::from_le_bytes([was[b], was[b + 1]])));
                            let (lo, hi) = (pair(0).to_le_bytes(), pair(2).to_le_bytes());
                            [lo[0], lo[1], hi[0], hi[1]]
                        }
                        _ => {
                            let word = |v: &[u8]| u32::from_le_bytes([v[0], v[1], v[2], v[3]]);
                            (word(now) ^ word(was)).rotate_left(u32::from(channel >> 4)).to_le_bytes()
                        }
                    };
                    for (b, d) in coded.into_iter().enumerate() {
                        deltas[(k + b) * capacity + i] = d;
                    }
                }
                last.copy_from_slice(vertex);
            }
            if channels.is_none() {
                for lane in deltas.chunks_exact(capacity) {
                    write_groups(&mut out, &lane[..padded], WIDTHS_V0);
                }
                continue;
            }
            // Per lane: all zero, literal bytes, or whichever width table packs it tighter.
            let control = out.len();
            out.resize(control + stride / 4, 0);
            for (k, lane) in deltas.chunks_exact(capacity).enumerate() {
                let sizes = [plan_groups(&lane[..padded], WIDTHS_V1[0]).1, plan_groups(&lane[..padded], WIDTHS_V1[1]).1];
                let mode = if lane[..n].iter().all(|&d| d == 0) {
                    2
                } else if n <= sizes[0].min(sizes[1]) {
                    3
                } else {
                    usize::from(sizes[1] < sizes[0])
                };
                out[control + k / 4] |= (mode as u8) << ((k % 4) * 2);
                match mode {
                    2 => {}
                    3 => out.extend_from_slice(&lane[..n]),
                    _ => write_groups(&mut out, &lane[..padded], WIDTHS_V1[mode]),
                }
            }
        }
        let tail = stride + channels.map_or(0, <[u8]>::len);
        let padding = tail.max(if channels.is_some() { 24 } else { 32 }) - tail;
        out.resize(out.len() + padding, 0);
        out.extend_from_slice(&first);
        out.extend_from_slice(channels.unwrap_or(&[]));
        out
    }

    /// `TRIANGLES`, version 1, in the simplest valid form: no triangle
    /// shares history with another, every index is an explicit delta.
    pub fn triangles(indices: &[u32]) -> Vec<u8> {
        assert!(indices.len() % 3 == 0);
        let mut out = vec![TRIANGLE_HEADER];
        out.resize(1 + indices.len() / 3, 0xff);
        let mut last = 0u32;
        for triangle in indices.chunks_exact(3) {
            out.push(0xff);
            for &index in triangle {
                varint(&mut out, zigzag32(index.wrapping_sub(last)));
                last = index;
            }
        }
        out.resize(out.len() + 16, 0);
        out
    }

    /// `INDICES`, version 1: each index against the nearer of the two baselines.
    pub fn sequence(indices: &[u32]) -> Vec<u8> {
        let mut out = vec![SEQUENCE_HEADER];
        let mut last = [0u32; 2];
        for &index in indices {
            let distance = |base: u32| (index.wrapping_sub(base) as i32).unsigned_abs();
            let baseline = usize::from(distance(last[1]) < distance(last[0]));
            varint(&mut out, (zigzag32(index.wrapping_sub(last[baseline])) << 1) | baseline as u32);
            last[baseline] = index;
        }
        out.resize(out.len() + SEQUENCE_TAIL, 0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// xorshift32: deterministic noise for round trips and corruption.
    struct Rng(u32);

    impl Rng {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            self.next() as usize % n
        }
    }

    /// Vertex bytes with lanes that are constant, slowly varying and noisy,
    /// so every group width and lane control shows up.
    fn vertex_bytes(rng: &mut Rng, count: usize, stride: usize) -> Vec<u8> {
        let mut raw = vec![0u8; count * stride];
        for (i, vertex) in raw.chunks_exact_mut(stride).enumerate() {
            for (k, byte) in vertex.iter_mut().enumerate() {
                *byte = match k % 5 {
                    0 => 0x42,
                    1 => (i / 3) as u8,
                    2 => (i as u8).wrapping_mul(7) ^ (rng.next() & 3) as u8,
                    3 => (rng.next() & 0x1f) as u8,
                    _ => rng.next() as u8,
                };
            }
        }
        raw
    }

    fn indices_le(indices: &[u32], stride: usize) -> Vec<u8> {
        let mut out = vec![0; indices.len() * stride];
        indices.iter().enumerate().for_each(|(at, &i)| put_index(&mut out, at, i, stride));
        out
    }

    #[test]
    fn attributes_round_trip_across_strides_block_edges_and_codec_versions() {
        let mut rng = Rng(0x9e37_79b9);
        for stride in [4, 8, 12, 16, 20, 32, 64, 256] {
            let capacity = block_capacity(stride);
            for count in [0, 1, 15, 16, 17, capacity - 1, capacity, capacity + 1, 2 * capacity + 33] {
                let raw = vertex_bytes(&mut rng, count, stride);
                let v0 = encode::attributes(&raw, stride);
                assert_eq!(decode(&v0, count, stride, Mode::Attributes, Filter::None).as_deref(), Ok(&raw[..]), "v0 stride {stride} count {count}");
                // Every channel kind, with a different XOR rotation per lane group.
                let channels: Vec<u8> = (0..stride / 4).map(|g| [0, 1, 2 | (((g * 5) & 15) as u8) << 4][g % 3]).collect();
                let v1 = encode::attributes_v1(&raw, stride, &channels);
                assert_eq!(decode(&v1, count, stride, Mode::Attributes, Filter::None).as_deref(), Ok(&raw[..]), "v1 stride {stride} count {count}");
            }
        }
    }

    #[test]
    fn triangles_and_sequences_round_trip_at_both_index_widths() {
        let mut rng = Rng(0x1234_5678);
        for (stride, limit) in [(2usize, 65_536usize), (4, 3_000_000)] {
            for count in [0usize, 3, 48, 999] {
                let indices: Vec<u32> = (0..count).map(|_| rng.below(limit) as u32).collect();
                let raw = indices_le(&indices, stride);
                assert_eq!(decode(&encode::triangles(&indices), count, stride, Mode::Triangles, Filter::None).as_deref(), Ok(&raw[..]));
                assert_eq!(decode(&encode::sequence(&indices), count, stride, Mode::Indices, Filter::None).as_deref(), Ok(&raw[..]));
            }
        }
    }

    #[test]
    fn layout_rules_are_enforced_before_any_decoding() {
        let stream = encode::attributes(&[0u8; 40], 20);
        for (count, stride) in [(2, 0), (2, 6), (2, 260)] {
            assert!(matches!(decode(&stream, count, stride, Mode::Attributes, Filter::None), Err(MeshoptError::Layout(_))), "stride {stride}");
        }
        let triangles = encode::triangles(&[0, 1, 2]);
        assert!(matches!(decode(&triangles, 4, 2, Mode::Triangles, Filter::None), Err(MeshoptError::Layout(_))), "count not a multiple of 3");
        assert!(matches!(decode(&triangles, 3, 3, Mode::Triangles, Filter::None), Err(MeshoptError::Layout(_))));
        assert!(matches!(decode(&encode::sequence(&[7]), 1, 8, Mode::Indices, Filter::None), Err(MeshoptError::Layout(_))));
        // Filters are a vertex feature, and each has its own element sizes.
        assert!(matches!(decode(&triangles, 3, 2, Mode::Triangles, Filter::Octahedral), Err(MeshoptError::Layout(_))));
        let twelve = encode::attributes(&[0u8; 24], 12);
        assert!(matches!(decode(&twelve, 2, 12, Mode::Attributes, Filter::Octahedral), Err(MeshoptError::Layout(_))));
        assert!(matches!(decode(&twelve, 2, 12, Mode::Attributes, Filter::Quaternion), Err(MeshoptError::Layout(_))));
        assert!(decode(&twelve, 2, 12, Mode::Attributes, Filter::Exponential).is_ok());
        assert_eq!(Mode::parse("POINTS"), Err(MeshoptError::Layout("unknown mode")));
        assert_eq!(Filter::parse(Some("COLOR")), Err(MeshoptError::Layout("unknown filter")));
        assert_eq!((Filter::parse(None), Filter::parse(Some("NONE"))), (Ok(Filter::None), Ok(Filter::None)));
    }

    #[test]
    fn foreign_headers_and_newer_codec_versions_are_refused() {
        let raw = [1u8; 40];
        let mut vertices = encode::attributes(&raw, 20);
        let mut triangles = encode::triangles(&[0, 1, 2]);
        let mut sequence = encode::sequence(&[0, 1, 2]);
        // Each stream is refused by the other two modes.
        assert_eq!(decode(&vertices, 3, 2, Mode::Indices, Filter::None), Err(MeshoptError::Header(0xa0)));
        assert_eq!(decode(&triangles, 3, 2, Mode::Indices, Filter::None), Err(MeshoptError::Header(0xe1)));
        assert_eq!(decode(&sequence, 2, 20, Mode::Attributes, Filter::None), Err(MeshoptError::Header(0xd1)));
        // Vertex streams exist in versions 0 and 1, index streams in version 1 only.
        for (stream, count, stride, mode, versions) in [
            (&mut vertices, 2, 20, Mode::Attributes, &[2u8, 15][..]),
            (&mut triangles, 3, 2, Mode::Triangles, &[0, 2][..]),
            (&mut sequence, 3, 2, Mode::Indices, &[0, 2][..]),
        ] {
            for &version in versions {
                stream[0] = (stream[0] & 0xf0) | version;
                assert_eq!(decode(stream, count, stride, mode, Filter::None), Err(MeshoptError::Header(stream[0])));
            }
        }
        assert_eq!(decode(&[], 2, 20, Mode::Attributes, Filter::None), Err(MeshoptError::Truncated));
    }

    /// One valid stream of every kind, with the layout that decodes it.
    fn samples() -> Vec<(Vec<u8>, usize, usize, Mode)> {
        let mut rng = Rng(0x0bad_5eed);
        let raw = vertex_bytes(&mut rng, 300, 20);
        let indices: Vec<u32> = (0..300).map(|_| rng.below(70_000) as u32).collect();
        vec![
            (encode::attributes(&raw, 20), 300, 20, Mode::Attributes),
            (encode::attributes_v1(&raw, 20, &[0, 1, 0x32, 1, 0]), 300, 20, Mode::Attributes),
            (encode::triangles(&indices), 300, 4, Mode::Triangles),
            (encode::sequence(&indices), 300, 4, Mode::Indices),
        ]
    }

    #[test]
    fn every_truncation_and_every_extension_is_an_error() {
        for (stream, count, stride, mode) in samples() {
            assert!(decode(&stream, count, stride, mode, Filter::None).is_ok());
            for len in 0..stream.len() {
                assert!(decode(&stream[..len], count, stride, mode, Filter::None).is_err(), "{mode:?} cut to {len} of {} bytes", stream.len());
            }
            let mut longer = stream.clone();
            longer.push(0);
            assert!(decode(&longer, count, stride, mode, Filter::None).is_err(), "{mode:?} with a trailing byte");
            // A stream does not store its element count, but it cannot stretch
            // to another group-header byte of vertices or to one more index.
            let more = match mode {
                Mode::Attributes => Some(count + 4 * GROUP),
                Mode::Indices => Some(count + 1),
                Mode::Triangles => None,
            };
            if let Some(more) = more {
                assert!(decode(&stream, more, stride, mode, Filter::None).is_err(), "{mode:?} asked for {more} elements");
            }
        }
    }

    #[test]
    fn corrupt_streams_never_panic_and_never_change_the_output_size() {
        let mut rng = Rng(0xfeed_f00d);
        for (stream, count, stride, mode) in samples() {
            for _ in 0..4_000 {
                let mut bad = stream.clone();
                for _ in 0..1 + rng.below(4) {
                    let at = rng.below(bad.len());
                    bad[at] ^= 1 << rng.below(8);
                }
                if rng.below(4) == 0 {
                    bad.truncate(rng.below(bad.len() + 1));
                }
                for filter in [Filter::None, Filter::Exponential] {
                    if let Ok(out) = decode(&bad, count, stride, mode, filter) {
                        assert_eq!(out.len(), count * stride);
                    }
                }
            }
        }
        // Pure noise, under every mode and filter.
        for round in 0..4_000 {
            let noise: Vec<u8> = (0..rng.below(96)).map(|_| rng.next() as u8).collect();
            let mode = [Mode::Attributes, Mode::Triangles, Mode::Indices][round % 3];
            let filter = [Filter::None, Filter::Octahedral, Filter::Quaternion, Filter::Exponential][round % 4];
            for (count, stride) in [(3, 4), (33, 8), (300, 2), (6, 20)] {
                let _ = decode(&noise, count, stride, mode, filter);
            }
        }
    }

    #[test]
    fn a_hostile_count_is_refused_without_allocating_for_it() {
        let tiny = encode::attributes(&[0u8; 20], 20);
        // Over the budget: refused on arithmetic alone.
        assert_eq!(decode(&tiny, usize::MAX, 20, Mode::Attributes, Filter::None), Err(MeshoptError::TooLarge));
        assert_eq!(decode(&tiny, MAX_DECODED_BYTES / 20 + 1, 20, Mode::Attributes, Filter::None), Err(MeshoptError::TooLarge));
        assert_eq!(decode(&encode::triangles(&[0, 1, 2]), usize::MAX / 2, 4, Mode::Triangles, Filter::None), Err(MeshoptError::TooLarge));
        // Within the budget but far beyond what the stream can hold: refused
        // by the size floor, for both vertex codec versions and both index streams.
        let big = MAX_DECODED_BYTES / 20;
        assert_eq!(decode(&tiny, big, 20, Mode::Attributes, Filter::None), Err(MeshoptError::Truncated));
        let tiny_v1 = encode::attributes_v1(&[0u8; 20], 20, &[0; 5]);
        assert_eq!(decode(&tiny_v1, big, 20, Mode::Attributes, Filter::None), Err(MeshoptError::Truncated));
        let triangles = MAX_DECODED_BYTES / 4 / 3 * 3;
        assert_eq!(decode(&encode::triangles(&[0, 1, 2]), triangles, 4, Mode::Triangles, Filter::None), Err(MeshoptError::Truncated));
        assert_eq!(decode(&encode::sequence(&[0, 1, 2]), MAX_DECODED_BYTES / 4, 4, Mode::Indices, Filter::None), Err(MeshoptError::Truncated));
    }

    #[test]
    fn a_version_one_stream_with_an_unknown_channel_is_corrupt() {
        let raw = [9u8; 40];
        let mut stream = encode::attributes_v1(&raw, 20, &[0; 5]);
        let channel = stream.len() - 5;
        stream[channel] = 3;
        assert_eq!(decode(&stream, 2, 20, Mode::Attributes, Filter::None), Err(MeshoptError::Corrupt));
    }

    #[test]
    fn filters_expand_in_place_and_survive_degenerate_elements() {
        // Octahedral (x, y, one) = (0, 0, 127) is +Z; w is carried through.
        let plus_z = encode::attributes(&[0, 0, 127, 5], 4);
        assert_eq!(decode(&plus_z, 1, 4, Mode::Attributes, Filter::Octahedral).unwrap(), [0, 0, 127, 5]);
        // (127, 0) on a 127 scale is +X; (-127, 0) is -X.
        let x = encode::attributes(&[127, 0, 127, 0, 129, 0, 127, 0], 4);
        assert_eq!(decode(&x, 2, 4, Mode::Attributes, Filter::Octahedral).unwrap(), [127, 0, 0, 0, 129, 0, 0, 0]);
        // The folded hemisphere: (0, 0) with z = -1 is the corner (±one, ±one).
        let minus_z = encode::attributes(&[127, 127, 127, 0], 4);
        assert_eq!(decode(&minus_z, 1, 4, Mode::Attributes, Filter::Octahedral).unwrap(), [0, 0, 129, 0]);
        // Quaternion identity: x = y = z = 0, w dropped (component 3).
        let identity: Vec<u8> = [0i16, 0, 0, (2047 << 2) | 3].into_iter().flat_map(i16::to_le_bytes).collect();
        let out = decode(&encode::attributes(&identity, 8), 1, 8, Mode::Attributes, Filter::Quaternion).unwrap();
        assert_eq!(out, [0i16, 0, 0, 32_767].into_iter().flat_map(i16::to_le_bytes).collect::<Vec<u8>>());
        // Exponential: mantissa 3, exponent -1 → 1.5; mantissa -5, exponent 2 → -20.
        let words: Vec<u8> = [(-1i32 << 24) | 3, (2 << 24) | (-5 & 0x00ff_ffff)].into_iter().flat_map(i32::to_le_bytes).collect();
        let out = decode(&encode::attributes(&words, 4), 2, 4, Mode::Attributes, Filter::Exponential).unwrap();
        assert_eq!(out, [1.5f32, -20.0].into_iter().flat_map(f32::to_le_bytes).collect::<Vec<u8>>());
        // All-zero elements divide by zero inside the filters: still no panic.
        for (filter, stride) in [(Filter::Octahedral, 4), (Filter::Octahedral, 8), (Filter::Quaternion, 8), (Filter::Exponential, 4)] {
            let zeros = encode::attributes(&vec![0u8; stride * 3], stride);
            assert_eq!(decode(&zeros, 3, stride, Mode::Attributes, filter).unwrap().len(), stride * 3);
        }
    }
}
