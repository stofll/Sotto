//! Minimal RIFF/WAVE encoder.
//!
//! Shared PCM packaging for audio cues, debug recordings and cloud requests,
//! and the reader for the custom cues the app stores in this format.

/// Wrap 16-bit mono PCM in a complete RIFF/WAVE image.
pub fn encode_pcm16_mono(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = samples.len() * 2;
    let mut wav = Vec::with_capacity(44 + data_bytes);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + data_bytes) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // format: PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // channels: mono
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_bytes as u32).to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Read back a WAV image produced by [`encode_pcm16_mono`]: samples and rate.
///
/// Only that exact layout is accepted. It reads files this app wrote itself,
/// and anything else in their place is treated as damaged rather than parsed.
#[cfg(any(windows, test))]
pub fn decode_pcm16_mono(wav: &[u8]) -> Option<(Vec<i16>, u32)> {
    let header = wav.get(..44)?;
    let u16_at = |at: usize| u16::from_le_bytes([header[at], header[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
    let layout = &header[0..4] == b"RIFF"
        && &header[8..16] == b"WAVEfmt "
        && u32_at(16) == 16
        && u16_at(20) == 1
        && u16_at(22) == 1
        && u16_at(34) == 16
        && &header[36..40] == b"data";
    let data = &wav[44..];
    if !layout || u32_at(40) as usize != data.len() || !data.len().is_multiple_of(2) {
        return None;
    }
    let samples = data
        .chunks_exact(2)
        .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    Some((samples, u32_at(24)))
}

/// Convert the pipeline's `f32` samples to 16-bit PCM.
///
/// Clamped, not wrapped: a sample above 1.0 (which a hot microphone does
/// produce) would otherwise wrap to full-scale negative and turn a loud
/// passage into a burst of noise.
pub fn f32_to_pcm16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&sample| (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_describes_the_payload() {
        let wav = encode_pcm16_mono(&[0, 1, -1], 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize,
            6
        );
        assert_eq!(
            u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize,
            wav.len() - 8
        );
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        // Byte rate at offset 28..32 = sample_rate * channels * bytes/sample.
        assert_eq!(u32::from_le_bytes(wav[28..32].try_into().unwrap()), 32_000);
        // Block align at offset 32..34 = 1 channel × 2 bytes.
        assert_eq!(u16::from_le_bytes(wav[32..34].try_into().unwrap()), 2);
    }

    #[test]
    fn empty_input_is_a_valid_header() {
        let wav = encode_pcm16_mono(&[], 16_000);
        assert_eq!(wav.len(), 44);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 0);
    }

    #[test]
    fn decoding_reads_back_what_encoding_wrote() {
        let wav = encode_pcm16_mono(&[0, 1, -1, i16::MAX], 44_100);
        assert_eq!(
            decode_pcm16_mono(&wav),
            Some((vec![0, 1, -1, i16::MAX], 44_100))
        );
    }

    #[test]
    fn decoding_refuses_a_damaged_image() {
        let wav = encode_pcm16_mono(&[0, 1, -1], 16_000);
        assert_eq!(decode_pcm16_mono(&wav[..wav.len() - 1]), None);
        assert_eq!(decode_pcm16_mono(&wav[..20]), None);
        assert_eq!(decode_pcm16_mono(&wav[..wav.len() - 2]), None);
        for (start, invalid) in [
            (0, &b"RIFX"[..]),
            (8, b"AIFF"),
            (16, &18_u32.to_le_bytes()),
            (20, &3_u16.to_le_bytes()),
            (22, &2_u16.to_le_bytes()),
            (35, &[1]), // Corrupt only the high byte of bits per sample.
        ] {
            let mut damaged = wav.clone();
            damaged[start..start + invalid.len()].copy_from_slice(invalid);
            assert_eq!(decode_pcm16_mono(&damaged), None, "offset {start}");
        }
    }

    #[test]
    fn conversion_clamps_instead_of_wrapping() {
        // A sample over 1.0 wrapping would flip a loud passage to full-scale
        // negative — audible as a burst of noise, not as clipping.
        let pcm = f32_to_pcm16(&[0.0, 1.0, -1.0, 4.2, -4.2]);
        assert_eq!(pcm, [0, i16::MAX, -i16::MAX, i16::MAX, -i16::MAX]);
    }
}
