//! Pinned public 16 kHz mono PCM fixtures, fetched into memory without user data.

#[allow(dead_code)]
pub const UKRAINIAN_SPEECH: (&str, &str) = (
    "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3/test_wavs/uk.wav",
    "e9c007687c3fb78fbd5382ab654093cb3c90989472607324faf487ae01de198f",
);

pub async fn speech_sample(client: &reqwest::Client, url: &str, sha256: &str) -> Vec<f32> {
    use sha2::{Digest, Sha256};
    let bytes = client
        .get(url)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        sha256,
        "fixture checksum"
    );
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(
        u16::from_le_bytes(bytes[20..22].try_into().unwrap()),
        1,
        "PCM"
    );
    assert_eq!(
        u16::from_le_bytes(bytes[22..24].try_into().unwrap()),
        1,
        "mono"
    );
    assert_eq!(
        u16::from_le_bytes(bytes[34..36].try_into().unwrap()),
        16,
        "16 bit"
    );
    assert_eq!(
        u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
        16_000,
        "the sample is expected to be 16 kHz"
    );
    let mut at = 12;
    loop {
        let chunk_id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        if chunk_id == b"data" {
            return bytes[at + 8..at + 8 + size]
                .chunks_exact(2)
                .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
                .collect();
        }
        at += 8 + size + (size & 1);
    }
}
