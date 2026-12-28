//! Only a verified, successfully probed local graph gets a cache index.
use crate::model::{self, BundleModelManifestEntry as Entry};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct CacheInfo {
    state: &'static str,
    bytes: u64,
    insufficient: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    preparation_id: Option<u32>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Action {
    Prepare,
    Cancel,
    Remove,
}

#[tauri::command]
pub(crate) async fn model_cache_action(
    app: tauri::AppHandle,
    model: String,
    action: Action,
    preparation_id: Option<u32>,
) -> Result<(), String> {
    let entry = model::bundle_manifest_entry(&model)?;
    #[cfg(sotto_sherpa)]
    {
        if matches!(action, Action::Cancel) {
            return native::cancel(entry, preparation_id.ok_or("CACHE_BUSY")?);
        }
        run_update(&app, entry, native::begin_update(entry, action)?).await
    }
    #[cfg(not(sotto_sherpa))]
    {
        let _ = (app, entry, action, preparation_id);
        Err("CACHE_UNSUPPORTED".into())
    }
}

#[cfg(sotto_sherpa)]
async fn run_update(
    app: &tauri::AppHandle,
    entry: &'static Entry,
    work: native::Update,
) -> Result<(), String> {
    use tauri::Emitter;

    // Reserve queued jobs immediately so cancellation and deletion see them.
    // Only one graph at a time may allocate a second set of model weights.
    static EXPORT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let permit = if let Some(id) = work.preparation_id {
        let _ = app.emit_to(
            "main",
            "model-cache-preparing",
            serde_json::json!({"model": entry.public_id, "preparation_id": id}),
        );
        Some(EXPORT.acquire().await.map_err(|_| "CACHE_FAILED")?)
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        work.run()
    })
    .await
    .map_err(|_| "CACHE_FAILED".to_string())?
}

#[cfg(sotto_sherpa)]
pub(crate) fn after_download(app: &tauri::AppHandle, entry: &'static Entry) {
    if let Some(work) = native::download_update(entry) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            finish_automatic(&app, entry, work).await;
        });
    }
}

#[cfg(sotto_sherpa)]
async fn finish_automatic(app: &tauri::AppHandle, entry: &'static Entry, work: native::Update) {
    use tauri::Emitter;
    if let Err(error) = run_update(app, entry, work).await {
        if error != "CACHE_CANCELLED" {
            log::warn!("automatic model cache unavailable, keeping original bundle");
        }
    }
    let _ = app.emit_to("main", "model-cache-finished", entry.public_id);
}

