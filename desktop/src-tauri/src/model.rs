//! Local speech model catalogue and on-disk cache helpers.
//!
//! whisper.cpp/GGML files live in one platform-native cache directory.
//! The public model id remains compatible with the existing frontend (`turbo`),
//! while the corresponding GGML filename uses the upstream name
//! `ggml-large-v3-turbo-q8_0.bin`.

use std::path::{Path, PathBuf};

use serde::Serialize;
// The CLI uses the static catalog for language selection without the model
// cache, runtime or Tauri commands. Tauri sets cfg(desktop) for the app.
#[cfg(desktop)]
use sha2::Digest;
#[cfg(desktop)]
use tauri::{AppHandle, Emitter};

const MIN_VALID_MODEL_BYTES: u64 = 10 * 1024 * 1024;

/// Every GGML model in the catalog comes from one family; bundles have theirs.
const WHISPER_FAMILY: &str = "Whisper";

/// Languages of multilingual Whisper, ISO 639-1 (with a couple of exceptions
/// such as `yue`, as the model itself names them).
///
/// The list is spelled out in full rather than folded into "multilingual": the
/// user does not ask "are there many languages" but "is mine there", and only
/// an enumeration can answer that.
pub(crate) const WHISPER_LANGUAGES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su", "yue",
];

/// The languages Nemotron 3.5 transcribes out of the box: its own
/// "transcription-ready" and "broad-coverage" tiers, folded from locales to
/// languages (the model separates `en-US` from `en-GB`, the catalog does not).
///
/// The third tier, "adaptation-ready" (el, lt, lv, mt, sl, he, th, nn), is
/// deliberately absent: those are in the token table but the model card says
/// they need fine-tuning before they transcribe, and a language that decodes
/// into nonsense is exactly what this list exists to keep out.
#[cfg(sotto_sherpa)]
const NEMOTRON_LANGUAGES: &[&str] = &[
    "ar", "bg", "cs", "da", "de", "en", "es", "et", "fi", "fr", "hi", "hr", "hu", "it", "ja", "ko",
    "nl", "no", "pl", "pt", "ro", "ru", "sk", "sv", "tr", "uk", "vi", "zh",
];

#[cfg(sotto_sherpa)]
const PARAKEET_V3_LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];

#[cfg(sotto_sherpa)]
const GIGAAM_MULTILINGUAL_V2_LANGUAGES: &[&str] = &[
    "ru", "en", "kk", "ky", "uz", "be", "fr", "es", "ba", "ka", "hy", "ro", "tk", "az", "tg", "de",
    "it", "nl", "pl", "pt", "tt",
];

#[cfg(sotto_sherpa)]
const QWEN3_LANGUAGES: &[&str] = &[
    "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
    "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "hu", "mk", "ro",
];

/// Authoritative manifest entry for one GGML model. The Rust
/// downloader treats this struct as the only source of truth
/// for `url`, `expected_bytes`, and `sha256`. The public `id` is
/// the value used by config / UI; `file_name` is the upstream
/// `ggml-*.bin` filename on the Hugging Face mirror.
///
/// `Copy` so it can live in a `&'static [ModelManifestEntry]`
/// alongside its lifetime-free string fields.
#[derive(Debug, Clone, Copy)]
pub struct ModelManifestEntry {
    pub public_id: &'static str,
    pub file_name: &'static str,
    pub download_url: &'static str,
    pub expected_bytes: u64,
    pub sha256: &'static str,
    pub recommended: bool,
}

/// A closed, multi-file model bundle. Unlike user supplied Whisper `.bin`
/// files, Sherpa/ONNX models are never auto-discovered: the C API can abort
/// the process when given an incompatible graph, so every artifact is pinned
/// to an exact URL, size and SHA-256.
/// What a bundle file *is*, so the loader can find it without knowing the
/// upstream naming of any particular model. A CTC bundle has `Model` +
/// `Tokens`; a transducer has `Encoder` + `Decoder` + `Joiner` + `Tokens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArtifactRole {
    Model,
    Vad,
    LanguageId,
    Encoder,
    Decoder,
    Joiner,
    /// Moonshine splits the decoder into two graphs and moves feature
    /// extraction into a separate preprocessor.
    Preprocessor,
    CachedDecoder,
    UncachedDecoder,
    Tokens,
    ConvFrontend,
    TokenizerVocab,
    TokenizerMerges,
    TokenizerConfig,
}

#[derive(Debug, Clone, Copy)]
pub struct BundleArtifactManifestEntry {
    pub role: ArtifactRole,
    pub file_name: &'static str,
    pub download_url: &'static str,
    pub expected_bytes: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct BundleModelManifestEntry {
    pub public_id: &'static str,
    pub directory_name: &'static str,
    pub artifacts: &'static [BundleArtifactManifestEntry],
    pub engine: ModelEngine,
    /// The family under whose heading the model stands in the catalog. It is a
    /// proper name and arrives from the backend ready-made: a new family must
    /// not require a frontend change to get a heading.
    pub family: &'static str,
    /// The languages the model supports, if its list is closed. A model asked
    /// about a foreign language does not fail — it silently produces garbage, so
    /// the pair is rejected up front. `None` — the model is multilingual and
    /// imposes no restrictions.
    pub languages: Option<&'static [&'static str]>,
    pub label: &'static str,
    pub size: &'static str,
    pub ram_mib: u64,
    pub recommended: bool,
}

/// The punctuating export of GigaAM v3, not the bare one: upstream publishes
/// the same graph twice, and the difference is the token table — 256 tokens
/// with `.`, `,`, `!`, `?` and capital letters instead of 61 lowercase ones.
/// For dictation that is the whole point, and the plain export has nothing to
/// offer over it, so only this one is in the catalog.
#[cfg(sotto_sherpa)]
const GIGAAM_V3_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-ctc-punct-giga-am-v3-russian-2025-12-16/resolve/4fb5407ff028a69fec516cdf4c10fac9ddea7c16/model.int8.onnx",
        expected_bytes: 224_893_661,
        sha256: "d5fea8df94263c285e54b21e5774b707c707192d3bdbeffd7b1eb07fb6743b35",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-ctc-punct-giga-am-v3-russian-2025-12-16/resolve/4fb5407ff028a69fec516cdf4c10fac9ddea7c16/tokens.txt",
        expected_bytes: 2_007,
        sha256: "142de7570b3de5b3035ce111a89c228e80e6085273731d944093ddf24fa539cd",
    },
];

#[cfg(sotto_sherpa)]
const GIGAAM_V4_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: "https://huggingface.co/ai-babai/gigaam-v4-onnx/resolve/d39e2a200f596315acef7003d246b65a73e9a327/ctc-e2e/model.int8.onnx",
        expected_bytes: 242_080_937,
        sha256: "0f61ec8ca69517cb68e24531c5000053b80ab84cf7071cc294571edfae493462",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: "https://huggingface.co/ai-babai/gigaam-v4-onnx/resolve/d39e2a200f596315acef7003d246b65a73e9a327/ctc-e2e/tokens.txt",
        expected_bytes: 843,
        sha256: "c6a37fab667d53c37e66835c90083808daa116c3993c5e93ce518b5a3896de6e",
    },
];

#[cfg(sotto_sherpa)]
const GIGAAM_MULTILINGUAL_V2_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "multilingual_v2_rnnt_encoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/ai-babai/gigaam-multilingual-v2-onnx/resolve/4e0da82538e6fc1fd8f27fe012451f83cc034974/",
            "multilingual_v2_rnnt_encoder.int8.onnx"
        ),
        expected_bytes: 787_823_851,
        sha256: "0c460231ed0d57e2f6251601d5459dd05cf55ab6a50b55ae2de9333f5bf58d3d",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "multilingual_v2_rnnt_advance.onnx",
        download_url: concat!(
            "https://huggingface.co/ai-babai/gigaam-multilingual-v2-onnx/resolve/4e0da82538e6fc1fd8f27fe012451f83cc034974/",
            "multilingual_v2_rnnt_advance.onnx"
        ),
        expected_bytes: 23_009_508,
        sha256: "7cba5f1245f9c14d2b9ec70c33d49b83babd864bb6753e8b6031dd4d7f1e80cc",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "multilingual_v2_rnnt_e2e_tokenizer.model",
        download_url: concat!(
            "https://huggingface.co/ai-babai/gigaam-multilingual-v2-onnx/resolve/4e0da82538e6fc1fd8f27fe012451f83cc034974/",
            "multilingual_v2_rnnt_e2e_tokenizer.model"
        ),
        expected_bytes: 54_214,
        sha256: "3b049685e51a893350452f31613b47f4bd7640857f53facdf32266de82df3c0a",
    },
];

/// Omnilingual ASR (Meta), the 300M CTC export: one graph plus its token
/// table, like GigaAM, but with its own config field in sherpa-onnx.
#[cfg(sotto_sherpa)]
const OMNILINGUAL_300M_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-int8-2025-11-12/resolve/6abf1ece20cd2308bdb7d13cd78ec1c44fa4c094",
            "/model.int8.onnx"
        ),
        expected_bytes: 365_352_120,
        sha256: "e7c4e54ee4c4c47829cc6667d5d00ed8ea7bef1dcfeef0fce766f77752a2726c",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-omnilingual-asr-1600-languages-300M-ctc-int8-2025-11-12/resolve/6abf1ece20cd2308bdb7d13cd78ec1c44fa4c094",
            "/tokens.txt"
        ),
        expected_bytes: 86_423,
        sha256: "a7a044c52cb29cbe8b0dc1953e92cefd4ca16b0ed968177b6beab21f9a7d0b31",
    },
];

/// Nemotron 3.5 ASR (NVIDIA), the multilingual streaming transducer.
///
/// The catalog pins the 560 ms cache-aware streaming export.
#[cfg(sotto_sherpa)]
const NEMOTRON_STREAMING_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3",
            "/encoder.int8.onnx"
        ),
        expected_bytes: 657_601_403,
        sha256: "012e9321373af99021415e0b0eb3ec827b4be3153be6f30d9b448fe65e896e68",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3",
            "/decoder.int8.onnx"
        ),
        expected_bytes: 14_978_075,
        sha256: "19f9c98fc6d0a2c33a65a43b36fdb2e914c26c0aa9764be3aebc502a1e982fb0",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3",
            "/joiner.int8.onnx"
        ),
        expected_bytes: 9_504_438,
        sha256: "4101c7c679a0bc30483794b27a059e34e79232aa2068d78d51231a22c8b0d7ce",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!(
            "https://huggingface.co/csukuangfj2/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11/resolve/ab43d895f5985b1bbab8b6eac8607fcdc05343f3",
            "/tokens.txt"
        ),
        expected_bytes: 131_440,
        sha256: "729cc103155bafa785f9cd45746cd41cabe97eab7182fc04d594129587958f8a",
    },
];

#[cfg(sotto_sherpa)]
const PARAKEET_TDT_V3_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78",
            "/encoder.int8.onnx"
        ),
        expected_bytes: 652_184_281,
        sha256: "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78",
            "/decoder.int8.onnx"
        ),
        expected_bytes: 11_845_275,
        sha256: "179e50c43d1a9de79c8a24149a2f9bac6eb5981823f2a2ed88d655b24248db4e",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78",
            "/joiner.int8.onnx"
        ),
        expected_bytes: 6_355_277,
        sha256: "3164c13fc2821009440d20fcb5fdc78bff28b4db2f8d0f0b329101719c0948b3",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8/resolve/2bda32ec70b097a55adaa07d9a7173915b43cc78",
            "/tokens.txt"
        ),
        expected_bytes: 93_939,
        sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    },
];

#[cfg(sotto_sherpa)]
const PARAKEET_TDT_V2_EN_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/1ab9323565ddb038682214b292f588070a538ce2",
            "/encoder.int8.onnx"
        ),
        expected_bytes: 652_184_296,
        sha256: "a32b12d17bbbc309d0686fbbcc2987b5e9b8333a7da83fa6b089f0a2acd651ab",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/1ab9323565ddb038682214b292f588070a538ce2",
            "/decoder.int8.onnx"
        ),
        expected_bytes: 7_257_753,
        sha256: "b6bb64963457237b900e496ee9994b59294526439fbcc1fecf705b31a15c6b4e",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/1ab9323565ddb038682214b292f588070a538ce2",
            "/joiner.int8.onnx"
        ),
        expected_bytes: 1_739_080,
        sha256: "7946164367946e7f9f29a122407c3252b680dbae9a51343eb2488d057c3c43d2",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!(
            "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/1ab9323565ddb038682214b292f588070a538ce2",
            "/tokens.txt"
        ),
        expected_bytes: 9_384,
        sha256: "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d",
    },
];

#[cfg(sotto_sherpa)]
const CANARY_180M_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-nemo-canary-180m-flash-en-es-de-fr-int8/resolve/9077164e0d3dd1d5353743e89ceaa1d3a770838c", "/encoder.int8.onnx"),
        expected_bytes: 132_678_643,
        sha256: "7a75b4e2a5857a6dcc0819503bbe3fad66943db4a3ccf21d3f27c633667d303f",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-nemo-canary-180m-flash-en-es-de-fr-int8/resolve/9077164e0d3dd1d5353743e89ceaa1d3a770838c", "/decoder.int8.onnx"),
        expected_bytes: 74_437_848,
        sha256: "e41a2ab9c0c2fe81a1e8ade5a45fb02a74bc4db7d1f91b89a54a25e2cf79cba2",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-nemo-canary-180m-flash-en-es-de-fr-int8/resolve/9077164e0d3dd1d5353743e89ceaa1d3a770838c", "/tokens.txt"),
        expected_bytes: 53_555,
        sha256: "2dae6fc7815f9640645e0c765522b278ee0cef49b482d91f6913e334628d3e77",
    },
];

#[cfg(sotto_sherpa)]
const SENSE_VOICE_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07", "/model.int8.onnx"),
        expected_bytes: 239_233_841,
        sha256: "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07", "/tokens.txt"),
        expected_bytes: 315_894,
        sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
    },
];

#[cfg(sotto_sherpa)]
const MOONSHINE_BASE_EN_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Preprocessor,
        file_name: "preprocess.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/052b0798ad1bf046a140fdd4efcd9426530fa3f5", "/preprocess.onnx"),
        expected_bytes: 14_077_290,
        sha256: "ffa630d395c5ccf76f5d4954be5b882df76aaf6491519ec01fd82ea7a3819fb2",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encode.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/052b0798ad1bf046a140fdd4efcd9426530fa3f5", "/encode.int8.onnx"),
        expected_bytes: 50_311_494,
        sha256: "7e38770f776f2e5583a53b052936005df2ba5c833d7e09c2a5fd796b94bf73e2",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::UncachedDecoder,
        file_name: "uncached_decode.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/052b0798ad1bf046a140fdd4efcd9426530fa3f5", "/uncached_decode.int8.onnx"),
        expected_bytes: 122_120_451,
        sha256: "c01f4b35093bcac20d352d23a75a539e772964579f9d024a90e5e6f09cae9987",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::CachedDecoder,
        file_name: "cached_decode.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/052b0798ad1bf046a140fdd4efcd9426530fa3f5", "/cached_decode.int8.onnx"),
        expected_bytes: 99_983_837,
        sha256: "2db74e51cedf64a8b1be3c8192e0bb5e4923af0e90bd9e87f8e8771873f8ea03",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/052b0798ad1bf046a140fdd4efcd9426530fa3f5", "/tokens.txt"),
        expected_bytes: 436_688,
        sha256: "1165c2aeb9f72f457a83be2d459a09054f27490acd9b41bd43794dfd25e296ea",
    },
];

#[cfg(sotto_sherpa)]
const ZIPFORMER_RU_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-zipformer-ru-int8-2025-04-20/resolve/641de8d322c05b9087ad2927ccda4bda3cccc159", "/encoder.int8.onnx"),
        expected_bytes: 70_876_638,
        sha256: "eb6c12fbad810d5bc3e427802e604604c69b5943a91feebc43424dd09d9ec407",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-zipformer-ru-int8-2025-04-20/resolve/641de8d322c05b9087ad2927ccda4bda3cccc159", "/decoder.onnx"),
        expected_bytes: 2_093_080,
        sha256: "dcbe1ffa0211e77ca6d3a80164df13fbda3ec00e47d12b9f449f89572df12136",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-zipformer-ru-int8-2025-04-20/resolve/641de8d322c05b9087ad2927ccda4bda3cccc159", "/joiner.int8.onnx"),
        expected_bytes: 259_417,
        sha256: "93f2e1d12b78d53e7802f1606488c14bb3d764b15fadf5ef6c022f6ba1fa40f7",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-zipformer-ru-int8-2025-04-20/resolve/641de8d322c05b9087ad2927ccda4bda3cccc159", "/tokens.txt"),
        expected_bytes: 6_388,
        sha256: "93bbbc0bae6b78c0bbb743d4aa9fded3bb5ff3aac5f0200e3a769a5a05e0fdf6",
    },
];

