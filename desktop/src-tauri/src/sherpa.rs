//! The small Sherpa-ONNX bridge used by the closed ONNX registry entries.
//!
//! The heavy lifting is the upstream `sherpa-onnx` crate, which owns the C
//! handles through RAII types. What stays here is what that crate does not do:
//! the input validation the rest of this codebase relies on, the `SHERPA_*`
//! error vocabulary, and the mapping from a registry entry to the one config
//! field that selects a model family. Callers must validate the closed-registry
//! SHA-256 manifest before constructing a recognizer, because sherpa-onnx may
//! throw a foreign C++ exception for an incompatible graph.
//!
//! The recognizer never leaves the engine thread. The upstream types are marked
//! `Send + Sync`, so the wrappers here opt back out with a `PhantomData` — the
//! single-thread rule is checked by the compiler rather than by convention.

#[cfg(sotto_sherpa)]
mod gigaam;
#[cfg(sotto_sherpa)]
pub use gigaam::runtime_path as gigaam_runtime_path;
#[cfg(sotto_sherpa)]
pub(crate) use gigaam::{compact, export_ort};
mod qwen3;
mod stitching;

/// Reuse GigaAM results only for the same recording, model and language hint.
/// Neither supported GigaAM path consumes a vocabulary prompt.
pub(crate) struct EarlyFragments {
    model: String,
    language: Option<String>,
    multilingual: bool,
    offset: usize,
    detector: crate::vad::FragmentDetector,
    completed: Vec<(std::ops::Range<usize>, String)>,
    failed: bool,
}

impl EarlyFragments {
    pub(crate) fn new(model: String) -> Self {
        Self {
            model,
            language: None,
            multilingual: false,
            offset: 0,
            detector: Default::default(),
            completed: Vec::new(),
            failed: false,
        }
    }

    pub(crate) fn with_multilingual_hint(mut self, language: Option<&str>) -> Self {
        self.language = language.map(str::to_owned);
        self.multilingual = true;
        self
    }

    pub(crate) fn matches_hint(&self, language: Option<&str>) -> bool {
        self.language.as_deref() == language
    }

    pub(crate) fn next_start(&self, model: &str) -> Option<usize> {
        (!self.failed && self.model == model)
            .then(|| self.offset + self.completed.last().map_or(0, |(range, _)| range.end))
    }

    pub(crate) fn matches_offset(&self, offset: usize) -> bool {
        self.offset == offset
    }

    pub(crate) fn prepare(
        &mut self,
        start: usize,
        samples: &[f32],
        trim: bool,
        cancelled: impl Fn() -> bool,
        decode: impl FnOnce(&[f32]) -> Result<String, String>,
    ) {
        if start == 0 && trim {
            let offset = crate::vad::leading_trim(samples, self.multilingual, &cancelled);
            let Some(offset) = offset else {
                self.failed = true;
                return;
            };
            if offset > 0 {
                // Wait for a complete window starting at the first kept sample.
                self.offset = offset;
                return;
            }
        }
        let Some(len) = self.detector.advance(samples, cancelled) else {
            return;
        };
        // A failed speculative decode must not fail the dictation or move
        // the detector forward a second time over the same samples.
        self.failed = true;
        if let Ok(text) = decode(&samples[..len]) {
            let relative = start - self.offset;
            self.completed.push((relative..relative + len, text));
            self.failed = false;
        }
    }

    #[cfg(test)]
    pub(crate) fn for_model(&self, model: &str) -> &[(std::ops::Range<usize>, String)] {
        self.for_request(model, None)
    }

    pub(crate) fn for_request(
        &self,
        model: &str,
        language: Option<&str>,
    ) -> &[(std::ops::Range<usize>, String)] {
        if self.model == model && self.matches_hint(language) {
            &self.completed
        } else {
            &[]
        }
    }
}

#[cfg(sotto_sherpa)]
use std::marker::PhantomData;
#[cfg(sotto_sherpa)]
use std::path::Path;

/// Unknown vocabulary tokens are decoder metadata, including in live drafts.
/// Only a result that carried one is respaced: removing a token between words
/// would otherwise leave two spaces, while other decoder output stays as is.
#[cfg(any(sotto_sherpa, test))]
fn clean_recognized_text(text: String) -> String {
    if !text.contains("<unk>") {
        return text;
    }
    text.replace("<unk>", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(sotto_sherpa)]
const PROVIDER_CPU: &str = "cpu";
#[cfg(sotto_sherpa)]
const DECODING_GREEDY: &str = "greedy_search";
#[cfg(sotto_sherpa)]
const LANG_EN: &str = "en";
#[cfg(sotto_sherpa)]
const LANG_AUTO: &str = "auto";
/// Audio a streaming recognizer accepts per native call on a final pass.
#[cfg(sotto_sherpa)]
const FEED_PIECE_SECONDS: usize = 30;

#[cfg(sotto_sherpa)]
pub struct OfflineRecognizer {
    backend: OfflineBackend,
    qwen3: bool,
    _not_send: PhantomData<*const ()>,
}

#[cfg(sotto_sherpa)]
enum OfflineBackend {
    Sherpa(sherpa_onnx::OfflineRecognizer),
    Gigaam(gigaam::Recognizer),
}

/// The upstream recognizer has no `Debug`, and the engine's state does.
#[cfg(sotto_sherpa)]
impl std::fmt::Debug for OfflineRecognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OfflineRecognizer")
    }
}

/// Paths reach the C API as NUL-terminated strings, and the upstream wrapper
/// panics on an interior NUL rather than reporting it. Reject it here, where
/// there is an error type to report it with.
#[cfg(sotto_sherpa)]
fn path_string(path: &Path) -> Result<String, String> {
    let path = path
        .to_str()
        .ok_or("SHERPA_INVALID_PATH: invalid UTF-8")?
        .to_owned();
    if path.contains('\0') {
        return Err("SHERPA_INVALID_PATH: path contains NUL".to_string());
    }
    Ok(path)
}

/// Keep CPU workers available for capture and the desktop during recognition.
pub fn inference_threads(id: &str) -> i32 {
    let available = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    thread_budget(id, available)
}

fn thread_budget(id: &str, available: usize) -> i32 {
    // Keep at least two cores free when lifting the usual ceiling.
    // Higher thread counts can change quantized GigaAM output.
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) && available >= 14 {
        match id {
            "gigaam-v3" | "gigaam-multilingual-v2" => return 12,
            "gigaam-v4" => return 9,
            "parakeet-tdt-v3" | "parakeet-ultra" if available >= 15 => return 13,
            _ => {}
        }
    }
    available.min(8) as i32
}

#[cfg(sotto_sherpa)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum CpuProfile {
    Default,
    ShortWait,
    WindowsGigaamV3,
    GigaamV3,
    GigaamV4,
    Parakeet,
}

#[cfg(sotto_sherpa)]
impl CpuProfile {
    fn windows(limit: bool) -> Self {
        if cfg!(windows) && limit {
            Self::ShortWait
        } else {
            Self::Default
        }
    }

    fn cached(engine: crate::model::ModelEngine, id: &str, threads: i32) -> Self {
        if cfg!(windows) && engine == crate::model::ModelEngine::SherpaNemoCtc && id == "gigaam-v3"
        {
            return Self::WindowsGigaamV3;
        }
        Self::offline(engine, id, threads)
    }

    fn offline(engine: crate::model::ModelEngine, id: &str, threads: i32) -> Self {
        use crate::model::ModelEngine;
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) && threads > 1 {
            match (engine, id) {
                (ModelEngine::SherpaNemoCtc, "gigaam-v3") => return Self::GigaamV3,
                (ModelEngine::SherpaNemoCtc, "gigaam-v4") => return Self::GigaamV4,
                (ModelEngine::SherpaNemoTransducer, "parakeet-tdt-v3" | "parakeet-ultra") => {
                    return Self::Parakeet
                }
                _ => {}
            }
        }
        // Idle pools compete with whichever graph is currently decoding.
        Self::windows(match engine {
            ModelEngine::SherpaNemoTransducer => threads > 1,
            ModelEngine::SherpaMoonshine => threads == 8,
            _ => false,
        })
    }
}

