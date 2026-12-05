//! `EXT_meshopt_compression` conformance.
//!
//! Every stream below was written by the reference encoder (meshoptimizer
//! 1.1.1) from the synthetic input that the matching function here rebuilds,
//! so a pass means the decoder reads what real exporters write, not merely
//! what this crate's own fixture encoder writes. The filter cases carry the
//! reference decoder's output, since a filter's rounding is part of the format.

use knz_scene::meshopt::{decode, Filter, Mode};

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len() % 2 == 0);
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex digit pair")).collect()
}

/// `.knznav` Layer C vertices: position `i16 × 3`, normal `i8 × 3`, colour
/// `u8 × 4`, feature id and material class `u16 × 2`, padded to 20 bytes.
fn layer_c_vertices(count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * 20);
    for i in 0..count as i32 {
        for v in [(i % 20) * 1600 - 16_000, (i / 20) * 1600 - 12_000, ((i * 7) % 5) * 300, 0] {
            out.extend_from_slice(&(v as i16).to_le_bytes());
        }
        let side = i % 9 == 0;
        out.extend_from_slice(&[if side { 127 } else { 0 }, 0, if side { 0 } else { 127 }, 0]);
        out.extend_from_slice(&[200 + (i % 3) as u8, 40, 30 + (i % 2) as u8 * 100, 255]);
        out.extend_from_slice(&((i / 37) as u16).to_le_bytes());
        out.extend_from_slice(&((i % 6) as u16).to_le_bytes());
    }
    out
}

/// 16-byte records whose lanes suit each delta channel: two counters,
/// a smooth float, a word whose changing bits straddle bytes, and noise.
fn mixed_records(count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(count * 16);
    for i in 0..count as u32 {
        out.extend_from_slice(&((i * 259 + 100) as u16).to_le_bytes());
        out.extend_from_slice(&((60_000 - i * 131) as u16).to_le_bytes());
        out.extend_from_slice(&(1.5 + i as f32 * 0.031_25).to_le_bytes());
        out.extend_from_slice(&(0x4000_0000 | (((i * 40_503) & 0xffff) << 12)).to_le_bytes());
        out.extend_from_slice(&((u64::from(i) * 2_654_435_761) as u32).to_le_bytes());
    }
    out
}

/// A 6 × 6 quad grid walked column by column, so vertices come back long
/// after they were first used.
fn column_major_grid() -> Vec<u32> {
    let mut out = Vec::new();
    for c in 0..6 {
        for r in 0..6 {
            let a = r * 7 + c;
            out.extend([a, a + 1, a + 7, a + 1, a + 8, a + 7]);
        }
    }
    out
}

/// A fan, then triangles that start over from vertex 0 and step backwards.
fn fan_with_restart() -> Vec<u32> {
    let mut out: Vec<u32> = (1..20).flat_map(|k| [0, k, k + 1]).collect();
    out.extend([0, 1, 2, 2, 1, 3, 5, 4, 6, 4, 2, 6, 100, 99, 98, 99, 97, 98]);
    out
}

/// Triangles with nothing in common and indices past 16 bits.
fn scattered_triangles() -> Vec<u32> {
    (0..40).flat_map(|t| [(t * 37) % 500, (t * 91 + 7) % 500 + 70_000, (t * 53 + 300) % 500]).collect()
}

fn read_indices(bytes: &[u8], stride: usize) -> Vec<u32> {
    bytes
        .chunks_exact(stride)
        .map(|b| if stride == 2 { u32::from(u16::from_le_bytes([b[0], b[1]])) } else { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) })
        .collect()
}

#[test]
fn version_0_vertex_streams_decode_to_the_encoded_bytes() {
    // 300 vertices: one full 256-vertex block and a partial one with a short last group.
    assert_eq!(decode(&hex(LAYER_C_V0), 300, 20, Mode::Attributes, Filter::None).unwrap(), layer_c_vertices(300));
    assert_eq!(decode(&hex(RECORDS_V0), 70, 16, Mode::Attributes, Filter::None).unwrap(), mixed_records(70));
}

#[test]
fn version_1_vertex_streams_decode_through_every_channel() {
    let stream = hex(LAYER_C_V1);
    assert_eq!(stream[0], 0xa1);
    assert_eq!(decode(&stream, 300, 20, Mode::Attributes, Filter::None).unwrap(), layer_c_vertices(300));
    // The encoder chose 16-bit deltas, 16-bit deltas, XOR rotated by 4, and byte deltas.
    let stream = hex(RECORDS_V1);
    assert_eq!(stream[stream.len() - 4..], [0x01, 0x01, 0x42, 0x00]);
    assert_eq!(decode(&stream, 70, 16, Mode::Attributes, Filter::None).unwrap(), mixed_records(70));
}

