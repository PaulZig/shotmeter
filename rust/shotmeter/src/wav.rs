//! 24-bit mono WAV output for recorded shots.

/// 44-byte header for `samples` 24-bit mono samples at `fs`.
pub fn header(fs: u32, samples: u32) -> [u8; 44] {
    let bytes = samples * 3;
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + bytes).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
    h[22..24].copy_from_slice(&1u16.to_le_bytes()); // mono
    h[24..28].copy_from_slice(&fs.to_le_bytes());
    h[28..32].copy_from_slice(&(fs * 3).to_le_bytes());
    h[32..34].copy_from_slice(&3u16.to_le_bytes());
    h[34..36].copy_from_slice(&24u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&bytes.to_le_bytes());
    h
}

/// Packs left-aligned 32-bit samples as 24-bit little-endian into `out`
/// (3 bytes per sample). Returns the bytes written.
pub fn pack24(samples: &[i32], out: &mut [u8]) -> usize {
    for (s, o) in samples.iter().zip(out.as_chunks_mut::<3>().0) {
        o.copy_from_slice(&s.to_le_bytes()[1..4]);
    }
    samples.len().min(out.len() / 3) * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_fields() {
        let h = header(96_000, 19_200);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 36 + 57_600);
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 96_000);
        assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 57_600);
    }

    #[test]
    fn pack_takes_top_24_bits() {
        let mut out = [0u8; 6];
        assert_eq!(pack24(&[0x1234_5600, -256], &mut out), 6);
        assert_eq!(out, [0x56, 0x34, 0x12, 0xff, 0xff, 0xff]);
    }
}