#[cfg(sotto_sherpa)]
const ZIPFORMER_RU_STREAMING_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16/resolve/31fa603e4f31279c6e1f7600fed13dc4312663ab", "/encoder.int8.onnx"),
        expected_bytes: 26_214_060,
        sha256: "e0db705e94ec35d803b1df4f40cda23d064e1142977c80ab288430b109777a9d",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16/resolve/31fa603e4f31279c6e1f7600fed13dc4312663ab", "/decoder.onnx"),
        expected_bytes: 2_093_080,
        sha256: "89b3088a9e20e1ef7f2e85ce1a3478afe6a9c4ac57369cabcc4beb8e95328ea0",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16/resolve/31fa603e4f31279c6e1f7600fed13dc4312663ab", "/joiner.int8.onnx"),
        expected_bytes: 259_417,
        sha256: "b55784b071ab7512eab4c7c44e4f5478284ef33c83562cc6a249b972515a31e5",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj/sherpa-onnx-streaming-zipformer-small-ru-vosk-int8-2025-08-16/resolve/31fa603e4f31279c6e1f7600fed13dc4312663ab", "/tokens.txt"),
        expected_bytes: 6_388,
        sha256: "93bbbc0bae6b78c0bbb743d4aa9fded3bb5ff3aac5f0200e3a769a5a05e0fdf6",
    },
];

#[cfg(sotto_sherpa)]
const PARAKEET_STREAMING_EN_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj2/sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-streaming-1120ms/resolve/615bf8c5ad39692dc96cf1105afde73ec3eb2a59", "/encoder.int8.onnx"),
        expected_bytes: 654_046_391,
        sha256: "1c03f1192de41771384af22972ca10203613ba56197a024f275b86727cd35911",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj2/sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-streaming-1120ms/resolve/615bf8c5ad39692dc96cf1105afde73ec3eb2a59", "/decoder.int8.onnx"),
        expected_bytes: 7_257_777,
        sha256: "34fea72425d2506600772ba191a6d3f99c0710abdb68d9a3dc89fa8cb2aa473a",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: concat!("https://huggingface.co/csukuangfj2/sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-streaming-1120ms/resolve/615bf8c5ad39692dc96cf1105afde73ec3eb2a59", "/joiner.int8.onnx"),
        expected_bytes: 1_735_860,
        sha256: "869f43f7d24595c55581ad3bf249a935fb8a71389fbdaa7504b9f46f93140f8a",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: concat!("https://huggingface.co/csukuangfj2/sherpa-onnx-nemo-parakeet-unified-en-0.6b-int8-streaming-1120ms/resolve/615bf8c5ad39692dc96cf1105afde73ec3eb2a59", "/tokens.txt"),
        expected_bytes: 8_952,
        sha256: "dc0b4584ab2e4ddbf888425c076c61b736e7356a015250db7d307e6f1a8188ff",
    },
];

#[cfg(sotto_sherpa)]
const PARAKEET_ULTRA_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: "https://huggingface.co/mldecode/parakeet-ultra-onnx-int8/resolve/3282a6e32885b431c1543d58c7710e6e3412eac0/decoder.int8.onnx",
        expected_bytes: 12_257_685,
        sha256: "0ba8ace2de04bb2d9a6b20ed2d67138c23df4a385f268438df0ff200502de77a",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: "https://huggingface.co/mldecode/parakeet-ultra-onnx-int8/resolve/3282a6e32885b431c1543d58c7710e6e3412eac0/encoder.int8.onnx",
        expected_bytes: 611_879_344,
        sha256: "181382735a719c75076d13658dc4418de4b566aef39935ca0f8f55da16928f4e",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Joiner,
        file_name: "joiner.int8.onnx",
        download_url: "https://huggingface.co/mldecode/parakeet-ultra-onnx-int8/resolve/3282a6e32885b431c1543d58c7710e6e3412eac0/joiner.int8.onnx",
        expected_bytes: 5_281_747,
        sha256: "20ae4350c2484ba607d94f08ef25ae3ead762d8aaf70753758ffcc504e255ebb",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: "https://huggingface.co/mldecode/parakeet-ultra-onnx-int8/resolve/3282a6e32885b431c1543d58c7710e6e3412eac0/tokens.txt",
        expected_bytes: 93_939,
        sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    },
];

#[cfg(sotto_sherpa)]
const GIGAAM_MULTILINGUAL_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: "https://huggingface.co/fussraider/GigaAM-Multilingual-sherpa-onnx-ctc/resolve/9f5a77e8975211abe8511693accd3a63ee1e9f43/model.int8.onnx",
        expected_bytes: 224_762_524,
        sha256: "2d94f93ffd4ef58e7899c9de885c25bbbc8c9f1073618868d118a674450ba5f7",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: "https://huggingface.co/fussraider/GigaAM-Multilingual-sherpa-onnx-ctc/resolve/9f5a77e8975211abe8511693accd3a63ee1e9f43/tokens.txt",
        expected_bytes: 391,
        sha256: "9b5df7987cb4ca52c1a468649ce897fab1cd182067416e29fef49dfaa7a856c2",
    },
];

#[cfg(sotto_sherpa)]
const GIGAAM_MULTILINGUAL_LARGE_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Model,
        file_name: "model.int8.onnx",
        download_url: "https://huggingface.co/fussraider/GigaAM-Multilingual-sherpa-onnx-ctc/resolve/9f5a77e8975211abe8511693accd3a63ee1e9f43/large/model.int8.onnx",
        expected_bytes: 591_645_642,
        sha256: "6b6f195026b0f90721cd4593c664becf009a71131550b664eec71446ec351c81",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Tokens,
        file_name: "tokens.txt",
        download_url: "https://huggingface.co/fussraider/GigaAM-Multilingual-sherpa-onnx-ctc/resolve/9f5a77e8975211abe8511693accd3a63ee1e9f43/large/tokens.txt",
        expected_bytes: 391,
        sha256: "9b5df7987cb4ca52c1a468649ce897fab1cd182067416e29fef49dfaa7a856c2",
    },
];

#[cfg(sotto_sherpa)]
const QWEN3_ASR_0_6B_ARTIFACTS: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::ConvFrontend,
        file_name: "conv_frontend.onnx",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/conv_frontend.onnx",
        expected_bytes: 44_148_281,
        sha256: "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Decoder,
        file_name: "decoder.int8.onnx",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/decoder.int8.onnx",
        expected_bytes: 755_914_231,
        sha256: "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::Encoder,
        file_name: "encoder.int8.onnx",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/encoder.int8.onnx",
        expected_bytes: 182_491_662,
        sha256: "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::TokenizerMerges,
        file_name: "merges.txt",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/merges.txt",
        expected_bytes: 1_671_853,
        sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::TokenizerConfig,
        file_name: "tokenizer_config.json",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/tokenizer_config.json",
        expected_bytes: 12_487,
        sha256: "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::TokenizerVocab,
        file_name: "vocab.json",
        download_url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/68818b2313fe77bd06f6a7c5068ff3ef59d02b8a/tokenizer/vocab.json",
        expected_bytes: 2_776_833,
        sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
    },
];

pub const TINYASR_SHARED_DIR: &str = "tinyasr-shared";

#[cfg(desktop)]
pub(crate) fn tinyasr_shared_file(name: &str) -> bool {
    TINYASR_SHARED.iter().any(|a| a.file_name == name)
}

#[cfg(desktop)]
impl BundleModelManifestEntry {
    fn artifact_path(&self, root: &Path, name: &str) -> PathBuf {
        let package = root.join(self.directory_name).join(name);
        if self.engine == ModelEngine::TinyAsr && tinyasr_shared_file(name) {
            let shared = root.join(TINYASR_SHARED_DIR).join(name);
            // Read the original standalone EN/RU/UK bundle without moving user files.
            if shared.exists() || !package.exists() {
                return shared;
            }
        }
        package
    }

    fn artifact_ready(&self, root: &Path, artifact: &BundleArtifactManifestEntry) -> bool {
        self.artifact_path(root, artifact.file_name)
            .symlink_metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() == artifact.expected_bytes)
    }

    pub(crate) fn download_bytes(&self, root: Option<&Path>, shared_bytes: u64) -> u64 {
        let total = self.artifacts.iter().map(|a| a.expected_bytes).sum::<u64>();
        if self.engine != ModelEngine::TinyAsr {
            return total;
        }
        let missing_shared =
            TINYASR_SHARED.iter().map(|a| a.expected_bytes).sum::<u64>() - shared_bytes;
        // A standalone pack can be ready even with an empty shared cache.
        if missing_shared > 0
            && root.is_some_and(|root| {
                self.artifacts
                    .iter()
                    .filter(|a| a.role == ArtifactRole::Model)
                    .all(|a| self.artifact_ready(root, a))
                    && TINYASR_SHARED.iter().any(|a| !self.artifact_ready(root, a))
            })
        {
            return missing_shared;
        }
        total - shared_bytes
    }
}

#[cfg(desktop)]
pub(crate) fn tinyasr_cached_bytes(root: &Path) -> u64 {
    let shared = root.join(TINYASR_SHARED_DIR);
    TINYASR_SHARED
        .iter()
        .filter(|a| {
            shared
                .join(a.file_name)
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file() && meta.len() == a.expected_bytes)
        })
        .map(|a| a.expected_bytes)
        .sum()
}

pub const TINYASR_SHARED: &[BundleArtifactManifestEntry] = &[
    BundleArtifactManifestEntry {
        role: ArtifactRole::Vad,
        file_name: "silero_vad.onnx.gz",
        download_url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/7a22af6ecb5b28aab96afb92be6b528b079a4d7d/models/silero_vad.onnx.gz",
        expected_bytes: 1_936_861,
        sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    },
    BundleArtifactManifestEntry {
        role: ArtifactRole::LanguageId,
        file_name: "tinylid.bin.gz",
        download_url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/7a22af6ecb5b28aab96afb92be6b528b079a4d7d/models/tinylid.bin.gz",
        expected_bytes: 3_877_996,
        sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
    },
];

#[cfg(sotto_sherpa)]
macro_rules! tinyasr_pack {
    ($pack:literal, $label:literal, $languages:expr, $size:literal, $bytes:literal, $digest:literal) => {
        BundleModelManifestEntry {
            public_id: concat!("tinyasr-", $pack),
            directory_name: concat!("tinyasr-", $pack),
            artifacts: &[
                BundleArtifactManifestEntry {
                    role: ArtifactRole::Model,
                    file_name: concat!($pack, ".tzf.gz"),
                    download_url: concat!("https://huggingface.co/TelegramMessenger/TinyASR/resolve/7a22af6ecb5b28aab96afb92be6b528b079a4d7d/models/", $pack, ".tzf.gz"),
                    expected_bytes: $bytes,
                    sha256: $digest,
                },
                TINYASR_SHARED[0],
                TINYASR_SHARED[1],
            ],
            engine: ModelEngine::TinyAsr,
            family: "TinyASR",
            languages: Some(&$languages),
            label: concat!("TinyASR ", $label),
            size: $size,
            ram_mib: 192,
            recommended: false,
        }
    };
}