#[test]
fn triangle_streams_decode_to_the_same_triangles() {
    for (name, stream, expected, stride) in [
        ("column-major grid", TRIANGLES_COLUMNS, column_major_grid(), 2),
        ("fan with restart", TRIANGLES_RESTART, fan_with_restart(), 4),
        ("scattered", TRIANGLES_SCATTER, scattered_triangles(), 4),
    ] {
        let decoded = read_indices(&decode(&hex(stream), expected.len(), stride, Mode::Triangles, Filter::None).unwrap(), stride);
        assert_eq!(decoded.len(), expected.len(), "{name}");
        // The codec keeps every triangle and its winding but may start it at another corner.
        for (t, (got, want)) in decoded.chunks_exact(3).zip(expected.chunks_exact(3)).enumerate() {
            let rotations = [[want[0], want[1], want[2]], [want[1], want[2], want[0]], [want[2], want[0], want[1]]];
            assert!(rotations.iter().any(|r| r == got), "{name}: triangle {t} decoded as {got:?}, encoded from {want:?}");
        }
    }
}

#[test]
fn index_sequences_decode_to_the_encoded_indices() {
    let narrow: Vec<u32> = (0..100).map(|i| (i * i * 3 + (i % 2) * 1000) % 60_000).collect();
    assert_eq!(read_indices(&decode(&hex(SEQUENCE_U16), 100, 2, Mode::Indices, Filter::None).unwrap(), 2), narrow);
    let wide: Vec<u32> = (0..50).map(|i| (i * 7919 + (i % 3) * 400_000) % 1_000_000).collect();
    assert_eq!(read_indices(&decode(&hex(SEQUENCE_U32), 50, 4, Mode::Indices, Filter::None).unwrap(), 4), wide);
}

#[test]
fn filters_match_the_reference_decoder_bit_for_bit() {
    for (name, stream, expected, stride, filter) in [
        ("octahedral, 8-bit", OCTAHEDRAL_8, OCTAHEDRAL_8_DECODED, 4, Filter::Octahedral),
        ("octahedral, 16-bit", OCTAHEDRAL_16, OCTAHEDRAL_16_DECODED, 8, Filter::Octahedral),
        ("quaternion", QUATERNION, QUATERNION_DECODED, 8, Filter::Quaternion),
        ("exponential", EXPONENTIAL, EXPONENTIAL_DECODED, 12, Filter::Exponential),
    ] {
        assert_eq!(decode(&hex(stream), 24, stride, Mode::Attributes, filter).unwrap(), hex(expected), "{name}");
    }
    // The 24 inputs were unit vectors: so are the decoded normals, to quantisation.
    for n in hex(OCTAHEDRAL_16_DECODED).chunks_exact(8) {
        let c = |k: usize| f64::from(i16::from_le_bytes([n[k], n[k + 1]])) / 32_767.0;
        assert!((c(0) * c(0) + c(2) * c(2) + c(4) * c(4) - 1.0).abs() < 1e-3);
    }
}

#[test]
fn reference_streams_survive_truncation_and_bit_flips_without_panicking() {
    let cases: [(&str, usize, usize, Mode, Filter); 8] = [
        (LAYER_C_V0, 300, 20, Mode::Attributes, Filter::None),
        (LAYER_C_V1, 300, 20, Mode::Attributes, Filter::None),
        (RECORDS_V1, 70, 16, Mode::Attributes, Filter::Exponential),
        (TRIANGLES_COLUMNS, 216, 2, Mode::Triangles, Filter::None),
        (TRIANGLES_RESTART, 75, 4, Mode::Triangles, Filter::None),
        (SEQUENCE_U16, 100, 2, Mode::Indices, Filter::None),
        (OCTAHEDRAL_16, 24, 8, Mode::Attributes, Filter::Octahedral),
        (QUATERNION, 24, 8, Mode::Attributes, Filter::Quaternion),
    ];
    let mut state = 0x2545_f491u32;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as usize
    };
    for (stream, count, stride, mode, filter) in cases {
        let stream = hex(stream);
        assert!(decode(&stream, count, stride, mode, filter).is_ok());
        for len in 0..stream.len() {
            assert!(decode(&stream[..len], count, stride, mode, filter).is_err(), "{mode:?} cut to {len} bytes");
        }
        for _ in 0..3_000 {
            let mut bad = stream.clone();
            for _ in 0..1 + random() % 3 {
                let at = random() % bad.len();
                bad[at] ^= 1 << (random() % 8);
            }
            if let Ok(out) = decode(&bad, count, stride, mode, filter) {
                assert_eq!(out.len(), count * stride);
            }
        }
    }
}

