//! Optional local ORT graphs. Only a successful explicit preparation publishes
//! an index entry. A downloaded bundle alone can never opt into a derived graph.
use crate::model::{self, BundleModelManifestEntry as Entry};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CacheInfo {
    state: &'static str,
    bytes: u64,
    insufficient: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Prepare,
    Cancel,
    Remove,
}

#[tauri::command]
pub(crate) async fn model_cache_action(model: String, action: Action) -> Result<(), String> {
    let entry = model::bundle_manifest_entry(&model)?;
    #[cfg(any(windows, target_os = "macos"))]
    {
        if matches!(action, Action::Cancel) {
            return native::cancel(entry);
        }
        tauri::async_runtime::spawn_blocking(move || native::update(entry, action))
            .await
            .map_err(|_| "CACHE_FAILED".to_string())?
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (entry, action);
        Err("CACHE_UNSUPPORTED".into())
    }
}

pub(crate) fn info(entry: &Entry) -> Option<CacheInfo> {
    #[cfg(any(windows, target_os = "macos"))]
    if native::cache_role(entry).is_some() && model::is_downloaded(entry.public_id) {
        return native::Cache::new(entry).ok()?.info();
    }
    let _ = entry;
    None
}

pub(crate) fn delete_bundle(entry: &Entry, path: &std::path::Path) -> Result<bool, String> {
    #[cfg(any(windows, target_os = "macos"))]
    if let Ok(cache) = native::Cache::new(entry) {
        return cache.delete_bundle(path);
    }
    let _ = entry;
    model::remove_bundle_path(path)
}

#[cfg(any(windows, target_os = "macos"))]
pub(crate) use native::open;

