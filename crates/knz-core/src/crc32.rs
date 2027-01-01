//! CRC-32 (IEEE), which every archive entry carries.
//!
//! Native targets use `crc32fast` and its SIMD. On wasm32 that crate has only
//! its table-driven fallback, and brotli cannot shrink the 16 KiB table: every
//! web module would carry it in full. There the same tables are computed on
//! first use instead, and as many bytes go in at a time.

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use crc32fast::{hash, Hasher};
#[cfg(target_arch = "wasm32")]
pub(crate) use tables::{hash, Hasher};

#[cfg(any(target_arch = "wasm32", test))]
mod tables {
    use std::sync::OnceLock;

    /// `[k][b]`: the CRC of byte `b` followed by `k` zero bytes.
    type Tables = [[u32; 256]; 16];

    fn tables() -> &'static Tables {
        static TABLES: OnceLock<Tables> = OnceLock::new();
        TABLES.get_or_init(|| {
            let mut t = [[0u32; 256]; 16];
            for (crc, b) in t[0].iter_mut().zip(0u32..) {
                *crc = (0..8).fold(b, |crc, _| (crc >> 1) ^ (0xedb8_8320 * (crc & 1)));
            }
            for k in 1..16 {
                for b in 0..256 {
                    let crc = t[k - 1][b];
                    t[k][b] = (crc >> 8) ^ t[0][(crc & 0xff) as usize];
                }
            }
            t
        })
    }

    pub(crate) struct Hasher(u32);

    impl Hasher {
        pub(crate) fn new() -> Self {
            Self(!0)
        }

        pub(crate) fn update(&mut self, bytes: &[u8]) {
            let t = tables();
            let mut crc = self.0;
            let mut blocks = bytes.chunks_exact(16);
            for b in &mut blocks {
                let [c0, c1, c2, c3] = crc.to_le_bytes();
                crc = t[15][(b[0] ^ c0) as usize]
                    ^ t[14][(b[1] ^ c1) as usize]
                    ^ t[13][(b[2] ^ c2) as usize]
                    ^ t[12][(b[3] ^ c3) as usize]
                    ^ t[11][b[4] as usize]
                    ^ t[10][b[5] as usize]
                    ^ t[9][b[6] as usize]
                    ^ t[8][b[7] as usize]
                    ^ t[7][b[8] as usize]
                    ^ t[6][b[9] as usize]
                    ^ t[5][b[10] as usize]
                    ^ t[4][b[11] as usize]
                    ^ t[3][b[12] as usize]
                    ^ t[2][b[13] as usize]
                    ^ t[1][b[14] as usize]
                    ^ t[0][b[15] as usize];
            }
            for &b in blocks.remainder() {
                crc = (crc >> 8) ^ t[0][((crc ^ u32::from(b)) & 0xff) as usize];
            }
            self.0 = crc;
        }

        pub(crate) fn finalize(self) -> u32 {
            !self.0
        }
    }

    pub(crate) fn hash(bytes: &[u8]) -> u32 {
        let mut hasher = Hasher::new();
        hasher.update(bytes);
        hasher.finalize()
    }
}

#[cfg(test)]
mod tests {
    use super::tables;

    /// The browser's CRC is the one the native builds compute, whatever the
    /// length and wherever a stream is cut.
    #[test]
    fn the_computed_tables_agree_with_crc32fast() {
        assert_eq!(tables::hash(b"123456789"), 0xcbf4_3926, "the standard check value");
        let bytes: Vec<u8> = (0..1_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        for len in (0..70).chain([255, 256, 257, 1_000]) {
            let whole = &bytes[..len];
            assert_eq!(tables::hash(whole), crc32fast::hash(whole), "{len} bytes");
            for cut in [1, 15, 16, 17, 40] {
                let (head, tail) = whole.split_at(cut.min(len));
                let mut pieces = tables::Hasher::new();
                pieces.update(head);
                pieces.update(tail);
                assert_eq!(pieces.finalize(), crc32fast::hash(whole), "{len} bytes, cut at {cut}");
            }
        }
    }
}
