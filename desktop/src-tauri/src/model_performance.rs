//! What a model card says: catalogue speed, and memory and disk fit on this
//! machine. Nothing here is recorded: the speed comes from the bundled
//! catalogue, not from the user's own dictations.
use crate::{hardware_profile, model};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

fn engine_versions() -> (&'static str, &'static str) {
    (env!("SOTTO_WHISPER_VERSION"), env!("SOTTO_SHERPA_VERSION"))
}

fn method() -> &'static str {
    concat!(
        "sotto-stt-v2-whisper-",
        env!("SOTTO_WHISPER_VERSION"),
        "-sherpa-",
        env!("SOTTO_SHERPA_VERSION")
    )
}

fn method_versions(method: &str) -> Option<(&str, &str)> {
    method
        .strip_prefix("sotto-stt-v2-whisper-")?
        .split_once("-sherpa-")
}

const TINYASR_METHOD: &str = concat!("sotto-stt-v2-tinyasr-", env!("SOTTO_TINYASR_VERSION"));

pub fn benchmark_method(model_id: &str) -> &'static str {
    if model::model_engine(model_id) == Ok(model::ModelEngine::TinyAsr) {
        TINYASR_METHOD
    } else {
        method()
    }
}

fn matches_engine(recorded: &str, engine: model::ModelEngine) -> bool {
    match engine {
        model::ModelEngine::TinyAsr => recorded == TINYASR_METHOD,
        _ => compatible_method(
            recorded,
            engine == model::ModelEngine::Whisper,
            engine_versions(),
        ),
    }
}

fn compatible_method(recorded: &str, whisper_model: bool, current: (&str, &str)) -> bool {
    let Some((whisper, sherpa)) = method_versions(recorded) else {
        return false;
    };
    if whisper_model {
        whisper == current.0
    } else {
        sherpa == current.1
    }
}

#[cfg(test)]
#[path = "../build_support/engine_versions.rs"]
mod build_versions;
/// The language setting that leaves the choice to the engine. Its measurement
/// is the one that fits any other language the model is asked for.
const GENERIC_LANGUAGE: &str = "auto";
/// Every catalogue reference is a processor measurement, and the cards are
/// meant to stay comparable between machines rather than to predict the
/// graphics card in front of the user.
const CATALOG_COMPUTE: &str = "cpu";
/// Apple Silicon keeps one memory pool for the processor and the graphics,
/// so free system memory is the budget whichever of them runs the model.
/// Elsewhere a graphics card has memory of its own that nothing here reads.
const UNIFIED_MEMORY: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub model_id: String,
    pub revision: String,
    pub hardware: String,
    pub method: String,
    pub compute: String,
}

impl Profile {
    pub fn new(model_id: &str, compute: &str) -> Self {
        Self {
            model_id: model_id.to_owned(),
            revision: revision(model_id),
            hardware: hardware_profile::fingerprint().to_owned(),
            method: benchmark_method(model_id).to_owned(),
            compute: compute.to_owned(),
        }
    }
}

pub fn revision(id: &str) -> String {
    if let Ok(manifest) = model::manifest_entry(id) {
        return manifest.sha256.to_owned();
    }
    if let Ok(manifest) = model::bundle_manifest_entry(id) {
        let mut hash = Sha256::new();
        for artifact in manifest.artifacts {
            hash.update(artifact.sha256);
        }
        return format!("{:x}", hash.finalize());
    }
    // A stat fingerprint avoids rereading multi-GB user files in the catalog.
    model::model_path(id)
        .ok()
        .and_then(|path| path.metadata().ok())
        .map(|meta| format!("{}:{:?}", meta.len(), meta.modified().ok()))
        .unwrap_or_else(|| "unknown".into())
}