#[cfg(sotto_sherpa)]
pub const BUNDLE_MODEL_MANIFEST: &[BundleModelManifestEntry] = &[
    tinyasr_pack!(
        "en-ru-uk",
        "EN / RU / UK",
        ["en", "ru", "uk"],
        "39 MB",
        33_400_935,
        "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53"
    ),
    tinyasr_pack!(
        "am",
        "AM",
        ["am"],
        "43 MB",
        36_730_123,
        "51a75b6df8bdc1b1d220015c5a9849499dfe63b8e1c59b7e9d4fa5777f6bb827"
    ),
    tinyasr_pack!(
        "ar",
        "AR",
        [
            "ar", "ar-EG", "apc", "afb", "ar-IQ", "ar-MA", "ar-DZ", "ar-TN", "ar-LY", "ar-SD",
            "ar-YE", "ar-MR"
        ],
        "37 MB",
        31_288_180,
        "ab77dcb6a17fd2b4b0d0ecf1534f6b1147ab28dbabcd6e5a4c4340bdd5eeb4e3"
    ),
    tinyasr_pack!(
        "be",
        "BE",
        ["be"],
        "43 MB",
        36_771_925,
        "550c75a2e67f7d9a8f9a294a30d174ea3d4e6823035ce7905581f034c406f744"
    ),
    tinyasr_pack!(
        "bg-sr-hr-bs-sl-mk",
        "BG / SR / HR / BS / SL / MK",
        ["bg", "sr", "sr-Latn", "hr", "bs", "sl", "mk"],
        "43 MB",
        36_792_910,
        "5a0818f88129b4ca15a6e5684901329a056661d9b8b8025d69ac8bb242d9d189"
    ),
    tinyasr_pack!(
        "bn",
        "BN",
        ["bn"],
        "42 MB",
        35_834_382,
        "acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791"
    ),
    tinyasr_pack!(
        "el",
        "EL",
        ["el"],
        "42 MB",
        35_845_004,
        "d3f8672c1908d2bcc34c92ee33b32ea89deea0c0e94559b923d5b4a7f3cc2361"
    ),
    tinyasr_pack!(
        "en-es-it-pt",
        "EN / ES / IT / PT",
        ["en", "es", "it", "pt"],
        "38 MB",
        32_201_841,
        "7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20"
    ),
    tinyasr_pack!(
        "en-fa",
        "EN / FA",
        ["en", "fa"],
        "36 MB",
        30_111_631,
        "026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411"
    ),
    tinyasr_pack!(
        "en-km",
        "EN / KM",
        ["en", "km"],
        "36 MB",
        30_127_841,
        "3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590"
    ),
    tinyasr_pack!(
        "fa",
        "FA",
        ["fa"],
        "42 MB",
        35_815_690,
        "88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f"
    ),
    tinyasr_pack!(
        "fr-de",
        "FR / DE",
        ["fr", "de"],
        "38 MB",
        32_274_593,
        "bad824503ae2250abab9004e36e863746e540209e01200a2294314e185a6b226"
    ),
    tinyasr_pack!(
        "gu-bn-pa-si-or-as",
        "GU / BN / PA / SI / OR / AS",
        ["gu", "bn", "pa", "si", "or", "as"],
        "44 MB",
        38_290_793,
        "5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d"
    ),
    tinyasr_pack!(
        "he",
        "HE",
        ["he"],
        "44 MB",
        37_799_563,
        "dcda824d137c690816796803af6dfccaab82beb3a1d9387e446803b12aa2d365"
    ),
    tinyasr_pack!(
        "hi-mr-ur",
        "HI / MR / UR",
        ["hi", "hi-Deva", "mr", "mr-Deva", "ur"],
        "38 MB",
        31_845_582,
        "e3e961db0dfb0fc7508b70015280a1e7aae97d5a458840ca08b7d475e59a94ed"
    ),
    tinyasr_pack!(
        "hu-fi-et",
        "HU / FI / ET",
        ["hu", "fi", "et"],
        "44 MB",
        37_774_766,
        "1a9748a89206e1dd0d34111d36e9c26e6ce81118da9258287601adcaaebca353"
    ),
    tinyasr_pack!(
        "id-ms",
        "ID / MS",
        ["id", "ms"],
        "37 MB",
        31_307_736,
        "5f4dc3a9a59b4ffbac3dfcef3cbd487c1859cb3967f38c1400e7a85230ae7eac"
    ),
    tinyasr_pack!(
        "ja",
        "JA",
        ["ja", "ja-Hira", "ja-Kana"],
        "45 MB",
        38_764_152,
        "a45ae9ceefd835f445129186d305162ee40a2c7603b2c8bd762e4a51cbb303d7"
    ),
    tinyasr_pack!(
        "ka-hy",
        "KA / HY",
        ["ka", "hy"],
        "43 MB",
        36_813_389,
        "28977ea8f4dae34968e1bc8f717dc8c34773fdbad97e5991c4fa369e22e5d73b"
    ),
    tinyasr_pack!(
        "kk-ky",
        "KK / KY",
        ["kk", "ky"],
        "44 MB",
        37_766_858,
        "9af0bc3bb49824d7c5e02a9f81118b19d5d8984af75479a8ab18e8e0ccc7bd12"
    ),
    tinyasr_pack!(
        "ko",
        "KO",
        ["ko"],
        "44 MB",
        37_771_646,
        "90628502ceb88b0d06f7d47a0d01f2a2c5be7ff5df940050c8a58837396a24f0"
    ),
    tinyasr_pack!(
        "ku",
        "KU",
        ["kmr", "ckb"],
        "43 MB",
        36_787_158,
        "142e1985f19571e75761fecd7d40d27d67f6c21090e4245cdebbb28205b08ae8"
    ),
    tinyasr_pack!(
        "lt-lv",
        "LT / LV",
        ["lt", "lv"],
        "43 MB",
        36_807_639,
        "908d833e27a77289c20ff114b9567e45836d33eb7b79af037df649906b7d6991"
    ),
    tinyasr_pack!(
        "mn",
        "MN",
        ["mn"],
        "43 MB",
        36_715_471,
        "4ad0c074a4996f2e7de27a96504b5967fb53dc218b1c701c7c7b34d87f50f295"
    ),
    tinyasr_pack!(
        "my",
        "MY",
        ["my"],
        "42 MB",
        35_838_550,
        "d0deec7b8c745e5f66424c3b98e745d300b0c5f881372a040216dfcbdffda7ce"
    ),
    tinyasr_pack!(
        "nl-sv-no-da-is-af",
        "NL / SV / NO / DA / IS / AF",
        ["nl", "sv", "no", "nn", "da", "is", "af"],
        "44 MB",
        38_278_216,
        "f3953e13b986071c11fc333ae6d9ca973fc0a67e9364fb5203e4ac7082e8d234"
    ),
    tinyasr_pack!(
        "pl-cs-sk",
        "PL / CS / SK",
        ["pl", "cs", "sk"],
        "38 MB",
        31_813_763,
        "66ecf9a7b787e9dc77e8b1eb56357e38f309101ea8c531825b34961f8da891fd"
    ),
    tinyasr_pack!(
        "ro-sq",
        "RO / SQ",
        ["ro", "sq"],
        "43 MB",
        36_809_390,
        "3ded1e7a2330cf38ebabbf1521d90f91ab6f3c32fbf01be009910fc190546d91"
    ),
    tinyasr_pack!(
        "ta-te-kn-ml",
        "TA / TE / KN / ML",
        ["ta", "te", "kn", "ml"],
        "45 MB",
        38_749_394,
        "650a602c38c3472f0edc7aed79419fa059dc1b8887dc2e49e2333503add04853"
    ),
    tinyasr_pack!(
        "tg",
        "TG",
        ["tg"],
        "43 MB",
        36_742_394,
        "362f72d70df36b7c7dfeb78b440165d2c3035468dcb39eed0997aa371ebe2f69"
    ),
    tinyasr_pack!(
        "th-lo",
        "TH / LO",
        ["th", "lo"],
        "43 MB",
        36_804_870,
        "0293cfe94a3a344c308365e348570427d6436f7bcc737da961d69eedc4c2b7d8"
    ),
    tinyasr_pack!(
        "tk",
        "TK",
        ["tk"],
        "43 MB",
        36_778_359,
        "17c8a03f92f6a80f3d20536fea81b685b8fe801f7b2226c767cf0f27fb27c967"
    ),
    tinyasr_pack!(
        "tr-az",
        "TR / AZ",
        ["tr", "az"],
        "37 MB",
        31_313_496,
        "8c24de3262e4615cb0734a32be7ebf9e48eaddf60d9a9bfd4f95d16bb0691a78"
    ),
    tinyasr_pack!(
        "tt-ba",
        "TT / BA",
        ["tt", "ba"],
        "44 MB",
        37_754_681,
        "3417ec872ce7cd9fff0935534a01d788d05b66d5c3e1b6c84f2b46d020442052"
    ),
    tinyasr_pack!(
        "uz",
        "UZ",
        ["uz", "uz-Latn", "uz-Cyrl", "en"],
        "40 MB",
        34_192_838,
        "28593eb4d94907077162a508c3953913e25ee1ae7e1c49888812e86e4a955546"
    ),
    tinyasr_pack!(
        "vi",
        "VI",
        ["vi"],
        "43 MB",
        36_794_068,
        "57435cb0ccc03aabd571b15fe550dcb5474f7abc75d4e7f541aaa7d5cf6d25fe"
    ),
    tinyasr_pack!(
        "yue",
        "YUE",
        ["yue"],
        "46 MB",
        39_728_127,
        "8e7cce5aed5c546930259bb7f0eb5073b72194c2a403775b5b30e00c32fec29e"
    ),
    tinyasr_pack!(
        "zh",
        "ZH",
        ["zh", "zh-Hant"],
        "43 MB",
        37_248_428,
        "533cd1ccf30fc6f4e0308dfa81f80f0323bacc51a927c1850a24e7a8e176bb59"
    ),
    BundleModelManifestEntry {
        public_id: "parakeet-ultra",
        directory_name: "parakeet-ultra",
        artifacts: PARAKEET_ULTRA_ARTIFACTS,
        engine: ModelEngine::SherpaNemoTransducer,
        family: "Parakeet",
        languages: Some(PARAKEET_V3_LANGUAGES),
        label: "Parakeet Ultra",
        size: "600 MB",
        ram_mib: 1536,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "gigaam-multilingual",
        directory_name: "gigaam-multilingual",
        artifacts: GIGAAM_MULTILINGUAL_ARTIFACTS,
        engine: ModelEngine::SherpaNemoCtc,
        family: "GigaAM",
        languages: Some(&["ru", "en", "kk", "ky", "uz"]),
        label: "GigaAM Multilingual",
        size: "214 MB",
        ram_mib: 768,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "gigaam-multilingual-large",
        directory_name: "gigaam-multilingual-large",
        artifacts: GIGAAM_MULTILINGUAL_LARGE_ARTIFACTS,
        engine: ModelEngine::SherpaNemoCtc,
        family: "GigaAM",
        languages: Some(&["ru", "en", "kk", "ky", "uz"]),
        label: "GigaAM Multilingual Large",
        size: "564 MB",
        ram_mib: 1536,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "gigaam-multilingual-v2",
        directory_name: "gigaam-multilingual-v2",
        artifacts: GIGAAM_MULTILINGUAL_V2_ARTIFACTS,
        engine: ModelEngine::SherpaGigaamRnnt,
        family: "GigaAM",
        languages: Some(GIGAAM_MULTILINGUAL_V2_LANGUAGES),
        label: "GigaAM Multilingual v2",
        size: "773 MB",
        ram_mib: 2048,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "qwen3-asr-0.6b",
        directory_name: "qwen3-asr-0.6b",
        artifacts: QWEN3_ASR_0_6B_ARTIFACTS,
        engine: ModelEngine::SherpaQwen3Asr,
        family: "Qwen3",
        languages: Some(QWEN3_LANGUAGES),
        label: "Qwen3 ASR 0.6B",
        size: "941 MB",
        ram_mib: 4096,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "gigaam-v4",
        directory_name: "gigaam-v4",
        artifacts: GIGAAM_V4_ARTIFACTS,
        engine: ModelEngine::SherpaNemoCtc,
        family: "GigaAM",
        languages: Some(&["ru", "en"]),
        label: "GigaAM v4",
        size: "231 MB",
        ram_mib: 768,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "gigaam-v3",
        directory_name: "gigaam-v3",
        artifacts: GIGAAM_V3_ARTIFACTS,
        engine: ModelEngine::SherpaNemoCtc,
        family: "GigaAM",
        languages: Some(&["ru"]),
        label: "GigaAM v3",
        size: "214 MB",
        ram_mib: 512,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "omnilingual-300m",
        directory_name: "omnilingual-300m",
        artifacts: OMNILINGUAL_300M_ARTIFACTS,
        engine: ModelEngine::SherpaOmnilingualCtc,
        family: "Omnilingual",
        // 1600+ languages, and no closed list worth writing down: what the
        // catalog would gain from enumerating them the picker could not show.
        languages: None,
        label: "Omnilingual 300M",
        size: "348 MB",
        ram_mib: 922,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "nemotron-streaming",
        directory_name: "nemotron-streaming",
        artifacts: NEMOTRON_STREAMING_ARTIFACTS,
        engine: ModelEngine::SherpaStreamingTransducer,
        family: "Nemotron",
        languages: Some(NEMOTRON_LANGUAGES),
        // This export caches encoder state between 560 ms chunks. It does
        // not use the overlapping-window path of Parakeet unified.
        label: "Nemotron 3.5",
        size: "651 MB",
        ram_mib: 1434,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "canary-180m-flash",
        directory_name: "canary-180m-flash",
        artifacts: CANARY_180M_ARTIFACTS,
        engine: ModelEngine::SherpaCanary,
        family: "Canary",
        // The model knows four languages, but the language pair is set when
        // the recognizer is created rather than per transcription. Ours is
        // pinned to English — see `sherpa::OfflineRecognizer::canary`.
        languages: Some(&["en"]),
        label: "Canary 180M Flash",
        size: "198 MB",
        ram_mib: 614,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "moonshine-base-en",
        directory_name: "moonshine-base-en",
        artifacts: MOONSHINE_BASE_EN_ARTIFACTS,
        engine: ModelEngine::SherpaMoonshine,
        family: "Moonshine",
        languages: Some(&["en"]),
        label: "Moonshine base",
        size: "274 MB",
        ram_mib: 819,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "sense-voice",
        directory_name: "sense-voice",
        artifacts: SENSE_VOICE_ARTIFACTS,
        engine: ModelEngine::SherpaSenseVoice,
        family: "SenseVoice",
        languages: Some(&["zh", "en", "ja", "ko", "yue"]),
        label: "SenseVoice small",
        size: "229 MB",
        ram_mib: 717,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "zipformer-ru",
        directory_name: "zipformer-ru",
        artifacts: ZIPFORMER_RU_ARTIFACTS,
        engine: ModelEngine::SherpaTransducer,
        family: "Zipformer",
        languages: Some(&["ru"]),
        label: "Zipformer",
        size: "70 MB",
        ram_mib: 410,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "zipformer-ru-streaming",
        directory_name: "zipformer-ru-streaming",
        artifacts: ZIPFORMER_RU_STREAMING_ARTIFACTS,
        engine: ModelEngine::SherpaStreamingTransducer,
        family: "Zipformer",
        languages: Some(&["ru"]),
        // "small" comes from the model's own upstream name, not our invention:
        // that is how it differs from the plain Zipformer of the same name.
        label: "Zipformer small",
        size: "27 MB",
        ram_mib: 307,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "parakeet-streaming-en",
        directory_name: "parakeet-streaming-en",
        artifacts: PARAKEET_STREAMING_EN_ARTIFACTS,
        engine: ModelEngine::SherpaStreamingTransducer,
        family: "Parakeet",
        languages: Some(&["en"]),
        // The 1120 ms preset advances 56 feature frames instead of 16,
        // reducing repeated encoder work at the cost of initial latency.
        // Keep speed references tied to this exact artifact revision.
        label: "Parakeet unified",
        size: "632 MB",
        ram_mib: 1434,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "parakeet-tdt-v2-en",
        directory_name: "parakeet-tdt-v2-en",
        artifacts: PARAKEET_TDT_V2_EN_ARTIFACTS,
        engine: ModelEngine::SherpaNemoTransducer,
        family: "Parakeet",
        languages: Some(&["en"]),
        label: "Parakeet TDT v2",
        size: "631 MB",
        ram_mib: 1434,
        recommended: false,
    },
    BundleModelManifestEntry {
        public_id: "parakeet-tdt-v3",
        directory_name: "parakeet-tdt-v3",
        artifacts: PARAKEET_TDT_V3_ARTIFACTS,
        engine: ModelEngine::SherpaNemoTransducer,
        family: "Parakeet",
        languages: Some(PARAKEET_V3_LANGUAGES),
        label: "Parakeet TDT v3",
        size: "639 MB",
        ram_mib: 1434,
        recommended: false,
    },
];

/// Targets without a packaged Sherpa runtime still offer Whisper.
#[cfg(not(sotto_sherpa))]
pub const BUNDLE_MODEL_MANIFEST: &[BundleModelManifestEntry] = &[];

pub fn bundle_manifest() -> &'static [BundleModelManifestEntry] {
    BUNDLE_MODEL_MANIFEST
}

pub fn bundle_manifest_entry(model_id: &str) -> Result<&'static BundleModelManifestEntry, String> {
    let id = normalize_model_id(model_id)?;
    BUNDLE_MODEL_MANIFEST
        .iter()
        .find(|entry| entry.public_id == id)
        .ok_or_else(|| format!("UNKNOWN_MODEL: {model_id}"))
}

/// All supported GGML artifacts. SHA-256 + byte counts are sourced
/// from the upstream `ggerganov/whisper.cpp` Hugging Face repo; see
/// `references/whisper-cpp-manifest.md` for the exact lookup.
///
/// `expected_bytes` is what Hugging Face's API reports as the LFS
/// payload size; the Rust downloader uses it as the *only* pre-check
/// (in addition to the streaming SHA-256) so a truncated or
/// transparently-replaced payload is rejected before being renamed
/// onto the final path.
///
/// `medium` and `turbo` point at the upstream `q8_0` builds rather than
/// f16: same checkpoint at 8-bit weights, roughly half the file and half
/// the resident memory, with a quality delta that measurements put inside
/// the noise for models this size. The small models stay f16 on purpose —
/// there quantisation costs the most and saves tens of megabytes. There is
/// no upstream `ggml-large-v3-q8_0.bin`, so `large-v3` also stays f16.
pub const MODEL_MANIFEST: &[ModelManifestEntry] = &[
    ModelManifestEntry {
        public_id: "tiny",
        file_name: "ggml-tiny.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
        expected_bytes: 77_691_713,
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "base",
        file_name: "ggml-base.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        expected_bytes: 147_951_465,
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "small",
        file_name: "ggml-small.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        expected_bytes: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "medium",
        file_name: "ggml-medium-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q8_0.bin",
        expected_bytes: 823_369_779,
        sha256: "42a1ffcbe4167d224232443396968db4d02d4e8e87e213d3ee2e03095dea6502",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "large-v3",
        file_name: "ggml-large-v3.bin",
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3.bin",
        expected_bytes: 3_095_033_483,
        sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "turbo",
        file_name: "ggml-large-v3-turbo-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin",
        expected_bytes: 874_188_075,
        sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
        recommended: true,
    },
    // English-only Whisper builds. Their multilingual head is trained away, so
    // Russian speech turns into garbage — their language is pinned.
    ModelManifestEntry {
        public_id: "tiny.en",
        file_name: "ggml-tiny.en-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.en-q8_0.bin",
        expected_bytes: 43_550_795,
        sha256: "5bc2b3860aa151a4c6e7bb095e1fcce7cf12c7b020ca08dcec0c6d018bb7dd94",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "base.en",
        file_name: "ggml-base.en-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q8_0.bin",
        expected_bytes: 81_781_811,
        sha256: "a4d4a0768075e13cfd7e19df3ae2dbc4a68d37d36a7dad45e8410c9a34f8c87e",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "small.en",
        file_name: "ggml-small.en-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q8_0.bin",
        expected_bytes: 264_477_561,
        sha256: "67a179f608ea6114bd3fdb9060e762b588a3fb3bd00c4387971be4d177958067",
        recommended: false,
    },
    ModelManifestEntry {
        public_id: "medium.en",
        file_name: "ggml-medium.en-q8_0.bin",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.en-q8_0.bin",
        expected_bytes: 823_382_461,
        sha256: "43fa2cd084de5a04399a896a9a7a786064e221365c01700cea4666005218f11c",
        recommended: false,
    },
];

/// Return the static manifest as a slice. Mirrors `MODELS` /
/// `list_models` semantically but exposes the download metadata
/// (URL, expected size, SHA-256) instead of the UI summary.
pub fn model_manifest() -> &'static [ModelManifestEntry] {
    MODEL_MANIFEST
}

/// Look up a single manifest entry by its public id (the same
/// string the rest of the app uses for config + UI). Returns
/// `Err(UNKNOWN_MODEL: …)` so the Tauri command layer
/// can return the same error string as the engine side.
pub fn manifest_entry(model_id: &str) -> Result<&'static ModelManifestEntry, String> {
    let id = normalize_model_id(model_id)?;
    MODEL_MANIFEST
        .iter()
        .find(|entry| entry.public_id == id)
        .ok_or_else(|| format!("UNKNOWN_MODEL: {model_id}"))
}

#[derive(Debug, Clone, Copy)]
struct ModelDefinition {
    id: &'static str,
    file_stem: &'static str,
    label: &'static str,
    size: &'static str,
    ram_mib: u64,
    /// See [`BundleModelManifestEntry::languages`]: English-only Whisper builds
    /// have their multilingual head trained away.
    languages: Option<&'static [&'static str]>,
    recommended: bool,
}

const MODELS: &[ModelDefinition] = &[
    ModelDefinition {
        id: "tiny",
        file_stem: "tiny",
        label: "Whisper tiny",
        size: "75 MB",
        ram_mib: 410,
        languages: Some(WHISPER_LANGUAGES),
        recommended: false,
    },
    ModelDefinition {
        id: "base",
        file_stem: "base",
        label: "Whisper base",
        size: "142 MB",
        ram_mib: 614,
        languages: Some(WHISPER_LANGUAGES),
        recommended: false,
    },
    ModelDefinition {
        id: "small",
        file_stem: "small",
        label: "Whisper small",
        size: "466 MB",
        ram_mib: 1434,
        languages: Some(WHISPER_LANGUAGES),
        recommended: false,
    },
    ModelDefinition {
        id: "medium",
        file_stem: "medium-q8_0",
        label: "Whisper medium",
        size: "785 MB",
        ram_mib: 2355,
        languages: Some(WHISPER_LANGUAGES),
        recommended: false,
    },
    ModelDefinition {
        id: "large-v3",
        file_stem: "large-v3",
        label: "Whisper large-v3",
        size: "3.1 GB",
        ram_mib: 6144,
        languages: Some(WHISPER_LANGUAGES),
        recommended: false,
    },
    ModelDefinition {
        id: "turbo",
        file_stem: "large-v3-turbo-q8_0",
        label: "Whisper turbo",
        size: "834 MB",
        ram_mib: 1741,
        languages: Some(WHISPER_LANGUAGES),
        recommended: true,
    },
    ModelDefinition {
        id: "tiny.en",
        file_stem: "tiny.en-q8_0",
        label: "Whisper tiny.en",
        size: "42 MB",
        ram_mib: 307,
        languages: Some(&["en"]),
        recommended: false,
    },
    ModelDefinition {
        id: "base.en",
        file_stem: "base.en-q8_0",
        label: "Whisper base.en",
        size: "78 MB",
        ram_mib: 410,
        languages: Some(&["en"]),
        recommended: false,
    },
    ModelDefinition {
        id: "small.en",
        file_stem: "small.en-q8_0",
        label: "Whisper small.en",
        size: "252 MB",
        ram_mib: 1024,
        languages: Some(&["en"]),
        recommended: false,
    },
    ModelDefinition {
        id: "medium.en",
        file_stem: "medium.en-q8_0",
        label: "Whisper medium.en",
        size: "785 MB",
        ram_mib: 2355,
        languages: Some(&["en"]),
        recommended: false,
    },
];

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub label: String,
    pub size: String,
    pub ram: String,
    pub ram_bytes: Option<u64>,
    pub recommended: bool,
    pub downloaded: bool,
    pub selected: bool,
    pub loaded: bool,
    /// The file was found in the models directory rather than being one of
    /// the catalogue entries. The UI must not offer to download it (there is
    /// no URL) or to delete it (the app did not put it there).
    pub local: bool,
    /// Inference engine family.
    pub engine: String,
    /// Actual backend used by the selected model. Sherpa is CPU-only;
    /// Whisper follows the configured CPU/GPU setting at load time.
    pub compute_backend: String,
    pub cpu_only: bool,
    /// The model's family ("Whisper", "GigaAM", …) — the group heading in the
    /// catalog. `None` for a file found in the models folder: the family of a
    /// foreign `.bin` is unknown.
    pub family: Option<String>,
    /// The model's closed language list; `None` means multilingual. It drives
    /// both the catalog filter and the speech language choice in settings.
    pub languages: Option<Vec<String>>,
    /// Whether the model can show text as the dictation goes.
    pub streaming: bool,
    /// Weight quantisation: `q8_0`, `int8`, `f16`. `None` means unknown, which
    /// happens only for a foreign file from the models folder.
    pub quantization: Option<String>,
    #[cfg(desktop)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_cache: Option<crate::model_cache::CacheInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelEngine {
    Whisper,
    TinyAsr,
    SherpaNemoCtc,
    SherpaTransducer,
    SherpaNemoTransducer,
    SherpaCanary,
    SherpaMoonshine,
    SherpaSenseVoice,
    SherpaOmnilingualCtc,
    SherpaQwen3Asr,
    SherpaGigaamRnnt,
    /// A Sherpa transducer that can reuse its live stream for the final result.
    SherpaStreamingTransducer,
}

