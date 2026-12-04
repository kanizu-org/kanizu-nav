//! A minimal PNG writer (8-bit RGBA, zlib via `miniz_oxide`).

use std::io::Write;
use std::path::Path;

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}

/// Encodes tightly packed, top-down RGBA8 pixels. The data is tagged sRGB.
///
/// # Panics
/// When `rgba.len() != width * height * 4`.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), width as usize * height as usize * 4, "pixel buffer does not match {width}x{height}");
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row.max(1)) {
        // Filter 0 (none): flat maquette shading compresses well enough as is.
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut png = Vec::with_capacity(raw.len() / 4 + 128);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    // 8 bits per channel, colour type 6 (RGBA), deflate, adaptive filtering, no interlace.
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"sRGB", &[0]);
    chunk(&mut png, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(&mut png, b"IEND", &[]);
    png
}

/// Writes a PNG, creating the parent directory if needed.
pub fn write_rgba(path: impl AsRef<Path>, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::File::create(path)?.write_all(&encode_rgba(width, height, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_inflate() {
        let (w, h) = (5u32, 3u32);
        let rgba: Vec<u8> = (0..w * h * 4).map(|i| (i * 7 % 251) as u8).collect();
        let png = encode_rgba(w, h, &rgba);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        // Walk the chunks, checking every CRC, and collect IDAT.
        let (mut at, mut idat, mut kinds) = (8usize, Vec::new(), Vec::new());
        while at < png.len() {
            let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
            let kind = &png[at + 4..at + 8];
            let data = &png[at + 8..at + 8 + len];
            let crc = u32::from_be_bytes(png[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32fast::hash(&png[at + 4..at + 8 + len]));
            kinds.push(String::from_utf8_lossy(kind).into_owned());
            if kind == b"IHDR" {
                assert_eq!(data, [0, 0, 0, 5, 0, 0, 0, 3, 8, 6, 0, 0, 0]);
            }
            if kind == b"IDAT" {
                idat.extend_from_slice(data);
            }
            at += 12 + len;
        }
        assert_eq!(kinds, ["IHDR", "sRGB", "IDAT", "IEND"]);
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).unwrap();
        let unfiltered: Vec<u8> = raw.chunks_exact(w as usize * 4 + 1).flat_map(|line| line[1..].to_vec()).collect();
        assert_eq!(unfiltered, rgba);
    }

    #[test]
    #[should_panic(expected = "does not match")]
    fn rejects_a_short_buffer() {
        encode_rgba(4, 4, &[0; 12]);
    }
}