const LAYER_C_V0: &str = "\
    a0ffffffff00808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080aaaaaaaa0cecccecccecccecccecfcecccecccecedccecccecfcecccecedccecccecccecfceced\
    ccecccecccecccecfcecccecccecccecedccecfcecccecccecedccecccecfcecccecedccecccecccecfcecedccecccecccecccecfcecccecccecccec\
    edccecfcecccecccecedccecccecfcecccecedccecccecccecfcecedccecccecccecccecfceccceccceccceced5454514500c00000800000c0008000\
    0000c080c00000008000c00000800000c00080000000c080c00000008000c00000800000c00080000000c080c0000000805454514500c000000c0000\
    c0000c000000c00cc00000000e00c000000c0000c0000c000000c00cc00000000e00c000000c0000c0000c000000c00cc00000000effffffff00b0b0\
    f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0\
    f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0\
    f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0\
    f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0\
    f8b0f8b0b0f8b0f8b0b0f8b0f8aaaaaaaa04454544545445454454544545445454454544545445454454544545445454454544545445454454544545\
    445454454544545445454454544545445454454544545445454454544545445454454544545445454454544545445454454544545445454454544545\
    4454544545445454454544545445454454544545445454454500000000000000005555555530003c00fdfefd0f0003c0fefdfefd00f0003cfefdfefd\
    000f0003fefdfec000f000fdfefd3c000f00fefdfefd03c000f0fefdfefd003c000ffefdfefd0003c000fefdf0003c00fefdfefd0f0003c0fefdfefd\
    00f0003cfefdfefd000f0003fefdfec000f000fdfefd3c000f00fefdfefd03c000f0fefdfefd000000005555555530003c00fefdfe0f0003c0fdfefd\
    fe00f0003cfdfefdfe000f0003fdfefdc000f000fefdfe3c000f00fdfefdfe03c000f0fdfefdfe003c000ffdfefdfe0003c000fdfef0003c00fdfefd\
    fe0f0003c0fdfefdfe00f0003cfdfefdfe000f0003fdfefdc000f000fefdfe3c000f00fdfefdfe03c000f0fdfefdfe00000000aaaaaaaa0223223223\
    223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223\
    223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223223\
    22322300000000ffffffff00c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7\
    c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7\
    c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7\
    c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7\
    c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8000000001011440400200000000008000000000200800000000020000000000800\
    000000555555552aaeaaea0909aeaaeaae090909aaeaaeaa0909eaaeaaea090909aeaaeaae090909aaeaaeaa0909eaaeaaea090909aeaaeaae090909\
    aaeaaeaa0909eaaeaaea090909aeaaeaae090909aaeaaeaa0909eaaeaaea090909aeaaeaae090909aaeaaeaa0909eaaeaaea090909000000003f8080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080000000002accecfcecccecccecedccecccec\
    fcecccecedccecccecccec00000500c00000800000c000800500c000000c0000c0000c3fb0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0\
    f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0000000002a445454454544545445454454544545445454454544540000000015003c000ffefdfefd\
    0003c000fefdf0003c00fefdfefd0015003c000ffdfefdfe0003c000fdfef0003c00fdfefdfe002a2232232232232232232232232232232232232232\
    23220000003fc7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c800000000001102000000\
    000080000015aeaaeaae090909aaeaaeaa0909eaaeaa0009090000000000000000000000000080c120d1000000007f000000c8281eff00000000";