impl ModelEngine {
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Whisper => "whisper.cpp",
            Self::TinyAsr => "tinyasr",
            _ => "sherpa-onnx",
        }
    }

    pub const fn is_sherpa(self) -> bool {
        !matches!(self, Self::Whisper | Self::TinyAsr)
    }

    pub const fn is_bundle(self) -> bool {
        !matches!(self, Self::Whisper)
    }

    /// Whether the engine returns text as speech goes. The live preview picks a
    /// model only among these; the rest stay silent until the recording ends.
    pub const fn is_streaming(self) -> bool {
        matches!(self, Self::SherpaStreamingTransducer | Self::TinyAsr)
    }

    /// The files without which a family will not load. The single place this
    /// knowledge lives: it is what the load spec is assembled from and what the
    /// tests check the manifest's completeness against.
    pub const fn required_roles(self) -> &'static [ArtifactRole] {
        match self {
            Self::Whisper => &[],
            Self::TinyAsr => &[
                ArtifactRole::Model,
                ArtifactRole::Vad,
                ArtifactRole::LanguageId,
            ],
            Self::SherpaNemoCtc | Self::SherpaSenseVoice | Self::SherpaOmnilingualCtc => {
                &[ArtifactRole::Model, ArtifactRole::Tokens]
            }
            Self::SherpaTransducer
            | Self::SherpaNemoTransducer
            | Self::SherpaStreamingTransducer => &[
                ArtifactRole::Encoder,
                ArtifactRole::Decoder,
                ArtifactRole::Joiner,
                ArtifactRole::Tokens,
            ],
            Self::SherpaCanary | Self::SherpaGigaamRnnt => &[
                ArtifactRole::Encoder,
                ArtifactRole::Decoder,
                ArtifactRole::Tokens,
            ],
            Self::SherpaMoonshine => &[
                ArtifactRole::Preprocessor,
                ArtifactRole::Encoder,
                ArtifactRole::UncachedDecoder,
                ArtifactRole::CachedDecoder,
                ArtifactRole::Tokens,
            ],
            Self::SherpaQwen3Asr => &[
                ArtifactRole::ConvFrontend,
                ArtifactRole::Encoder,
                ArtifactRole::Decoder,
                ArtifactRole::TokenizerVocab,
                ArtifactRole::TokenizerMerges,
                ArtifactRole::TokenizerConfig,
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModelLoadSpec {
    TinyAsr {
        files: BundleFiles,
    },
    Whisper {
        path: PathBuf,
        use_gpu: bool,
    },
    /// Any sherpa family in one shape: the engine plus files by role. There
    /// used to be a variant per family here, and adding a new one meant editing
    /// both this and the engine thread, even though neither is obliged to know
    /// anything about families.
    Sherpa {
        engine: ModelEngine,
        files: BundleFiles,
    },
}

/// Paths to a bundle's files, laid out by role.
#[derive(Debug, Clone, PartialEq)]
pub struct BundleFiles {
    pub(crate) public_id: &'static str,
    paths: Vec<(ArtifactRole, PathBuf)>,
}

impl BundleFiles {
    #[cfg(sotto_sherpa)]
    pub(crate) fn with_cached_graph(
        &self,
        role: ArtifactRole,
        graph: &Path,
    ) -> Result<Self, String> {
        let mut files = self.clone();
        let (_, path) = files
            .paths
            .iter_mut()
            .find(|(candidate, _)| *candidate == role)
            .ok_or_else(|| format!("MODEL_BUNDLE_INCOMPLETE: no {role:?}"))?;
        *path = graph.to_owned();
        Ok(files)
    }

    pub fn path(&self, role: ArtifactRole) -> Result<&Path, String> {
        self.paths
            .iter()
            .find(|(candidate, _)| *candidate == role)
            .map(|(_, path)| path.as_path())
            .ok_or_else(|| format!("MODEL_BUNDLE_INCOMPLETE: no {role:?}"))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub state: String,
    pub model_loaded: bool,
    pub model: Option<String>,
    pub requested_model: Option<String>,
    pub path: Option<String>,
    pub last_error: Option<String>,
}

pub fn normalize_model_id(value: &str) -> Result<&'static str, String> {
    catalog_model(value)
        .map(|model| model.id)
        .ok_or_else(|| format!("UNKNOWN_MODEL: {value}"))
}

pub struct CatalogModel {
    pub id: &'static str,
    pub label: &'static str,
    pub engine: ModelEngine,
}

/// Static product metadata only; never discovers files or reads user state.
pub fn catalog_model(value: &str) -> Option<CatalogModel> {
    let normalized = value.trim().to_ascii_lowercase();
    let public_id = match normalized.as_str() {
        // Keep compatibility with existing config/UI values and accept the
        // native whisper.cpp name at command boundaries.
        "large-v3-turbo" => "turbo",
        other => other,
    };
    MODELS
        .iter()
        .find(|model| model.id == public_id)
        .map(|model| CatalogModel {
            id: model.id,
            label: model.label,
            engine: ModelEngine::Whisper,
        })
        .or_else(|| {
            BUNDLE_MODEL_MANIFEST
                .iter()
                .find(|model| model.public_id == public_id)
                .map(|model| CatalogModel {
                    id: model.public_id,
                    label: model.label,
                    engine: model.engine,
                })
        })
}

fn definition(model_id: &str) -> Result<&'static ModelDefinition, String> {
    let id = normalize_model_id(model_id)?;
    MODELS
        .iter()
        .find(|model| model.id == id)
        .ok_or_else(|| format!("UNKNOWN_MODEL: {model_id}"))
}

/// Retained for the Windows uninstaller only.
#[cfg(windows)]
const LEGACY_CACHE_DIR: &str = "whisper-desktop";
const CACHE_DIR: &str = "sotto";

#[cfg(desktop)]
pub fn models_dir() -> Result<PathBuf, String> {
    if let Some(dir) = crate::portable::data_dir() {
        return Ok(dir.join("models"));
    }
    if let Some(override_dir) = crate::user_data::env_override("SOTTO_MODELS_DIR") {
        if !override_dir.trim().is_empty() {
            return Ok(PathBuf::from(override_dir));
        }
    }
    let cache =
        dirs::cache_dir().ok_or_else(|| "MODEL_CACHE_UNAVAILABLE: no cache dir".to_string())?;
    Ok(cache.join(CACHE_DIR).join("models"))
}

/// The model directories this app creates when neither the portable folder
/// nor `SOTTO_MODELS_DIR` is in use, including the pre-rename one. The
/// uninstaller's data removal deletes them.
#[cfg(windows)]
pub(crate) fn default_models_dirs() -> Vec<PathBuf> {
    let Some(cache) = dirs::cache_dir() else {
        return Vec::new();
    };
    [CACHE_DIR, LEGACY_CACHE_DIR]
        .iter()
        .map(|name| cache.join(name).join("models"))
        .collect()
}

#[cfg(desktop)]
pub fn model_path(model_id: &str) -> Result<PathBuf, String> {
    if let Ok(model) = definition(model_id) {
        return Ok(models_dir()?.join(format!("ggml-{}.bin", model.file_stem)));
    }
    // Not in the catalogue — a file the user dropped into the models
    // directory, whose id *is* its file stem.
    let stem = local_model_stem(model_id)?;
    Ok(models_dir()?.join(format!("{stem}.bin")))
}

pub fn model_engine(model_id: &str) -> Result<ModelEngine, String> {
    match normalize_model_id(model_id) {
        Ok(id) => Ok(BUNDLE_MODEL_MANIFEST
            .iter()
            .find(|entry| entry.public_id == id)
            .map_or(ModelEngine::Whisper, |entry| entry.engine)),
        Err(_) => {
            local_model_stem(model_id)?;
            Ok(ModelEngine::Whisper)
        }
    }
}

/// The longest fragment an offline Sherpa model decodes in one pass. Parakeet
/// punctuates and capitalises only with the sentence around it, and a fragment
/// that starts mid-sentence comes back as bare lowercase words, so v3 and Ultra
/// get fewer seams. Their attention grows quadratically: on the reference CPU
/// two minutes add about 0.3 GB over the loaded model, five minutes 1.4–2 GB,
/// and TDT aborts the whole process on ten. TDT v2 drops repeated phrases from
/// a two-minute window, so it stays with the others at the short-utterance
/// length they were trained on.
#[cfg(desktop)]
pub fn fragment_seconds(model_id: &str) -> usize {
    match normalize_model_id(model_id) {
        Ok("parakeet-tdt-v3" | "parakeet-ultra") => 120,
        _ => crate::vad::FRAGMENT_SECONDS,
    }
}

/// Explain the model's restriction in the UI language. It lives next to the
/// rule itself so a new monolingual model does not ship without a message.
pub fn language_unsupported_message(languages: &[&str]) -> String {
    match languages {
        ["en"] => crate::ui_text::t("Эта модель распознаёт только английскую речь."),
        ["ru"] => crate::ui_text::t("Эта модель распознаёт только русскую речь."),
        _ => crate::ui_text::t("Эта модель не поддерживает выбранный язык."),
    }
}

/// The decoder's language list. Only unrestricted engines return `None`.
pub fn model_languages(model_id: &str) -> Option<&'static [&'static str]> {
    let Ok(id) = normalize_model_id(model_id) else {
        // User-supplied GGML files always run through whisper.cpp.
        return local_model_stem(model_id).ok().map(|_| WHISPER_LANGUAGES);
    };
    MODELS
        .iter()
        .find(|model| model.id == id)
        .and_then(|model| model.languages)
        .or_else(|| {
            BUNDLE_MODEL_MANIFEST
                .iter()
                .find(|entry| entry.public_id == id)
                .and_then(|entry| entry.languages)
        })
}

/// Whether the model can transcribe this language. `auto` and an empty string
/// mean "let the model decide" and always pass.
pub fn model_supports_language(model_id: &str, language: &str) -> bool {
    if language.is_empty() || language == "auto" {
        return true;
    }
    model_languages(model_id).is_none_or(|languages| languages.contains(&language))
}

#[cfg(desktop)]
pub fn model_load_spec(model_id: &str, use_gpu: bool) -> Result<ModelLoadSpec, String> {
    let engine = model_engine(model_id)?;
    if engine == ModelEngine::Whisper {
        return Ok(ModelLoadSpec::Whisper {
            path: model_path(model_id)?,
            use_gpu,
        });
    }
    let entry = bundle_manifest_entry(model_id)?;
    let root = models_dir()?;
    // We collect only the roles the engine expects: a surplus file in a bundle
    // is silently ignored, a missing one stops the load here rather than at the
    // C boundary, where sherpa answers by crashing the process.
    let mut files = Vec::with_capacity(engine.required_roles().len());
    for role in engine.required_roles() {
        files.push((
            *role,
            entry.artifact_path(&root, artifact_named(entry, *role)?),
        ));
    }
    let files = BundleFiles {
        public_id: entry.public_id,
        paths: files,
    };
    Ok(match engine {
        ModelEngine::TinyAsr => ModelLoadSpec::TinyAsr { files },
        _ => ModelLoadSpec::Sherpa { engine, files },
    })
}

/// File names are upstream's business, roles are ours: the loader asks for
/// the encoder, not for `encoder.int8.onnx`.
fn artifact_named(
    entry: &'static BundleModelManifestEntry,
    role: ArtifactRole,
) -> Result<&'static str, String> {
    entry
        .artifacts
        .iter()
        .find(|artifact| artifact.role == role)
        .map(|artifact| artifact.file_name)
        .ok_or_else(|| {
            format!(
                "MODEL_BUNDLE_INCOMPLETE: {} has no {role:?}",
                entry.public_id
            )
        })
}

/// Validate a local-model id before it is turned into a path.
///
/// The id round-trips through the frontend, so it is untrusted input that
/// ends up in `models_dir().join(...)`. Restricting it to a flat filename
/// keeps a crafted id from naming a file outside the models directory.
fn local_model_stem(model_id: &str) -> Result<&str, String> {
    let model_id = match model_id.strip_prefix("local:") {
        Some(stem) if bundle_manifest_entry(stem).is_ok() => stem,
        _ => model_id,
    };
    let acceptable = !model_id.is_empty()
        && model_id.len() <= 128
        && !model_id.starts_with('.')
        && !model_id.contains("..")
        && model_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if acceptable {
        Ok(model_id)
    } else {
        Err(format!("UNKNOWN_MODEL: {model_id}"))
    }
}

// Older Linux builds had no bundle catalog, so a saved bare ID
// could only designate a local GGML file. Never override an installed bundle.
#[cfg(all(target_os = "linux", sotto_sherpa, desktop))]
pub(crate) fn migrate_local_selection(data: &mut serde_json::Value) -> Result<(), String> {
    let Some(id) = data.get("model").and_then(|v| v.as_str()) else {
        return Ok(());
    };
    let Ok(entry) = bundle_manifest_entry(id) else {
        return Ok(());
    };
    if local_model_stem(id).is_err() {
        return Ok(());
    }
    let dir = models_dir()?;
    match std::fs::symlink_metadata(dir.join(entry.directory_name)) {
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("MODEL_BUNDLE_STAT_FAILED: {e}")),
    }
    if inspect_model_file(&dir.join(format!("{id}.bin")))
        .map_err(|e| format!("MODEL_FILE_STAT_FAILED: {e}"))?
    {
        data["model"] = format!("local:{id}").into();
    }
    Ok(())
}

/// GGML files sitting in the models directory that the catalogue does not
/// account for: quantised turbo builds, Russian fine-tunes, anything the
/// user downloaded themselves.
///
/// Returns them sorted by id so the model list has a stable order. A models
/// directory that cannot be read yields an empty list — a missing directory
/// is the normal first-run state, not an error worth surfacing.
#[cfg(desktop)]
fn discover_local_models() -> Vec<(String, u64)> {
    match models_dir() {
        Ok(dir) => discover_local_models_in(&dir),
        Err(_) => Vec::new(),
    }
}