/// Sherpa reads CPU options while constructing the recognizer. Keep the
/// file private and alive through creation, never in the models directory.
#[cfg(sotto_sherpa)]
fn cpu_options(
    provider: &mut Option<String>,
    cached: Option<crate::model::ModelEngine>,
    profile: CpuProfile,
) -> Result<Option<tempfile::NamedTempFile>, String> {
    use crate::model::ModelEngine;
    use std::io::Write;
    if cached.is_none() && profile == CpuProfile::Default {
        return Ok(None);
    }
    let mut options = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    if let Some(engine) = cached {
        // The provider file is shared by every graph. In particular, turning
        // off optimization for Qwen's uncached encoder changes its output.
        if matches!(
            engine,
            ModelEngine::SherpaNemoCtc
                | ModelEngine::SherpaNemoTransducer
                | ModelEngine::SherpaOmnilingualCtc
                | ModelEngine::SherpaSenseVoice
        ) {
            options
                .write_all(b"GraphOptimizationLevel=0\n")
                .map_err(|e| e.to_string())?;
        }
        options
            .write_all(
                concat!(
                    "SessionConfig.session.use_memory_mapped_ort_model=1\n",
                    "SessionConfig.session.use_ort_model_bytes_for_initializers=1\n",
                )
                .as_bytes(),
            )
            .map_err(|e| e.to_string())?;
    }
    match profile {
        CpuProfile::Default => (),
        // Replaying the compact v3 memory pattern retains an extra arena
        // allocation on the second long decode. Keep the CPU arena itself.
        CpuProfile::WindowsGigaamV3 => options
            .write_all(b"EnableMemPattern=0\n")
            .map_err(|e| e.to_string())?,
        CpuProfile::ShortWait => options
            .write_all(b"SessionConfig.session.intra_op.spin_duration_us=100\n")
            .map_err(|e| e.to_string())?,
        CpuProfile::GigaamV3 | CpuProfile::GigaamV4 | CpuProfile::Parakeet => {
            if cached.is_some() && matches!(profile, CpuProfile::GigaamV4 | CpuProfile::Parakeet) {
                // Skips the sequential buffer search. A per-session inter-op
                // pool of one would silently revert to the sequential planner.
                options
                    .write_all(
                        concat!(
                            "SessionConfig.session.execution_mode=parallel\n",
                            "SessionConfig.session.inter_op_num_threads=2\n",
                            "SessionConfig.session.inter_op.allow_spinning=0\n",
                        )
                        .as_bytes(),
                    )
                    .map_err(|e| e.to_string())?;
            }
            // Disabling all packing changes v4 convolution outputs.
            if profile == CpuProfile::GigaamV3 {
                options
                    .write_all(b"SessionConfig.session.disable_prepacking=1\n")
                    .map_err(|e| e.to_string())?;
            }
            options
                .write_all(
                    concat!(
                        "SessionConfig.session.force_spinning_stop=1\n",
                        "SessionConfig.session.intra_op.spin_duration_us=25\n",
                    )
                    .as_bytes(),
                )
                .map_err(|e| e.to_string())?;
        }
    }
    *provider = Some(format!(
        "cpu:{}",
        options.path().to_str().ok_or("Invalid options path")?
    ));
    Ok(Some(options))
}

#[cfg(sotto_sherpa)]
fn optional_cpu_options(
    provider: &mut Option<String>,
    profile: CpuProfile,
) -> Option<tempfile::NamedTempFile> {
    cpu_options(provider, None, profile).unwrap_or_else(|_| {
        log::warn!("custom CPU options unavailable, using default settings");
        None
    })
}

#[cfg(all(test, unix, sotto_sherpa))]
#[test]
fn rejects_lossy_paths() {
    use std::os::unix::ffi::OsStrExt;
    assert!(path_string(Path::new(std::ffi::OsStr::from_bytes(b"bad\xff"))).is_err());
}

#[cfg(sotto_sherpa)]
impl OfflineRecognizer {
    fn cached(
        files: &crate::model::BundleFiles,
        threads: i32,
        engine: crate::model::ModelEngine,
    ) -> Result<Self, String> {
        use crate::model::{ArtifactRole as R, ModelEngine};
        // The exporter links a separate Sherpa build. Use the same decoder
        // and feature extraction here as for the original catalog bundle.
        let (mut model, features) = match engine {
            ModelEngine::SherpaNemoCtc
            | ModelEngine::SherpaOmnilingualCtc
            | ModelEngine::SherpaSenseVoice => (
                Self::single_graph_config(
                    engine,
                    files.path(R::Model)?,
                    files.path(R::Tokens)?,
                    threads,
                )?,
                None,
            ),
            ModelEngine::SherpaNemoTransducer | ModelEngine::SherpaTransducer => (
                Self::catalog_transducer_config(engine, files, threads)?,
                Some((16_000, 80)),
            ),
            ModelEngine::SherpaQwen3Asr => {
                (Self::qwen3_config(files, threads)?, Some((16_000, 128)))
            }
            // These loaders accept ORT files directly with the original session options.
            _ => return Self::open(engine, files, threads),
        };
        let _options = cpu_options(
            &mut model.provider,
            Some(engine),
            CpuProfile::cached(engine, files.public_id, threads),
        )?;
        Self::create(model, features)
    }

    /// The single entry point for every sherpa family: the engine picks the
    /// constructor, file roles arrive from the manifest. Neither the engine
    /// thread nor the catalog knows how many graphs a given family consists of.
    pub fn open(
        engine: crate::model::ModelEngine,
        files: &crate::model::BundleFiles,
        num_threads: i32,
    ) -> Result<Self, String> {
        use crate::model::{ArtifactRole as R, ModelEngine};
        match engine {
            ModelEngine::Whisper | ModelEngine::TinyAsr => {
                Err(format!("SHERPA_WRONG_ENGINE: {}", engine.wire_name()))
            }
            ModelEngine::SherpaNemoCtc => Self::nemo_ctc_with_profile(
                files.path(R::Model)?,
                files.path(R::Tokens)?,
                num_threads,
                CpuProfile::offline(engine, files.public_id, num_threads),
            ),
            ModelEngine::SherpaTransducer | ModelEngine::SherpaNemoTransducer => {
                Self::open_transducer(engine, files, num_threads, None)
            }
            ModelEngine::SherpaCanary => Self::canary(
                files.path(R::Encoder)?,
                files.path(R::Decoder)?,
                files.path(R::Tokens)?,
                num_threads,
            ),
            ModelEngine::SherpaMoonshine => Self::moonshine(
                files.path(R::Preprocessor)?,
                files.path(R::Encoder)?,
                files.path(R::UncachedDecoder)?,
                files.path(R::CachedDecoder)?,
                files.path(R::Tokens)?,
                num_threads,
            ),
            ModelEngine::SherpaSenseVoice => {
                Self::sense_voice(files.path(R::Model)?, files.path(R::Tokens)?, num_threads)
            }
            ModelEngine::SherpaOmnilingualCtc => {
                Self::omnilingual(files.path(R::Model)?, files.path(R::Tokens)?, num_threads)
            }
            ModelEngine::SherpaQwen3Asr => {
                Self::create(Self::qwen3_config(files, num_threads)?, Some((16_000, 128)))
            }
            ModelEngine::SherpaGigaamRnnt => Ok(Self {
                backend: OfflineBackend::Gigaam(gigaam::Recognizer::open(files, num_threads)?),
                qwen3: false,
                _not_send: PhantomData,
            }),
            ModelEngine::SherpaStreamingTransducer => {
                Err("SHERPA_WRONG_ENGINE: streaming models need the online recognizer".to_string())
            }
        }
    }

    /// NeMo Canary: encoder and decoder plus a language pair.
    ///
    /// `src_lang`/`tgt_lang` are set when the recognizer is created rather than
    /// per transcription, so the model's language is pinned to English here —
    /// changing it would require reloading the model. `use_pnc` turns on
    /// punctuation and capitalisation; without it the text arrives as one
    /// continuous string.
    pub fn canary(
        encoder_path: &Path,
        decoder_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        check_threads(num_threads)?;
        let model_config = sherpa_onnx::OfflineModelConfig {
            canary: sherpa_onnx::OfflineCanaryModelConfig {
                encoder: Some(path_string(encoder_path)?),
                decoder: Some(path_string(decoder_path)?),
                src_lang: Some(LANG_EN.to_string()),
                tgt_lang: Some(LANG_EN.to_string()),
                use_pnc: true,
            },
            ..common_model_config(path_string(tokens_path)?, num_threads)
        };
        Self::create(model_config, None)
    }

    /// Moonshine: a preprocessor, an encoder and a decoder in two forms —
    /// cached and not. The first decoding step goes through the "cold" graph,
    /// the rest through the cached one; sherpa switches between them itself.
    pub fn moonshine(
        preprocessor_path: &Path,
        encoder_path: &Path,
        uncached_decoder_path: &Path,
        cached_decoder_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        check_threads(num_threads)?;
        let mut model_config = sherpa_onnx::OfflineModelConfig {
            moonshine: sherpa_onnx::OfflineMoonshineModelConfig {
                preprocessor: Some(path_string(preprocessor_path)?),
                encoder: Some(path_string(encoder_path)?),
                uncached_decoder: Some(path_string(uncached_decoder_path)?),
                cached_decoder: Some(path_string(cached_decoder_path)?),
                // Newer sherpa releases accept a single merged decoder graph
                // instead. The catalog ships the two-graph export.
                merged_decoder: None,
            },
            ..common_model_config(path_string(tokens_path)?, num_threads)
        };
        let _options = optional_cpu_options(
            &mut model_config.provider,
            CpuProfile::offline(crate::model::ModelEngine::SherpaMoonshine, "", num_threads),
        );
        Self::create(model_config, None)
    }