const LAYER_C_V1: &str = "\
    a107a799b998008080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080808080\
    80808080808080808080808080808080808080808080aaaaaaaa0cecccecccecccecccecfcecccecccecedccecccecfcecccecedccecccecccecfcec\
    edccecccecccecccecfcecccecccecccecedccecfcecccecccecedccecccecfcecccecedccecccecccecfcecedccecccecccecccecfceccceccceccc\
    ecedccecfcecccecccecedccecccecfcecccecedccecccecccecfcecedccecccecccecccecfceccceccceccceced5454514510008000018000108001\
    00801000800001800010800100801000800001800010800100805454514510000c00010c00100c01000e10000c00010c00100c01000e10000c00010c\
    00100c01000e00b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8\
    b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8\
    b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8\
    b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8\
    b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8aaaaaaaa04454544545445454454544545445454454544545445454454544545445454454544\
    545445454454544545445454454544545445454454544545445454454544545445454454544545445454454544545445454454544545445454454544\
    54544545445454454544545445454454544545445454454544545445454454544545000000000206fdfefd0c18fefdfefd3060fefdfefdc080fefdfe\
    0103fdfefd060cfefdfefd1830fefdfefd60c0fefdfefd8001fefd0306fefdfefd0c18fefdfefd3060fefdfefdc080fefdfe0103fdfefd060cfefdfe\
    fd1830fefdfefd000000000206fefdfe0c18fdfefdfe3060fdfefdfec080fdfefd0103fefdfe060cfdfefdfe1830fdfefdfe60c0fdfefdfe8001fdfe\
    0306fdfefdfe0c18fdfefdfe3060fdfefdfec080fdfefd0103fefdfe060cfdfefdfe1830fdfefdfeaaaaaaaa02232232232232232232232232232232\
    232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232232\
    2322322322322322322322322322322322322322322322322322322322322322322322322322322322322322322322322322322300c8c7c8c7c8c7c8\
    c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8\
    c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8\
    c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8\
    c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8\
    c7c8c7c8c7c8c7c810114404200002000402008002100002000202004002555555552aaeaaea0909aeaaeaae090909aaeaaeaa0909eaaeaaea090909\
    aeaaeaae090909aaeaaeaa0909eaaeaaea090909aeaaeaae090909aaeaaeaa0909eaaeaaea090909aeaaeaae090909aaeaaeaa0909eaaeaaea090909\
    aeaaeaae090909aaeaaeaa0909eaaeaaea09090907a799b9988080808080808080808080808080808080808080808080808080808080808080808080\
    8080808080808080802accecfcecccecccecedccecccecfcecccecedccecccecccec0000051000800001800510000c00010cb0b0f8b0f8b0b0f8b0f8\
    b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b0f8b0b0f8b02a44545445454454544545445454454544545445454454000000\
    60c0fefdfefd8001fefd0306fefdfefd0060c0fdfefdfe8001fdfe0306fdfefdfe2a223223223223223223223223223223223223223223220000c7c8\
    c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c8c7c81108000200010215aeaaeaae090909aaeaae\
    aa0909eaaeaa00090980c120d1000000007f000000c8281eff000000000000000000";

const RECORDS_V0: &str = "\
    a0aa020666666666666666666666666666666666666666666666666666666666666666666666000000000055012aaaaaaaaaaaaaaaaaaaaaaaaaeaaa\
    aa04aaa00000ff0100fafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafa\
    fafafafafafafafafafafafafff00000fafafafafafa5501111111111111111114444444444444444440000000000000aa0208888888888888888444\
    4444444444444444444444444444444444444444444444444400000000000400800000000000ff0100e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0\
    e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0e0fff00000e0e0e0e0e0e0ff0100393937\
    393739373939373937393739373939373937393739393739373937393739393739373937393937393739373937393937393739373939373937393739\
    fff00000373939373937aa020fbfbbfbfdbfbbfb121414141414fbdfbfbbfbbfbfbb141414141214fbbfdfbbfbfbbfbb141414141412fbfbbfdfbbfb\
    bfbf14141414141412bbfbbf00000000001414ff01009d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d\
    9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9dfff000009d9d9d9d9d9dff0100f2f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4f4\
    f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4fff00000f4f2f4f4f4f2ff01006e6e706e706e\
    706e706e706e706e706e706e706e6e706e706e706e706e706e706e706e706e706e706e6e706e706e706e706e706e706e706e706e706e6e706efff000\
    00706e706e706eff0100c3c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c3c1c3c3c3\
    c1c3c3c3c3c1c3c3c3c1c3c3c3fff00000c3c1c3c3c3c300000000000000000000000000000000640060ea0000c03f0000004000000000";