#[cfg(desktop)]
fn discover_local_models_in(dir: &Path) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    // File names the catalogue already owns; a partially-downloaded catalogue
    // model must not reappear as a second, "local" entry.
    let catalogue: Vec<String> = MODELS
        .iter()
        .map(|model| format!("ggml-{}.bin", model.file_stem))
        .collect();

    let mut found: Vec<(String, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()?.to_str()? != "bin" {
                return None;
            }
            let file_name = path.file_name()?.to_str()?.to_string();
            if catalogue.contains(&file_name) {
                return None;
            }
            if !is_model_file_ready(&path) {
                return None;
            }
            let stem = path.file_stem()?.to_str()?;
            // Same validation as the inbound path, so a file the app cannot
            // later resolve by id never makes it into the list.
            // The namespace separator is not part of any valid file stem.
            if local_model_stem(stem).ok()? != stem {
                return None;
            }
            // Catalogue ids (including aliases such as `turbo`) win in
            // `model_path`. Publishing `turbo.bin` as a local model would
            // therefore create a duplicate UI id and selecting it would load
            // the catalogue's `ggml-large-v3-turbo-q8_0.bin` instead.
            let id = match catalog_model(stem) {
                Some(model) if model.engine.is_bundle() => format!("local:{stem}"),
                Some(_) => return None,
                None => stem.to_string(),
            };
            let bytes = path.metadata().ok()?.len();
            Some((id, bytes))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// `ggml-` is a whisper.cpp file-naming convention, not part of the model's
/// name — showing it in the picker is noise.
fn local_model_label(stem: &str) -> &str {
    stem.strip_prefix("ggml-").unwrap_or(stem)
}

fn human_size(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GB {
        format!("{:.1} GB", bytes / GB)
    } else {
        format!("{:.0} MB", bytes / MB)
    }
}

#[cfg(desktop)]
fn inspect_model_file(path: &Path) -> std::io::Result<bool> {
    match path.metadata() {
        Ok(meta) => Ok(meta.is_file() && meta.len() >= MIN_VALID_MODEL_BYTES),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(desktop)]
pub fn is_model_file_ready(path: &Path) -> bool {
    inspect_model_file(path).unwrap_or(false)
}

#[cfg(desktop)]
pub fn is_downloaded(model_id: &str) -> bool {
    match model_engine(model_id) {
        Ok(ModelEngine::Whisper) => model_path(model_id)
            .map(|path| is_model_file_ready(&path))
            .unwrap_or(false),
        Ok(_) => bundle_is_ready(model_id),
        Err(_) => false,
    }
}

#[cfg(desktop)]
fn bundle_is_ready(model_id: &str) -> bool {
    let Ok(dir) = models_dir() else {
        return false;
    };
    bundle_is_ready_at(model_id, &dir)
}

/// Path-closed variant of [`bundle_is_ready`]: tests the readiness check
/// against an explicit models root without touching `models_dir()`.
#[cfg(desktop)]
fn bundle_is_ready_at(model_id: &str, root: &Path) -> bool {
    let Ok(entry) = bundle_manifest_entry(model_id) else {
        return false;
    };
    entry
        .artifacts
        .iter()
        .all(|a| entry.artifact_ready(root, a))
}

/// Validate a closed-registry bundle immediately before crossing the Sherpa
/// C FFI boundary. This is intentionally synchronous and hash-based: an
/// invalid ONNX graph can throw a foreign C++ exception that Rust cannot catch.
#[cfg(desktop)]
pub fn verify_bundle_files(model_id: &str) -> Result<(), String> {
    verify_bundle_files_at(model_id, &models_dir()?)
}

#[cfg(desktop)]
fn verify_bundle_files_at(model_id: &str, root: &Path) -> Result<(), String> {
    let entry = bundle_manifest_entry(model_id)?;
    for artifact in entry.artifacts {
        verify_artifact(
            &entry.artifact_path(root, artifact.file_name),
            artifact.expected_bytes,
            artifact.sha256,
        )?;
    }
    Ok(())
}

/// Check one bundle file: present, of the right size, with the right content.
///
/// A separate function, because otherwise there is nothing to cover the content
/// check with a test: GigaAM's first artifact weighs 224 MB, and execution never
/// reaches the second — the one that would fit in a test. Because of that the
/// SHA-256 branch ran in no test at all: it could have been deleted outright and
/// the whole suite would still be green.
///
/// The check goes from cheap to expensive: presence, then size, and only then
/// the hash. Size rejects a truncated download without reading two hundred
/// megabytes.
#[cfg(desktop)]
fn verify_artifact(path: &Path, expected_bytes: u64, sha256: &str) -> Result<(), String> {
    let metadata = std::fs::metadata(path).map_err(|error| {
        let kind = if error.kind() == std::io::ErrorKind::NotFound {
            "MODEL_MISSING"
        } else {
            "MODEL_STAT_FAILED"
        };
        format!("{kind}: {}: {error}", path.display())
    })?;
    if metadata.len() != expected_bytes {
        return Err(format!(
            "MODEL_SIZE_MISMATCH: {} expected {} bytes, got {}",
            path.display(),
            expected_bytes,
            metadata.len()
        ));
    }
    let actual = file_digest(path)?;
    if !actual.eq_ignore_ascii_case(sha256) {
        return Err(format!(
            "MODEL_SHA256_MISMATCH: {} expected {}, got {}",
            path.display(),
            sha256,
            actual
        ));
    }
    Ok(())
}

#[cfg(desktop)]
pub(crate) fn file_digest(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("MODEL_OPEN_FAILED: {}: {error}", path.display()))?;
    use std::io::Read;
    let mut hasher = sha2::Sha256::new();
    // Keep large sequential reads off the engine thread's stack.
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("MODEL_READ_FAILED: {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Verify an existing bundle. Remove invalid private files together, but
/// preserve valid weights when only the shared TinyASR cache needs repair.
/// This helper is intentionally path-closed and is run off the async runtime
/// by the download command.
#[cfg(desktop)]
pub fn recover_bundle_if_needed(model_id: &str) -> Result<bool, String> {
    recover_bundle_if_needed_at(model_id, &models_dir()?)
}

#[cfg(desktop)]
fn recover_bundle_if_needed_at(model_id: &str, root: &Path) -> Result<bool, String> {
    let entry = bundle_manifest_entry(model_id)?;
    let final_dir = root.join(entry.directory_name);
    let Some(files) = bundle_contents(&final_dir, entry)? else {
        return Ok(false);
    };
    let mut ready = true;
    for artifact in entry.artifacts {
        let path = entry.artifact_path(root, artifact.file_name);
        let Err(error) = verify_artifact(&path, artifact.expected_bytes, artifact.sha256) else {
            continue;
        };
        if ![
            "MODEL_MISSING:",
            "MODEL_SIZE_MISMATCH:",
            "MODEL_SHA256_MISMATCH:",
        ]
        .iter()
        .any(|prefix| error.starts_with(prefix))
        {
            return Err(error);
        }
        if entry.engine == ModelEngine::TinyAsr && tinyasr_shared_file(artifact.file_name) {
            ready = false;
            continue;
        }
        remove_checked_bundle(&final_dir, files)
            .map_err(|e| format!("MODEL_DELETE_FAILED: {e}"))?;
        return Ok(false);
    }
    Ok(ready)
}

#[cfg(desktop)]
pub(crate) struct CheckedBundle {
    pub(crate) files: Vec<PathBuf>,
    pub(crate) directory: std::fs::File,
}

#[cfg(desktop)]
impl CheckedBundle {
    // On Unix a validated path can be replaced while its directory is open.
    // Windows holds the directory without FILE_SHARE_DELETE.
    pub(crate) fn file_with_size(&self, name: &str) -> Option<(&Path, u64)> {
        let file = self
            .files
            .iter()
            .find(|f| f.file_name() == Some(name.as_ref()))?;
        #[cfg(unix)]
        {
            use rustix::fs::{statat, AtFlags, FileType};
            let stat = statat(&self.directory, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
            (FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile)
                .then_some((file, stat.st_size as u64))
        }
        #[cfg(not(unix))]
        {
            let meta = file.symlink_metadata().ok()?;
            meta.is_file().then_some((file, meta.len()))
        }
    }

    pub(crate) fn remove_file(&self, file: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use rustix::fs::{unlinkat, AtFlags};
            unlinkat(&self.directory, file.file_name().unwrap(), AtFlags::empty())?;
            Ok(())
        }
        #[cfg(not(unix))]
        std::fs::remove_file(file)
    }

    pub(crate) fn verify_location(&self, path: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let original = self.directory.metadata()?;
            let current = std::fs::symlink_metadata(path)?;
            if (original.dev(), original.ino()) != (current.dev(), current.ino()) {
                return Err(std::io::Error::other("model directory replaced"));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if self.directory.metadata()?.file_attributes() & 0x400 != 0 || !path.is_dir() {
                return Err(std::io::Error::other("model directory replaced"));
            }
        }
        Ok(())
    }
}

// A model root can be shared with other software. Never recurse into an
// unrecognised directory, even when the expected model failed verification.
#[cfg(desktop)]
pub(crate) fn checked_bundle_files(
    path: &Path,
    allowed: impl Fn(&str) -> bool,
) -> std::io::Result<CheckedBundle> {
    use std::{fs, io};
    fn check_type(path: &Path, dir: bool) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        let mut valid = if dir { meta.is_dir() } else { meta.is_file() };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            valid &= dir || meta.nlink() == 1;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            valid &= meta.file_attributes() & 0x400 == 0;
        }
        if !valid {
            return Err(io::Error::other(format!(
                "unsafe model path: {}",
                path.display()
            )));
        }
        Ok(())
    }
    check_type(path, true)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Hold the directory without FILE_SHARE_DELETE until cleanup finishes.
        options.share_mode(3).custom_flags(0x02000000 | 0x00200000);
    }
    let directory = options.open(path)?;
    let files = fs::read_dir(path)?
        .map(|entry| {
            let entry = entry?;
            let file = entry.path();
            if !entry.file_name().to_str().is_some_and(&allowed) {
                return Err(io::Error::other(format!(
                    "unexpected file in model directory: {}",
                    file.display()
                )));
            }
            check_type(&file, false)?;
            fs::File::open(&file)?;
            Ok(file)
        })
        .collect::<io::Result<Vec<_>>>()?;
    let checked = CheckedBundle { files, directory };
    checked.verify_location(path)?;
    Ok(checked)
}

#[cfg(desktop)]
fn bundle_contents(
    path: &Path,
    entry: &BundleModelManifestEntry,
) -> Result<Option<CheckedBundle>, String> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("MODEL_BUNDLE_STAT_FAILED: {e}")),
        Ok(_) => (),
    }
    checked_bundle_files(path, |name| {
        #[cfg(sotto_sherpa)]
        if crate::model_cache::is_cache_file(entry, name) {
            return true;
        }
        entry.artifacts.iter().any(|a| name == a.file_name)
    })
    .map(Some)
    .map_err(|e| format!("MODEL_BUNDLE_CONFLICT: {e}"))
}

#[cfg(desktop)]
pub(crate) fn remove_checked_bundle(path: &Path, checked: CheckedBundle) -> std::io::Result<()> {
    checked.verify_location(path)?;
    for file in &checked.files {
        checked.remove_file(file)?;
    }
    checked.verify_location(path)?;
    drop(checked);
    std::fs::remove_dir(path)
}

/// The catalogue plus whatever GGML files the user put in the models
/// directory themselves — see [`discover_local_models`]. Discovery is what
/// makes quantised turbo builds and third-party Whisper fine-tunes usable
/// without touching the inference code.
/// Quantisation markers that occur in the manifest's file names.
const QUANTIZATION_TAGS: &[&str] = &["q8_0", "q6_k", "q5_1", "q5_0", "q4_1", "q4_0", "int8"];

/// The precision of whisper.cpp GGML builds with no marker in the name.
const GGML_DEFAULT_PRECISION: &str = "f16";

/// Quantisation from the file name.
///
/// We read the name rather than keep yet another field beside it: the names in
/// the manifest are ours and are nailed down as constants together with the size
/// and the checksum, whereas a separate quantisation field would be forgotten on
/// the very first build swap — and would lie without breaking anything.
pub fn quantization_of(file_name: &str) -> Option<&'static str> {
    if file_name.ends_with(".tzf.gz") {
        return Some("int4");
    }
    QUANTIZATION_TAGS
        .iter()
        .copied()
        .find(|tag| file_name.contains(tag))
}

#[cfg(desktop)]
pub fn list_model_infos(selected: &str, loaded_model_id: Option<&str>) -> Vec<ModelInfo> {
    let selected = normalize_model_id(selected).unwrap_or(selected);
    let catalogue = MODELS.iter().map(|model| ModelInfo {
        load_cache: None,
        id: model.id.to_string(),
        label: model.label.to_string(),
        size: model.size.to_string(),
        ram: format!("~{:.1} GB", model.ram_mib as f64 / 1024.0),
        ram_bytes: Some(model.ram_mib * 1024 * 1024),
        recommended: model.recommended,
        downloaded: is_downloaded(model.id),
        selected: model.id == selected,
        loaded: loaded_model_id == Some(model.id),
        local: false,
        engine: ModelEngine::Whisper.wire_name().to_string(),
        compute_backend: "CPU/GPU".to_string(),
        cpu_only: false,
        family: Some(WHISPER_FAMILY.to_string()),
        languages: model
            .languages
            .map(|codes| codes.iter().map(|c| c.to_string()).collect()),
        streaming: false,
        // With no marker in the name a GGML build ships at its source
        // precision.
        quantization: Some(
            quantization_of(model.file_stem)
                .unwrap_or(GGML_DEFAULT_PRECISION)
                .to_string(),
        ),
    });
    let root = models_dir().ok();
    let shared_bytes = root.as_deref().map_or(0, tinyasr_cached_bytes);
    let bundles = BUNDLE_MODEL_MANIFEST.iter().map(|model| ModelInfo {
        load_cache: crate::model_cache::info(model),
        id: model.public_id.to_string(),
        label: model.label.to_string(),
        size: if model.engine == ModelEngine::TinyAsr {
            format!(
                "{} MB",
                (model.download_bytes(root.as_deref(), shared_bytes) + 500_000) / 1_000_000
            )
        } else {
            model.size.to_string()
        },
        ram: format!("~{:.1} GB", model.ram_mib as f64 / 1024.0),
        ram_bytes: Some(model.ram_mib * 1024 * 1024),
        recommended: model.recommended,
        downloaded: is_downloaded(model.public_id),
        selected: model.public_id == selected,
        loaded: loaded_model_id == Some(model.public_id),
        local: false,
        engine: model.engine.wire_name().to_string(),
        compute_backend: "CPU".to_string(),
        cpu_only: true,
        family: Some(model.family.to_string()),
        languages: model
            .languages
            .map(|codes| codes.iter().map(|c| c.to_string()).collect()),
        streaming: model.engine.is_streaming(),
        // By the first marked artifact: inside a bundle the heavy graphs are
        // quantised while the vocabulary and preprocessor stay as they are.
        quantization: model
            .artifacts
            .iter()
            .find_map(|artifact| quantization_of(artifact.file_name))
            .map(str::to_string),
    });
    let local = discover_local_models().into_iter().map(|(id, bytes)| {
        let stem = id.strip_prefix("local:").unwrap_or(&id);
        ModelInfo {
            load_cache: None,
            id: id.clone(),
            label: local_model_label(stem).to_string(),
            size: human_size(bytes),
            // Peak RAM depends on the architecture and quantisation baked
            // into the file, neither of which is readable from the outside.
            ram: "—".to_string(),
            ram_bytes: None,
            recommended: false,
            downloaded: true,
            selected: id == selected,
            loaded: loaded_model_id == Some(id.as_str()),
            local: true,
            engine: ModelEngine::Whisper.wire_name().to_string(),
            compute_backend: "CPU/GPU".to_string(),
            cpu_only: false,
            family: None,
            languages: Some(
                WHISPER_LANGUAGES
                    .iter()
                    .map(|code| code.to_string())
                    .collect(),
            ),
            streaming: false,
            // A marker in the name is the only thing that can be learned about
            // a foreign file without opening it; its absence is more honest
            // than a guess.
            quantization: quantization_of(stem).map(str::to_string),
        }
    });
    catalogue.chain(bundles).chain(local).collect()
}

/// Delete a model's file: a catalogue download, a bundle directory, or a file
/// the user put in the models directory themselves.
///
/// Own files used to be refused here, on the grounds that the app cannot get
/// one back the way it can re-download a catalogue model. But the file is in
/// the app's directory, the app is what shows it, and the only way out was a
/// file manager — a refusal that protects nobody from anything. What the
/// difference actually deserves is a different sentence in the confirmation,
/// and that is where it now lives.
///
/// The id of an own file is its file stem, validated by `local_model_stem`
/// through `model_path`, so nothing outside the models directory is
/// reachable from here.
#[cfg(desktop)]
pub fn delete_cached_model(model_id: &str) -> Result<bool, String> {
    reserve_model_deletion(model_id)?.remove(None)
}

#[cfg(desktop)]
enum ModelDeletion {
    File(PathBuf),
    #[cfg(sotto_sherpa)]
    Bundle(PathBuf, crate::model_cache::Deletion),
}

#[cfg(desktop)]
fn reserve_model_deletion(model_id: &str) -> Result<ModelDeletion, String> {
    // Closed bundles live in directories, not in `.bin` files.
    // Asking the engine rather than naming one family keeps a model added to
    // the catalog from being undeletable: the id of a bundle also passes
    // `local_model_stem`, so the file branch below would look for
    // `parakeet-tdt-v3.bin`, not find it, and report "nothing to delete"
    // while the bundle stayed on disk.
    #[cfg(sotto_sherpa)]
    if model_engine(model_id)?.is_bundle() {
        let entry = bundle_manifest_entry(model_id)?;
        let path = models_dir()?.join(entry.directory_name);
        return Ok(ModelDeletion::Bundle(
            path,
            crate::model_cache::reserve_delete(entry)?,
        ));
    }
    Ok(ModelDeletion::File(model_path(model_id)?))
}

#[cfg(desktop)]
impl ModelDeletion {
    fn remove(self, original: Option<CheckedBundle>) -> Result<bool, String> {
        let path = match self {
            Self::File(path) => path,
            #[cfg(sotto_sherpa)]
            Self::Bundle(path, deletion) => {
                let Some(files) = bundle_contents(&path, deletion.entry)? else {
                    return Ok(false);
                };
                if let Some(original) = original {
                    original
                        .verify_location(&path)
                        .map_err(|e| format!("MODEL_DELETE_FAILED: {e}"))?;
                }
                remove_checked_bundle(&path, files)
                    .map_err(|e| format!("MODEL_DELETE_FAILED: {e}"))?;
                deletion.invalidate();
                return Ok(true);
            }
        };
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("MODEL_DELETE_FAILED: {}: {error}", path.display())),
        }
    }
}