/// What a model card says about speed: one bounded score, or nothing.
///
/// The card draws three fixed levels from `score` and explains them in a
/// sentence, so anything finer — sample counts, medians, the machine the
/// catalogue was measured on — would be carried across the bridge for no
/// reader. `source` stays because "not measured" is a state the interface
/// distinguishes.
#[derive(Clone, Debug, Serialize)]
pub struct SpeedAssessment {
    pub score: Option<f64>,
    pub source: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryAssessment {
    pub score: Option<f64>,
    pub status: &'static str,
    pub required_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Assessment {
    pub id: String,
    pub compute: String,
    pub speed: SpeedAssessment,
    pub memory: MemoryAssessment,
    pub download: DownloadAssessment,
}

#[derive(Clone, Debug, Serialize)]
pub struct DownloadAssessment {
    pub required_bytes: Option<u64>,
    pub available_bytes: Option<u64>,
    pub insufficient: bool,
}

fn download_assessment(
    id: &str,
    available_bytes: Option<u64>,
    root: Option<&std::path::Path>,
    shared_bytes: u64,
) -> DownloadAssessment {
    let expected = model::manifest_entry(id)
        .ok()
        .map(|entry| entry.expected_bytes)
        .or_else(|| {
            model::bundle_manifest_entry(id)
                .ok()
                .map(|entry| entry.download_bytes(root, shared_bytes))
        });
    let required_bytes = expected.map(crate::model_download::required_free_space);
    DownloadAssessment {
        required_bytes,
        available_bytes,
        insufficient: required_bytes
            .zip(available_bytes)
            .is_some_and(|(required, available)| available < required),
    }
}

/// A bounded monotonic display scale, not a benchmark percentile or accuracy.
pub fn speed_score(rtf: f64) -> f64 {
    // Real-time processing is the midpoint; 4x faster fills 80% of the bar.
    (1.0 / (1.0 + rtf)).clamp(0.0, 1.0)
}

pub fn memory_assessment(
    required: Option<u64>,
    available: Option<u64>,
    loaded: bool,
    compute: &str,
) -> MemoryAssessment {
    let mut result = MemoryAssessment {
        score: None,
        status: "unknown",
        required_bytes: required,
        available_bytes: available,
    };
    if compute != "cpu" && !UNIFIED_MEMORY {
        result.status = if loaded { "loaded" } else { "gpu_unknown" };
        return result;
    }
    let (Some(required), Some(available)) = (required.filter(|n| *n > 0), available) else {
        if loaded {
            result.status = "loaded";
        }
        return result;
    };
    // A model already in memory holds part of what is in use, and unloading it
    // gives that back. Counting its own footprint into the budget is what
    // keeps the question the same one every other card answers — whether this
    // machine has room for this model — instead of leaving the one model that
    // demonstrably fits as the only card without a bar.
    let budget = (available as f64 + if loaded { required as f64 } else { 0.0 }) * 0.8;
    result.status = if loaded {
        "loaded"
    } else if budget < required as f64 {
        "low"
    } else {
        "enough"
    };
    result.score = Some(if budget <= 0.0 {
        0.0
    } else {
        (1.0 - required as f64 / budget).clamp(0.0, 1.0)
    });
    result
}

#[derive(Deserialize)]
pub struct Reference {
    pub model_id: String,
    pub revision: String,
    pub compute: String,
    pub language: String,
    pub rtf: f64,
    pub median_ms: f64,
    pub audio_seconds: f64,
    pub fixture_language: String,
    pub machine: String,
    pub method: String,
}

/// The catalogue measurement for `model_id` under the configured `language`,
/// falling back to the automatic-detection one.
///
/// The language is not decoration. Multilingual Whisper pays for a detection
/// pass, so its `auto` rows run 1.5–2 times its explicit-language rows —
/// enough to move `medium` a level down the card. Sherpa
/// models and English-only Whisper are indifferent, and their two rows agree
/// within a few percent. Showing the `auto` number to someone who has chosen a
/// language therefore understates Whisper against Sherpa on one shared scale.
fn reference(model_id: &str, language: &str) -> Option<&'static Reference> {
    static REFERENCES: OnceLock<Vec<Reference>> = OnceLock::new();
    let references = REFERENCES.get_or_init(|| {
        serde_json::from_str(include_str!("model_reference.json")).unwrap_or_default()
    });
    let revision = revision(model_id);
    let engine = model::model_engine(model_id).ok()?;
    let measured = |language: &str| {
        references.iter().find(|value| {
            value.model_id == model_id
                && value.revision == revision
                && value.compute == CATALOG_COMPUTE
                && matches_engine(&value.method, engine)
                && value.language == language
                && value.rtf.is_finite()
                && value.rtf > 0.0
        })
    };
    measured(language).or_else(|| measured(GENERIC_LANGUAGE))
}

/// The catalogue number a model card shows.
///
/// One fixed processor context keeps the cards comparable between machines,
/// while the language follows the configured one because it changes Whisper's
/// cost by about a factor of two.
fn catalog_speed(id: &str, language: &str) -> SpeedAssessment {
    match reference(id, language) {
        Some(reference) => SpeedAssessment {
            score: Some(speed_score(reference.rtf)),
            source: "reference",
        },
        None => SpeedAssessment {
            score: None,
            source: "unknown",
        },
    }
}

pub fn assess(models: &[model::ModelInfo], gpu: bool, language: &str) -> Vec<Assessment> {
    let hardware = hardware_profile::snapshot();
    let root = model::models_dir().ok();
    let disk_available = root
        .as_deref()
        .and_then(crate::model_download::available_bytes);
    let shared_bytes = root.as_deref().map_or(0, model::tinyasr_cached_bytes);

    models
        .iter()
        .map(|model| {
            let compute = hardware_profile::compute(model.cpu_only, gpu);
            Assessment {
                id: model.id.clone(),
                compute: compute.to_owned(),
                speed: catalog_speed(&model.id, language),
                download: download_assessment(
                    &model.id,
                    disk_available,
                    root.as_deref(),
                    shared_bytes,
                ),
                memory: memory_assessment(
                    model.ram_bytes,
                    hardware.available_bytes,
                    model.loaded,
                    compute,
                ),
            }
        })
        .collect()
}

#[tauri::command]
pub async fn model_assessments(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
) -> Result<Vec<Assessment>, String> {
    let current = state.loaded_model_id();
    tauri::async_runtime::spawn_blocking(move || {
        let config = crate::config::Config::load(&app)?;
        let selected = config.get_string("model").unwrap_or_default();
        let language = crate::config::explicit_language(config.as_value()).unwrap_or("auto");
        let gpu = crate::config::resolve_device(config.as_value()) != "cpu";
        let models = model::list_model_infos(&selected, current.as_deref());
        Ok(assess(&models, gpu, language))
    })
    .await
    .map_err(|_| "PERFORMANCE_UNAVAILABLE".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiled_method_uses_the_pinned_engines() {
        let actual = build_versions::versions(
            include_str!("../Cargo.lock"),
            include_str!("../../../scripts/sherpa-runtime.lock"),
        )
        .unwrap();
        assert_eq!(engine_versions(), actual);
        assert_eq!(method_versions(method()), Some(actual));
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn tinyasr_measurements_are_independent_of_sherpa() {
        let profile = Profile::new("tinyasr-en-ru-uk", "cpu");
        let version =
            build_versions::locked_version(include_str!("../Cargo.lock"), "tinyasr").unwrap();
        assert_eq!(profile.method, format!("sotto-stt-v2-tinyasr-{version}"));
        assert!(matches_engine(&profile.method, model::ModelEngine::TinyAsr));
        assert!(!matches_engine(method(), model::ModelEngine::TinyAsr));
        for language in ["ru", "en", "uk", "auto"] {
            assert_eq!(
                reference(&profile.model_id, language).unwrap().language,
                language
            );
        }
    }

    #[test]
    fn engine_upgrade_invalidates_only_its_references() {
        let historical = "sotto-stt-v2-whisper-0.14.4-sherpa-1.13.7";
        assert!(compatible_method(historical, true, ("0.14.4", "1.13.8")));
        assert!(!compatible_method(historical, false, ("0.14.4", "1.13.8")));
        assert!(!compatible_method(historical, true, ("0.15.0", "1.13.7")));
        assert!(compatible_method(historical, false, ("0.15.0", "1.13.7")));
        assert!(!compatible_method("unknown", true, engine_versions()));
        assert!(!compatible_method(
            "sotto-stt-v1-whisper-0.14.4-sherpa-1.13.7",
            false,
            engine_versions()
        ));
    }

    #[test]
    fn incompatible_historical_rows_are_not_displayed_as_current() {
        let values: Vec<Reference> =
            serde_json::from_str(include_str!("model_reference.json")).unwrap();
        for value in values {
            let Ok(engine) = model::model_engine(&value.model_id) else {
                continue;
            };
            if !matches_engine(&value.method, engine) {
                assert!(reference(&value.model_id, &value.language).is_none());
            }
        }
    }
    #[test]
    fn memory_keeps_unknown_zero_loaded_and_gpu_distinct() {
        let unknown = memory_assessment(Some(0), Some(125), false, "cpu");
        assert_eq!(unknown.status, "unknown");
        assert_eq!(unknown.score, None);
        let exact = memory_assessment(Some(100), Some(125), false, "cpu");
        assert_eq!(exact.status, "enough");
        assert_eq!(exact.score, Some(0.0));
        assert_eq!(
            memory_assessment(Some(100), None, false, "cpu").status,
            "unknown"
        );
        assert_eq!(
            memory_assessment(Some(100), Some(0), false, "cpu").score,
            Some(0.0)
        );
        assert_eq!(
            memory_assessment(Some(100), Some(120), false, "cpu").status,
            "low"
        );
        assert_eq!(
            memory_assessment(Some(100), Some(200), false, "cpu").status,
            "enough"
        );
        // The model in memory is the one that demonstrably fits, so it gets a
        // bar like every other card: its own footprint counts into the budget.
        let loaded = memory_assessment(Some(100), Some(200), true, "cpu");
        assert_eq!(loaded.status, "loaded");
        assert_eq!(loaded.score, Some(1.0 - 100.0 / 240.0));
        // A graphics card keeps memory of its own that nothing here reads; a
        // shared pool is the same question as the processor's.
        let discrete = memory_assessment(Some(100), Some(200), false, "gpu_unverified");
        if UNIFIED_MEMORY {
            assert_eq!(discrete.status, "enough");
            assert_eq!(discrete.score, Some(1.0 - 100.0 / 160.0));
        } else {
            assert_eq!(discrete.status, "gpu_unknown");
            assert_eq!(discrete.score, None);
        }
    }

    #[test]
    fn loaded_memory_budget_does_not_overflow_at_large_values() {
        // The available pool and an already-loaded model's footprint are
        // independent u64 values. Their sum can exceed u64::MAX even though
        // the memory assessment should remain finite.
        let assessment = memory_assessment(Some(u64::MAX), Some(u64::MAX), true, "cpu");
        assert_eq!(assessment.status, "loaded");
        assert!(assessment.score.unwrap().is_finite());
        assert_eq!(assessment.score, Some(0.375));
    }

    #[test]
    fn the_configured_language_selects_the_reference_measured_with_it() {
        // Whisper pays for a detection pass, so the `auto` row must not stand
        // in while the language the user chose has a row of its own.
        let explicit = reference("tiny", "ru").expect("ru is measured");
        assert_eq!(explicit.language, "ru");
        let detected = reference("tiny", GENERIC_LANGUAGE).expect("auto is measured");
        assert!(
            detected.rtf > explicit.rtf * 1.2,
            "detection should cost Whisper real time: {} vs {}",
            detected.rtf,
            explicit.rtf
        );
        // A language the catalogue does not hold falls back to detection
        // rather than leaving the card blank.
        assert_eq!(
            reference("tiny", "de").expect("auto stands in").language,
            GENERIC_LANGUAGE
        );
        assert!(reference("custom-missing", "ru").is_none());
    }

    #[test]
    fn scale_is_monotonic_and_not_a_percentage_of_accuracy() {
        assert!(speed_score(0.05) > speed_score(0.5));
        assert!(speed_score(0.5) > speed_score(2.0));
        assert_eq!(speed_score(1.0), 0.5);
    }
    #[test]
    fn catalog_speed_follows_the_configured_language() {
        let configured = catalog_speed("tiny", "ru");
        assert_eq!(configured.source, "reference");
        assert_eq!(
            configured.score,
            Some(speed_score(reference("tiny", "ru").unwrap().rtf))
        );
        assert!(configured.score > catalog_speed("tiny", GENERIC_LANGUAGE).score);
        let missing = catalog_speed("custom-missing", "ru");
        assert_eq!(missing.score, None);
        assert_eq!(missing.source, "unknown");
    }

    #[test]
    fn detection_overhead_does_not_demote_a_model_whose_language_is_set() {
        // `medium` reads as the lowest level at `auto` and the middle one with
        // a language chosen. Showing the detection number to someone who will
        // never pay for detection understates Whisper against Sherpa.
        let configured = catalog_speed("medium", "ru").score.unwrap();
        let detected = catalog_speed("medium", GENERIC_LANGUAGE).score.unwrap();
        assert!(detected < 0.5, "auto should fall below the middle level");
        assert!(configured >= 0.5, "a chosen language should reach it");
    }

    #[test]
    fn download_capacity_distinguishes_full_and_unknown_disk() {
        let download_assessment = |id, available| download_assessment(id, available, None, 0);
        assert!(download_assessment("tiny", Some(0)).insufficient);
        assert!(!download_assessment("tiny", None).insufficient);
        let required = download_assessment("tiny", None).required_bytes.unwrap();
        assert!(!download_assessment("tiny", Some(required)).insufficient);
        assert!(download_assessment("tiny", Some(required - 1)).insufficient);
        assert!(!download_assessment("custom-missing", Some(0)).insufficient);
    }

    #[test]
    fn reference_catalog_has_valid_metrics_and_unique_contexts() {
        let values: Vec<Reference> =
            serde_json::from_str(include_str!("model_reference.json")).unwrap();
        let mut seen = std::collections::HashSet::new();
        for value in values {
            assert_eq!(value.revision.len(), 64);
            assert!(value.revision.bytes().all(|byte| byte.is_ascii_hexdigit()));
            if let Some(version) = value.method.strip_prefix("sotto-stt-v2-tinyasr-") {
                assert!(semver::Version::parse(version).is_ok());
            } else {
                let (whisper, sherpa) =
                    method_versions(&value.method).expect("known historical method");
                assert!(semver::Version::parse(whisper).is_ok());
                assert!(semver::Version::parse(sherpa).is_ok());
            }
            assert!(value.rtf.is_finite() && value.rtf > 0.0);
            assert!(value.audio_seconds.is_finite() && value.audio_seconds > 0.0);
            assert!(value.median_ms.is_finite() && value.median_ms > 0.0);
            assert!((value.rtf - value.median_ms / 1000.0 / value.audio_seconds).abs() < 1e-9);
            assert!(!value.machine.is_empty());
            assert!(matches!(
                value.fixture_language.as_str(),
                "ru" | "en" | "uk"
            ));
            assert!(seen.insert((value.model_id, value.compute, value.language)));
        }
    }

    #[test]
    fn reference_artifacts_match_the_platform_catalog() {
        let values: Vec<Reference> =
            serde_json::from_str(include_str!("model_reference.json")).unwrap();
        let mut checked = 0;
        for value in values {
            // The shared references include bundles absent on Whisper-only targets.
            if !cfg!(sotto_sherpa) && model::catalog_model(&value.model_id).is_none() {
                continue;
            }
            assert!(
                model::catalog_model(&value.model_id).is_some(),
                "{}",
                value.model_id
            );
            assert_eq!(
                value.revision,
                revision(&value.model_id),
                "{}",
                value.model_id
            );
            if matches_engine(&value.method, model::model_engine(&value.model_id).unwrap()) {
                let found = reference(&value.model_id, &value.language).unwrap();
                assert_eq!(found.model_id, value.model_id);
                assert_eq!(found.language, value.language);
            }
            checked += 1;
        }
        assert!(
            checked > 0,
            "no reference artifacts checked for this target"
        );
    }
}