const RECORDS_V1: &str = "\
    a1559afaffaa020666666666666666666666666666666666666666666666666666666666666666666666000000000055012aaaaaaaaaaaaaaaaaaaaa\
    aaaaaaaaaaaaa00000aa0205555555555555555555555555555555555555555555555555555555555555555555550000000000550115555555555555\
    55555555555555555555500000aa0208888888888888888444444444444444444444444444444444444444444444444444440000000000003759cb79\
    cf59cb3957c97bc95fc93b49d779cb59cf394bd977c95bc93f49db49f759cb394fd94bf957c93b49df49fb49d7394bd94ff94bd93749db49ff49db49\
    37d94bf94f009ea2e6a26fa2e6a27ea1e2a662afe2a6629ea1e2a662aee3a662bee1a266a2eea366a29ee2a166a2eea366a2fea261a6e2ae62a7e29e\
    a261a6e2ae62a7e2be62a6e1a26ea2009d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d\
    9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d9d00f2f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4\
    f4f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2f4f4f2f4f4f2f4f4f2f4f4f4f2006e6e706e706e706e706e706e706e706e706e706e6e706e70\
    6e706e706e706e706e706e706e706e706e6e706e706e706e706e706e706e706e706e706e6e706e706e706e706e00c3c3c3c3c1c3c3c3c3c1c3c3c3c1\
    c3c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c1c3c3c3c3c1c3c3c3c30000000064\
    0060ea0000c03f000000400000000001014200";

const TRIANGLES_COLUMNS: &str = "\
    e1fe1e0f1e0f1e0f1e0f1e0f1efe2f0a1f091f081f071f061ff42f061f061f061f061f061ff42f061f061f061f061f061ff42f061f061f061f061f06\
    1ff42f061f061f061f061f061f0f0e0c0c0c0c0cbd430e0e0e0e0e430e0e0e0e0e430e0e0e0e0e430e0e0e0e0e430e0e0e0e0e007687566778a98665\
    89689801690000";

const TRIANGLES_RESTART: &str = "\
    e1f0000000000000000000000000000000000000fe10fe24ff1d00f00cffbc010101007687566778a9866589689801690000";

const TRIANGLES_SCATTER: &str = "\
    e1feffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeec50895c108ff8d04dac608e1c108ffad04\
    c6c708adc208ffcd04b2c808f9c208ffed049ec908adcb08ffda028aca08f9cb08ffba028ec308ddc408ff9a02fac308a9c508fffa01e6c408f5c508\
    ffda01d2c508c1c608ffba01bec6088dc708ff9a01c2bf08f1bf08ff7aaec008bdc008ff5a9ac10889c108ffad07eec908bdc908ff1adaca0889ca08\
    ff05c6cb08d5ca08ff25cac408b9c308ff45b6c50885c408ff65a2c608d1c408ff85018ec7089dc508ffa501fac708e9c508ffc501fec008cdbe08ff\
    e501eac10881c708ffe205d6c208cdc708ffc205c2c30899c808ffa205aec408e5c808ff82059ac508b1c908ff850386c60895c208ffa503f2c608e1\
    c208ffc503dec708adc308ffe503cac808f9c308ff8504b6c908c5c408ffa504bac20891c508ffa203a6c308ddc508ff820392c408a9c608ffe202fe\
    c408f5c608ffc202eac508c1c708ffa202d6c6088dc808ff8202dabf08f1c008007687566778a9866589689801690000";

const SEQUENCE_U16: &str = "\
    d100ad1f30619001c101f001a102d0028103b003e1039004c104f004a105d0058106b006e1069007c107f007a108d0088109b009e109900ac10af00a\
    a10bd00b810cb00ce10c900dc10df00da10ed00e810fb00fe10f9010c110f010a111d0118112b012e1129013c113f013a114d0148115b015e1159016\
    c116f016a117d0178118b018e1189019c119f019a11ad01a811bb01be11b901cc11cf01ca11dd01d811eb01ee11e901fc11ff01fa120d0208121b021\
    e1219022c122f022a123d0238124b024e12400000000";

const SEQUENCE_U32: &str = "\
    d100bdcb63f896c70187e55d86e55df996c70186e55d87e55df896c70187e55d86e55df996c70186e55d87e55df896c70187e55d86e55df996c70186\
    e55d87e55df896c70187e55d86e55df996c70186e55d87e55d86fb2c87e55df8ac960187fb2c86e55df9ac960186fb2c87e55df8ac960187fb2c86e5\
    5df9ac960186fb2c87e55df8ac960187fb2c86e55df9ac960186fb2c87e55df8ac960187fb2c86e55df9ac960100000000";