/// List available models with download/selection status.
/// Boot-blocking — called from `MainWindow.load()` via `Promise.all`.
///
/// Delegates to [`list_model_infos`] which returns `Vec<ModelInfo>` with
/// `id`, `label`, `size`, `ram`, `recommended`, `downloaded`, and
/// `selected` fields.
#[cfg(desktop)]
#[tauri::command]
pub(crate) async fn list_models(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
) -> Result<Vec<ModelInfo>, String> {
    let current = state.loaded_model_id();
    // A file check for every catalog model: off the main thread, which also
    // runs the global hotkey.
    tauri::async_runtime::spawn_blocking(move || {
        let selected = crate::config::Config::load(&app)
            .ok()
            .and_then(|c| c.get_string("model"))
            .unwrap_or_else(|| "turbo".to_string());
        list_model_infos(&selected, current.as_deref())
    })
    .await
    .map_err(|e| e.to_string())
}

/// Load a downloaded model into the local engine.
///
/// Sends `EngineCommand::SetModel` to the engine thread. The engine
/// emits `model-loading` then `model-ready` or `model-load-failed`.
/// Returns `Err` if the model is not downloaded or the engine channel
/// is closed.
#[cfg(desktop)]
#[tauri::command]
pub(crate) async fn set_model(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    model: String,
) -> Result<(), String> {
    crate::load_model_into_engine(
        &app,
        &state.engine_cmd_tx,
        &model,
        crate::whisper::ModelLoadReason::Requested,
    )
    .await
}

/// Delete a cached model file or bundle directory.
///
/// The model the engine is currently holding may be deleted too. Refusing it
/// left downloading something else as the only way out of a full disk, which
/// is backwards — the files are the user's. The engine unloads the model
/// first and the reply is awaited, so its memory is freed and, on Windows,
/// the file handles are released before the removal is attempted. After this
/// the app has no model until one is downloaded again; the confirmation
/// dialog says so before calling this.
///
/// Returns `true` if the file existed and was deleted, `false` if it
/// was already absent.
#[cfg(desktop)]
#[tauri::command]
pub(crate) async fn delete_model(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    model: String,
) -> Result<bool, String> {
    // A user's own file is unknown to the catalog and normalisation fails on it.
    // Its identifier is the file name, and `delete_cached_model` checks it by the
    // same rule as a download does: there is no way out of the models directory
    // from here.
    let normalized = normalize_model_id(&model)
        .map(str::to_string)
        .unwrap_or_else(|_| model.clone());
    // Fail on a conflicting export before unloading a usable recognizer.
    let deletion = reserve_model_deletion(&model)?;
    let loaded = state.loaded_model_id();
    let mut checked = None;
    if loaded.as_deref() == Some(normalized.as_str()) {
        // Reject conflicts before evicting a working model. Hold the
        // directory until its location and contents can be checked again.
        #[cfg(sotto_sherpa)]
        if let ModelDeletion::Bundle(path, guard) = &deletion {
            checked = bundle_contents(path, guard.entry)?;
            if checked.is_none() {
                return Ok(false);
            }
        }
        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel::<()>();
        state
            .engine_cmd_tx
            .send(crate::whisper::EngineCommand::UnloadModel { reply: reply_tx })
            .await
            .map_err(|e| format!("engine channel closed: {e}"))?;
        // Commands are served in order on one thread, so this reply also
        // means any transcription that was already queued has finished.
        reply_rx
            .await
            .map_err(|e| format!("engine reply dropped: {e}"))?;
        let _ = app.emit("model-unloaded", normalized.clone());
    }
    let removed = deletion.remove(checked)?;
    if removed {
        use tauri::Manager;
        if let Some(telemetry) = app.try_state::<crate::telemetry::Telemetry>() {
            telemetry.record_model_deleted(&model);
        }
    }
    Ok(removed)
}