#[cfg(any(windows, target_os = "macos"))]
mod native {
    use super::*;
    use crate::model::{ArtifactRole, BundleFiles, ModelEngine};
    use crate::model_performance::Profile;
    use crate::sherpa::{self, SherpaRecognizer};
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    };

    // Publishing / removing a graph must not race a verified open. Dictation
    // uses the original immediately if a maintenance operation owns the lock.
    static ACCESS: Mutex<()> = Mutex::new(());
    static PREPARING: Mutex<Option<&'static str>> = Mutex::new(None);
    static CANCELLED: AtomicBool = AtomicBool::new(false);

    #[derive(Serialize, serde::Deserialize)]
    struct Index {
        profile: Profile,
        version: String,
        bytes: u64,
        sha256: String,
    }

    pub(super) struct Cache<'a> {
        entry: &'a Entry,
        graph: PathBuf,
        index: PathBuf,
        source: &'a model::BundleArtifactManifestEntry,
    }

    pub(super) fn cache_role(entry: &Entry) -> Option<ArtifactRole> {
        match entry.engine {
            ModelEngine::SherpaNemoCtc => Some(ArtifactRole::Model),
            ModelEngine::SherpaNemoTransducer => Some(ArtifactRole::Encoder),
            ModelEngine::SherpaQwen3Asr => Some(ArtifactRole::Decoder),
            ModelEngine::SherpaStreamingTransducer
                if entry.public_id == "parakeet-streaming-en" =>
            {
                Some(ArtifactRole::Encoder)
            }
            _ => None,
        }
    }

    impl<'a> Cache<'a> {
        pub(super) fn new(entry: &'a Entry) -> Result<Self, String> {
            Self::at(entry, &model::models_dir()?, &crate::user_data::data_dir())
        }

        fn at(entry: &'a Entry, models: &Path, data: &Path) -> Result<Self, String> {
            let role = cache_role(entry).ok_or("CACHE_UNSUPPORTED")?;
            let source = entry
                .artifacts
                .iter()
                .find(|a| a.role == role)
                .ok_or("CACHE_UNSUPPORTED")?;
            let dir = models.join(entry.directory_name);
            if let Ok(meta) = dir.symlink_metadata() {
                if !meta.file_type().is_dir() {
                    return Err("CACHE_UNSAFE_DIRECTORY".into());
                }
            }
            // Separate model roots (including isolated test and portable
            // profiles) cannot activate or invalidate one another's files.
            let root = Sha256::digest(models.as_os_str().as_encoded_bytes());
            Ok(Self {
                entry,
                source,
                graph: dir.join(".sotto-cache.ort"),
                index: data
                    .join("model-cache")
                    .join(format!("{}-{root:x}.json", entry.public_id)),
            })
        }

        fn version() -> &'static str {
            concat!("ort-mmap-v1-", env!("CARGO_PKG_VERSION"))
        }

        fn read_index(&self) -> Option<Index> {
            let meta = self.index.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > 4096 {
                return None;
            }
            let stored: Index = serde_json::from_slice(&fs::read(&self.index).ok()?).ok()?;
            let graph = self.graph.symlink_metadata().ok()?;
            (graph.is_file()
                && graph.len() == stored.bytes
                && stored.bytes > 0
                && stored.version == Self::version()
                && stored.profile == Profile::new(self.entry.public_id, "cpu"))
            .then_some(stored)
        }

        pub(super) fn info(&self) -> Option<CacheInfo> {
            let size = self.source.expected_bytes;
            let (state, bytes) =
                if *crate::mutex_recover::lock(&PREPARING) == Some(self.entry.public_id) {
                    ("preparing", size)
                } else if let Ok(meta) = self.graph.symlink_metadata() {
                    (
                        if self.read_index().is_some() {
                            "ready"
                        } else {
                            "invalid"
                        },
                        meta.len(),
                    )
                } else {
                    ("absent", size)
                };
            Some(CacheInfo {
                state,
                bytes,
                insufficient: state == "absent"
                    && crate::model_download::ensure_free_space(self.graph.parent()?, size)
                        .is_err(),
            })
        }

        fn invalidate(&self) {
            let _ = fs::remove_file(&self.index);
        }

        pub(super) fn delete_bundle(&self, path: &Path) -> Result<bool, String> {
            let _guard = ACCESS.try_lock().map_err(|_| "CACHE_BUSY")?;
            let removed = model::remove_bundle_path(path)?;
            self.invalidate();
            Ok(removed)
        }

        fn remove(&self) -> Result<(), String> {
            match fs::remove_file(&self.graph) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err("CACHE_REMOVE_FAILED".into()),
            }
            self.invalidate();
            Ok(())
        }

        fn prepare(&self) -> Result<(), String> {
            let dir = self.graph.parent().ok_or("CACHE_UNSUPPORTED")?;
            if self.graph.try_exists().map_err(|_| "CACHE_IO")? {
                return Err("CACHE_EXISTS".into());
            }
            crate::model_download::ensure_free_space(dir, self.source.expected_bytes)
                .map_err(|_| "CACHE_SPACE")?;
            model::verify_bundle_files(self.entry.public_id).map_err(|_| "CACHE_ORIGINAL")?;
            let model::ModelLoadSpec::Sherpa { files, .. } =
                model::model_load_spec(self.entry.public_id, false)?
            else {
                return Err("CACHE_UNSUPPORTED".into());
            };
            check_cancelled()?;
            let staged = tempfile::Builder::new()
                .prefix(".sotto-")
                .suffix(".ort")
                .tempfile_in(dir)
                .map_err(|_| "CACHE_IO")?
                .into_temp_path();
            let threads = crate::whisper::sherpa_threads();
            sherpa::export_ort(files.path(self.source.role)?, &staged, threads)
                .map_err(|_| "CACHE_EXPORT")?;
            check_cancelled()?;
            let mut probe = SherpaRecognizer::cached(&staged, &files, threads, self.entry.engine)
                .map_err(|_| "CACHE_PROBE")?;
            probe
                .transcribe(16000, &vec![0.0; 16000])
                .map_err(|_| "CACHE_PROBE")?;
            drop(probe);
            check_cancelled()?;
            let record = Index {
                version: Self::version().into(),
                profile: Profile::new(self.entry.public_id, "cpu"),
                bytes: staged.metadata().map_err(|_| "CACHE_IO")?.len(),
                sha256: model::file_digest(&staged).map_err(|_| "CACHE_IO")?,
            };
            let index_dir = self.index.parent().ok_or("CACHE_IO")?;
            fs::create_dir_all(index_dir).map_err(|_| "CACHE_IO")?;
            let mut index = tempfile::NamedTempFile::new_in(index_dir).map_err(|_| "CACHE_IO")?;
            index
                .write_all(&serde_json::to_vec(&record).map_err(|_| "CACHE_IO")?)
                .map_err(|_| "CACHE_IO")?;
            check_cancelled()?;
            staged
                .persist_noclobber(&self.graph)
                .map_err(|_| "CACHE_IO")?;
            if index.persist(&self.index).is_err() {
                let _ = fs::remove_file(&self.graph);
                return Err("CACHE_IO".into());
            }
            Ok(())
        }
    }

    fn check_cancelled() -> Result<(), String> {
        if CANCELLED.load(Ordering::Acquire) {
            Err("CACHE_CANCELLED".into())
        } else {
            Ok(())
        }
    }

    pub(super) fn cancel(entry: &Entry) -> Result<(), String> {
        if *crate::mutex_recover::lock(&PREPARING) == Some(entry.public_id) {
            CANCELLED.store(true, Ordering::Release);
        }
        Ok(())
    }

    pub(super) fn update(entry: &Entry, action: Action) -> Result<(), String> {
        let _access = ACCESS.try_lock().map_err(|_| "CACHE_BUSY")?;
        let cache = Cache::new(entry)?;
        if matches!(action, Action::Remove) {
            return cache.remove();
        }
        CANCELLED.store(false, Ordering::Release);
        *crate::mutex_recover::lock(&PREPARING) = Some(entry.public_id);
        let result = cache.prepare();
        *crate::mutex_recover::lock(&PREPARING) = None;
        result
    }

    // Explicit loads already verified the original on the blocking pool.
    // Restores always check it, even with a valid cache.
    pub(crate) fn open(
        name: &str,
        files: &BundleFiles,
        threads: i32,
        reason: crate::whisper::ModelLoadReason,
        can_open: impl FnOnce() -> bool,
    ) -> Result<Option<SherpaRecognizer>, String> {
        let restore = reason == crate::whisper::ModelLoadReason::Restore;
        let access = ACCESS.try_lock().ok();
        let cache = access.as_ref().and_then(|_| {
            let cache = Cache::new(model::bundle_manifest_entry(name).ok()?).ok()?;
            let index = cache.read_index()?;
            Some((cache, index))
        });
        let started = std::time::Instant::now();
        let verified = match cache.as_ref() {
            Some((cache, index)) => cache.verify(index, restore),
            None if restore => model::verify_bundle_files(name).map(|_| false),
            None => Ok(false),
        };
        if restore || cache.is_some() {
            crate::whisper::log_model_timing("verify", reason.label(), started, verified.is_ok());
        }
        let valid = verified?;
        if !can_open() {
            return Err("capture restore not confirmed".into());
        }
        let Some((cache, _)) = cache else {
            return Ok(None);
        };
        if valid {
            let started = std::time::Instant::now();
            if let Ok(recognizer) =
                SherpaRecognizer::cached(&cache.graph, files, threads, cache.entry.engine)
            {
                crate::whisper::log_model_timing("cached_context", reason.label(), started, true);
                return Ok(Some(recognizer));
            }
        }
        cache.invalidate();
        log::warn!("model cache rejected, using the original bundle");
        Ok(None)
    }

    impl Cache<'_> {
        fn verify(&self, index: &Index, restore: bool) -> Result<bool, String> {
            std::thread::scope(|s| {
                let original = restore.then(|| {
                    std::thread::Builder::new()
                        .spawn_scoped(s, || model::verify_bundle_files(self.entry.public_id))
                });
                let valid = model::file_digest(&self.graph).is_ok_and(|hash| hash == index.sha256);
                match original {
                    Some(Ok(task)) => task.join().map_err(|_| "CACHE_VERIFY_FAILED")??,
                    Some(Err(_)) => model::verify_bundle_files(self.entry.public_id)?,
                    None => (),
                }
                Ok(valid)
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn entry(id: &str) -> &'static Entry {
            model::bundle_manifest_entry(id).unwrap()
        }

        #[test]
        fn cache_actions_select_the_pinned_heavy_graph() {
            let root = tempfile::tempdir().unwrap();
            let cache = |id| Cache::at(entry(id), root.path(), root.path());
            for id in [
                "zipformer-ru",
                "zipformer-ru-streaming",
                "gigaam-multilingual-v2",
                "nemotron-streaming",
            ] {
                assert!(cache(id).is_err(), "{id}");
            }
            assert_eq!(cache("gigaam-v4").unwrap().source.role, ArtifactRole::Model);
            assert_eq!(
                cache("qwen3-asr-0.6b").unwrap().source.role,
                ArtifactRole::Decoder
            );
            assert_eq!(
                cache("parakeet-streaming-en").unwrap().source.role,
                ArtifactRole::Encoder
            );
            assert_eq!(
                cache("parakeet-ultra").unwrap().source.role,
                ArtifactRole::Encoder
            );
        }

        #[test]
        fn invalid_or_stale_graphs_are_not_trusted_and_cleanup_preserves_the_original() {
            let root = tempfile::tempdir().unwrap();
            let data = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("gigaam-v4"), root.path(), data.path()).unwrap();
            fs::create_dir_all(cache.graph.parent().unwrap()).unwrap();
            let original = cache.graph.with_file_name(cache.source.file_name);
            fs::write(&original, b"original").unwrap();
            assert_eq!(cache.info().unwrap().state, "absent");
            fs::write(&cache.graph, b"graph").unwrap();
            assert_eq!(cache.info().unwrap().state, "invalid");
            fs::create_dir_all(cache.index.parent().unwrap()).unwrap();
            let mut index = Index {
                profile: Profile::new("gigaam-v4", "cpu"),
                version: Cache::version().into(),
                bytes: 5,
                sha256: model::file_digest(&cache.graph).unwrap(),
            };
            let write =
                |r: &Index| fs::write(&cache.index, serde_json::to_vec(r).unwrap()).unwrap();
            write(&index);
            assert_eq!(cache.info().unwrap().state, "ready");
            assert!(cache.verify(&index, false).unwrap());
            fs::write(&cache.graph, b"other").unwrap();
            assert!(!cache.verify(&index, false).unwrap());
            fs::write(&cache.graph, b"shorter").unwrap();
            assert!(cache.read_index().is_none());
            fs::write(&cache.graph, b"graph").unwrap();
            index.profile.hardware.push('x');
            write(&index);
            assert!(cache.read_index().is_none());
            index.profile = Profile::new("gigaam-v3", "cpu");
            write(&index);
            assert!(cache.read_index().is_none());
            cache.remove().unwrap();
            cache.remove().unwrap();
            assert_eq!(fs::read(original).unwrap(), b"original");
            assert!(!cache.index.exists() && !cache.graph.exists());
        }

        #[test]
        #[ignore = "requires SOTTO_TEST_MODELS_DIR, SOTTO_TEST_SHERPA_MODEL and an isolated SOTTO_DATA_DIR"]
        fn round_trip_native_cache() {
            let id = std::env::var("SOTTO_TEST_SHERPA_MODEL").unwrap();
            let source = PathBuf::from(std::env::var_os("SOTTO_TEST_MODELS_DIR").unwrap());
            let data = std::env::var_os("SOTTO_DATA_DIR").expect("use an isolated data directory");
            let root = tempfile::tempdir().unwrap();
            let _guard = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", root.path());
            assert_eq!(model::models_dir().unwrap(), root.path());
            assert_eq!(crate::user_data::data_dir(), PathBuf::from(data));
            let entry = entry(&id);
            let dir = root.path().join(entry.directory_name);
            fs::create_dir(&dir).unwrap();
            for a in entry.artifacts {
                fs::copy(
                    source.join(entry.directory_name).join(a.file_name),
                    dir.join(a.file_name),
                )
                .unwrap();
            }
            let cache = Cache::new(entry).unwrap();
            update(entry, Action::Prepare).unwrap();
            assert_eq!(cache.info().unwrap().state, "ready");
            assert!(update(entry, Action::Prepare).is_err());
            let model::ModelLoadSpec::Sherpa { engine, files } =
                model::model_load_spec(&id, false).unwrap()
            else {
                panic!()
            };
            let threads = crate::whisper::sherpa_threads();
            assert!(open(
                &id,
                &files,
                threads,
                crate::whisper::ModelLoadReason::Restore,
                || false,
            )
            .is_err());
            assert_eq!(cache.info().unwrap().state, "ready");
            let mut normal = SherpaRecognizer::open(engine, &files, threads).unwrap();
            let mut cached = open(
                &id,
                &files,
                threads,
                crate::whisper::ModelLoadReason::Restore,
                || true,
            )
            .unwrap()
            .unwrap();
            assert_eq!(cached.is_streaming(), normal.is_streaming());
            let samples = vec![0.0; 16000];
            assert_eq!(
                cached.transcribe(16000, &samples).unwrap(),
                normal.transcribe(16000, &samples).unwrap()
            );
            drop(cached);
            fs::OpenOptions::new()
                .write(true)
                .open(&cache.graph)
                .unwrap()
                .write_all(b"broken")
                .unwrap();
            assert!(open(
                &id,
                &files,
                threads,
                crate::whisper::ModelLoadReason::Requested,
                || true,
            )
            .unwrap()
            .is_none());
            assert_eq!(cache.info().unwrap().state, "invalid");
            update(entry, Action::Remove).unwrap();
            assert_eq!(cache.info().unwrap().state, "absent");
            assert!(model::is_downloaded(&id));
            drop(normal);
            fs::write(files.path(cache.source.role).unwrap(), b"broken").unwrap();
            assert!(open(
                &id,
                &files,
                threads,
                crate::whisper::ModelLoadReason::Restore,
                || panic!("a corrupt source must be rejected before capture confirmation"),
            )
            .is_err());
        }
    }
}