const OCTAHEDRAL_8: &str = "\
    a0070007376d6d072ebd3a222840d336156bffff0000652f043a14314113070044520739c94f271415201d3058b03e7fff0000493d0938181f59000a\
    03434343434343434343434300000000000000000000000000000000000000000000000000000000000000002d007f81";

const OCTAHEDRAL_8_DECODED: &str = "\
    3d006f81463a597f136f3a81c06c157f892aef8194d7cc7fd1adac810cc0937f18ec8581f900817fdfe48981f4b29c7f36a8b78173dad97f762fff81\
    3a6b237fea674781c132627fd1ff7681f8f97f7f041b7c81de356e7fa81d578197d4397f";

const OCTAHEDRAL_16: &str = "\
    a007002d1d07d884873abd2dfcb2b6054599ffff0000264f61a25c4e62b7070007376d6f0930bb3c1e283ecf36136fffff0000652f043a1631431307\
    00b74a21dbd044c78933d3d61b948752ffff0000c77c8d55753a6022070044520739cb51251415201d3058b23e7fff0000493f093a18215900000a03\
    434343434343434343434300000000051999999999990000000000000000000000000000000000000000000000000000382d0000ff7f0180";

const OCTAHEDRAL_16_DECODED: &str = "\
    5d3d0000547001803a46263b2d59ff7f63136a700f3a018052c0e16cc215ff7f6888852a83ef018003932dd7bbcaff7f34d1cfacb8aa01804f0c2dbf\
    5292ff7fc017abecb983018088f8e0ff3980ff7f26de80e223880180fcf39db2c29aff7f64367fa66cb601806f7322d9a9d8ff7f1577e82e6afe0180\
    5e3af96b4d24ff7f60ea4f68f54601807dc0f2314563ff7f2cd063feb77601801af8e1f88e7fff7fc403471b007d018041de7d35486fff7f15a7491c\
    9e570180b3950cd42238ff7f";

const QUATERNION: &str = "\
    a00700c835d6e15bc1184417d763c1d683bdffff00001b04fa40e3e13e390a066f068fa84075f7131312753c6653000000000700ff980bed6e1a2620\
    2de62cb634dc17ffff0000c6f783e35a76ac160a0359ac115578e0f41186104bb2000000000700d383ee351d5fc6d87b32d93b379c8dfffe00001f76\
    f6abb9ee83050f11faaf0d12110e1107f7cb00000a0e15040e050302b00c050306030c00000504000000000000000000000000000000000000000000\
    0000000000003504f504ff07";

const QUATERNION_DECODED: &str = "\
    00009e2f1c38ba686126a41e6c336e6a2447baf445e13f65fa4cafda2fc7674c5f5eb0d584fa354bd6599cf5dd403a3f3d59ea291e361b3d2a36df50\
    42b9a42b640ac0c9c5725bf3b7741a206be78f210953f631e8b3aa224366c02f28e27c34a861820969357a3eba54f6e090368e48ea433cca22e69d5a\
    c21d58e0b8b5c05eddefff119bed577cfecd782e733fbc5790b18d2b402eb64e0f63e4f6832642b9485d201f233fc8cbc766163cd5fd0bd167b272d9\
    1b5a801b35beb928e6659503";

const EXPONENTIAL: &str = "\
    a00700161616292c2c2a5c589b8787b98813ffff000056a02c2a2cf816160500020afd6a650312100000010002000005004045fa0708202000000700\
    4747490191918f4bdcdb008b8b00dbffdf0000dc4b8f919149470700080808350e10102d1e1d007c7a001dffff00001e2d10100e3508080100000080\
    05004045fa0708202000000607112010416aff93d9d610100000000005004045fa0708202000000000000000000000000000000000000000000000b4\
    fffffdb4d1fffd080000fd";

const EXPONENTIAL_DECODED: &str = "\
    000018c10030b9c40000803f000002c100c0a9c40000003f0000d8c000509ac40000c03e0000acc000e48ac40000803e000080c000e876c40000403e\
    000028c0000c58c40000403e0000a0bf003039c40000003e0000803d00501ac40000003e0000bc3f00e8f6c30000003e000036400030b9c30000c03d\
    0080864000e876c30000c03d0040b24000e8f6c20000b03d0014de400000000000009e3d0000054100e8f6420000903d00001b4100e876430000803d\
    000031410030b9430000803d0080464100e8f6430000803d00005d4100501a440000803d00007341003039440000803d00008441000c58440000803d\
    00008f4100e876440000803d00009a4100e48a44000000000000a54100509a44000000000000b04100c0a94400000000";