#[cfg(all(
    sotto_sherpa,
    any(windows, all(target_os = "macos", target_arch = "aarch64"))
))]
pub(crate) async fn upgrade_installed(app: &tauri::AppHandle) {
    // The configured model gets the first load. Backfill even when the app
    // starts in cloud mode or another model is selected.
    for entry in model::bundle_manifest() {
        if !entry
            .artifacts
            .iter()
            .any(|a| crate::sherpa::compact::recipe(a).is_some())
        {
            continue;
        }
        while crate::whisper::app_is_busy(app) {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let work =
            tauri::async_runtime::spawn_blocking(move || native::automatic_update(entry)).await;
        if let Ok(Some(work)) = work {
            finish_automatic(app, entry, work).await;
        }
    }
}

pub(crate) fn info(entry: &Entry) -> Option<CacheInfo> {
    #[cfg(sotto_sherpa)]
    if native::cache_role(entry).is_some() && model::is_downloaded(entry.public_id) {
        return native::Cache::new(entry).ok()?.info();
    }
    let _ = entry;
    None
}

#[cfg(sotto_sherpa)]
pub(crate) use native::{check_open, is_cache_file, reserve_delete, CheckedOpen, Deletion};

#[cfg(sotto_sherpa)]
mod native {
    use super::*;
    use crate::model::{ArtifactRole, BundleFiles, ModelEngine};
    use crate::model_performance::Profile;
    use crate::sherpa::{self, SherpaRecognizer};
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Operation {
        Preparing(u32),
        Cancelled(u32),
        Publishing(u32),
        Removing,
        Deleting,
    }

    impl Operation {
        fn preparation_id(&self) -> Option<u32> {
            match *self {
                Self::Preparing(id) | Self::Cancelled(id) | Self::Publishing(id) => Some(id),
                _ => None,
            }
        }
    }

    // Reserve the model before queuing work. Never hold a mutex across a native
    // call or an await, including the engine's reply to an unload request.
    struct Active {
        jobs: BTreeMap<&'static str, Operation>,
        // An open may read the original during cache preparation or removal.
        // Finishing that job must not release the bundle for deletion.
        opening: BTreeSet<&'static str>,
    }

    static ACTIVE: Mutex<Active> = Mutex::new(Active {
        jobs: BTreeMap::new(),
        opening: BTreeSet::new(),
    });
    // A readable index can survive a failed unlink. Scope rejections to the
    // profile and model root, just like the index itself.
    static REJECTED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());
    const GRAPH_NAME: &str = ".sotto-cache.ort";
    const STAGING_NAME: &str = ".sotto-cache.pending.ort";

    #[cfg(windows)]
    const COMPACT_VERSION: &str = "onnx-external-probed-v2";
    #[cfg(not(windows))]
    const COMPACT_VERSION: &str = "onnx-external-v1";
    const COMPACT_NAME: &str = ".sotto-cache.onnx";
    const COMPACT_STAGING: &str = ".sotto-cache.pending.onnx";

    pub(crate) fn is_cache_file(entry: &Entry, name: &str) -> bool {
        match name {
            GRAPH_NAME | STAGING_NAME => cache_role(entry).is_some(),
            COMPACT_NAME | COMPACT_STAGING => entry
                .artifacts
                .iter()
                .any(|file| sherpa::compact::recipe(file).is_some()),
            _ => false,
        }
    }

    struct Reservation(&'static str);

    impl Reservation {
        fn claim(entry: &Entry, op: Operation) -> Result<Self, String> {
            let mut active = crate::mutex_recover::lock(&ACTIVE);
            if active.opening.contains(entry.public_id) || active.jobs.contains_key(entry.public_id)
            {
                return Err("CACHE_BUSY".into());
            }
            active.jobs.insert(entry.public_id, op);
            Ok(Self(entry.public_id))
        }

        fn check_cancelled(&self) -> Result<(), String> {
            if matches!(
                crate::mutex_recover::lock(&ACTIVE).jobs.get(self.0),
                Some(Operation::Cancelled(_))
            ) {
                return Err("CACHE_CANCELLED".into());
            }
            Ok(())
        }

        fn begin_publish(&self) -> Result<(), String> {
            let mut active = crate::mutex_recover::lock(&ACTIVE);
            let Some(Operation::Preparing(id)) = active.jobs.get(self.0).copied() else {
                return Err("CACHE_CANCELLED".into());
            };
            active.jobs.insert(self.0, Operation::Publishing(id));
            Ok(())
        }
    }

    impl Drop for Reservation {
        fn drop(&mut self) {
            crate::mutex_recover::lock(&ACTIVE).jobs.remove(self.0);
        }
    }

    pub(crate) struct Deletion {
        _reservation: Reservation,
        pub(crate) entry: &'static Entry,
    }

    pub(crate) fn reserve_delete(entry: &'static Entry) -> Result<Deletion, String> {
        Ok(Deletion {
            _reservation: Reservation::claim(entry, Operation::Deleting)?,
            entry,
        })
    }

    impl Deletion {
        pub(crate) fn invalidate(self) {
            if let Ok(cache) = Cache::new(self.entry) {
                cache.invalidate();
                cache.clear_opt_out();
            }
        }
    }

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
        compact: Option<sherpa::compact::Compact>,
        index: PathBuf,
        source: &'a model::BundleArtifactManifestEntry,
    }

    pub(super) fn cache_role(entry: &Entry) -> Option<ArtifactRole> {
        match entry.engine {
            ModelEngine::SherpaNemoCtc
            | ModelEngine::SherpaOmnilingualCtc
            | ModelEngine::SherpaSenseVoice => Some(ArtifactRole::Model),
            ModelEngine::SherpaNemoTransducer
            | ModelEngine::SherpaTransducer
            | ModelEngine::SherpaStreamingTransducer
            | ModelEngine::SherpaGigaamRnnt
            | ModelEngine::SherpaCanary => Some(ArtifactRole::Encoder),
            ModelEngine::SherpaQwen3Asr => Some(ArtifactRole::Decoder),
            ModelEngine::SherpaMoonshine => Some(ArtifactRole::UncachedDecoder),
            ModelEngine::Whisper | ModelEngine::TinyAsr => None,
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
            let index = data
                .join("model-cache")
                .join(format!("{}-{root:x}.json", entry.public_id));
            // On Windows a legacy ORT file survives until publication, but never
            // supplies the recognizer for a compact-only model.
            let compact = sherpa::compact::recipe(source);
            #[cfg(windows)]
            if compact.is_none()
                && matches!(
                    entry.public_id,
                    "gigaam-v3"
                        | "gigaam-v4"
                        | "gigaam-multilingual-v2"
                        | "parakeet-tdt-v3"
                        | "parakeet-ultra"
                )
            {
                return Err("CACHE_UNSUPPORTED".into());
            }
            #[cfg(not(windows))]
            let compact = compact.filter(|_| {
                dir.join(GRAPH_NAME).symlink_metadata().is_err()
                    || (dir.join(COMPACT_NAME).symlink_metadata().is_ok()
                        && Self::stored_index(&index).is_some_and(|i| i.version == COMPACT_VERSION))
            });
            Ok(Self {
                entry,
                source,
                compact,
                graph: dir.join(if compact.is_some() {
                    COMPACT_NAME
                } else {
                    GRAPH_NAME
                }),
                index,
            })
        }

        fn version(&self) -> &'static str {
            if self.compact.is_some() {
                COMPACT_VERSION
            } else {
                concat!("ort-mmap-v1-", env!("CARGO_PKG_VERSION"))
            }
        }

        fn stored_index(path: &Path) -> Option<Index> {
            let meta = path.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > 4096 {
                return None;
            }
            serde_json::from_slice(&fs::read(path).ok()?).ok()
        }

        fn read_index(&self) -> Option<Index> {
            if crate::mutex_recover::lock(&REJECTED).contains(&self.index) {
                return None;
            }
            let stored = Self::stored_index(&self.index)?;
            let graph = self.graph.symlink_metadata().ok()?;
            (graph.is_file()
                && graph.len() == stored.bytes
                && stored.bytes > 0
                && stored.version == self.version()
                && self.compact.is_none_or(|recipe| {
                    stored.bytes == recipe.bytes && stored.sha256 == recipe.digest
                })
                && stored.profile == Profile::new(self.entry.public_id, "cpu"))
            .then_some(stored)
        }

        fn source_is_safe(&self) -> bool {
            self.compact.is_none()
                || self
                    .graph
                    .with_file_name(self.source.file_name)
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file())
        }

        fn estimate(&self) -> u64 {
            self.compact
                .map_or(self.source.expected_bytes, |recipe| recipe.bytes)
        }

        fn staging_name(&self) -> &'static str {
            if self.compact.is_some() {
                COMPACT_STAGING
            } else {
                STAGING_NAME
            }
        }

        fn opt_out(&self) -> PathBuf {
            self.index.with_extension("manual")
        }

        fn opt_out_of_preparation(&self) -> Result<(), String> {
            if sherpa::compact::recipe(self.source).is_none() {
                return Ok(());
            }
            fs::create_dir_all(self.index.parent().ok_or("CACHE_IO")?).map_err(|_| "CACHE_IO")?;
            match fs::File::create_new(self.opt_out()) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
                Err(_) => Err("CACHE_IO".into()),
            }
        }

        fn clear_opt_out(&self) {
            if sherpa::compact::recipe(self.source).is_some() {
                let _ = fs::remove_file(self.opt_out());
                #[cfg(windows)]
                let _ = fs::remove_file(self.index.with_extension("incompatible"));
            }
        }

        // A failed probe suppresses only automatic retries for this exact
        // profile. The marker cannot authorize a graph or replace a valid index.
        #[cfg(windows)]
        fn probe_key(&self) -> Option<Vec<u8>> {
            let id = self.entry.public_id;
            serde_json::to_vec(&(
                Profile::new(id, "cpu"),
                self.compact?.digest,
                self.version(),
                env!("CARGO_PKG_VERSION"),
                sherpa::inference_threads(id),
            ))
            .ok()
        }

        #[cfg(windows)]
        fn incompatible(&self) -> bool {
            let path = self.index.with_extension("incompatible");
            path.symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= 4096)
                && self
                    .probe_key()
                    .is_some_and(|key| fs::read(path).is_ok_and(|saved| saved == key))
        }

        #[cfg(windows)]
        fn remember_incompatible(&self) -> std::io::Result<()> {
            let (Some(dir), Some(key)) = (self.index.parent(), self.probe_key()) else {
                return Ok(());
            };
            fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(&key)?;
            temp.persist(self.index.with_extension("incompatible"))?;
            Ok(())
        }

        fn has_interrupted_export(&self, preparation_id: Option<u32>) -> bool {
            preparation_id.is_none()
                && [STAGING_NAME, COMPACT_STAGING].iter().any(|name| {
                    is_cache_file(self.entry, name) && self.graph.with_file_name(name).exists()
                })
        }

        pub(super) fn info(&self) -> Option<CacheInfo> {
            let size = self.estimate();
            let preparation_id = crate::mutex_recover::lock(&ACTIVE)
                .jobs
                .get(self.entry.public_id)
                .and_then(Operation::preparation_id);
            if self.has_interrupted_export(preparation_id) {
                if let Ok(_guard) = Reservation::claim(self.entry, Operation::Removing) {
                    self.reclaim_interrupted();
                }
            }
            let (state, bytes) = if preparation_id.is_some() {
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
                preparation_id,
                insufficient: state == "absent"
                    && crate::model_download::ensure_free_space(self.graph.parent()?, size)
                        .is_err(),
            })
        }

        fn invalidate(&self) {
            match fs::remove_file(&self.index) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    crate::mutex_recover::lock(&REJECTED).insert(self.index.clone());
                }
                _ => {
                    crate::mutex_recover::lock(&REJECTED).remove(&self.index);
                }
            }
        }

        fn publish_index(&self, index: tempfile::NamedTempFile) -> Result<(), String> {
            index.persist(&self.index).map_err(|_| "CACHE_IO")?;
            crate::mutex_recover::lock(&REJECTED).remove(&self.index);
            Ok(())
        }

        // A direct process exit skips TempPath::drop. Reclaim only our
        // reserved staging path while holding this model's reservation.
        fn reclaim_interrupted(&self) {
            for name in [STAGING_NAME, COMPACT_STAGING] {
                let path = self.graph.with_file_name(name);
                if is_cache_file(self.entry, name)
                    && path.symlink_metadata().is_ok_and(|meta| meta.is_file())
                {
                    let _ = fs::remove_file(path);
                }
            }
        }

        fn remove_legacy(&self) {
            let legacy = self.graph.with_file_name(GRAPH_NAME);
            if legacy.symlink_metadata().is_ok_and(|m| m.is_file()) {
                // A mapped file may remain allocated until the current recognizer unloads.
                if fs::remove_file(legacy).is_err() {
                    log::warn!("old model cache cleanup deferred until next launch");
                }
            }
        }

        fn remove(&self) -> Result<(), String> {
            for name in [GRAPH_NAME, COMPACT_NAME] {
                if !is_cache_file(self.entry, name) {
                    continue;
                }
                match fs::remove_file(self.graph.with_file_name(name)) {
                    Ok(()) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(_) => return Err("CACHE_REMOVE_FAILED".into()),
                }
            }
            self.invalidate();
            Ok(())
        }

        fn recognizer(
            &self,
            graph: &Path,
            files: &BundleFiles,
            threads: i32,
        ) -> Result<SherpaRecognizer, String> {
            let files = files.with_cached_graph(self.source.role, graph)?;
            SherpaRecognizer::cached(&files, threads, self.entry.engine)
        }

        fn prepare(&self, job: &Reservation, replace: bool) -> Result<(), String> {
            job.check_cancelled()?;
            self.reclaim_interrupted();
            let dir = self.graph.parent().ok_or("CACHE_UNSUPPORTED")?;
            match self.graph.symlink_metadata() {
                Ok(meta) if !replace || !meta.is_file() => return Err("CACHE_EXISTS".into()),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err("CACHE_IO".into()),
                _ => (),
            }
            crate::model_download::ensure_free_space(dir, self.estimate())
                .map_err(|_| "CACHE_SPACE")?;
            if !self.source_is_safe() {
                return Err("CACHE_ORIGINAL".into());
            }
            model::verify_bundle_files(self.entry.public_id).map_err(|_| "CACHE_ORIGINAL")?;
            let model::ModelLoadSpec::Sherpa { files, .. } =
                model::model_load_spec(self.entry.public_id, false)?
            else {
                return Err("CACHE_UNSUPPORTED".into());
            };
            job.check_cancelled()?;
            let staged = tempfile::Builder::new()
                .prefix(self.staging_name())
                .rand_bytes(0)
                .tempfile_in(dir)
                .map_err(|_| "CACHE_IO")?
                .into_temp_path();
            let threads = sherpa::inference_threads(self.entry.public_id);
            let input = files.path(self.source.role)?;
            if let Some(recipe) = self.compact {
                recipe.export(self.source, input, &staged)?;
                // Check the pinned references before even probing the native loader.
                if model::file_digest(&staged)? != recipe.digest {
                    job.check_cancelled()?;
                    return Err(if cfg!(windows) {
                        "CACHE_INCOMPATIBLE"
                    } else {
                        "CACHE_EXPORT"
                    }
                    .into());
                }
            } else {
                sherpa::export_ort(input, &staged, threads.min(8)).map_err(|_| "CACHE_EXPORT")?;
            }
            job.check_cancelled()?;
            #[cfg(windows)]
            if self.compact.is_some() {
                let samples = sherpa::compact::probe_samples();
                // Release the reference session before allocating the candidate.
                let reference = SherpaRecognizer::open(self.entry.engine, &files, threads)
                    .and_then(|mut rec| rec.transcribe(16000, &samples))
                    .map_err(|_| "CACHE_PROBE")?;
                job.check_cancelled()?;
                let candidate = self
                    .recognizer(&staged, &files, threads)
                    .and_then(|mut rec| rec.transcribe(16000, &samples))
                    .map_err(|_| "CACHE_PROBE")?;
                job.check_cancelled()?;
                if !probe_matches(&reference, &candidate) {
                    return Err("CACHE_INCOMPATIBLE".into());
                }
            }
            if !cfg!(windows) || self.compact.is_none() {
                self.recognizer(&staged, &files, threads)
                    .and_then(|mut probe| probe.transcribe(16000, &vec![0.0; 16000]))
                    .map_err(|_| "CACHE_PROBE")?;
            }
            job.check_cancelled()?;
            let record = Index {
                version: self.version().into(),
                profile: Profile::new(self.entry.public_id, "cpu"),
                bytes: staged.metadata().map_err(|_| "CACHE_IO")?.len(),
                sha256: model::file_digest(&staged).map_err(|_| "CACHE_IO")?,
            };
            if self
                .compact
                .is_some_and(|r| r.digest != record.sha256 || r.bytes != record.bytes)
            {
                return Err("CACHE_EXPORT".into());
            }
            let index_dir = self.index.parent().ok_or("CACHE_IO")?;
            fs::create_dir_all(index_dir).map_err(|_| "CACHE_IO")?;
            let mut index = tempfile::NamedTempFile::new_in(index_dir).map_err(|_| "CACHE_IO")?;
            index
                .write_all(&serde_json::to_vec(&record).map_err(|_| "CACHE_IO")?)
                .map_err(|_| "CACHE_IO")?;
            job.begin_publish()?;
            if replace {
                // Only an invalid or uncommitted compact graph can be replaced.
                // Preserve the old ORT file until the index switches.
                staged.persist(&self.graph).map_err(|_| "CACHE_IO")?;
            } else {
                staged
                    .persist_noclobber(&self.graph)
                    .map_err(|_| "CACHE_IO")?;
            }
            if let Err(error) = self.publish_index(index) {
                let _ = fs::remove_file(&self.graph);
                return Err(error);
            }
            if replace || (cfg!(windows) && self.compact.is_some()) {
                self.remove_legacy();
            }
            Ok(())
        }
    }

    #[cfg(windows)]
    fn probe_matches(reference: &str, candidate: &str) -> bool {
        !reference.trim().is_empty() && reference == candidate
    }

    pub(super) fn cancel(entry: &Entry, id: u32) -> Result<(), String> {
        let mut active = crate::mutex_recover::lock(&ACTIVE);
        match active.jobs.get(entry.public_id) {
            Some(Operation::Preparing(current) | Operation::Cancelled(current))
                if *current == id =>
            {
                active
                    .jobs
                    .insert(entry.public_id, Operation::Cancelled(id));
                Cache::new(entry)?.opt_out_of_preparation()
            }
            _ => Err("CACHE_BUSY".into()),
        }
    }

    pub(super) struct Update {
        entry: &'static Entry,
        automatic: bool,
        job: Reservation,
        pub(super) preparation_id: Option<u32>,
    }

    pub(super) fn download_update(entry: &'static Entry) -> Option<Update> {
        let cache = Cache::new(entry).ok()?;
        cache.compact?;
        if cache.graph.try_exists().ok()? {
            return None;
        }
        let work = begin_update(entry, Action::Prepare).ok()?;
        cache.clear_opt_out();
        Some(work)
    }

    #[cfg(any(test, windows, all(target_os = "macos", target_arch = "aarch64")))]
    pub(super) fn automatic_update(entry: &'static Entry) -> Option<Update> {
        let cache = Cache::new(entry).ok()?;
        sherpa::compact::recipe(cache.source)?;
        if !model::is_downloaded(entry.public_id) || cache.opt_out().try_exists().unwrap_or(true) {
            return None;
        }
        if cache.compact.is_some()
            && cache
                .read_index()
                .is_some_and(|i| cache.verify(&i, false).unwrap_or(false))
        {
            // Recover an exit after switching the index but before unlinking the old graph.
            if cache.graph.with_file_name(GRAPH_NAME).exists() {
                let _guard = Reservation::claim(entry, Operation::Removing).ok()?;
                cache.remove_legacy();
            }
            return None;
        }
        #[cfg(windows)]
        if cache.incompatible() {
            return None;
        }
        let mut work = begin_update(entry, Action::Prepare).ok()?;
        // Removal or another export could have finished during the digest check.
        if cache.opt_out().try_exists().unwrap_or(true) {
            return None;
        }
        work.automatic = true;
        Some(work)
    }

    pub(super) fn begin_update(entry: &'static Entry, action: Action) -> Result<Update, String> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let op = match action {
            Action::Prepare => Operation::Preparing(NEXT.fetch_add(1, Ordering::Relaxed)),
            Action::Remove => Operation::Removing,
            Action::Cancel => return Err("CACHE_BUSY".into()),
        };
        Ok(Update {
            entry,
            automatic: false,
            job: Reservation::claim(entry, op)?,
            preparation_id: op.preparation_id(),
        })
    }

    impl Update {
        pub(super) fn run(self) -> Result<(), String> {
            let mut cache = Cache::new(self.entry)?;
            if self.preparation_id.is_none() {
                cache.opt_out_of_preparation()?;
                return cache.remove();
            }
            if self.automatic {
                cache.compact =
                    Some(sherpa::compact::recipe(cache.source).ok_or("CACHE_UNSUPPORTED")?);
                cache.graph.set_file_name(COMPACT_NAME);
            }
            let result = cache.prepare(&self.job, self.automatic);
            match &result {
                #[cfg(windows)]
                Err(error) if error == "CACHE_INCOMPATIBLE" => {
                    let _ = cache.remember_incompatible();
                }
                Err(error) if error == "CACHE_CANCELLED" => cache.opt_out_of_preparation()?,
                Ok(()) => cache.clear_opt_out(),
                _ => (),
            }
            result
        }
    }

    // A check applies to a single queued open. Keep the reservation through
    // route validation and native construction, including cancellation.
    pub(crate) struct CheckedOpen {
        id: &'static str,
        graph: Option<(Cache<'static>, bool)>,
        reason: Option<crate::whisper::ModelLoadReason>,
    }

    impl Drop for CheckedOpen {
        fn drop(&mut self) {
            crate::mutex_recover::lock(&ACTIVE).opening.remove(self.id);
        }
    }

    #[cfg(test)]
    fn open(
        name: &str,
        files: &BundleFiles,
        threads: i32,
        reason: crate::whisper::ModelLoadReason,
        can_open: impl FnOnce() -> bool,
    ) -> Result<Option<SherpaRecognizer>, String> {
        check_open(name, reason)?.open(files, threads, can_open)
    }

    pub(crate) fn check_open(
        name: &str,
        reason: crate::whisper::ModelLoadReason,
    ) -> Result<CheckedOpen, String> {
        let check_source = reason.verifies_on_engine();
        let entry = model::bundle_manifest_entry(name)?;
        let id = entry.public_id;
        let use_cache = {
            let mut active = crate::mutex_recover::lock(&ACTIVE);
            if active.jobs.get(id) == Some(&Operation::Deleting) || !active.opening.insert(id) {
                return Err("CACHE_BUSY".into());
            }
            !active.jobs.contains_key(id)
        };
        let mut checked = CheckedOpen {
            id,
            graph: None,
            reason: Some(reason),
        };
        let cache = use_cache.then_some(entry).and_then(|entry| {
            let cache = Cache::new(entry).ok()?;
            let index = cache.read_index()?;
            Some((cache, index))
        });
        let started = std::time::Instant::now();
        let verified = match cache.as_ref() {
            Some((cache, index)) => cache.verify(index, check_source),
            None if check_source => model::verify_bundle_files(name).map(|_| false),
            None => Ok(false),
        };
        if check_source || cache.is_some() {
            crate::whisper::log_model_timing("verify", reason.label(), started, verified.is_ok());
        }
        let valid = verified?;
        checked.graph = cache.map(|(cache, _)| (cache, valid));
        Ok(checked)
    }

    impl CheckedOpen {
        pub(crate) fn open(
            &mut self,
            files: &BundleFiles,
            threads: i32,
            can_open: impl FnOnce() -> bool,
        ) -> Result<Option<SherpaRecognizer>, String> {
            // Consume the verification once, even on cancellation or fallback.
            let reason = self.reason.take().ok_or("MODEL_CHECK_CONSUMED")?;
            if self.id != files.public_id {
                return Err("MODEL_BUNDLE_MISMATCH".into());
            }
            if !can_open() {
                return Err("capture restore not confirmed".into());
            }
            let Some((cache, valid)) = self.graph.take() else {
                return Ok(None);
            };
            if valid {
                let started = std::time::Instant::now();
                if let Ok(recognizer) = cache.recognizer(&cache.graph, files, threads) {
                    crate::whisper::log_model_timing(
                        "cached_context",
                        reason.label(),
                        started,
                        true,
                    );
                    return Ok(Some(recognizer));
                }
            }
            cache.invalidate();
            log::warn!("model cache rejected, using the original bundle");
            Ok(None)
        }
    }

    impl Cache<'_> {
        fn verify(&self, index: &Index, check_source: bool) -> Result<bool, String> {
            std::thread::scope(|s| {
                let original = check_source.then(|| {
                    std::thread::Builder::new()
                        .spawn_scoped(s, || model::verify_bundle_files(self.entry.public_id))
                });
                let valid = self.source_is_safe()
                    && model::file_digest(&self.graph).is_ok_and(|hash| hash == index.sha256);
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
        fn cache_is_offered_only_for_downloaded_models_and_deletion_clears_the_index() {
            // The public wrappers resolve both roots from the environment. Isolate
            // them in a child so concurrent tests cannot observe either override.
            let Some(root) = std::env::var_os("SOTTO_TEST_CACHE_ROOT") else {
                let temp = tempfile::tempdir().unwrap();
                let root = temp.path().join("profile");
                let result = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "model_cache::native::tests::cache_is_offered_only_for_downloaded_models_and_deletion_clears_the_index"])
                    .env("SOTTO_TEST_CACHE_ROOT", &root)
                    .env("SOTTO_DATA_DIR", &root)
                    .env("SOTTO_MODELS_DIR", root.join("models"))
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stdout)
                );
                assert!(root.join("checked").exists());
                return;
            };
            let root = PathBuf::from(root);
            assert_eq!(crate::user_data::data_dir(), root);
            assert_eq!(model::models_dir().unwrap(), root.join("models"));
            // Never write into a pre-existing profile, even with inherited overrides.
            fs::create_dir(&root).unwrap();
            let model = entry("gigaam-v4");
            assert!(crate::model_cache::info(model).is_none());
            let cache = Cache::new(model).unwrap();
            let dir = cache.graph.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            for artifact in model.artifacts {
                fs::File::create(dir.join(artifact.file_name))
                    .unwrap()
                    .set_len(artifact.expected_bytes)
                    .unwrap();
            }
            assert_eq!(crate::model_cache::info(model).unwrap().state, "absent");
            fs::create_dir_all(cache.index.parent().unwrap()).unwrap();
            let id = model.public_id;
            let model::ModelLoadSpec::Sherpa { files, .. } =
                model::model_load_spec(id, false).unwrap()
            else {
                panic!()
            };
            assert_open_lifetime(model, &files);
            if cache.compact.is_some() {
                assert!(automatic_update(entry("zipformer-ru")).is_none());
                assert!(automatic_update(model).is_some());
                #[cfg(windows)]
                {
                    cache.remember_incompatible().unwrap();
                    assert!(automatic_update(model).is_none());
                    fs::write(
                        cache.index.with_extension("incompatible"),
                        b"previous profile",
                    )
                    .unwrap();
                    assert!(automatic_update(model).is_some());
                    cache.clear_opt_out();
                }
                let legacy = dir.join(GRAPH_NAME);
                fs::write(&legacy, b"legacy").unwrap();
                fs::write(&cache.index, b"old-index").unwrap();
                let update = automatic_update(model).expect("upgrade installed ORT automatically");
                assert_eq!(update.run().unwrap_err(), "CACHE_ORIGINAL");
                assert_eq!(fs::read(&legacy).unwrap(), b"legacy");
                assert_eq!(fs::read(&cache.index).unwrap(), b"old-index");
                let update = automatic_update(model).unwrap();
                cancel(model, update.preparation_id.unwrap()).unwrap();
                assert!(cache.opt_out().exists());
                drop(update);
                assert!(automatic_update(model).is_none());
                cache.clear_opt_out();
                let publishing = automatic_update(model).unwrap();
                publishing.job.begin_publish().unwrap();
                assert!(cancel(model, publishing.preparation_id.unwrap()).is_err());
                assert!(!cache.opt_out().exists());
                drop(publishing);
                let update = automatic_update(model).unwrap();
                cancel(model, update.preparation_id.unwrap()).unwrap();
                assert!(cache.opt_out().exists());
                assert_eq!(update.run().unwrap_err(), "CACHE_CANCELLED");
                assert_eq!(fs::read(&legacy).unwrap(), b"legacy");
                assert_eq!(fs::read(&cache.index).unwrap(), b"old-index");
                begin_update(model, Action::Remove).unwrap().run().unwrap();
                assert!(!legacy.exists());
                assert!(automatic_update(model).is_none());
                let job = download_update(model).unwrap();
                assert!(!cache.opt_out().exists());
                assert!(automatic_update(model).is_none());
                assert_eq!(cache.info().unwrap().state, "preparing");
                assert!(reserve_delete(model).is_err());
                cancel(model, job.preparation_id.unwrap()).unwrap();
                assert_eq!(job.run().unwrap_err(), "CACHE_CANCELLED");
                assert_eq!(cache.info().unwrap().state, "absent");
                assert!(automatic_update(model).is_none());
                cache.clear_opt_out();
                assert_eq!(
                    automatic_update(model).unwrap().run().unwrap_err(),
                    "CACHE_ORIGINAL"
                );
                assert!(!cache.graph.exists());
            }
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            {
                use crate::whisper::ModelLoadReason::Startup;
                // The sparse bundle has the expected sizes, but contains no valid weights.
                let rejected = || {
                    let result = open(id, &files, 1, Startup, || panic!("unchecked source"));
                    assert!(matches!(result, Err(s) if s.contains("SHA256_MISMATCH")));
                };
                rejected();
                fs::write(&cache.graph, b"graph").unwrap();
                let index = Index {
                    profile: Profile::new(id, "cpu"),
                    version: cache.version().into(),
                    bytes: 5,
                    sha256: model::file_digest(&cache.graph).unwrap(),
                };
                fs::write(&cache.index, serde_json::to_vec(&index).unwrap()).unwrap();
                // A matching local index cannot bless arbitrary external references.
                assert!(cache.read_index().is_none());
                rejected();
            }
            fs::write(&cache.index, b"stale").unwrap();
            cache.opt_out_of_preparation().unwrap();
            reserve_delete(model).unwrap().invalidate();
            assert!(!cache.opt_out().exists());
            assert!(!cache.index.exists());
            fs::write(root.join("checked"), b"").unwrap();
        }

        fn assert_open_lifetime(model: &'static Entry, files: &BundleFiles) {
            use crate::whisper::ModelLoadReason::Requested;
            let id = model.public_id;
            for action in [None, Some(Action::Prepare), Some(Action::Remove)] {
                let job = action.map(|a| begin_update(model, a).unwrap());
                let mut checked = check_open(id, Requested).unwrap();
                // A concurrent cache job can finish before the original is opened.
                drop(job);
                assert!(reserve_delete(model).is_err());
                assert!(checked.open(files, 1, || true).unwrap().is_none());
                assert!(
                    reserve_delete(model).is_err(),
                    "bundle deletion admitted before native open"
                );
                assert!(
                    matches!(checked.open(files, 1, || true), Err(e) if e == "MODEL_CHECK_CONSUMED")
                );
                drop(checked);
                let deletion = reserve_delete(model).unwrap();
                assert!(matches!(check_open(id, Requested), Err(e) if e == "CACHE_BUSY"));
                drop(deletion);
            }
            let mut cancelled = check_open(id, Requested).unwrap();
            assert!(cancelled.open(files, 1, || false).is_err());
            assert!(
                matches!(cancelled.open(files, 1, || true), Err(e) if e == "MODEL_CHECK_CONSUMED")
            );
            drop(cancelled);
            assert!(reserve_delete(model).is_ok());
        }

        #[test]
        fn interrupted_export_is_reclaimed_without_touching_other_files() {
            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("gigaam-v4"), root.path(), root.path()).unwrap();
            let dir = cache.graph.parent().unwrap();
            fs::create_dir(dir).unwrap();
            let interrupted = dir.join(cache.staging_name());
            assert!(!cache.has_interrupted_export(None));
            fs::write(&interrupted, b"unfinished").unwrap();
            assert!(!cache.has_interrupted_export(Some(1)));
            let keep = [
                "model.onnx",
                "own.ort",
                cache.graph.file_name().unwrap().to_str().unwrap(),
                ".sotto-backup.ort",
            ];
            for name in keep {
                fs::write(dir.join(name), b"keep").unwrap();
            }
            assert_eq!(cache.info().unwrap().state, "invalid");
            assert!(!interrupted.exists());
            for name in keep {
                assert_eq!(fs::read(dir.join(name)).unwrap(), b"keep");
            }
        }

        #[test]
        fn cancelling_an_inactive_export_does_not_report_success() {
            assert!(cancel(entry("parakeet-tdt-v2-en"), 1).is_err());
        }

        #[test]
        fn queued_export_can_be_cancelled_and_only_reserves_its_own_model() {
            let model = entry("qwen3-asr-0.6b");
            let other = entry("parakeet-streaming-en");
            let queued = begin_update(model, Action::Prepare).unwrap();
            assert!(reserve_delete(model).is_err());
            let deletion = reserve_delete(other).unwrap();
            assert!(begin_update(other, Action::Remove).is_err());
            drop(deletion);
            let id = queued.preparation_id.unwrap();
            assert!(cancel(other, id).is_err());
            cancel(model, id).unwrap();
            assert_eq!(queued.run().unwrap_err(), "CACHE_CANCELLED");
            let deletion = reserve_delete(model).unwrap();
            assert!(begin_update(model, Action::Prepare).is_err());
            drop(deletion);

            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(model, root.path(), root.path()).unwrap();
            fs::create_dir(cache.graph.parent().unwrap()).unwrap();
            let staging = cache.graph.with_file_name(STAGING_NAME);
            fs::write(&staging, b"active").unwrap();
            let work = begin_update(model, Action::Prepare).unwrap();
            assert_eq!(cache.info().unwrap().state, "preparing");
            assert!(staging.exists());
            assert!(cancel(model, id).is_err());
            work.job.check_cancelled().unwrap();
            cancel(model, cache.info().unwrap().preparation_id.unwrap()).unwrap();
            assert_eq!(work.job.begin_publish().unwrap_err(), "CACHE_CANCELLED");
            drop(work);
            let retry = begin_update(model, Action::Prepare).unwrap();
            retry.job.begin_publish().unwrap();
            assert!(cancel(model, retry.preparation_id.unwrap()).is_err());
        }

        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        #[test]
        fn compact_cache_is_limited_to_verified_models_and_preserves_legacy_files() {
            let root = tempfile::tempdir().unwrap();
            for (id, bytes) in [
                ("gigaam-v3", 685_567),
                ("gigaam-v4", 2_139_548),
                ("gigaam-multilingual-v2", 1_481_981),
                ("parakeet-tdt-v3", 886_139),
                ("parakeet-ultra", 903_428),
            ] {
                let cache = Cache::at(entry(id), root.path(), root.path()).unwrap();
                assert_eq!(cache.info().unwrap().bytes, bytes, "{id}");
                assert!(cache.graph.ends_with(".sotto-cache.onnx"));
                fs::create_dir_all(cache.graph.parent().unwrap()).unwrap();
                let legacy = cache.graph.with_file_name(".sotto-cache.ort");
                fs::write(&legacy, b"legacy").unwrap();
                let existing = Cache::at(entry(id), root.path(), root.path()).unwrap();
                assert_eq!(existing.graph, legacy);
                assert_ne!(existing.version(), cache.version());
                assert!(is_cache_file(entry(id), COMPACT_NAME));
                assert!(is_cache_file(entry(id), COMPACT_STAGING));
                assert_eq!(existing.info().unwrap().state, "invalid");
            }
            for id in [
                "parakeet-tdt-v2-en",
                "parakeet-streaming-en",
                "zipformer-ru",
                "gigaam-multilingual",
            ] {
                let cache = Cache::at(entry(id), root.path(), root.path()).unwrap();
                assert!(!is_cache_file(entry(id), COMPACT_NAME));
                assert!(cache.graph.ends_with(".sotto-cache.ort"));
                assert_eq!(cache.info().unwrap().bytes, cache.source.expected_bytes);
            }
        }

        #[cfg(any(windows, all(target_os = "macos", target_arch = "aarch64")))]
        #[test]
        fn interrupted_migration_follows_the_published_index() {
            let root = tempfile::tempdir().unwrap();
            let model = entry("parakeet-ultra");
            let current = || Cache::at(model, root.path(), root.path()).unwrap();
            let compact = current();
            let dir = compact.graph.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            fs::create_dir_all(compact.index.parent().unwrap()).unwrap();
            let legacy = dir.join(GRAPH_NAME);
            fs::write(&legacy, b"old").unwrap();
            let mut index = Index {
                profile: Profile::new(model.public_id, "cpu"),
                version: concat!("ort-mmap-v1-", env!("CARGO_PKG_VERSION")).into(),
                bytes: 3,
                sha256: model::file_digest(&legacy).unwrap(),
            };
            let write =
                |idx: &Index| fs::write(&compact.index, serde_json::to_vec(idx).unwrap()).unwrap();
            write(&index);
            let pending = dir.join(COMPACT_STAGING);
            fs::write(&pending, b"partial").unwrap();
            assert_eq!(
                current().info().unwrap().state,
                if cfg!(windows) { "absent" } else { "ready" }
            );
            assert!(!pending.exists());
            let recipe = compact.compact.unwrap();
            fs::File::create(&compact.graph)
                .unwrap()
                .set_len(recipe.bytes)
                .unwrap();
            assert_eq!(current().read_index().is_some(), !cfg!(windows));
            index.version = COMPACT_VERSION.into();
            index.bytes = recipe.bytes;
            index.sha256 = recipe.digest.into();
            write(&index);
            assert_eq!(current().graph, compact.graph);
            assert!(current().read_index().is_some());
            // Even a matching local digest cannot authorize a different graph.
            let pinned = index.sha256.clone();
            index.sha256 = model::file_digest(&compact.graph).unwrap();
            write(&index);
            assert!(current().read_index().is_none());
            index.sha256 = pinned;
            write(&index);
            assert!(!current().verify(&index, false).unwrap());
            assert_eq!(fs::read(legacy).unwrap(), b"old");
        }

        #[test]
        fn cache_actions_select_the_pinned_heavy_graph() {
            let root = tempfile::tempdir().unwrap();
            let cache = |id| Cache::at(entry(id), root.path(), root.path());
            for (id, role) in [
                ("gigaam-multilingual-v2", ArtifactRole::Encoder),
                ("zipformer-ru", ArtifactRole::Encoder),
                ("zipformer-ru-streaming", ArtifactRole::Encoder),
                ("nemotron-streaming", ArtifactRole::Encoder),
                ("canary-180m-flash", ArtifactRole::Encoder),
                ("moonshine-base-en", ArtifactRole::UncachedDecoder),
                ("omnilingual-300m", ArtifactRole::Model),
                ("sense-voice", ArtifactRole::Model),
            ] {
                let graph = cache(id).unwrap();
                assert_eq!(graph.source.role, role, "{id}");
                if graph.compact.is_none() {
                    assert_eq!(graph.info().unwrap().bytes, graph.source.expected_bytes);
                }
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

        #[cfg(windows)]
        #[test]
        fn windows_compact_graphs_are_limited_to_qualified_sources() {
            for id in [
                "gigaam-v3",
                "parakeet-tdt-v3",
                "parakeet-ultra",
                "gigaam-v4",
                "gigaam-multilingual-v2",
            ] {
                let model = entry(id);
                assert!(is_cache_file(model, COMPACT_NAME));
                let source = model
                    .artifacts
                    .iter()
                    .find(|f| Some(f.role) == cache_role(model))
                    .unwrap();
                let changed = model::BundleArtifactManifestEntry {
                    sha256: "unverified",
                    ..*source
                };
                assert!(sherpa::compact::recipe(&changed).is_none());
            }
            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("zipformer-ru"), root.path(), root.path()).unwrap();
            assert!(cache.graph.ends_with(GRAPH_NAME));
            assert!(!is_cache_file(cache.entry, COMPACT_NAME));
        }

        #[cfg(windows)]
        #[test]
        fn compatibility_requires_identical_nonempty_output() {
            assert!(probe_matches("One, 2.", "One, 2."));
            for other in ["One 2.", "One, 3.", "One, 2", ""] {
                assert!(!probe_matches("One, 2.", other));
            }
            assert!(!probe_matches(" ", " "));
        }

        #[cfg(windows)]
        #[test]
        fn locked_index_stays_rejected_until_replacement_is_published() {
            use std::os::windows::fs::OpenOptionsExt;
            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("zipformer-ru"), root.path(), root.path()).unwrap();
            fs::create_dir_all(cache.graph.parent().unwrap()).unwrap();
            let dir = cache.index.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            fs::write(&cache.graph, b"graph").unwrap();
            let index = Index {
                profile: Profile::new("zipformer-ru", "cpu"),
                version: cache.version().into(),
                bytes: 5,
                sha256: model::file_digest(&cache.graph).unwrap(),
            };
            let bytes = serde_json::to_vec(&index).unwrap();
            fs::write(&cache.index, &bytes).unwrap();
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&cache.index)
                .unwrap();
            fs::write(&cache.graph, b"other").unwrap();
            assert!(!cache.verify(&index, false).unwrap());
            cache.invalidate();
            assert_eq!(fs::read(&cache.index).unwrap(), bytes);
            assert_eq!(cache.info().unwrap().state, "invalid");
            drop(lock);
            let replacement = Cache::at(entry("zipformer-ru"), root.path(), root.path()).unwrap();
            assert!(replacement.read_index().is_none());
            fs::write(&replacement.graph, b"graph").unwrap();
            let mut file = tempfile::NamedTempFile::new_in(dir).unwrap();
            file.write_all(&bytes).unwrap();
            replacement.publish_index(file).unwrap();
            assert_eq!(replacement.info().unwrap().state, "ready");
        }

        #[test]
        fn cache_index_size_limit_is_inclusive_and_empty_graphs_are_invalid() {
            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("zipformer-ru"), root.path(), root.path()).unwrap();
            fs::create_dir_all(cache.graph.parent().unwrap()).unwrap();
            fs::create_dir_all(cache.index.parent().unwrap()).unwrap();
            fs::write(&cache.graph, b"graph").unwrap();
            let mut index = Index {
                profile: Profile::new("zipformer-ru", "cpu"),
                version: concat!("ort-mmap-v1-", env!("CARGO_PKG_VERSION")).into(),
                bytes: 5,
                sha256: model::file_digest(&cache.graph).unwrap(),
            };
            assert_eq!(index.profile.hardware.len(), 64);
            assert!(index
                .profile
                .hardware
                .bytes()
                .all(|c| c.is_ascii_hexdigit()));

            let mut bytes = serde_json::to_vec(&index).unwrap();
            bytes.resize(4096, b' ');
            fs::write(&cache.index, &bytes).unwrap();
            assert!(cache.read_index().is_some());
            bytes.push(b' ');
            fs::write(&cache.index, &bytes).unwrap();
            assert!(cache.read_index().is_none());

            fs::write(&cache.graph, b"").unwrap();
            index.bytes = 0;
            index.sha256 = model::file_digest(&cache.graph).unwrap();
            fs::write(&cache.index, serde_json::to_vec(&index).unwrap()).unwrap();
            assert!(cache.read_index().is_none());
        }

        #[test]
        fn only_an_absent_cache_can_need_space_for_preparation() {
            let root = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("zipformer-ru"), root.path(), root.path()).unwrap();
            let source = model::BundleArtifactManifestEntry {
                expected_bytes: u64::MAX,
                ..*cache.source
            };
            let cache = Cache {
                source: &source,
                ..cache
            };
            let dir = cache.graph.parent().unwrap();
            fs::create_dir_all(dir).unwrap();
            if crate::model_download::available_bytes(dir).is_some() {
                assert!(cache.info().unwrap().insufficient);
            }
            fs::write(&cache.graph, b"broken").unwrap();
            assert!(!cache.info().unwrap().insufficient);
        }

        #[test]
        fn invalid_or_stale_graphs_are_not_trusted_and_cleanup_preserves_the_original() {
            let root = tempfile::tempdir().unwrap();
            let data = tempfile::tempdir().unwrap();
            let cache = Cache::at(entry("zipformer-ru"), root.path(), data.path()).unwrap();
            fs::create_dir_all(cache.graph.parent().unwrap()).unwrap();
            let original = cache.graph.with_file_name(cache.source.file_name);
            fs::write(&original, b"original").unwrap();
            assert_eq!(cache.info().unwrap().state, "absent");
            fs::write(&cache.graph, b"graph").unwrap();
            assert_eq!(cache.info().unwrap().state, "invalid");
            fs::create_dir_all(cache.index.parent().unwrap()).unwrap();
            let mut index = Index {
                profile: Profile::new("zipformer-ru", "cpu"),
                version: cache.version().into(),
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

        // Alternate restore order with the same weights and audio. Hiding only
        // the isolated index exercises the normal fallback and both hash checks.
        fn compare_restores(cache: &Cache, files: &BundleFiles, threads: i32, audio: &Path) {
            let samples = crate::audio_file::decode_to_pcm16k_mono(audio)
                .unwrap()
                .samples;
            let id = cache.entry.public_id;
            let index = fs::read(&cache.index).unwrap();
            let mut reference = None;
            for pair in 0..4 {
                for enabled in [pair % 2 == 1, pair % 2 == 0] {
                    if !enabled {
                        fs::remove_file(&cache.index).unwrap();
                    }
                    let start = std::time::Instant::now();
                    let cached = open(
                        id,
                        files,
                        threads,
                        crate::whisper::ModelLoadReason::Restore,
                        || true,
                    )
                    .unwrap();
                    assert_eq!(cached.is_some(), enabled);
                    let mut recognizer = cached.unwrap_or_else(|| {
                        SherpaRecognizer::open(cache.entry.engine, files, threads).unwrap()
                    });
                    let load = start.elapsed();
                    let text = recognizer.transcribe(16000, &samples).unwrap();
                    let total = start.elapsed();
                    assert!(!text.trim().is_empty(), "empty transcript for {id}");
                    assert_eq!(reference.get_or_insert_with(|| text.clone()), &text);
                    println!(
                        "RESTORE {id} {threads} {pair} {enabled} {} {} {}",
                        load.as_micros(),
                        total.as_micros(),
                        cache.graph.metadata().unwrap().len()
                    );
                    if !enabled {
                        fs::write(&cache.index, &index).unwrap();
                    }
                }
            }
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
            if cache.compact.is_some() {
                download_update(entry).unwrap().run().unwrap();
                assert!(download_update(entry).is_none());
                assert!(automatic_update(entry).is_none());
                assert_eq!(cache.graph.metadata().unwrap().len(), cache.estimate());
            } else {
                begin_update(entry, Action::Prepare).unwrap().run().unwrap();
            }
            assert_eq!(cache.info().unwrap().state, "ready");
            assert!(begin_update(entry, Action::Prepare).unwrap().run().is_err());
            let model::ModelLoadSpec::Sherpa { engine, files } =
                model::model_load_spec(&id, false).unwrap()
            else {
                panic!()
            };
            let threads = sherpa::inference_threads(&id);
            if let Some(audio) = std::env::var_os("SOTTO_TEST_CACHE_WAV") {
                compare_restores(&cache, &files, threads, Path::new(&audio));
            }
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
            begin_update(entry, Action::Remove).unwrap().run().unwrap();
            assert_eq!(cache.info().unwrap().state, "absent");
            assert!(model::is_downloaded(&id));
            if let Some(recipe) = cache.compact {
                assert!(automatic_update(entry).is_none());
                // Recreate a pre-upgrade installation and exercise a real replacement.
                cache.clear_opt_out();
                let mut legacy = Cache::new(entry).unwrap();
                legacy.graph.set_file_name(GRAPH_NAME);
                legacy.compact = None;
                let export = begin_update(entry, Action::Prepare).unwrap();
                legacy.prepare(&export.job, false).unwrap();
                drop(export);
                assert!(legacy.read_index().is_some());
                // Simulate exit before the compact index was published.
                fs::write(&cache.graph, b"partial").unwrap();
                assert_eq!(
                    Cache::new(entry).unwrap().graph == legacy.graph,
                    !cfg!(windows)
                );
                automatic_update(entry).unwrap().run().unwrap();
                assert!(!legacy.graph.exists());
                assert_eq!(cache.graph.metadata().unwrap().len(), recipe.bytes);
                assert_eq!(cache.info().unwrap().state, "ready");
                assert!(automatic_update(entry).is_none());
                // A same-size corruption must be repaired even for an inactive model.
                fs::OpenOptions::new()
                    .write(true)
                    .open(&cache.graph)
                    .unwrap()
                    .write_all(b"broken")
                    .unwrap();
                automatic_update(entry).unwrap().run().unwrap();
                assert_eq!(model::file_digest(&cache.graph).unwrap(), recipe.digest);
                assert!(open(
                    &id,
                    &files,
                    threads,
                    crate::whisper::ModelLoadReason::Restore,
                    || true
                )
                .unwrap()
                .is_some());
                begin_update(entry, Action::Remove).unwrap().run().unwrap();
            }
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
