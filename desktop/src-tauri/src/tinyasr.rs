//! CPU inference for the verified Telegram TinyASR language pack.

use crate::model::{ArtifactRole, BundleFiles};
use flate2::read::GzDecoder;
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use tinyasr::{lid, Files, Models, Transcription, DEFAULT_BEAM};

pub struct Recognizer {
    models: Models,
    detector: lid::Model,
    languages: &'static [&'static str],
}

#[test]
#[cfg(sotto_sherpa)]
#[ignore = "requires SOTTO_TEST_CATALOG_DIR with TinyASR EN/RU/UK and SOTTO_TEST_TINYASR_HI_WAV"]
fn auto_recovers_a_short_word_without_decoding_silence_as_text() {
    use crate::model::{self, ModelLoadSpec};
    let root = std::path::PathBuf::from(std::env::var_os("SOTTO_TEST_CATALOG_DIR").unwrap());
    let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", &root);
    let id = "tinyasr-en-ru-uk";
    model::verify_bundle_files(id).unwrap();
    let ModelLoadSpec::TinyAsr { files } = model::model_load_spec(id, false).unwrap() else {
        panic!()
    };
    let asr = Recognizer::open(&files).unwrap();
    // Reproduced with Microsoft Zira Desktop saying "hi" at SAPI rate 5, 16 kHz mono.
    let path = std::path::PathBuf::from(std::env::var_os("SOTTO_TEST_TINYASR_HI_WAV").unwrap());
    let audio = crate::audio_file::decode_to_pcm16k_mono(&path).unwrap();
    let samples = &audio.samples;
    assert!(asr.detector.speech(samples).unwrap().is_empty());
    let explicit = asr.transcribe(samples, Some("en"), || false).unwrap();
    assert!(explicit.0.to_lowercase().contains("hi"));
    assert_eq!(asr.transcribe(samples, None, || false).unwrap(), explicit);
    for len in [3200, 16000] {
        assert_eq!(
            asr.transcribe(&vec![0.0; len], None, || false).unwrap(),
            (String::new(), None)
        );
    }
}

#[test]
#[cfg(sotto_sherpa)]
#[ignore = "requires SOTTO_TEST_CATALOG_DIR with all TinyASR packs and public speech/<code>.wav fixtures"]
fn all_tinyasr_packs_open_and_recognize_public_speech() {
    use crate::model::{self, ModelEngine, ModelLoadSpec};
    let root = std::path::PathBuf::from(std::env::var_os("SOTTO_TEST_CATALOG_DIR").unwrap());
    let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", &root);
    let mut opened = 0;
    for pack in model::bundle_manifest()
        .iter()
        .filter(|p| p.engine == ModelEngine::TinyAsr)
    {
        let id = pack.public_id;
        model::verify_bundle_files(id).unwrap();
        let ModelLoadSpec::TinyAsr { files } = model::model_load_spec(id, false).unwrap() else {
            panic!()
        };
        let asr = Recognizer::open(&files).unwrap_or_else(|e| panic!("{id}: {e}"));
        opened += 1;
        assert!(asr
            .transcribe(&[0.0; 16000], None, || false)
            .unwrap()
            .0
            .is_empty());
        for &code in asr.languages {
            assert!(
                asr.detector
                    .languages()
                    .iter()
                    .any(|lang| lang == detector_code(code)),
                "{id} {code}"
            );
            let keyword = match code {
                "fr" => "pays",
                "de" => "Wurst",
                "es" => "país",
                "ar" => "تسأل",
                "zh" => "国家",
                "ja" => "あなた",
                "ko" => "조국",
                "vi" => "nước",
                _ => continue,
            };
            let path = root.join("speech").join(format!("{code}.wav"));
            let audio = crate::audio_file::decode_to_pcm16k_mono(&path).unwrap();
            let explicit = asr
                .transcribe(&audio.samples, Some(code), || false)
                .unwrap();
            let start = std::time::Instant::now();
            let auto = asr.transcribe(&audio.samples, None, || false).unwrap();
            let rtf = start.elapsed().as_secs_f64() * 16000.0 / audio.samples.len() as f64;
            eprintln!("{id} {code} RTF {rtf:.3}: {auto:?}");
            assert!(explicit.0.contains(keyword), "{id} {code}");
            assert_eq!(explicit.1.as_deref(), Some(code));
            assert_eq!(explicit, auto, "{id} {code}");
        }
    }
    assert_eq!(opened, 38);
}

#[cfg(all(test, sotto_sherpa))]
#[test]
fn tinyasr_arabic_dialects_are_selectable() {
    for (tag, decoder) in [("apc", "ar-Levantine"), ("afb", "ar-Gulf")] {
        assert!(crate::model::model_supports_language("tinyasr-ar", tag));
        assert_eq!(detector_code(tag), "ar");
        assert_eq!(decoder_code(tag), decoder);
    }
}

fn detector_code(code: &str) -> &str {
    match code {
        "kmr" | "ckb" => decoder_code(code),
        "apc" | "afb" => "ar",
        "nn" => "no",
        _ => code.split('-').next().unwrap_or(code),
    }
}