#[cfg(desktop)]
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    #[test]
    fn linux_catalog_includes_offline_and_live_cpu_models() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let models = list_model_infos("turbo", None);
        for id in ["gigaam-v4", "gigaam-multilingual-v2", "qwen3-asr-0.6b"] {
            assert!(models
                .iter()
                .any(|m| m.id == id && m.cpu_only && !m.streaming));
        }
        for id in [
            "zipformer-ru-streaming",
            "nemotron-streaming",
            "parakeet-streaming-en",
        ] {
            assert!(models
                .iter()
                .any(|m| m.id == id && m.cpu_only && m.streaming));
        }
    }

    #[test]
    fn only_parakeet_v3_and_ultra_take_long_fragments() {
        let short = crate::vad::FRAGMENT_SECONDS;
        for id in ["tiny", "not a catalog model"] {
            assert_eq!(fragment_seconds(id), short, "{id}");
        }
        #[cfg(sotto_sherpa)]
        {
            for id in ["parakeet-tdt-v3", " Parakeet-Ultra "] {
                assert!(fragment_seconds(id) > short, "{id}");
            }
            for id in [
                "parakeet-tdt-v2-en",
                "parakeet-streaming-en",
                "zipformer-ru",
                "qwen3-asr-0.6b",
                "canary-180m-flash",
            ] {
                assert_eq!(fragment_seconds(id), short, "{id}");
            }
        }
    }

    #[test]
    fn turbo_aliases_resolve_to_public_id() {
        assert_eq!(normalize_model_id("turbo").unwrap(), "turbo");
        assert_eq!(normalize_model_id("large-v3-turbo").unwrap(), "turbo");
    }

    #[test]
    fn unknown_model_is_rejected() {
        assert!(normalize_model_id("not-a-model").is_err());
    }

    #[test]
    fn turbo_uses_upstream_ggml_filename() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let path = model_path("turbo").unwrap();
        assert!(path
            .to_string_lossy()
            .ends_with("ggml-large-v3-turbo-q8_0.bin"));
    }

    #[test]
    fn catalogue_has_one_recommended_model() {
        assert_eq!(MODELS.iter().filter(|model| model.recommended).count(), 1);
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn tinyasr_repair_estimate_excludes_existing_weights() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let id = "tinyasr-en-ru-uk";
        let entry = bundle_manifest_entry(id).unwrap();
        let dir = root.path().join(id);
        std::fs::create_dir(&dir).unwrap();
        let weight = &entry.artifacts[0];
        std::fs::File::create(dir.join(weight.file_name))
            .unwrap()
            .set_len(weight.expected_bytes)
            .unwrap();
        let pack = list_model_infos(id, None)
            .into_iter()
            .find(|m| m.id == id)
            .unwrap();
        assert!(!pack.downloaded);
        assert_eq!(pack.size, "6 MB");

        for detector in TINYASR_SHARED {
            std::fs::File::create(dir.join(detector.file_name))
                .unwrap()
                .set_len(detector.expected_bytes)
                .unwrap();
        }
        let standalone = list_model_infos(id, None)
            .into_iter()
            .find(|m| m.id == id)
            .unwrap();
        assert!(standalone.downloaded);
        assert_eq!(standalone.size, "39 MB");
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn tinyasr_packages_share_detectors_but_not_speech_weights() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let packs: Vec<_> = bundle_manifest()
            .iter()
            .filter(|e| e.engine == ModelEngine::TinyAsr)
            .collect();
        assert_eq!(packs.len(), 38);
        let mut detector_paths = std::collections::HashSet::new();
        let mut weights = std::collections::HashSet::new();
        for pack in packs {
            let ModelLoadSpec::TinyAsr { files } = model_load_spec(pack.public_id, false).unwrap()
            else {
                panic!()
            };
            assert!(weights.insert(files.path(ArtifactRole::Model).unwrap().to_owned()));
            for role in [ArtifactRole::Vad, ArtifactRole::LanguageId] {
                detector_paths.insert(files.path(role).unwrap().to_owned());
            }
        }
        assert_eq!(detector_paths.len(), 2);
        assert!(model_supports_language("tinyasr-fr-de", "de"));
        assert!(model_supports_language("tinyasr-zh", "zh"));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn tinyasr_is_a_cpu_bundle_without_an_onnx_cache() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let id = "tinyasr-en-ru-uk";
        let models = list_model_infos(id, None);
        let model = models
            .iter()
            .find(|m| m.id == id)
            .expect("TinyASR in catalog");
        assert_eq!(model.engine, "tinyasr");
        assert_eq!(model.quantization.as_deref(), Some("int4"));
        assert!(model.selected && model.cpu_only && !model.downloaded);
        assert!(model.load_cache.is_none());
        assert!(!model_engine(id).unwrap().is_sherpa());
        assert_eq!(bundle_manifest_entry(id).unwrap().artifacts.len(), 3);
        let ModelLoadSpec::TinyAsr { files } = model_load_spec(id, true).unwrap() else {
            panic!("expected TinyASR even with GPU enabled");
        };
        assert!(files
            .path(ArtifactRole::Model)
            .unwrap()
            .ends_with("en-ru-uk.tzf.gz"));
        assert!(matches!(
            reserve_model_deletion(id),
            Ok(ModelDeletion::Bundle(..))
        ));
        for language in ["ru", "en", "uk", "auto"] {
            assert!(model_supports_language(id, language));
        }
        assert!(!model_supports_language(id, "de"));
    }

    #[test]
    fn custom_whisper_excludes_tinyasr_language_tags() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        std::fs::File::create(root.path().join("custom.bin"))
            .unwrap()
            .set_len(MIN_VALID_MODEL_BYTES)
            .unwrap();
        let custom = list_model_infos("custom", None)
            .into_iter()
            .find(|m| m.id == "custom")
            .unwrap();
        assert!(custom.local);
        assert!(model_supports_language("custom", "zh"));
        assert!(!model_supports_language("custom", "zh-Hant"));
        assert_eq!(custom.languages.unwrap(), WHISPER_LANGUAGES);
    }

    #[test]
    fn list_models_marks_turbo_alias_selected() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let models = list_model_infos("large-v3-turbo", None);
        assert_eq!(models.iter().filter(|model| model.selected).count(), 1);
        assert!(models
            .iter()
            .any(|model| model.id == "turbo" && model.selected));
    }

    #[test]
    fn readiness_rejects_partial_files() {
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(MIN_VALID_MODEL_BYTES - 1).unwrap();
        assert!(!is_model_file_ready(file.path()));
        file.as_file().set_len(MIN_VALID_MODEL_BYTES).unwrap();
        assert!(is_model_file_ready(file.path()));
    }

    #[test]
    fn manifest_has_unique_public_ids_and_files() {
        use std::collections::HashSet;
        let manifest = model_manifest();
        let mut ids = HashSet::new();
        let mut files = HashSet::new();
        for entry in manifest {
            assert!(
                ids.insert(entry.public_id),
                "duplicate public_id: {}",
                entry.public_id
            );
            assert!(
                files.insert(entry.file_name),
                "duplicate file_name: {}",
                entry.file_name
            );
            assert!(
                entry.expected_bytes > 0,
                "{}: expected_bytes must be > 0",
                entry.public_id
            );
            assert_eq!(
                entry.sha256.len(),
                64,
                "{}: sha256 must be 64 hex chars",
                entry.public_id
            );
            assert!(
                entry.download_url.ends_with(entry.file_name),
                "{}: download_url must end with file_name",
                entry.public_id
            );
        }
    }

    #[test]
    fn manifest_entry_round_trip_for_known_models() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        for known in [
            "tiny",
            "base",
            "small",
            "medium",
            "large-v3",
            "turbo",
            "tiny.en",
            "base.en",
            "small.en",
            "medium.en",
        ] {
            let entry = manifest_entry(known).expect("known model");
            assert_eq!(entry.public_id, known);
            assert_eq!(
                model_path(known)
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy(),
                entry.file_name
            );
        }
    }

    #[test]
    fn manifest_turbo_alias_resolves() {
        let entry = manifest_entry("large-v3-turbo").unwrap();
        assert_eq!(entry.public_id, "turbo");
    }

    /// An English-only Whisper build produces garbage rather than an error on
    /// Russian speech, so its language is pinned as firmly as GigaAM's.
    #[test]
    fn quantization_is_read_from_the_file_name() {
        // A separate field next to the URL would be forgotten on the very first
        // build swap and would lie without breaking anything. A file name cannot
        // lie: it is what the model is downloaded by.
        assert_eq!(quantization_of("medium-q8_0"), Some("q8_0"));
        assert_eq!(quantization_of("large-v3-turbo-q8_0"), Some("q8_0"));
        assert_eq!(quantization_of("encoder.int8.onnx"), Some("int8"));
        // No marker means source precision, and there is nothing to invent on
        // the file's behalf.
        assert_eq!(quantization_of("large-v3"), None);
        assert_eq!(quantization_of("tokens.txt"), None);
    }

    #[test]
    fn every_catalogue_model_says_how_it_is_quantised() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        // The question "what exactly am I downloading" is about size and
        // precision at once, and blank space instead of an answer is worse than
        // the answer "f16".
        for model in list_model_infos("tiny", None) {
            if model.local {
                continue;
            }
            assert!(
                model.quantization.is_some(),
                "{} does not report its quantization",
                model.id
            );
        }

        let whisper = list_model_infos("tiny", None);
        let large = whisper.iter().find(|m| m.id == "large-v3").unwrap();
        assert_eq!(large.quantization.as_deref(), Some("f16"));
        let turbo = whisper.iter().find(|m| m.id == "turbo").unwrap();
        assert_eq!(turbo.quantization.as_deref(), Some("q8_0"));
        // Inside a bundle the heavy graphs are quantised while the vocabulary
        // stays as it is — the marker is taken from the first marked artifact.
        #[cfg(sotto_sherpa)]
        {
            let gigaam = whisper.iter().find(|m| m.id == "gigaam-v3").unwrap();
            assert_eq!(gigaam.quantization.as_deref(), Some("int8"));
        }
    }

    #[test]
    fn english_whisper_builds_are_pinned_to_english() {
        assert_eq!(model_languages("small.en"), Some(&["en"][..]));
        assert_eq!(model_languages("medium.en"), Some(&["en"][..]));
        // Multilingual builds list their languages explicitly: "multilingual"
        // is not an answer to "is my language in there".
        assert!(model_supports_language("small", "de"));
        assert!(model_supports_language("turbo", "ru"));
        assert!(!model_supports_language("small.en", "de"));
        assert_eq!(model_engine("small.en").unwrap(), ModelEngine::Whisper);
        assert!(!model_supports_language("small.en", "ru"));
        assert!(model_supports_language("small.en", "en"));
        // A multilingual model restricts nothing; "auto" passes everywhere.
        assert!(model_supports_language("small.en", "auto"));
    }

    #[test]
    fn a_one_language_model_explains_its_own_limit() {
        assert!(language_unsupported_message(&["en"]).contains("англ"));
        assert!(language_unsupported_message(&["ru"]).contains("русск"));
        // For a model with several languages there is no way to list them in
        // the error — the message is generic but still about the language.
        assert!(language_unsupported_message(&["zh", "en"]).contains("язык"));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn offline_transducers_distinguish_nemo_from_zipformer_before_loading() {
        let zipformer = model_engine("zipformer-ru").unwrap();
        let nemo = model_engine("parakeet-ultra").unwrap();
        assert_ne!(nemo, zipformer);
        for id in ["parakeet-tdt-v2-en", "parakeet-tdt-v3"] {
            assert_eq!(model_engine(id).unwrap(), nemo, "{id}");
        }
        assert_eq!(nemo.required_roles(), zipformer.required_roles());
        assert!(!nemo.is_streaming() && !zipformer.is_streaming());
        assert!(model_engine("parakeet-streaming-en")
            .unwrap()
            .is_streaming());
        assert!(model_engine("zipformer-ru-streaming")
            .unwrap()
            .is_streaming());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn parakeet_is_a_multilingual_transducer_bundle() {
        assert_eq!(
            model_engine("parakeet-tdt-v3").unwrap(),
            ModelEngine::SherpaNemoTransducer
        );
        // A multilingual model must not inherit GigaAM's language restriction:
        // with it an English dictation would be rejected.
        // Twenty-five European languages rather than "multilingual": Russian is
        // in the list while, say, Japanese is not, and that matters.
        assert!(model_supports_language("parakeet-tdt-v3", "ru"));
        assert!(model_supports_language("parakeet-tdt-v3", "de"));
        assert!(!model_supports_language("parakeet-tdt-v3", "ja"));
        assert_eq!(model_languages("gigaam-v3"), Some(&["ru"][..]));
        let entry = bundle_manifest_entry("parakeet-tdt-v3").unwrap();
        assert_eq!(entry.family, "Parakeet");
        assert_eq!(entry.artifacts.len(), 4);
        for role in [
            ArtifactRole::Encoder,
            ArtifactRole::Decoder,
            ArtifactRole::Joiner,
            ArtifactRole::Tokens,
        ] {
            assert!(
                artifact_named(entry, role).is_ok(),
                "the transducer needs {role:?}"
            );
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn new_bundles_keep_languages_artifacts_and_existing_models_separate() {
        for id in ["gigaam-multilingual", "gigaam-multilingual-large"] {
            for language in ["ru", "en", "kk", "ky", "uz", "auto"] {
                assert!(model_supports_language(id, language), "{id}/{language}");
            }
            assert!(!model_supports_language(id, "uk"));
            assert_eq!(model_engine(id).unwrap(), ModelEngine::SherpaNemoCtc);
        }
        assert!(model_supports_language("parakeet-ultra", "uk"));
        assert!(!model_supports_language("parakeet-ultra", "ja"));
        assert!(model_supports_language("qwen3-asr-0.6b", "ja"));
        assert!(!model_supports_language("qwen3-asr-0.6b", "uk"));
        assert_eq!(model_languages("qwen3-asr-0.6b").unwrap().len(), 30);
        assert!(!model_supports_language("gigaam-v3", "en"));
        let ultra = bundle_manifest_entry("parakeet-ultra").unwrap();
        let v3 = bundle_manifest_entry("parakeet-tdt-v3").unwrap();
        assert_ne!(ultra.directory_name, v3.directory_name);
        for role in [
            ArtifactRole::Encoder,
            ArtifactRole::Decoder,
            ArtifactRole::Joiner,
        ] {
            assert_ne!(
                ultra
                    .artifacts
                    .iter()
                    .find(|a| a.role == role)
                    .unwrap()
                    .sha256,
                v3.artifacts.iter().find(|a| a.role == role).unwrap().sha256
            );
        }
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let ModelLoadSpec::Sherpa { engine, files } =
            model_load_spec("qwen3-asr-0.6b", true).unwrap()
        else {
            panic!("expected sherpa")
        };
        assert_eq!(engine, ModelEngine::SherpaQwen3Asr);
        assert!(!engine.is_streaming());
        for (role, name) in [
            (ArtifactRole::TokenizerVocab, "vocab.json"),
            (ArtifactRole::TokenizerMerges, "merges.txt"),
            (ArtifactRole::TokenizerConfig, "tokenizer_config.json"),
        ] {
            assert_eq!(
                files.path(role).unwrap(),
                root.path().join("qwen3-asr-0.6b").join(name)
            );
        }
    }

    /// Roles, not file names: the loader asks the manifest where the encoder is,
    /// and swapping a name in the manifest must reach the paths.
    #[cfg(sotto_sherpa)]
    #[test]
    fn transducer_load_spec_resolves_every_artifact_by_role() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let entry = bundle_manifest_entry("parakeet-tdt-v3").unwrap();
        let spec = model_load_spec("parakeet-tdt-v3", true).unwrap();
        let ModelLoadSpec::Sherpa { engine, files } = spec else {
            panic!("the transducer did not load as sherpa: {spec:?}");
        };
        assert_eq!(engine, ModelEngine::SherpaNemoTransducer);
        // The names are literals rather than fetched via `artifact_named`:
        // checking a function against itself would pass even with roles swapped.
        let name =
            |path: &std::path::Path| path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            name(files.path(ArtifactRole::Encoder).unwrap()),
            "encoder.int8.onnx"
        );
        assert_eq!(
            name(files.path(ArtifactRole::Decoder).unwrap()),
            "decoder.int8.onnx"
        );
        assert_eq!(
            name(files.path(ArtifactRole::Joiner).unwrap()),
            "joiner.int8.onnx"
        );
        assert_eq!(
            name(files.path(ArtifactRole::Tokens).unwrap()),
            "tokens.txt"
        );
        assert!(files
            .path(ArtifactRole::Encoder)
            .unwrap()
            .starts_with(models_dir().unwrap().join(entry.directory_name)));
    }

    /// Streaming is a property of the engine and must reach the catalog: the
    /// live preview picks a model by exactly this trait.
    #[cfg(sotto_sherpa)]
    #[test]
    fn catalog_marks_live_preview_engines_as_streaming() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        assert!(ModelEngine::SherpaStreamingTransducer.is_streaming());
        assert!(!ModelEngine::SherpaTransducer.is_streaming());
        assert!(!ModelEngine::Whisper.is_streaming());

        let models = list_model_infos("turbo", None);
        let streaming = models
            .iter()
            .find(|m| m.id == "zipformer-ru-streaming")
            .unwrap();
        let offline = models.iter().find(|m| m.id == "zipformer-ru").unwrap();
        assert!(streaming.streaming);
        assert!(models
            .iter()
            .any(|m| m.id == "tinyasr-en-ru-uk" && m.streaming));
        assert!(!offline.streaming);
        // Both Russian, both in one family — only the engine tells them apart.
        assert_eq!(streaming.family.as_deref(), Some("Zipformer"));
        assert_eq!(offline.family.as_deref(), Some("Zipformer"));
        assert!(!models.iter().any(|m| m.id == "turbo" && m.streaming));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn every_bundle_pins_unique_roles_and_verifiable_artifacts() {
        use std::collections::HashSet;
        let mut ids = HashSet::new();
        let mut dirs = HashSet::new();
        for entry in bundle_manifest() {
            assert!(
                ids.insert(entry.public_id),
                "duplicate id: {}",
                entry.public_id
            );
            assert!(
                dirs.insert(entry.directory_name),
                "duplicate directory: {}",
                entry.directory_name
            );
            let mut roles = HashSet::new();
            for artifact in entry.artifacts {
                assert!(
                    roles.insert(artifact.role),
                    "{}: role {:?} appears twice",
                    entry.public_id,
                    artifact.role
                );
                assert_eq!(
                    artifact.sha256.len(),
                    64,
                    "{}: sha256 must be 64 hex characters",
                    entry.public_id
                );
                assert!(
                    artifact.expected_bytes > 0,
                    "{}: the artifact size is zero",
                    entry.public_id
                );
                assert!(
                    artifact.download_url.ends_with(artifact.file_name),
                    "{}: the URL does not end with the file name",
                    entry.public_id
                );
            }
            for role in entry.engine.required_roles() {
                assert!(
                    artifact_named(entry, *role).is_ok(),
                    "{}: missing role {role:?}",
                    entry.public_id
                );
            }
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn gigaam_is_a_closed_cpu_only_bundle() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        assert_eq!(normalize_model_id("gigaam-v3").unwrap(), "gigaam-v3");
        assert_eq!(
            model_engine("gigaam-v3").unwrap(),
            ModelEngine::SherpaNemoCtc
        );
        let entry = bundle_manifest_entry("gigaam-v3").unwrap();
        assert_eq!(entry.artifacts.len(), 2);
        assert_eq!(entry.artifacts[0].file_name, "model.int8.onnx");
        assert!(entry.artifacts[0]
            .download_url
            .contains("4fb5407ff028a69fec516cdf4c10fac9ddea7c16"));
        assert_eq!(entry.artifacts[0].expected_bytes, 224_893_661);
        assert_eq!(
            entry.artifacts[0].sha256,
            "d5fea8df94263c285e54b21e5774b707c707192d3bdbeffd7b1eb07fb6743b35"
        );
        assert_eq!(entry.artifacts[1].file_name, "tokens.txt");
        assert!(entry.artifacts[1]
            .download_url
            .contains("4fb5407ff028a69fec516cdf4c10fac9ddea7c16"));
        assert_eq!(entry.artifacts[1].expected_bytes, 2_007);
        assert_eq!(
            entry.artifacts[1].sha256,
            "142de7570b3de5b3035ce111a89c228e80e6085273731d944093ddf24fa539cd"
        );
        // The punctuating export, not the bare one: they differ only in the
        // token table, and picking the wrong URL would be invisible until
        // someone noticed the dictation had lost its commas.
        assert!(entry
            .artifacts
            .iter()
            .all(|artifact| artifact.download_url.contains("nemo-ctc-punct-giga-am-v3")));
        assert!(entry
            .artifacts
            .iter()
            .all(|artifact| artifact.sha256.len() == 64));
        let models = list_model_infos("gigaam-v3", None);
        let gigaam = models.iter().find(|model| model.id == "gigaam-v3").unwrap();
        assert!(gigaam.cpu_only);
        assert_eq!(gigaam.engine, "sherpa-onnx");
        assert_eq!(gigaam.compute_backend, "CPU");
        assert_eq!(gigaam.family.as_deref(), Some("GigaAM"));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn gigaam_v4_is_a_separate_bilingual_cpu_model() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        let catalog = list_model_infos("gigaam-v4", None);
        let v4 = catalog
            .iter()
            .find(|model| model.id == "gigaam-v4")
            .unwrap();
        assert!(v4.selected);
        assert!(v4.cpu_only);
        assert_eq!(v4.family.as_deref(), Some("GigaAM"));
        assert_eq!(model_languages("gigaam-v4"), Some(&["ru", "en"][..]));
        assert!(!model_supports_language("gigaam-v4", "kk"));
        assert_ne!(
            bundle_manifest_entry("gigaam-v4").unwrap().directory_name,
            bundle_manifest_entry("gigaam-v3").unwrap().directory_name
        );
    }

    #[test]
    fn gigaam_multilingual_v2_is_available_in_the_desktop_catalog() {
        let entry = catalog_model("gigaam-multilingual-v2");
        assert_eq!(entry.is_some(), cfg!(sotto_sherpa));
        if let Some(entry) = entry {
            assert!(!entry.engine.is_streaming());
            assert_eq!(model_languages("gigaam-multilingual-v2").unwrap().len(), 21);
            for language in ["ru", "en", "kk", "auto"] {
                assert!(model_supports_language("gigaam-multilingual-v2", language));
            }
            assert!(!model_supports_language("gigaam-multilingual-v2", "uk"));
        }
    }

    /// The two families added on top of the sherpa move. Both are pinned the
    /// same way as GigaAM: the commit in the URL is what makes a re-download
    /// give the same bytes as the hash beside it.
    #[cfg(sotto_sherpa)]
    #[test]
    fn the_new_sherpa_families_are_pinned_and_correctly_shaped() {
        let omnilingual = bundle_manifest_entry("omnilingual-300m").unwrap();
        assert_eq!(omnilingual.engine, ModelEngine::SherpaOmnilingualCtc);
        assert!(!omnilingual.engine.is_streaming());
        // No language list: the model knows more languages than the picker
        // could ever show, and a closed list would only lock it down.
        assert!(omnilingual.languages.is_none());
        assert_eq!(omnilingual.artifacts[0].expected_bytes, 365_352_120);
        assert_eq!(
            omnilingual.artifacts[0].sha256,
            "e7c4e54ee4c4c47829cc6667d5d00ed8ea7bef1dcfeef0fce766f77752a2726c"
        );

        let nemotron = bundle_manifest_entry("nemotron-streaming").unwrap();
        assert_eq!(nemotron.engine, ModelEngine::SherpaStreamingTransducer);
        assert!(nemotron.engine.is_streaming());
        // The look-ahead is part of the pin, not a detail of the URL: the
        // other four exports carry the same file names and the same shape.
        assert!(nemotron
            .artifacts
            .iter()
            .all(|artifact| artifact.download_url.contains("-560ms-int8-")));
        let languages = nemotron.languages.unwrap();
        assert!(languages.contains(&"ru") && languages.contains(&"en"));
        // Its "adaptation-ready" tier is in the token table but does not
        // transcribe without fine-tuning, so it must not be offered.
        assert!(!languages.contains(&"th"), "adaptation-ready tier offered");

        for entry in [omnilingual, nemotron] {
            for artifact in entry.artifacts {
                assert_eq!(artifact.sha256.len(), 64, "{}", entry.public_id);
                assert!(
                    artifact.download_url.starts_with("https://huggingface.co/"),
                    "{}",
                    entry.public_id
                );
            }
        }
    }

    // ------------------------------------------------------------------
    // Bundle artifact verification
    //
    // Before these tests the SHA-256 branch never ran once: it cannot be
    // reached through `verify_bundle_files_at` because GigaAM's first artifact
    // weighs 224 MB. The hash is the only thing that tells a fully downloaded
    // file from a substituted one, so "there is a test for it" is no formality
    // here.
    // ------------------------------------------------------------------

    /// sha256("hello") — the reference for the tests below.
    const HELLO_SHA: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[test]
    fn artifact_digest_includes_full_blocks_and_a_partial_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        let mut bytes = vec![0x5a; 512 * 1024 + 17];
        let expected = format!("{:x}", sha2::Sha256::digest(&bytes));
        std::fs::write(&path, &bytes).unwrap();
        assert!(verify_artifact(&path, bytes.len() as u64, &expected).is_ok());
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(verify_artifact(&path, bytes.len() as u64, &expected)
            .unwrap_err()
            .contains("SHA256_MISMATCH"));
    }

    #[test]
    fn an_artifact_that_matches_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"hello").unwrap();

        assert!(verify_artifact(&path, 5, HELLO_SHA).is_ok());
    }

    /// The case of the hash in the manifest must not decide a download's fate.
    #[test]
    fn the_expected_hash_is_compared_case_insensitively() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"hello").unwrap();

        assert!(verify_artifact(&path, 5, &HELLO_SHA.to_uppercase()).is_ok());
    }

    /// The main case: the file arrived complete and at the right size, but the
    /// content is wrong. Neither presence nor size catches that — only the hash.
    #[test]
    fn an_artifact_of_the_right_size_but_wrong_content_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"world").unwrap();

        let error = verify_artifact(&path, 5, HELLO_SHA).unwrap_err();
        assert!(
            error.starts_with("MODEL_SHA256_MISMATCH"),
            "a substituted file was accepted as valid: {error}"
        );
    }

    #[test]
    fn an_artifact_of_the_wrong_size_is_rejected_before_hashing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"hell").unwrap();

        let error = verify_artifact(&path, 5, HELLO_SHA).unwrap_err();
        assert!(error.starts_with("MODEL_SIZE_MISMATCH"), "got: {error}");
    }

    #[test]
    fn a_missing_artifact_is_reported_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let error = verify_artifact(&dir.path().join("nope.bin"), 5, HELLO_SHA).unwrap_err();
        assert!(error.starts_with("MODEL_MISSING"), "got: {error}");
    }

    /// An empty file is the typical result of a broken download: it exists, it
    /// opens, and it is zero bytes long.
    #[test]
    fn an_empty_artifact_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("artifact.bin");
        std::fs::write(&path, b"").unwrap();

        assert!(verify_artifact(&path, 5, HELLO_SHA).is_err());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_recovery_removes_final_dir_when_artifact_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let final_dir = dir.path().join("gigaam-v3");
        std::fs::create_dir_all(&final_dir).unwrap();
        std::fs::write(final_dir.join("tokens.txt"), b"partial").unwrap();

        assert!(!recover_bundle_if_needed_at("gigaam-v3", dir.path()).unwrap());
        assert!(!final_dir.exists());
    }

    #[cfg(all(windows, sotto_sherpa))]
    #[test]
    fn bundle_recovery_preserves_files_when_the_checksum_read_is_blocked() {
        let root = tempfile::tempdir().unwrap();
        let entry = bundle_manifest_entry("moonshine-base-en").unwrap();
        let dir = root.path().join(entry.directory_name);
        std::fs::create_dir(&dir).unwrap();
        let artifact = &entry.artifacts[0];
        let path = dir.join(artifact.file_name);
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(artifact.expected_bytes).unwrap();
        // Windows permits inspection and opening but denies reads on another handle.
        file.try_lock().unwrap();
        let error = recover_bundle_if_needed_at(entry.public_id, root.path()).unwrap_err();
        drop(file);
        assert!(error.starts_with("MODEL_READ_FAILED:"), "{error}");
        assert_eq!(path.metadata().unwrap().len(), artifact.expected_bytes);
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_recovery_removes_final_dir_when_artifact_size_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let final_dir = dir.path().join("gigaam-v3");
        std::fs::create_dir_all(&final_dir).unwrap();
        std::fs::write(final_dir.join("model.int8.onnx"), b"wrong-size").unwrap();
        std::fs::write(final_dir.join("tokens.txt"), b"partial").unwrap();

        assert!(!recover_bundle_if_needed_at("gigaam-v3", dir.path()).unwrap());
        assert!(!final_dir.exists());
    }

    // ------------------------------------------------------------------
    // Local (user-supplied) model discovery
    // ------------------------------------------------------------------

    /// Create a `.bin` in `dir` that passes the readiness size check.
    fn write_model_file(dir: &Path, name: &str) {
        let file = std::fs::File::create(dir.join(name)).unwrap();
        file.set_len(MIN_VALID_MODEL_BYTES).unwrap();
    }

    #[test]
    fn discovery_finds_unknown_ggml_files() {
        let dir = tempfile::tempdir().unwrap();
        write_model_file(dir.path(), "ggml-large-v3-turbo-q5_0.bin");
        write_model_file(dir.path(), "russian-finetune.bin");

        let found: Vec<String> = discover_local_models_in(dir.path())
            .into_iter()
            .map(|(stem, _)| stem)
            .collect();
        assert_eq!(found, ["ggml-large-v3-turbo-q5_0", "russian-finetune"]);
    }

    #[test]
    fn discovery_skips_catalogue_files_and_non_models() {
        let dir = tempfile::tempdir().unwrap();
        // Already in the catalogue — must not appear a second time as a
        // "local" entry.
        write_model_file(dir.path(), "ggml-large-v3-turbo-q8_0.bin");
        // Not a GGML file.
        write_model_file(dir.path(), "notes.txt");
        // A partial download: too small to be a usable model.
        std::fs::File::create(dir.path().join("half-done.bin")).unwrap();

        assert!(discover_local_models_in(dir.path()).is_empty());
    }

    #[test]
    fn discovery_skips_local_files_whose_stem_is_a_catalogue_id_or_alias() {
        let dir = tempfile::tempdir().unwrap();
        write_model_file(dir.path(), "tiny.bin");
        write_model_file(dir.path(), "turbo.bin");
        write_model_file(dir.path(), "large-v3-turbo.bin");

        assert!(discover_local_models_in(dir.path()).is_empty());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn local_whisper_and_sherpa_can_share_a_stem() {
        let dir = tempfile::tempdir().unwrap();
        let _env = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        write_model_file(dir.path(), "gigaam-v3.bin");
        let local = "local:gigaam-v3";
        assert!(is_downloaded(local));
        assert!(model_engine("gigaam-v3").unwrap().is_sherpa());
        assert_eq!(model_engine(local).unwrap(), ModelEngine::Whisper);
        let ModelLoadSpec::Whisper { path, .. } = model_load_spec(local, false).unwrap() else {
            panic!("expected Whisper")
        };
        assert_eq!(path, dir.path().join("gigaam-v3.bin"));
        let models = list_model_infos(local, Some(local));
        assert!(models
            .iter()
            .any(|m| m.id == local && m.local && m.selected && m.loaded));
        assert!(models
            .iter()
            .any(|m| m.id == "gigaam-v3" && !m.local && !m.selected));
        assert!(model_path("local:../gigaam-v3").is_err());
        assert!(model_path("local:tiny").is_err());
        std::fs::create_dir(dir.path().join("gigaam-v3")).unwrap();
        assert!(delete_cached_model(local).unwrap());
        assert!(dir.path().join("gigaam-v3").exists());
    }

    #[test]
    fn discovery_tolerates_a_missing_directory() {
        // First run: the models directory does not exist yet.
        assert!(discover_local_models_in(Path::new("no/such/dir")).is_empty());
    }

    #[test]
    fn local_model_ids_cannot_escape_the_models_dir() {
        // The id round-trips through the frontend before being joined onto
        // the models directory.
        for hostile in ["../../secrets", "a/b", "a\\b", ".hidden", "", "..", "a?b"] {
            assert!(
                local_model_stem(hostile).is_err(),
                "{hostile:?} should be rejected"
            );
            assert!(model_path(hostile).is_err(), "{hostile:?} resolved a path");
        }
        assert!(local_model_stem("ggml-turbo-q5_0").is_ok());
    }

    #[test]
    fn local_model_path_uses_the_stem_verbatim() {
        let root = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
        // Catalogue ids map id → file_stem; local ids ARE the file stem.
        let path = model_path("russian-finetune").unwrap();
        assert!(path.to_string_lossy().ends_with("russian-finetune.bin"));
    }

    /// There used to be a refusal here: the app had not downloaded this file
    /// and could not bring it back. The refusal is gone — and with it the model
    /// the list showed but offered no way to remove from that same list. The one
    /// thing that must not happen is an error on an already-missing file: the UI
    /// would show it as "deletion failed".
    #[test]
    fn deleting_an_absent_own_file_is_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        assert_eq!(delete_cached_model("russian-finetune"), Ok(false));
    }

    #[test]
    fn local_label_drops_the_ggml_prefix() {
        assert_eq!(local_model_label("ggml-turbo-q5_0"), "turbo-q5_0");
        assert_eq!(local_model_label("russian-finetune"), "russian-finetune");
    }

    #[test]
    fn human_size_switches_unit_at_a_gigabyte() {
        assert_eq!(human_size(500 * 1024 * 1024), "500 MB");
        assert_eq!(human_size(1024 * 1024 * 1024), "1.0 GB");
        assert_eq!(human_size(1_624_555_275), "1.5 GB");
    }

    #[test]
    fn catalogue_entries_are_not_marked_local() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        assert!(list_model_infos("turbo", None)
            .iter()
            .all(|model| !model.local));
    }

    #[test]
    fn manifest_and_ui_summary_cover_the_same_models() {
        // The UI summary (list_models) and the downloader manifest
        // (model_manifest) must stay in sync — a model id present in
        // one but not the other produces a broken Settings state
        // (user can select a model that the downloader cannot fetch).
        let ui_ids: std::collections::HashSet<&'static str> =
            MODELS.iter().map(|model| model.id).collect();
        let manifest_ids: std::collections::HashSet<&'static str> =
            MODEL_MANIFEST.iter().map(|entry| entry.public_id).collect();
        assert_eq!(ui_ids, manifest_ids);
    }

    // `models_dir()` honours `SOTTO_MODELS_DIR`, so tests exercising
    // `models_dir`-bound functions point it at a temp dir. `EnvGuard` restores
    // the previous value and serializes against every other env-var test.
    use crate::test_support::EnvGuard;

    const MODELS_DIR_ENV: &str = "SOTTO_MODELS_DIR";

    // ------------------------------------------------------------------
    // Bundle readiness / recovery / discovery / deletion via paths
    // ------------------------------------------------------------------

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_is_ready_at_requires_every_artifact_at_exact_size() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("gigaam-v3");
        std::fs::create_dir_all(&bundle).unwrap();
        // Sizes come from the manifest rather than being spelled out again:
        // what this test is about is the readiness rule, and the pinned values
        // are the business of `gigaam_is_a_closed_cpu_only_bundle`.
        let entry = bundle_manifest_entry("gigaam-v3").unwrap();
        let model_bytes = entry.artifacts[0].expected_bytes;
        let tokens_bytes = usize::try_from(entry.artifacts[1].expected_bytes).unwrap();
        // tokens.txt at the right size, model missing → not ready.
        std::fs::write(bundle.join("tokens.txt"), vec![0u8; tokens_bytes]).unwrap();
        assert!(!bundle_is_ready_at("gigaam-v3", dir.path()));

        // Model present but the wrong size → not ready (catches `&&` → `||`).
        std::fs::File::create(bundle.join("model.int8.onnx"))
            .unwrap()
            .set_len(100)
            .unwrap();
        assert!(!bundle_is_ready_at("gigaam-v3", dir.path()));

        // Model at exactly the manifest size → ready (catches `==` → `!=`).
        std::fs::File::create(bundle.join("model.int8.onnx"))
            .unwrap()
            .set_len(model_bytes)
            .unwrap();
        assert!(bundle_is_ready_at("gigaam-v3", dir.path()));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_recovery_returns_false_for_a_missing_dir() {
        let dir = tempfile::tempdir().unwrap();
        // No bundle at all is the "needs download" case, not an error.
        assert!(!recover_bundle_if_needed_at("gigaam-v3", dir.path()).unwrap());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_recovery_wrapper_respects_models_dir() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        let final_dir = dir.path().join("gigaam-v3");
        std::fs::create_dir_all(&final_dir).unwrap();
        std::fs::write(final_dir.join("tokens.txt"), b"partial").unwrap();

        // Corrupt bundle under the models dir → removed, and the wrapper
        // reports "needs download".
        assert!(!recover_bundle_if_needed("gigaam-v3").unwrap());
        assert!(!final_dir.exists());
    }

    #[cfg(desktop)]
    #[test]
    fn cleanup_rechecks_that_the_bundle_directory_still_exists() {
        let dir = tempfile::tempdir().unwrap();
        let checked = checked_bundle_files(dir.path(), |_| true).unwrap();
        checked.verify_location(dir.path()).unwrap();
        assert!(checked
            .verify_location(&dir.path().join("missing"))
            .is_err());
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_rejects_a_directory_replaced_after_inspection() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("model");
        let other = dir.path().join("personal");
        for path in [&original, &other] {
            std::fs::create_dir(path).unwrap();
            std::fs::write(path.join("tokens.txt"), b"keep").unwrap();
        }
        let checked = checked_bundle_files(&original, |name| name == "tokens.txt").unwrap();
        let moved = dir.path().join("moved");
        std::fs::rename(&original, &moved).unwrap();
        std::os::unix::fs::symlink(&other, &original).unwrap();
        assert!(remove_checked_bundle(&original, checked).is_err());
        assert!(other.join("tokens.txt").is_file());
        assert!(moved.join("tokens.txt").is_file());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn model_delete_checks_before_and_after_unload() {
        let dir = tempfile::tempdir().unwrap();
        let _env = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        let entry = bundle_manifest_entry("gigaam-v3").unwrap();
        let path = dir.path().join(entry.directory_name);
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("tokens.txt"), b"fixture").unwrap();
        let deletion = reserve_model_deletion(entry.public_id).unwrap();
        let checked = bundle_contents(&path, entry).unwrap();
        std::fs::write(path.join("notes"), b"mine").unwrap();
        assert!(bundle_contents(&path, entry).is_err());
        assert!(deletion.remove(checked).is_err());
        assert!(path.join("tokens.txt").exists());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_deletion_accepts_only_its_own_cache_files() {
        let dir = tempfile::tempdir().unwrap();
        let _env = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        let entry = bundle_manifest_entry("gigaam-v3").unwrap();
        let path = dir.path().join(entry.directory_name);
        std::fs::create_dir(&path).unwrap();
        for name in [
            "tokens.txt",
            ".sotto-cache.ort",
            ".sotto-cache.pending.ort",
            "other.ort",
        ] {
            std::fs::write(path.join(name), b"fixture").unwrap();
        }
        assert!(delete_cached_model(entry.public_id).is_err());
        assert_eq!(std::fs::read_dir(&path).unwrap().count(), 4);
        std::fs::remove_file(path.join("other.ort")).unwrap();
        let zipformer = bundle_manifest_entry("zipformer-ru").unwrap();
        assert!(bundle_contents(&path, zipformer).is_ok());
        std::fs::write(path.join(".sotto-cache-copy.ort"), b"unrelated").unwrap();
        assert!(bundle_contents(&path, zipformer).is_err());
        std::fs::remove_file(path.join(".sotto-cache-copy.ort")).unwrap();
        assert!(delete_cached_model(entry.public_id).unwrap());
        assert!(!path.exists());
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn nested_directory_with_an_allowed_filename_is_unsafe() {
        let root = tempfile::tempdir().unwrap();
        let nested = root.path().join("tokens.txt");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(nested.join("keep"), b"mine").unwrap();
        let err = checked_bundle_files(root.path(), |name| name == "tokens.txt")
            .err()
            .expect("reject a directory masquerading as a model artifact");
        assert!(err.to_string().contains("unsafe model path"), "{err}");
        assert_eq!(std::fs::read(nested.join("keep")).unwrap(), b"mine");
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn bundle_conflicts_preserve_all_files() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("gigaam-v3");
        std::fs::write(&bundle, b"mine").unwrap();
        assert!(recover_bundle_if_needed_at("gigaam-v3", dir.path()).is_err());
        assert_eq!(std::fs::read(&bundle).unwrap(), b"mine");
        std::fs::remove_file(&bundle).unwrap();
        std::fs::create_dir(&bundle).unwrap();
        for name in ["tokens.txt", "notes"] {
            std::fs::write(bundle.join(name), b"mine").unwrap();
        }
        assert!(recover_bundle_if_needed_at("gigaam-v3", dir.path()).is_err());
        for name in ["tokens.txt", "notes"] {
            assert_eq!(std::fs::read(bundle.join(name)).unwrap(), b"mine");
        }
    }

    #[test]
    fn discover_local_models_wrapper_reads_the_models_dir() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        // Empty dir → no local models.
        assert!(discover_local_models().is_empty());

        write_model_file(dir.path(), "russian-finetune.bin");
        let found: Vec<String> = discover_local_models()
            .into_iter()
            .map(|(stem, _)| stem)
            .collect();
        assert_eq!(found, ["russian-finetune"]);
    }

    #[test]
    fn is_downloaded_distinguishes_present_from_absent() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        assert!(
            !is_downloaded("tiny"),
            "absent model must not be downloaded"
        );

        std::fs::File::create(dir.path().join("ggml-tiny.bin"))
            .unwrap()
            .set_len(MIN_VALID_MODEL_BYTES)
            .unwrap();
        assert!(is_downloaded("tiny"), "ready model must be downloaded");
    }

    #[test]
    fn delete_cached_model_removes_existing_and_reports_missing() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        // Absent → false, nothing touched.
        assert!(!delete_cached_model("tiny").unwrap());

        // Present → true and removed.
        std::fs::File::create(dir.path().join("ggml-tiny.bin"))
            .unwrap()
            .set_len(MIN_VALID_MODEL_BYTES)
            .unwrap();
        assert!(delete_cached_model("tiny").unwrap());
        assert!(!dir.path().join("ggml-tiny.bin").exists());
    }

    /// Deletion used to name one family — NeMo CTC — and every other bundle
    /// fell through to the `.bin` branch, where the id of a directory is also
    /// a valid file stem: the lookup missed, deletion reported "nothing to
    /// remove", and the gigabyte stayed on disk.
    #[cfg(sotto_sherpa)]
    #[test]
    fn delete_cached_model_removes_a_bundle_of_any_family() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        for id in ["gigaam-v3", "omnilingual-300m", "nemotron-streaming"] {
            let entry = bundle_manifest_entry(id).unwrap();
            let bundle = dir.path().join(entry.directory_name);
            std::fs::create_dir_all(&bundle).unwrap();
            std::fs::write(bundle.join(entry.artifacts[0].file_name), b"stub").unwrap();

            assert!(delete_cached_model(id).unwrap(), "{id} reported nothing");
            assert!(!bundle.exists(), "{id} left its directory behind");
        }
    }

    /// A user's own file is unknown to the catalog, and deletion used to refuse
    /// on it: the list showed a model that could not be removed from that list.
    #[test]
    fn delete_cached_model_removes_a_file_the_user_added() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        let own = dir.path().join("ggml-my-finetune.bin");
        std::fs::File::create(&own)
            .unwrap()
            .set_len(MIN_VALID_MODEL_BYTES)
            .unwrap();
        // This is exactly how the file is named in the model list.
        assert_eq!(
            discover_local_models_in(dir.path()),
            vec![("ggml-my-finetune".to_string(), MIN_VALID_MODEL_BYTES)],
        );

        assert!(delete_cached_model("ggml-my-finetune").unwrap());
        assert!(!own.exists());
        assert!(discover_local_models_in(dir.path()).is_empty());
    }

    /// The identifier of a user's own file comes from the frontend, and the path
    /// is assembled from it by concatenation. Escaping the models directory must
    /// run into the same check as a download does, not into a lucky coincidence
    /// of names.
    #[test]
    fn delete_cached_model_refuses_to_walk_out_of_the_models_directory() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        let outsider = dir.path().parent().unwrap().join("outsider.bin");
        std::fs::write(&outsider, b"not a model").unwrap();

        assert!(delete_cached_model("../outsider").is_err());
        assert!(delete_cached_model("/etc/passwd").is_err());
        assert!(outsider.exists());
    }

    // ------------------------------------------------------------------
    // `list_models` distinguishes models by id, not just list length
    // ------------------------------------------------------------------

    #[test]
    fn list_models_marks_whisper_selected_and_loaded_by_id() {
        let root = tempfile::tempdir().unwrap();
        let _env = EnvGuard::set(MODELS_DIR_ENV, root.path());
        let models = list_model_infos("turbo", Some("turbo"));
        let turbo = models.iter().find(|m| m.id == "turbo").unwrap();
        assert!(turbo.selected, "turbo must be selected when requested");
        assert!(turbo.loaded, "turbo must be loaded when reported loaded");
        let tiny = models.iter().find(|m| m.id == "tiny").unwrap();
        assert!(!tiny.selected && !tiny.loaded, "tiny must be neither");
        assert_eq!(tiny.ram_bytes, Some(410 * 1024 * 1024));
        assert_eq!(tiny.ram, "~0.4 GB");
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn list_models_marks_bundle_selected_and_loaded_by_id() {
        let root = tempfile::tempdir().unwrap();
        let _env = EnvGuard::set(MODELS_DIR_ENV, root.path());
        let models = list_model_infos("gigaam-v3", Some("gigaam-v3"));
        let gigaam = models.iter().find(|m| m.id == "gigaam-v3").unwrap();
        assert!(gigaam.selected, "gigaam must be selected when requested");
        assert!(gigaam.loaded, "gigaam must be loaded when reported loaded");
        assert_eq!(gigaam.ram_bytes, Some(512 * 1024 * 1024));
        assert_eq!(gigaam.ram, "~0.5 GB");
    }

    #[test]
    fn list_models_marks_local_model_selected_and_loaded_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let _g = EnvGuard::set(MODELS_DIR_ENV, dir.path());
        write_model_file(dir.path(), "russian-finetune.bin");

        let models = list_model_infos("russian-finetune", Some("russian-finetune"));
        let local = models.iter().find(|m| m.id == "russian-finetune").unwrap();
        assert!(local.local, "discovered file must be marked local");
        assert!(
            local.selected,
            "local model must be selected when requested"
        );
        assert!(
            local.loaded,
            "local model must be loaded when reported loaded"
        );
    }

    #[test]
    fn missing_model_is_not_a_storage_failure() {
        let root = tempfile::tempdir().unwrap();
        assert!(!inspect_model_file(&root.path().join("missing.bin")).unwrap());
    }

    #[test]
    fn min_valid_model_bytes_boundary_is_ten_mib() {
        // Pin the threshold with a literal, not the `MIN_VALID_MODEL_BYTES`
        // constant — a test that reuses the constant cannot see it change.
        const TEN_MIB: u64 = 10 * 1024 * 1024;
        let file = tempfile::NamedTempFile::new().unwrap();
        file.as_file().set_len(TEN_MIB - 1).unwrap();
        assert!(
            !is_model_file_ready(file.path()),
            "one byte under 10 MiB must not be ready"
        );
        file.as_file().set_len(TEN_MIB).unwrap();
        assert!(
            is_model_file_ready(file.path()),
            "exactly 10 MiB must be ready"
        );
    }
}