    /// SenseVoice: a single graph and a token table, like NeMo CTC, but with its
    /// own config field. `auto` leaves language detection to the model itself;
    /// `use_itn` enables inverse normalisation — numbers and dates arrive as
    /// digits rather than words.
    pub fn sense_voice(
        model_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        Self::create(
            Self::single_graph_config(
                crate::model::ModelEngine::SherpaSenseVoice,
                model_path,
                tokens_path,
                num_threads,
            )?,
            None,
        )
    }

    /// Omnilingual ASR: one CTC graph plus its token table, shaped exactly
    /// like NeMo CTC but selected by its own config field. It has no language
    /// setting at all — the token table spans every language it knows, and
    /// which one was spoken is decided by the decoding itself.
    pub fn omnilingual(
        model_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        Self::create(
            Self::single_graph_config(
                crate::model::ModelEngine::SherpaOmnilingualCtc,
                model_path,
                tokens_path,
                num_threads,
            )?,
            None,
        )
    }

    /// NeMo CTC (GigaAM): one graph plus its token table.
    pub fn nemo_ctc(
        model_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        Self::nemo_ctc_with_profile(model_path, tokens_path, num_threads, CpuProfile::Default)
    }

    fn nemo_ctc_with_profile(
        model_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
        profile: CpuProfile,
    ) -> Result<Self, String> {
        let mut model = Self::single_graph_config(
            crate::model::ModelEngine::SherpaNemoCtc,
            model_path,
            tokens_path,
            num_threads,
        )?;
        let _options = optional_cpu_options(&mut model.provider, profile);
        Self::create(model, None)
    }