// Keep Sotto's language tags portable even when a TZF uses a private spelling.
fn decoder_code(language: &str) -> &str {
    match language {
        "sr-Latn" => "sr_latn",
        "apc" => "ar-Levantine",
        "afb" => "ar-Gulf",
        "zh" => "zh-Hans",
        "no" => "no-Bokmål",
        "nn" => "no-Nynorsk",
        "kmr" => "ku-Kurmanji",
        "ckb" => "ku-Sorani",
        "uz" => "uz-Latin-Russian",
        code => code,
    }
}

fn unpack(files: &BundleFiles, role: ArtifactRole, limit: u64) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(files.path(role)?).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    GzDecoder::new(std::io::BufReader::new(file))
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("TinyASR {role:?}: {e}"))?;
    if bytes.len() as u64 > limit {
        return Err(format!("TinyASR {role:?} exceeds unpacked size limit"));
    }
    Ok(bytes)
}

impl Recognizer {
    pub fn open(files: &BundleFiles) -> Result<Self, String> {
        let asr = unpack(files, ArtifactRole::Model, 64 << 20)?;
        let vad = unpack(files, ArtifactRole::Vad, 4 << 20)?;
        let mut models = catch_unwind(|| {
            Models::load(Files {
                asr: &asr,
                vad: &vad,
            })
        })
        .map_err(|_| "TinyASR model loading failed")??;
        drop(asr);
        let mut detector =
            lid::Model::from_bytes(&unpack(files, ArtifactRole::LanguageId, 8 << 20)?)?;
        detector.set_vad(&vad)?;
        let languages =
            crate::model::model_languages(files.public_id).ok_or("Missing TinyASR languages")?;
        let available = models.langs();
        if languages.is_empty()
            || languages
                .iter()
                .any(|lang| !available.contains(&decoder_code(lang)))
        {
            return Err("TinyASR language pack mismatch".into());
        }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        models.set_threads(threads);
        detector.set_threads(threads);
        Ok(Self {
            models,
            detector,
            languages,
        })
    }

    // Letting the decoder choose by transcript score confuses Russian and Ukrainian.
    fn detect_language(&self, audio: &[f32]) -> Option<&'static str> {
        // The detector hears a language, not its written script.
        let allowed: Vec<_> = self
            .languages
            .iter()
            .map(|lang| detector_code(lang))
            .collect();
        if allowed.iter().all(|code| *code == allowed[0]) {
            return Some(self.languages[0]);
        }
        let speech = self.detector.speech(audio)?;
        if speech.is_empty() {
            return None;
        }
        let scores = self.detector.predict_parallel(&speech, lid::Mode::Fast);
        let scores = self.detector.restrict(&scores, &allowed);
        self.detector
            .languages()
            .iter()
            .zip(scores)
            .filter_map(|(lang, score)| {
                allowed
                    .iter()
                    .position(|code| code == lang)
                    .map(|i| (self.languages[i], score))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(lang, _)| lang)
    }

    pub fn transcribe(
        &self,
        audio: &[f32],
        language: Option<&str>,
        cancelled: impl Fn() -> bool,
    ) -> Result<(String, Option<String>), String> {
        let language = language.filter(|lang| !matches!(*lang, "" | "auto"));
        // TinyASR silently tries every language for an unrecognised code.
        if language.is_some_and(|lang| !self.languages.contains(&lang)) {
            return Err(crate::model::language_unsupported_message(self.languages));
        }
        catch_unwind(AssertUnwindSafe(|| {
            // Transcription copies its input. Bound that copy for long files.
            let segments = crate::vad::recognition_segments_unless(audio, 120, None, &cancelled)
                .ok_or("TinyASR cancelled")?;
            let mut text = String::new();
            let mut selected = language;
            for range in segments {
                if cancelled() {
                    return Err("TinyASR cancelled".into());
                }
                let samples = &audio[range];
                selected = selected.or_else(|| self.detect_language(samples));
                if cancelled() {
                    return Err("TinyASR cancelled".into());
                }
                let mut transcription = if let Some(lang) = selected {
                    Transcription::new(&self.models, samples, &[decoder_code(lang)], DEFAULT_BEAM)
                } else {
                    // TinyLID drops speech under 250 ms. The decoder has its own VAD
                    // and can still recognize a word among the pack's languages.
                    let codes: Vec<_> = self
                        .languages
                        .iter()
                        .map(|lang| decoder_code(lang))
                        .collect();
                    Transcription::new(&self.models, samples, &codes, DEFAULT_BEAM)
                };
                while let Some(words) = transcription.next() {
                    if cancelled() {
                        return Err("TinyASR cancelled".into());
                    }
                    if selected.is_none() && !words.is_empty() {
                        selected = self
                            .languages
                            .iter()
                            .copied()
                            .find(|lang| decoder_code(lang) == transcription.lang());
                    }
                    for word in words {
                        if !word.join && !text.is_empty() {
                            text.push(' ');
                        }
                        text.push_str(&word.text);
                    }
                }
            }
            if cancelled() {
                return Err("TinyASR cancelled".into());
            }
            let detected = selected.filter(|_| !text.is_empty()).map(str::to_owned);
            Ok((text, detected))
        }))
        .map_err(|_| "TinyASR inference failed")?
    }
}