    fn single_graph_config(
        engine: crate::model::ModelEngine,
        model_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<sherpa_onnx::OfflineModelConfig, String> {
        use crate::model::ModelEngine;
        check_threads(num_threads)?;
        let mut config = common_model_config(path_string(tokens_path)?, num_threads);
        let model = Some(path_string(model_path)?);
        match engine {
            ModelEngine::SherpaNemoCtc => config.nemo_ctc.model = model,
            ModelEngine::SherpaOmnilingualCtc => config.omnilingual.model = model,
            ModelEngine::SherpaSenseVoice => {
                config.sense_voice.model = model;
                config.sense_voice.language = Some(LANG_AUTO.to_string());
                config.sense_voice.use_itn = true;
            }
            _ => return Err("SHERPA_WRONG_ENGINE: expected a single graph".into()),
        }
        Ok(config)
    }

    fn qwen3_config(
        files: &crate::model::BundleFiles,
        num_threads: i32,
    ) -> Result<sherpa_onnx::OfflineModelConfig, String> {
        use crate::model::ArtifactRole as R;
        check_threads(num_threads)?;
        // The tokenizer lives alongside the graphs. Keeping the bundle flat
        // preserves the downloader's verified staging and atomic publication.
        let tokenizer = files
            .path(R::TokenizerVocab)?
            .parent()
            .ok_or_else(|| "SHERPA_INVALID_PATH: tokenizer has no parent".to_string())?;
        for role in [R::TokenizerMerges, R::TokenizerConfig] {
            if files.path(role)?.parent() != Some(tokenizer) {
                return Err("SHERPA_INVALID_PATH: tokenizer files must share a directory".into());
            }
        }
        Ok(sherpa_onnx::OfflineModelConfig {
            qwen3_asr: sherpa_onnx::OfflineQwen3ASRModelConfig {
                conv_frontend: Some(path_string(files.path(R::ConvFrontend)?)?),
                encoder: Some(path_string(files.path(R::Encoder)?)?),
                decoder: Some(path_string(files.path(R::Decoder)?)?),
                tokenizer: Some(path_string(tokenizer)?),
                // This pinned decoder has a dynamic KV-cache axis. Leave room
                // for 25 s of audio, bounded hints and generated text together.
                max_total_len: 2048,
                max_new_tokens: 512,
                ..Default::default()
            },
            num_threads,
            provider: Some(PROVIDER_CPU.to_string()),
            ..Default::default()
        })
    }

    /// An explicit family avoids opening the entire encoder for type detection.
    /// The NeMo decoder still reads the TDT flag and feature dimensions itself.
    pub fn open_transducer(
        engine: crate::model::ModelEngine,
        files: &crate::model::BundleFiles,
        num_threads: i32,
        beam_size: Option<i32>,
    ) -> Result<Self, String> {
        let mut config = Self::catalog_transducer_config(engine, files, num_threads)?;
        let _options = optional_cpu_options(
            &mut config.provider,
            CpuProfile::offline(engine, files.public_id, num_threads),
        );
        Self::create_with_beam(config, Some((16_000, 80)), beam_size)
    }

    fn catalog_transducer_config(
        engine: crate::model::ModelEngine,
        files: &crate::model::BundleFiles,
        num_threads: i32,
    ) -> Result<sherpa_onnx::OfflineModelConfig, String> {
        use crate::model::{ArtifactRole as R, ModelEngine};
        let model_type = match engine {
            ModelEngine::SherpaTransducer => "transducer",
            ModelEngine::SherpaNemoTransducer => "nemo_transducer",
            _ => return Err("SHERPA_WRONG_ENGINE: expected an offline transducer".into()),
        };
        let mut config = Self::transducer_config(
            files.path(R::Encoder)?,
            files.path(R::Decoder)?,
            files.path(R::Joiner)?,
            files.path(R::Tokens)?,
            num_threads,
        )?;
        config.model_type = Some(model_type.into());
        Ok(config)
    }

    /// Raw paths lack a catalog family, so let Sherpa inspect the encoder.
    pub fn transducer(
        encoder_path: &Path,
        decoder_path: &Path,
        joiner_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<Self, String> {
        Self::transducer_with_beam(
            encoder_path,
            decoder_path,
            joiner_path,
            tokens_path,
            num_threads,
            None,
        )
    }

    /// Explicit evaluation override. Normal application constructors stay greedy.
    pub fn transducer_with_beam(
        encoder_path: &Path,
        decoder_path: &Path,
        joiner_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
        beam_size: Option<i32>,
    ) -> Result<Self, String> {
        let config = Self::transducer_config(
            encoder_path,
            decoder_path,
            joiner_path,
            tokens_path,
            num_threads,
        )?;
        Self::create_with_beam(config, Some((16_000, 80)), beam_size)
    }

    fn transducer_config(
        encoder_path: &Path,
        decoder_path: &Path,
        joiner_path: &Path,
        tokens_path: &Path,
        num_threads: i32,
    ) -> Result<sherpa_onnx::OfflineModelConfig, String> {
        check_threads(num_threads)?;
        Ok(sherpa_onnx::OfflineModelConfig {
            transducer: sherpa_onnx::OfflineTransducerModelConfig {
                encoder: Some(path_string(encoder_path)?),
                decoder: Some(path_string(decoder_path)?),
                joiner: Some(path_string(joiner_path)?),
            },
            ..common_model_config(path_string(tokens_path)?, num_threads)
        })
    }

    /// # Panics
    /// Never: `create` reports a null recognizer as an error.
    fn create(
        model_config: sherpa_onnx::OfflineModelConfig,
        feat_config: Option<(i32, i32)>,
    ) -> Result<Self, String> {
        Self::create_with_beam(model_config, feat_config, None)
    }

    fn create_with_beam(
        model_config: sherpa_onnx::OfflineModelConfig,
        feat_config: Option<(i32, i32)>,
        beam_size: Option<i32>,
    ) -> Result<Self, String> {
        if beam_size.is_some_and(|size| !(1..=8).contains(&size)) {
            return Err("SHERPA_INVALID_BEAM: beam size must be in 1..=8".into());
        }
        let qwen3 = model_config.qwen3_asr.conv_frontend.is_some();
        let mut config = sherpa_onnx::OfflineRecognizerConfig {
            model_config,
            decoding_method: Some(DECODING_GREEDY.to_string()),
            ..Default::default()
        };
        if let Some(size) = beam_size {
            config.decoding_method = Some("modified_beam_search".into());
            config.max_active_paths = size;
        }
        // `None` means the zeroed feature config every family except the
        // transducer was created with before this crate owned the C calls —
        // those models carry their own front end and read this back. The
        // remaining defaults (`max_active_paths`, `blank_penalty`, the LM) are
        // inert under greedy decoding with no LM configured.
        let (sample_rate, feature_dim) = feat_config.unwrap_or((0, 0));
        config.feat_config.sample_rate = sample_rate;
        config.feat_config.feature_dim = feature_dim;

        let recognizer = sherpa_onnx::OfflineRecognizer::create(&config)
            .ok_or_else(|| "SHERPA_CREATE_FAILED: offline recognizer returned null".to_string())?;
        Ok(Self {
            backend: OfflineBackend::Sherpa(recognizer),
            qwen3,
            _not_send: PhantomData,
        })
    }

    pub fn transcribe(&mut self, sample_rate: u32, samples: &[f32]) -> Result<String, String> {
        self.transcribe_with_context(sample_rate, samples, None, None)
    }

    fn transcribe_with_context(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
        language: Option<&str>,
        hotwords: Option<&str>,
    ) -> Result<String, String> {
        validate_audio(sample_rate, samples)?;
        if samples.is_empty() {
            return Ok(String::new());
        }

        let recognizer = match &mut self.backend {
            OfflineBackend::Sherpa(recognizer) => recognizer,
            OfflineBackend::Gigaam(recognizer) => {
                return recognizer
                    .transcribe(sample_rate, samples, language)
                    .map(clean_recognized_text);
            }
        };
        // A `SHERPA_STREAM_FAILED` used to guard this: the C API can hand back
        // a null stream, and the old code checked for it. `create_stream` wraps
        // the pointer without checking and keeps it private, so the check is
        // gone — not dropped by choice. If the C call ever does return null,
        // the next line dereferences it inside the DLL instead of reporting it.
        let stream = recognizer.create_stream();
        if self.qwen3 {
            if let Some(language) = language.and_then(qwen3::language_name) {
                stream.set_option("language", language);
            }
            if let Some(hotwords) = hotwords {
                stream.set_option("hotwords", hotwords);
            }
        }
        stream.accept_waveform(sample_rate as i32, samples);
        recognizer.decode(&stream);
        stream
            .get_result()
            .map(|result| clean_recognized_text(result.text))
            .ok_or_else(|| "SHERPA_RESULT_FAILED: offline result returned null".to_string())
    }
}

/// Every field a family does not use must stay unset: sherpa-onnx picks the
/// implementation by the first non-empty model field.
#[cfg(sotto_sherpa)]
fn common_model_config(tokens: String, num_threads: i32) -> sherpa_onnx::OfflineModelConfig {
    sherpa_onnx::OfflineModelConfig {
        tokens: Some(tokens),
        num_threads,
        debug: false,
        provider: Some(PROVIDER_CPU.to_string()),
        ..Default::default()
    }
}

/// A recognizer holds native state the engine keeps on one thread. The
/// upstream types are marked `Send + Sync`, so nothing but the `PhantomData` in
/// these wrappers stops one from being moved across threads — assert at compile
/// time that it is still doing its job.
///
/// Inherent items win over trait items when their bounds hold, so `SEND` reads
/// `true` only for a type that really is `Send`. The `u32` line is the control:
/// if the trick ever stopped resolving that way, it would fail first, instead of
/// quietly passing everything.
#[cfg(sotto_sherpa)]
const _: () = {
    struct IsSend<T>(PhantomData<T>);

    trait Fallback {
        const SEND: bool = false;
    }

    impl<T> Fallback for IsSend<T> {}

    impl<T: Send> IsSend<T> {
        const SEND: bool = true;
    }

    assert!(IsSend::<u32>::SEND);
    assert!(!IsSend::<OfflineRecognizer>::SEND);
    assert!(!IsSend::<OnlineRecognizer>::SEND);
    assert!(!IsSend::<SherpaRecognizer>::SEND);
};

/// Checks common to both recognizers. sherpa does not check for NaN in the
/// buffer and answers incompatible input by crashing the process, so the audio
/// is inspected before the C boundary.
#[cfg(sotto_sherpa)]
fn validate_audio(sample_rate: u32, samples: &[f32]) -> Result<(), String> {
    if sample_rate == 0 || sample_rate > i32::MAX as u32 {
        return Err(format!("SHERPA_INVALID_SAMPLE_RATE: {sample_rate}"));
    }
    if samples.len() > i32::MAX as usize {
        return Err("SHERPA_AUDIO_TOO_LARGE: sample buffer exceeds C API limit".to_string());
    }
    if samples.iter().any(|sample| !sample.is_finite()) {
        return Err("SHERPA_INVALID_AUDIO: sample buffer contains NaN or infinity".to_string());
    }
    Ok(())
}

#[cfg(sotto_sherpa)]
fn check_threads(num_threads: i32) -> Result<(), String> {
    if num_threads <= 0 {
        return Err("SHERPA_INVALID_THREADS: num_threads must be positive".to_string());
    }
    Ok(())
}

/// Keep the engine command surface cross-platform while making the
/// unsupported native runtime explicit. The bundle registry is empty on these
/// targets, so this is a defensive error path rather than a user-visible
/// model option.
#[cfg(not(sotto_sherpa))]
#[derive(Debug)]
pub struct OfflineRecognizer;

#[cfg(not(sotto_sherpa))]
const UNSUPPORTED: &str = "SHERPA_UNSUPPORTED_PLATFORM: no ONNX runtime for this target";

#[cfg(not(sotto_sherpa))]
impl OfflineRecognizer {
    pub fn open(
        _engine: crate::model::ModelEngine,
        _files: &crate::model::BundleFiles,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn nemo_ctc(
        _model_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn canary(
        _encoder_path: &std::path::Path,
        _decoder_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn moonshine(
        _preprocessor_path: &std::path::Path,
        _encoder_path: &std::path::Path,
        _uncached_decoder_path: &std::path::Path,
        _cached_decoder_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn sense_voice(
        _model_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn omnilingual(
        _model_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn transducer(
        _encoder_path: &std::path::Path,
        _decoder_path: &std::path::Path,
        _joiner_path: &std::path::Path,
        _tokens_path: &std::path::Path,
        _num_threads: i32,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn transcribe(&mut self, _sample_rate: u32, _samples: &[f32]) -> Result<String, String> {
        Err(UNSUPPORTED.to_string())
    }

    fn transcribe_with_context(
        &mut self,
        _sample_rate: u32,
        _samples: &[f32],
        _language: Option<&str>,
        _hotwords: Option<&str>,
    ) -> Result<String, String> {
        Err(UNSUPPORTED.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gigaam_cpu_budget_leaves_room_for_the_desktop() {
        let apple = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        for (id, budget) in [
            ("gigaam-v3", 12),
            ("gigaam-v4", 9),
            ("gigaam-multilingual-v2", 12),
        ] {
            for available in [1, 4, 8, 10, 12, 13] {
                assert_eq!(thread_budget(id, available), available.min(8) as i32);
            }
            for available in [14, 15, 16, 24] {
                assert_eq!(thread_budget(id, available), if apple { budget } else { 8 });
            }
        }
        for id in ["gigaam-multilingual", "gigaam-multilingual-large", "turbo"] {
            assert_eq!(thread_budget(id, 15), 8);
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn offline_parakeet_uses_bounded_threads_and_fast_cache_planning() {
        use crate::model::ModelEngine::{SherpaNemoTransducer, SherpaTransducer};
        let apple = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        for (engine, id, eligible) in [
            (SherpaNemoTransducer, "parakeet-tdt-v3", true),
            (SherpaNemoTransducer, "parakeet-tdt-v2-en", false),
            (SherpaNemoTransducer, "parakeet-ultra", true),
            (SherpaTransducer, "parakeet-ultra", false),
            (SherpaTransducer, "parakeet-tdt-v3", false),
        ] {
            for available in [1, 8, 12, 14, 15, 16, 24] {
                let threads = thread_budget(id, available);
                let expected = match id {
                    "parakeet-tdt-v3" if apple && available >= 15 => 13,
                    "parakeet-ultra" if apple && available >= 15 => 13,
                    _ => available.min(8) as i32,
                };
                assert_eq!(threads, expected);
                for cached in [false, true] {
                    let mut provider = Some("cpu".to_owned());
                    let options = cpu_options(
                        &mut provider,
                        cached.then_some(engine),
                        CpuProfile::offline(engine, id, threads),
                    )
                    .unwrap();
                    let settings = options
                        .map(|file| std::fs::read_to_string(file.path()).unwrap())
                        .unwrap_or_default();
                    let tuned = apple && eligible && threads > 1;
                    for name in [
                        "session.force_spinning_stop=1",
                        "session.intra_op.spin_duration_us=25",
                    ] {
                        assert_eq!(settings.contains(name), tuned);
                    }
                    assert!(!settings.contains("session.disable_prepacking=1"));
                    for name in [
                        "session.execution_mode=parallel",
                        "session.inter_op_num_threads=2",
                        "session.inter_op.allow_spinning=0",
                    ] {
                        assert_eq!(settings.contains(name), tuned && cached);
                    }
                    assert_eq!(
                        settings.contains("session.use_memory_mapped_ort_model=1"),
                        cached
                    );
                    let windows = cfg!(windows) && engine == SherpaNemoTransducer && threads > 1;
                    assert_eq!(
                        settings.contains("session.intra_op.spin_duration_us=100"),
                        windows
                    );
                }
            }
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn gigaam_cpu_options_are_scoped_to_the_tested_bundles() {
        use crate::model::ModelEngine::SherpaNemoCtc;
        let apple = cfg!(all(target_os = "macos", target_arch = "aarch64"));
        for (id, threads, tuned) in [
            ("gigaam-v3", 12, apple),
            ("gigaam-v3", 8, apple),
            ("gigaam-v4", 9, apple),
            ("gigaam-v4", 8, apple),
            ("gigaam-v4", 1, false),
            ("gigaam-v3", 1, false),
            ("gigaam-multilingual", 12, false),
            ("gigaam-multilingual-large", 12, false),
        ] {
            for cached in [false, true] {
                let mut model = common_model_config("tokens.txt".into(), threads);
                let options = cpu_options(
                    &mut model.provider,
                    cached.then_some(SherpaNemoCtc),
                    if cached {
                        CpuProfile::cached(SherpaNemoCtc, id, threads)
                    } else {
                        CpuProfile::offline(SherpaNemoCtc, id, threads)
                    },
                )
                .unwrap();
                if !tuned && !cached {
                    assert!(options.is_none());
                    assert_eq!(model.provider.as_deref(), Some("cpu"));
                    continue;
                }
                let path = Path::new(
                    model
                        .provider
                        .as_deref()
                        .unwrap()
                        .strip_prefix("cpu:")
                        .unwrap(),
                );
                let settings = std::fs::read_to_string(path).unwrap();
                assert_eq!(
                    settings.lines().any(|line| line == "EnableMemPattern=0"),
                    cfg!(windows) && cached && id == "gigaam-v3"
                );
                assert_eq!(
                    settings.contains("session.disable_prepacking=1"),
                    tuned && id == "gigaam-v3"
                );
                for key in [
                    "session.execution_mode=parallel",
                    "session.inter_op_num_threads=2",
                    "session.inter_op.allow_spinning=0",
                ] {
                    assert_eq!(
                        settings
                            .lines()
                            .any(|line| line == format!("SessionConfig.{key}")),
                        tuned && cached && id == "gigaam-v4"
                    );
                }
                for key in [
                    "session.force_spinning_stop=1",
                    "session.intra_op.spin_duration_us=25",
                ] {
                    assert_eq!(
                        settings
                            .lines()
                            .any(|line| line == format!("SessionConfig.{key}")),
                        tuned
                    );
                }
                assert_eq!(
                    settings.contains("session.use_memory_mapped_ort_model=1"),
                    cached
                );
                assert_eq!(
                    settings.contains("session.use_ort_model_bytes_for_initializers=1"),
                    cached
                );
                assert_eq!(settings.contains("GraphOptimizationLevel=0"), cached);
                drop(options);
                assert!(!path.exists());
            }
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn offline_config_preserves_token_file_and_cpu_thread_budget() {
        let config = common_model_config("fixture/tokens.txt".into(), 3);
        assert_eq!(config.tokens.as_deref(), Some("fixture/tokens.txt"));
        assert_eq!(config.num_threads, 3);
        assert_eq!(config.provider.as_deref(), Some("cpu"));
        assert!(!config.debug);
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn offline_session_settings_preserve_cache_mapping_and_expire_after_open() {
        use crate::model::ModelEngine::{
            SherpaMoonshine, SherpaNemoCtc, SherpaNemoTransducer, SherpaOmnilingualCtc,
            SherpaSenseVoice, SherpaTransducer,
        };
        for (engine, threads, cached, limit) in [
            (SherpaNemoTransducer, 8, false, true),
            (SherpaNemoTransducer, 8, true, true),
            (SherpaNemoTransducer, 1, false, false),
            (SherpaTransducer, 8, false, false),
            (SherpaNemoCtc, 8, true, false),
            (SherpaSenseVoice, 8, true, false),
            (SherpaOmnilingualCtc, 8, true, false),
            (SherpaNemoCtc, 8, false, false),
            (SherpaMoonshine, 8, false, true),
            (SherpaMoonshine, 4, false, false),
        ] {
            let mut model = common_model_config("tokens.txt".into(), threads);
            let options = cpu_options(
                &mut model.provider,
                cached.then_some(engine),
                CpuProfile::offline(engine, "", threads),
            )
            .unwrap();
            let provider = model.provider.as_deref().unwrap();
            let limit = cfg!(windows) && limit;
            if !cached && !limit {
                assert!(options.is_none());
                assert_eq!(provider, "cpu");
                continue;
            }
            let path = Path::new(provider.strip_prefix("cpu:").unwrap());
            let settings = std::fs::read_to_string(path).unwrap();
            assert_eq!(
                settings
                    .lines()
                    .any(|s| s == "SessionConfig.session.intra_op.spin_duration_us=100"),
                limit
            );
            assert_eq!(
                settings
                    .lines()
                    .any(|s| s == "SessionConfig.session.use_memory_mapped_ort_model=1"),
                cached
            );
            assert_eq!(
                settings.lines().any(|s| s == "GraphOptimizationLevel=0"),
                cached
            );
            drop(options);
            assert!(!path.exists());
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn mapped_qwen_and_streaming_parakeet_keep_onnx_optimizations() {
        use crate::model::ModelEngine::{SherpaQwen3Asr, SherpaStreamingTransducer};
        for engine in [SherpaQwen3Asr, SherpaStreamingTransducer] {
            let mut provider = Some(PROVIDER_CPU.to_string());
            let options = cpu_options(&mut provider, Some(engine), CpuProfile::Default)
                .unwrap()
                .unwrap();
            let settings = std::fs::read_to_string(options.path()).unwrap();
            assert!(settings.contains("session.use_memory_mapped_ort_model=1"));
            assert!(settings.contains("session.use_ort_model_bytes_for_initializers=1"));
            assert!(!settings.contains("GraphOptimizationLevel"));
        }
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn streaming_model_selection_is_independent_of_cpu_scheduling() {
        for (name, threads, model_type, limit) in [
            ("nemotron-streaming", 8, None, true),
            ("nemotron-streaming", 4, None, true),
            ("nemotron-streaming", 2, None, false),
            ("parakeet-streaming-en", 8, None, true),
            ("parakeet-streaming-en", 4, None, false),
            ("zipformer-ru-streaming", 8, Some("zipformer2"), true),
            ("zipformer-ru-streaming", 4, Some("zipformer2"), false),
            ("zipformer-ru-streaming", 2, None, false),
        ] {
            let mut model = sherpa_onnx::OnlineModelConfig {
                num_threads: threads,
                provider: Some(PROVIDER_CPU.to_string()),
                ..Default::default()
            };
            let file = OnlineRecognizer::session_options(&mut model, name, false).unwrap();
            assert_eq!(model.model_type.as_deref(), model_type);
            if cfg!(windows) && limit {
                let path = file.unwrap();
                assert_eq!(
                    model.provider.unwrap(),
                    format!("cpu:{}", path.path().display())
                );
                assert_eq!(
                    std::fs::read_to_string(path.path()).unwrap(),
                    "SessionConfig.session.intra_op.spin_duration_us=100\n"
                );
            } else {
                assert!(file.is_none());
                assert_eq!(model.provider.as_deref(), Some("cpu"));
            }
        }
    }

    #[test]
    fn recognized_text_removes_unknown_tokens_without_stripping_user_markup() {
        for (input, expected) in [
            ("<unk>Драфт<unk>.", "Драфт."),
            ("<unk>Hello<unk>, world!", "Hello, world!"),
            ("  <unk><unk>  ", ""),
            ("Слово <unk> слово", "Слово слово"),
            ("Текст <draft> и unknown", "Текст <draft> и unknown"),
            ("  Ordinary text.  ", "  Ordinary text.  "),
        ] {
            assert_eq!(clean_recognized_text(input.into()), expected);
        }
    }

    #[test]
    fn bounded_offline_decode_keeps_all_samples_and_does_not_recheck_punctuation() {
        let audio = vec![0.01; 51 * 16_000 + 17];
        let mut seen = 0;
        let mut calls = 0;
        let text = transcribe_segments(
            &audio,
            false,
            crate::vad::FRAGMENT_SECONDS,
            &[],
            None,
            || false,
            |fragment| {
                assert!(fragment.len() <= 25 * 16_000);
                seen += fragment.len();
                calls += 1;
                Ok("Остались новые Записи для проверки".into())
            },
        )
        .unwrap();
        assert_eq!(seen, audio.len());
        assert_eq!(calls, 3);
        assert_eq!(text.matches("Записи").count(), 3);
        let mut decoded = false;
        assert!(transcribe_segments(
            &audio,
            false,
            crate::vad::FRAGMENT_SECONDS,
            &[],
            None,
            || true,
            |_| {
                decoded = true;
                Ok(String::new())
            }
        )
        .is_err());
        assert!(!decoded);
    }

    #[test]
    fn longform_keeps_repeated_words_and_discards_partial_results_on_failure() {
        let audio = vec![0.0; 51 * 16_000];
        let mut count = 0;
        let text = transcribe_gigaam_segments(
            &audio,
            || false,
            |_| {
                count += 1;
                Ok(" да ".to_owned())
            },
        )
        .unwrap();
        assert_eq!(count, 3);
        assert_eq!(text, "да да да");
        let mut count = 0;
        let result = transcribe_gigaam_segments(
            &audio,
            || false,
            |_| {
                count += 1;
                if count == 2 {
                    Err("synthetic inference failure".into())
                } else {
                    Ok("prefix".into())
                }
            },
        );
        assert_eq!(result.unwrap_err(), "synthetic inference failure");
    }

    #[test]
    fn longform_cancellation_does_not_deliver_an_incomplete_transcript() {
        let cancelled = std::cell::Cell::new(false);
        let audio = vec![0.0; 51 * 16_000];
        let result = transcribe_gigaam_segments(
            &audio,
            || cancelled.get(),
            |_| {
                cancelled.set(true);
                Ok("partial result".into())
            },
        );
        assert!(result.unwrap_err().contains("cancelled"));
    }

    #[test]
    fn cancellation_during_longform_detection_never_starts_native_decode() {
        let checks = std::cell::Cell::new(0);
        let mut decoded = false;
        let audio = vec![0.0; 26 * 16_000];
        let result = transcribe_gigaam_segments(
            &audio,
            || {
                checks.set(checks.get() + 1);
                checks.get() >= 12
            },
            |_| {
                decoded = true;
                Ok("must not be decoded".into())
            },
        );
        assert!(result.unwrap_err().contains("cancelled"));
        assert!(!decoded);
        assert_eq!(checks.get(), 12);
    }

    #[test]
    fn early_multilingual_uses_only_matching_language_and_range() {
        let audio = vec![0.0; 31 * 16000];
        let model = "gigaam-multilingual-v2";
        let mut early = EarlyFragments::new(model.to_owned()).with_multilingual_hint(Some("ru"));
        early.prepare(0, &audio, false, || false, |_| Ok("first".into()));
        let mut calls = 0;
        for (lang, expected, total) in [
            (Some("ru"), "first tail", 1),
            (None, "tail tail", 3),
            (Some("en"), "tail tail", 5),
        ] {
            let result = transcribe_segments(
                &audio,
                false,
                25,
                early.for_request(model, lang),
                None,
                || false,
                |_| {
                    calls += 1;
                    Ok("tail".into())
                },
            )
            .unwrap();
            assert_eq!(result, expected);
            assert_eq!(calls, total);
        }
        let result = transcribe_segments(
            &audio[..24 * 16000],
            false,
            25,
            early.for_request(model, Some("ru")),
            None,
            || false,
            |_| Ok("whole".into()),
        )
        .unwrap();
        assert_eq!(result, "whole");
    }

    #[test]
    fn early_ctc_reuses_only_the_same_cut_and_still_checks_the_seam() {
        let audio = vec![0.0; 31 * 16_000];
        let mut early = EarlyFragments::new("gigaam-v4".into());
        early.prepare(0, &audio, false, || false, |_| Ok("Остались новые".into()));
        assert!(early.for_model("gigaam-v3").is_empty());
        let first = early.next_start("gigaam-v4").unwrap();
        assert!(first > 0);
        let prepared = early.for_model("gigaam-v4");
        let mut calls = Vec::new();
        let result = transcribe_segments(
            &audio,
            true,
            crate::vad::FRAGMENT_SECONDS,
            prepared,
            None,
            || false,
            |part| {
                calls.push(part.len());
                Ok(if calls.len() == 1 {
                    "Записи для проверки."
                } else {
                    "Остались новые записи для проверки"
                }
                .into())
            },
        )
        .unwrap();
        assert_eq!(result, "Остались новые записи для проверки.");
        assert_eq!(calls, [audio.len() - first, 8 * 16_000]);

        // Trimming the tail can turn the recording back into one utterance.
        let shorter = &audio[..24 * 16_000];
        let result = transcribe_segments(
            shorter,
            true,
            crate::vad::FRAGMENT_SECONDS,
            prepared,
            None,
            || false,
            |part| {
                assert_eq!(part.len(), shorter.len());
                Ok("Целая фраза".into())
            },
        )
        .unwrap();
        assert_eq!(result, "Целая фраза");
    }

    #[test]
    fn early_failure_retries_on_stop_and_cancellation_does_not_decode() {
        let audio = vec![0.0; 26 * 16_000];
        let mut early = EarlyFragments::new("gigaam-v4".into());
        early.prepare(0, &audio, false, || true, |_| panic!("cancelled"));
        early.prepare(
            0,
            &audio,
            false,
            || false,
            |_| Err("synthetic failure".into()),
        );
        assert!(early.next_start("gigaam-v4").is_none());
        let mut seen = 0;
        let result = transcribe_segments(
            &audio,
            true,
            crate::vad::FRAGMENT_SECONDS,
            early.for_model("gigaam-v4"),
            None,
            || false,
            |part| {
                seen += part.len();
                Ok("да".into())
            },
        )
        .unwrap();
        assert_eq!(seen, audio.len());
        assert_eq!(result, "да да");
    }

    #[test]
    fn longform_rechecks_the_seam_without_replacing_recognized_words() {
        let audio = vec![0.0; 26 * 16_000];
        for (context, expected) in [
            (
                Ok("Остались новые записи для проверки"),
                "Остались новые записи для проверки.",
            ),
            (
                Ok("Остались старые записи для проверки"),
                "Остались новые Записи для проверки.",
            ),
            (
                Err("synthetic context failure"),
                "Остались новые Записи для проверки.",
            ),
        ] {
            let mut responses =
                [Ok("Остались новые"), Ok("Записи для проверки."), context].into_iter();
            let text = transcribe_gigaam_segments(
                &audio,
                || false,
                |_| {
                    responses
                        .next()
                        .unwrap()
                        .map(str::to_owned)
                        .map_err(str::to_owned)
                },
            )
            .unwrap();
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn cancellation_during_boundary_recheck_discards_the_entire_result() {
        let cancelled = std::cell::Cell::new(false);
        let audio = vec![0.0; 26 * 16_000];
        let mut calls = 0;
        let result = transcribe_gigaam_segments(
            &audio,
            || cancelled.get(),
            |_| {
                calls += 1;
                match calls {
                    1 => Ok("Остались новые".into()),
                    2 => Ok("Записи для проверки.".into()),
                    _ => {
                        cancelled.set(true);
                        Ok("Остались новые записи для проверки".into())
                    }
                }
            },
        );
        assert!(result.unwrap_err().contains("cancelled"));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn rejects_invalid_thread_count_before_ffi() {
        let err = OfflineRecognizer::nemo_ctc(Path::new("model.onnx"), Path::new("tokens.txt"), 0)
            .unwrap_err();
        assert!(err.contains("SHERPA_INVALID_THREADS"));
    }

    #[cfg(sotto_sherpa)]
    #[test]
    fn transducer_rejects_invalid_thread_count_before_ffi() {
        let err = OfflineRecognizer::transducer(
            Path::new("encoder.onnx"),
            Path::new("decoder.onnx"),
            Path::new("joiner.onnx"),
            Path::new("tokens.txt"),
            0,
        )
        .unwrap_err();
        assert!(err.contains("SHERPA_INVALID_THREADS"));
    }

    /// The upstream wrapper turns a path into a `CString` with `.unwrap()`, so
    /// an interior NUL has to be rejected on this side of the boundary.
    #[cfg(sotto_sherpa)]
    #[test]
    fn rejects_path_with_interior_nul_before_ffi() {
        let err =
            OfflineRecognizer::nemo_ctc(Path::new("mo\0del.onnx"), Path::new("tokens.txt"), 4)
                .unwrap_err();
        assert!(err.contains("SHERPA_INVALID_PATH"));
    }

    #[cfg(not(sotto_sherpa))]
    #[test]
    fn reports_unsupported_platform_without_ffi() {
        let err = OfflineRecognizer::nemo_ctc(
            std::path::Path::new("model.onnx"),
            std::path::Path::new("tokens.txt"),
            4,
        )
        .unwrap_err();
        assert!(err.contains("SHERPA_UNSUPPORTED_PLATFORM"));
    }
}

/// Streaming sherpa recognizer.
///
/// It differs from the offline one not by the model but by the conversation:
/// audio is fed in chunks, the recognizer itself reports whether enough has
/// accumulated for a decoding step, and at any step it returns the current
/// hypothesis. The stream lives between calls, which is why it is a field here
/// rather than a local variable.
#[cfg(sotto_sherpa)]
pub struct OnlineRecognizer {
    // Declared before the recognizer so it is dropped first: the stream is
    // borrowed from the recognizer for the whole of its life.
    stream: sherpa_onnx::OnlineStream,
    recognizer: sherpa_onnx::OnlineRecognizer,
    /// The rate the phrase is being fed at, remembered from the first chunk.
    /// sherpa aborts the process — not returns an error — when a stream is
    /// handed a second sample rate, so the tail padding below must use the
    /// rate the stream already has rather than the model's own.
    input_rate: Option<u32>,
    _not_send: PhantomData<*const ()>,
}

#[cfg(sotto_sherpa)]
impl std::fmt::Debug for OnlineRecognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OnlineRecognizer")
    }
}

#[cfg(sotto_sherpa)]
impl OnlineRecognizer {
    fn session_options(
        model: &mut sherpa_onnx::OnlineModelConfig,
        id: &str,
        cached: bool,
    ) -> Result<Option<tempfile::NamedTempFile>, String> {
        let limit_spinning = match id {
            "zipformer-ru-streaming" if matches!(model.num_threads, 4 | 8) => {
                // The pinned encoder declares zipformer2. Without this hint
                // Sherpa opens the entire encoder just to read its metadata.
                // Two-worker trials loaded faster but regressed during decode.
                model.model_type = Some("zipformer2".into());
                model.num_threads == 8
            }
            "nemotron-streaming" => matches!(model.num_threads, 4 | 8),
            "parakeet-streaming-en" => model.num_threads == 8,
            _ => false,
        };
        let profile = CpuProfile::windows(limit_spinning);
        if cached {
            cpu_options(
                &mut model.provider,
                Some(crate::model::ModelEngine::SherpaStreamingTransducer),
                profile,
            )
        } else {
            Ok(optional_cpu_options(&mut model.provider, profile))
        }
    }

    fn streaming_transducer(
        files: &crate::model::BundleFiles,
        num_threads: i32,
        cached: bool,
    ) -> Result<Self, String> {
        use crate::model::ArtifactRole as R;
        check_threads(num_threads)?;
        let mut config = sherpa_onnx::OnlineRecognizerConfig {
            // The default feature config is the 16 kHz, 80-dim log-mel front
            // end every streaming zipformer export expects.
            model_config: sherpa_onnx::OnlineModelConfig {
                transducer: sherpa_onnx::OnlineTransducerModelConfig {
                    encoder: Some(path_string(files.path(R::Encoder)?)?),
                    decoder: Some(path_string(files.path(R::Decoder)?)?),
                    joiner: Some(path_string(files.path(R::Joiner)?)?),
                },
                tokens: Some(path_string(files.path(R::Tokens)?)?),
                num_threads,
                debug: false,
                provider: Some(PROVIDER_CPU.to_string()),
                ..Default::default()
            },
            decoding_method: Some(DECODING_GREEDY.to_string()),
            // The bounds of a dictation are set by the hotkey, not by silence
            // in the microphone: with endpoint detection enabled the recognizer
            // would cut a pause mid-thought and start the phrase over.
            enable_endpoint: false,
            ..Default::default()
        };

        let _options = Self::session_options(&mut config.model_config, files.public_id, cached)?;
        let recognizer = sherpa_onnx::OnlineRecognizer::create(&config)
            .ok_or_else(|| "SHERPA_CREATE_FAILED: online recognizer returned null".to_string())?;
        let stream = recognizer.create_stream();
        Ok(Self {
            stream,
            recognizer,
            input_rate: None,
            _not_send: PhantomData,
        })
    }

    /// Feed the next chunk of audio and advance decoding as far as the
    /// available data allows. Does not block until the end of the phrase.
    ///
    /// Returns whether a decode step ran: without one the hypothesis is
    /// unchanged and [`Self::text`] need not be asked again.
    pub fn feed(&mut self, sample_rate: u32, samples: &[f32]) -> Result<bool, String> {
        validate_audio(sample_rate, samples)?;
        self.accept(sample_rate, samples);
        Ok(self.decode_ready(&|| false) != Some(0))
    }

    /// [`Self::feed`] that stops decoding once `cancelled` turns true and
    /// returns `false`. A whole recording arrives as one call, and on a slow
    /// model its decode runs for minutes. It is accepted in bounded pieces: feature
    /// extraction is one uncancellable native call per piece, and a
    /// multi-hour file would otherwise spend it all before the first check.
    pub fn feed_unless(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        validate_audio(sample_rate, samples)?;
        if samples.is_empty() {
            return Ok(self.decode_ready(cancelled).is_some());
        }
        for piece in samples.chunks(FEED_PIECE_SECONDS * sample_rate as usize) {
            self.accept(sample_rate, piece);
            if self.decode_ready(cancelled).is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn accept(&mut self, sample_rate: u32, samples: &[f32]) {
        if !samples.is_empty() {
            self.input_rate.get_or_insert(sample_rate);
            self.stream.accept_waveform(sample_rate as i32, samples);
        }
    }

    /// The current hypothesis in full. The text grows and may be corrected
    /// retroactively, so it must never be inserted anywhere — only displayed.
    ///
    /// The only accessor upstream offers serialises the result to JSON and
    /// parses it back, tokens and timestamps included, so the live preview pays
    /// one parse per chunk over a hypothesis that grows for the whole dictation
    /// — where the previous binding read a single C string. A failed parse
    /// arrives here as the same `SHERPA_RESULT_FAILED` as a null result.
    pub fn text(&self) -> Result<String, String> {
        self.recognizer
            .get_result(&self.stream)
            .map(|result| clean_recognized_text(result.text))
            .ok_or_else(|| "SHERPA_RESULT_FAILED: online result returned null".to_string())
    }

    /// Close the phrase: finish the tail and return the final text.
    ///
    /// The last words are padded with silence first. A cache-aware model
    /// decodes a chunk only once the look-ahead behind it has arrived, so
    /// closing the stream on the final syllable leaves that chunk undecoded
    /// and the phrase ends mid-word — «для своєї краї» instead of «країни».
    /// The padding is what the audio would have contained had the person
    /// stopped talking a moment before releasing the hotkey.
    pub fn finish(&mut self) -> Result<String, String> {
        if let Some(rate) = self.input_rate {
            // Covers the cache-aware catalog models. Buffered Parakeet also
            // zero-pads its remaining right context after input_finished().
            let samples = vec![0.0_f32; (rate as usize) * 3 / 5];
            self.stream.accept_waveform(rate as i32, &samples);
        }
        self.stream.input_finished();
        self.decode_ready(&|| false);
        self.text()
    }

    /// Feed the rest of the phrase, close it and start over, unless
    /// `cancelled` stops the decode first.
    fn finish_unless(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        let result = match self.feed_unless(sample_rate, samples, cancelled) {
            Ok(true) => self.finish(),
            Ok(false) => Err("sherpa transcribe cancelled during decoding".to_string()),
            Err(error) => Err(error),
        };
        self.reset();
        result
    }

    /// Forget what was accumulated and start the next dictation from scratch.
    ///
    /// A new stream, not `OnlineRecognizer::reset`: that one only rewinds the
    /// decoder and keeps the features it has not decoded yet. After a live
    /// preview those are the last syllables of the phrase, and the final pass
    /// over the whole recording would read them first — «ёный ничьих не
    /// требуя…». It would also keep a stream closed by `finish`.
    pub fn reset(&mut self) {
        self.stream = self.recognizer.create_stream();
        // The next phrase may arrive at another rate — from a file rather than
        // from the microphone — and the padding must follow it, not the last
        // one.
        self.input_rate = None;
    }

    /// Decode what is ready; `false` when `cancelled` stopped it first.
    /// The number of decode steps run, or `None` once `cancelled` stopped them.
    fn decode_ready(&self, cancelled: &dyn Fn() -> bool) -> Option<usize> {
        let mut steps = 0;
        while self.recognizer.is_ready(&self.stream) {
            if cancelled() {
                return None;
            }
            self.recognizer.decode(&self.stream);
            steps += 1;
        }
        Some(steps)
    }
}

#[cfg(not(sotto_sherpa))]
#[derive(Debug)]
pub struct OnlineRecognizer;

#[cfg(not(sotto_sherpa))]
impl OnlineRecognizer {
    fn streaming_transducer(
        _files: &crate::model::BundleFiles,
        _num_threads: i32,
        _cached: bool,
    ) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn feed(&mut self, _sample_rate: u32, _samples: &[f32]) -> Result<bool, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn feed_unless(
        &mut self,
        _sample_rate: u32,
        _samples: &[f32],
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<bool, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn text(&self) -> Result<String, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn finish(&mut self) -> Result<String, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn reset(&mut self) {}

    fn finish_unless(
        &mut self,
        _sample_rate: u32,
        _samples: &[f32],
        _cancelled: &dyn Fn() -> bool,
    ) -> Result<String, String> {
        Err(UNSUPPORTED.to_string())
    }
}

/// A recognizer of any sherpa family — streaming or not.
///
/// This is what the engine thread holds: what matters to it is that the model
/// is loaded and can transcribe a buffer, while how many graphs it is assembled
/// from and which API it uses is this module's business.
#[derive(Debug)]
pub enum SherpaRecognizer {
    Offline(OfflineRecognizer),
    Online(OnlineRecognizer),
}

#[derive(Default)]
pub(crate) struct PreparedSegments<'a> {
    pub text: &'a [(std::ops::Range<usize>, String)],
    pub frames: Option<&'a crate::vad::SpeechFrames>,
}

impl SherpaRecognizer {
    /// Bounded path for every offline model except GigaAM CTC: an offline encoder
    /// sees the whole buffer at once and degrades past short utterances.
    /// Supported language and vocabulary hints belong to a fresh stream, so
    /// changing a dictionary never reloads weights or leaks hints.
    pub fn transcribe_segmented(
        &mut self,
        samples: &[f32],
        fragment_seconds: usize,
        language: Option<&str>,
        prompt: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        self.finish_segmented(
            samples,
            fragment_seconds,
            PreparedSegments::default(),
            language,
            prompt,
            cancelled,
        )
    }

    pub(crate) fn finish_segmented(
        &mut self,
        samples: &[f32],
        fragment_seconds: usize,
        prepared: PreparedSegments<'_>,
        language: Option<&str>,
        prompt: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        let hotwords = prompt.map(qwen3::bounded_hotwords);
        transcribe_segments(
            samples,
            false,
            fragment_seconds,
            prepared.text,
            prepared.frames,
            cancelled,
            |fragment| self.decode_offline_fragment(fragment, language, hotwords.as_deref()),
        )
    }

    pub(crate) fn decode_offline_fragment(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        hotwords: Option<&str>,
    ) -> Result<String, String> {
        match self {
            Self::Offline(recognizer) => {
                recognizer.transcribe_with_context(16_000, samples, language, hotwords)
            }
            Self::Online(_) => {
                Err("SHERPA_WRONG_ENGINE: segmentation requires an offline model".into())
            }
        }
    }

    /// Bounded GigaAM recognition shared by microphone and file transcription.
    /// Each fragment uses a fresh offline stream; cancellation never returns
    /// the successfully decoded prefix as if it were the full recording.
    pub fn transcribe_gigaam(
        &mut self,
        samples: &[f32],
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        self.finish_gigaam(samples, PreparedSegments::default(), cancelled)
    }

    pub(crate) fn finish_gigaam(
        &mut self,
        samples: &[f32],
        prepared: PreparedSegments<'_>,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        transcribe_segments(
            samples,
            true,
            crate::vad::FRAGMENT_SECONDS,
            prepared.text,
            prepared.frames,
            cancelled,
            |fragment| self.transcribe(16_000, fragment),
        )
    }

    #[cfg(sotto_sherpa)]
    pub(crate) fn cached(
        files: &crate::model::BundleFiles,
        threads: i32,
        engine: crate::model::ModelEngine,
    ) -> Result<Self, String> {
        if engine.is_streaming() {
            OnlineRecognizer::streaming_transducer(files, threads, true).map(Self::Online)
        } else {
            OfflineRecognizer::cached(files, threads, engine).map(Self::Offline)
        }
    }

    pub fn open(
        engine: crate::model::ModelEngine,
        files: &crate::model::BundleFiles,
        num_threads: i32,
    ) -> Result<Self, String> {
        if engine.is_streaming() {
            return Ok(Self::Online(OnlineRecognizer::streaming_transducer(
                files,
                num_threads,
                false,
            )?));
        }
        OfflineRecognizer::open(engine, files, num_threads).map(Self::Offline)
    }

    /// Transcribe a complete buffer. A streaming recognizer takes the same path
    /// as the live preview, only without pauses: feed everything, close the
    /// phrase, take the text.
    pub fn transcribe(&mut self, sample_rate: u32, samples: &[f32]) -> Result<String, String> {
        self.transcribe_unless(sample_rate, samples, || false)
    }

    /// [`Self::transcribe`] that a streaming recognizer abandons between decode
    /// steps once `cancelled` turns true. An offline decode is one native call
    /// and still has to finish.
    pub fn transcribe_unless(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        match self {
            Self::Offline(recognizer) => recognizer.transcribe(sample_rate, samples),
            Self::Online(recognizer) => {
                recognizer.reset();
                recognizer.finish_unless(sample_rate, samples, &cancelled)
            }
        }
    }

    /// Close the live preview's stream with `rest`, the recording after what
    /// the preview has fed, so the final text does not decode the whole
    /// dictation again. The caller vouches that the preview fed exactly the
    /// recording's start; a non-streaming recognizer has no such stream.
    pub fn finish_preview(
        &mut self,
        sample_rate: u32,
        rest: &[f32],
        cancelled: impl Fn() -> bool,
    ) -> Result<String, String> {
        match self {
            Self::Offline(_) => Err("finish_preview: the recognizer does not stream".to_string()),
            Self::Online(recognizer) => recognizer.finish_unless(sample_rate, rest, &cancelled),
        }
    }

    pub const fn is_streaming(&self) -> bool {
        matches!(self, Self::Online(_))
    }

    /// Forget the accumulated hypothesis. A non-streaming recognizer has
    /// nothing to accumulate, so the call is harmless.
    pub fn reset_preview(&mut self) {
        if let Self::Online(recognizer) = self {
            recognizer.reset();
        }
    }

    /// Live preview: feed a chunk and return the current hypothesis, or `None`
    /// when the chunk decoded nothing new. A non-streaming recognizer has no
    /// hypothesis — it stays silent until the recording ends.
    pub fn feed_preview(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
    ) -> Result<Option<String>, String> {
        match self {
            Self::Offline(_) => Ok(None),
            // A chunk shorter than the model's step only queues audio; the
            // JSON round-trip of `text` waits for a step that decodes it.
            Self::Online(recognizer) => {
                if recognizer.feed(sample_rate, samples)? {
                    recognizer.text().map(Some)
                } else {
                    Ok(None)
                }
            }
        }
    }
}

#[cfg(test)]
fn transcribe_gigaam_segments(
    samples: &[f32],
    cancelled: impl Fn() -> bool,
    decode: impl FnMut(&[f32]) -> Result<String, String>,
) -> Result<String, String> {
    transcribe_segments(
        samples,
        true,
        crate::vad::FRAGMENT_SECONDS,
        &[],
        None,
        cancelled,
        decode,
    )
}

fn transcribe_segments(
    samples: &[f32],
    recover_boundary: bool,
    fragment_seconds: usize,
    prepared: &[(std::ops::Range<usize>, String)],
    frames: Option<&crate::vad::SpeechFrames>,
    cancelled: impl Fn() -> bool,
    mut decode: impl FnMut(&[f32]) -> Result<String, String>,
) -> Result<String, String> {
    let cancel_error = || "sherpa transcribe cancelled between fragments".to_owned();
    if cancelled() {
        return Err(cancel_error());
    }
    let ranges =
        crate::vad::recognition_segments_unless(samples, fragment_seconds, frames, &cancelled)
            .ok_or_else(cancel_error)?;
    let mut text = String::new();
    for (index, range) in ranges.into_iter().enumerate() {
        if cancelled() {
            return Err(cancel_error());
        }
        let fragment = match prepared.get(index) {
            Some((prior, text)) if *prior == range => text.clone(),
            _ => decode(&samples[range.clone()])?,
        };
        if cancelled() {
            return Err(cancel_error());
        }
        let fragment = fragment.trim();
        if !fragment.is_empty() {
            if recover_boundary && stitching::needs_context(&text, fragment) {
                if cancelled() {
                    return Err(cancel_error());
                }
                // Independent fragments lose sentence context at their edges.
                // Recheck only the seam; a disagreement must never replace words.
                let start = range.start.saturating_sub(4 * 16_000);
                let end = (range.start + 4 * 16_000).min(range.end);
                let context = decode(&samples[start..end]);
                if cancelled() {
                    return Err(cancel_error());
                }
                if let Ok(context) = context {
                    if let Some(boundary) = stitching::recover(&text, fragment, &context) {
                        text.push_str(boundary.punctuation);
                        text.push(' ');
                        text.push(boundary.initial);
                        text.push_str(&fragment[fragment.chars().next().unwrap().len_utf8()..]);
                        continue;
                    }
                }
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(fragment);
        }
    }
    Ok(text)
}
