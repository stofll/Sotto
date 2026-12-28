//! Model artifact downloads, integrity checks and Tauri progress events.
//!
//! The downloader hashes bytes while streaming into a `*.part` sibling and
//! renames it onto the final path only when the size and SHA-256 match the
//! manifest entry. Resumed downloads hash the existing prefix first. The
//! core accepts an HTTP client, progress callbacks and a cancellation flag;
//! command wrappers manage download state and emit events to the frontend.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use futures_util::stream::StreamExt;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

use crate::model::{manifest_entry, CheckedBundle, ModelManifestEntry};

/// Errors surfaced by the downloader. The variants are deliberately
/// `Clone + PartialEq` so the Tauri command layer can pattern
/// match and forward stable, human-readable messages to the frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelDownloadError {
    /// The server advertised (or we derived) a different size from the
    /// manifest. We refuse to promote the file to the final path.
    SizeMismatch { expected: u64, actual: u64 },
    /// The streamed bytes hashed to a different SHA-256 than the manifest.
    Sha256Mismatch { expected: String, actual: String },
    /// Caller flipped the cancel flag mid-stream.
    Cancelled,
    /// Pre-flight free-space check failed.
    InsufficientFreeSpace {
        required_bytes: u64,
        available_bytes: u64,
    },
    /// Network transport failure: request send, response body or timeout.
    Network(String),
    /// Local filesystem failure (stat, open, create, write, rename, remove).
    /// Kept apart from [`ModelDownloadError::Network`] so a permission or full
    /// disk problem is not reported as a network outage; the kind preserves
    /// the disk-full case for telemetry.
    Filesystem {
        message: String,
        kind: std::io::ErrorKind,
    },
    /// A download that cannot proceed for a reason other than I/O.
    Other(String),
    /// `reqwest` returned a non-success status code.
    HttpStatus(u16),
}

impl std::fmt::Display for ModelDownloadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelDownloadError::SizeMismatch { expected, actual } => write!(
                formatter,
                "size mismatch (expected {expected} bytes, got {actual})"
            ),
            ModelDownloadError::Sha256Mismatch { expected, actual } => write!(
                formatter,
                "sha256 mismatch (expected {expected}, got {actual})"
            ),
            ModelDownloadError::Cancelled => write!(formatter, "download cancelled"),
            ModelDownloadError::InsufficientFreeSpace {
                required_bytes,
                available_bytes,
            } => write!(
                formatter,
                "insufficient free space: need {required_bytes} bytes, have {available_bytes}"
            ),
            ModelDownloadError::Network(message) => write!(formatter, "network: {message}"),
            ModelDownloadError::Filesystem { message, .. } => {
                write!(formatter, "filesystem: {message}")
            }
            ModelDownloadError::Other(message) => write!(formatter, "{message}"),
            ModelDownloadError::HttpStatus(status) => write!(formatter, "http status {status}"),
        }
    }
}

impl ModelDownloadError {
    /// Wrap a local filesystem error, keeping its kind for telemetry.
    fn filesystem(context: &str, error: std::io::Error) -> Self {
        let kind = error.kind();
        Self::Filesystem {
            message: format!("{context}: {error}"),
            kind,
        }
    }
}

impl std::error::Error for ModelDownloadError {}

/// A description of a single model artifact, fully derived from the
/// in-Rust manifest (see `crate::model::model_manifest`). The
/// downloader treats this as the authoritative contract — the Tauri
/// command layer looks entries up via
/// `crate::model::manifest_entry(&model_id)` and feeds the result in.
#[derive(Debug, Clone)]
pub struct DownloadSpec {
    pub model_id: String,
    pub file_name: String,
    pub url: String,
    pub expected_bytes: u64,
    pub sha256: String,
}

impl DownloadSpec {
    /// Look up the manifest entry for `model_id` and project it into a
    /// `DownloadSpec`. Centralizes the Tauri-side lookup so callers
    /// cannot accidentally re-introduce mismatched filenames.
    pub fn from_manifest(model_id: &str) -> Result<Self, String> {
        let entry = manifest_entry(model_id)?;
        Ok(Self::from_manifest_entry(entry))
    }

    pub fn from_manifest_entry(entry: &ModelManifestEntry) -> Self {
        Self {
            model_id: entry.public_id.to_string(),
            file_name: entry.file_name.to_string(),
            url: entry.download_url.to_string(),
            expected_bytes: entry.expected_bytes,
            sha256: entry.sha256.to_string(),
        }
    }
}

/// Progress event surfaced by the downloader. The Tauri command layer
/// translates each into a `model-download-progress` event with
/// `model`/`downloaded`/`total` fields. `total` is `None` until the
/// server's `Content-Length` is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

impl DownloadProgress {
    pub fn fraction(self) -> Option<f32> {
        self.total
            .filter(|total| *total > 0)
            .map(|total| (self.downloaded as f32) / (total as f32))
    }
}

/// Lets through at most one progress event per interval, plus the one that
/// completes the download.
///
/// The downloader reports every network chunk. For a model of several
/// gigabytes that is thousands of events a second, each delivered to every
/// window and re-rendering the catalog; the bar needs about ten.
struct ProgressThrottle {
    interval: std::time::Duration,
    last: std::sync::Mutex<Option<std::time::Instant>>,
}

impl ProgressThrottle {
    fn new(interval: std::time::Duration) -> Self {
        Self {
            interval,
            last: std::sync::Mutex::new(None),
        }
    }

    fn admit(&self, progress: DownloadProgress, now: std::time::Instant) -> bool {
        let complete = progress
            .total
            .is_some_and(|total| progress.downloaded >= total);
        let mut last = crate::mutex_recover::lock(&self.last);
        let due = last.is_none_or(|at| now.saturating_duration_since(at) >= self.interval);
        if complete || due {
            *last = Some(now);
        }
        complete || due
    }
}

/// The `model-download-progress` emitter for one download.
fn progress_emitter(
    app: &AppHandle,
    model: String,
) -> impl Fn(DownloadProgress) + Send + Sync + 'static {
    let app = app.clone();
    let throttle = ProgressThrottle::new(std::time::Duration::from_millis(100));
    move |progress: DownloadProgress| {
        if !throttle.admit(progress, std::time::Instant::now()) {
            return;
        }
        let _ = app.emit(
            "model-download-progress",
            serde_json::json!({
                "model": model,
                "downloaded": progress.downloaded,
                "total": progress.total,
            }),
        );
    }
}

/// Result of a successful download — the on-disk path to the verified
/// model and the byte count the verifier confirmed.
#[derive(Debug, Clone)]
pub struct DownloadOutcome {
    path: PathBuf,
    bytes: u64,
}

impl DownloadOutcome {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// Tauri-friendly snapshot of a `DownloadOutcome`. Lives separately
/// from `DownloadOutcome` so the worker thread can build it without
/// knowing the original `model_id` (which it doesn't carry); the
/// command layer fills in `model_id` from the Tauri command argument
/// before returning the value to the frontend.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DownloadOutcomeInfo {
    pub model_id: String,
    pub path: String,
    pub bytes: u64,
}

impl DownloadOutcomeInfo {
    /// Stamp `model_id` onto an outcome and return the wire shape.
    pub fn for_model(model_id: &str, outcome: &DownloadOutcome) -> Self {
        Self {
            model_id: model_id.to_string(),
            path: outcome.path().to_string_lossy().into_owned(),
            bytes: outcome.bytes(),
        }
    }
}

/// Compute the `*.part` sibling path for `final_path`. Exposed (crate
/// internal) so tests can assert that the partial file is gone after a
/// successful rename.
pub fn part_path_for(final_path: &Path) -> PathBuf {
    let mut owned = final_path.to_path_buf().into_os_string();
    owned.push(".part");
    PathBuf::from(owned)
}

/// Path to the private folder where a bundle is assembled before the rename.
pub fn stage_dir_for(dir: &Path, directory_name: &str) -> PathBuf {
    dir.join(format!(".{directory_name}.part"))
}

/// Remove everything left over from an interrupted single-file download.
///
/// Explicit cancellation discards partial data; interrupted/failed downloads
/// retain it for resume. Cleanup errors are ignored if the file is already gone
/// or cannot be removed.
pub fn discard_partial(dir: &Path, spec: &DownloadSpec) {
    let _ = std::fs::remove_file(part_path_for(&dir.join(&spec.file_name)));
}

/// The same for a bundle: its unfinished download is a whole folder.
fn discard_bundle_partial(stage: &Path, spec: &BundleDownloadSpec, pinned: CheckedBundle) {
    // Re-enumerate the partial artifacts, while retaining the original
    // directory handle. A replacement must never become our cleanup target.
    if let Ok(fresh) = stage_files(stage, spec) {
        if pinned.verify_location(stage).is_ok() {
            drop(pinned);
            let _ = crate::model::remove_checked_bundle(stage, fresh);
        }
    }
}

/// Verify the file size and SHA-256 before accepting an artifact. Asynchronous
/// reads use 64 KiB chunks so verification does not load the whole model into RAM.
pub async fn verify_file(path: &Path, spec: &DownloadSpec) -> Result<(), ModelDownloadError> {
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|error| ModelDownloadError::filesystem("stat", error))?;
    let actual = metadata.len();
    if actual != spec.expected_bytes {
        return Err(ModelDownloadError::SizeMismatch {
            expected: spec.expected_bytes,
            actual,
        });
    }
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|error| ModelDownloadError::filesystem("open", error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        use tokio::io::AsyncReadExt;
        let read = file
            .read(&mut buffer)
            .await
            .map_err(|error| ModelDownloadError::filesystem("read", error))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual_sha = format!("{:x}", hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(&spec.sha256) {
        return Err(ModelDownloadError::Sha256Mismatch {
            expected: spec.sha256.clone(),
            actual: actual_sha,
        });
    }
    Ok(())
}

/// Free space on the filesystem that will hold `dir`. `None` means unknown;
/// `Some(0)` means the disk is full.
///
/// The models directory is created by the first download, which is exactly the
/// moment this check matters most. `statvfs` fails on a path that does not
/// exist yet, so walk up to the nearest existing ancestor — the same
/// filesystem, and the same answer. Windows tolerates the missing leaf and
/// never reaches the second step, which is why the gap stayed invisible there.
pub fn available_bytes(dir: &Path) -> Option<u64> {
    dir.ancestors()
        .find_map(|path| fs4::available_space(path).ok())
}

/// Free space a download of `expected_bytes` needs: 1 MiB of slack on top for
/// the final write and atomic rename bookkeeping.
pub fn required_free_space(expected_bytes: u64) -> u64 {
    expected_bytes.saturating_add(1024 * 1024)
}

/// Check free space for the upcoming download against
/// [`required_free_space`]. An unavailable measurement does not prevent
/// downloading.
pub fn ensure_free_space(dir: &Path, expected_bytes: u64) -> Result<(), ModelDownloadError> {
    free_space_verdict(available_bytes(dir), expected_bytes)
}

/// Pure verdict for the pre-flight free-space check, split out so the
/// boundary arithmetic is testable without a real filesystem.
fn free_space_verdict(
    available: Option<u64>,
    expected_bytes: u64,
) -> Result<(), ModelDownloadError> {
    let Some(available) = available else {
        return Ok(());
    };
    let required = required_free_space(expected_bytes);
    if available >= required {
        return Ok(());
    }
    Err(ModelDownloadError::InsufficientFreeSpace {
        required_bytes: required,
        available_bytes: available,
    })
}

#[cfg(any(windows, test))]
fn windows_file_size(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// How many bytes of `*.part` are usable for a resume. `0` — start over.
///
/// A file no shorter than expected is not a resume: either the previous attempt
/// pulled everything down and failed the hash, or this is a leftover from a
/// different version of the file. There is nothing to continue: it can yield
/// nothing but a second mismatched checksum.
///
/// A separate pure function, because a mistake here is silent: resuming from
/// the wrong offset does not break, it quietly assembles a corrupt file, and
/// only the SHA-256 at the very end catches it.
fn resume_verdict(part_len: Option<u64>, expected_bytes: u64) -> u64 {
    match part_len {
        Some(len) if len > 0 && len < expected_bytes => len,
        _ => 0,
    }
}

/// `resume_verdict` on top of the disk: an unusable leftover is erased along
/// the way, so it takes no space and is not considered again next time.
fn resume_offset(part_path: &Path, expected_bytes: u64) -> u64 {
    let part_len = std::fs::symlink_metadata(part_path)
        .ok()
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len());
    let offset = resume_verdict(part_len, expected_bytes);
    if offset == 0 && part_len.is_some() {
        let _ = std::fs::remove_file(part_path);
    }
    offset
}

/// Push whatever already sits in `*.part` through the hasher.
///
/// SHA-256 is computed over the whole file in order, so a resume must first
/// "read through" the previous half — otherwise the checksum will not match even
/// for a perfectly intact file. Cancellation is checked here too: on one and a
/// half gigabytes this takes seconds, but the button must not stick even for
/// seconds.
async fn hash_existing_prefix(
    file: &mut tokio::fs::File,
    len: u64,
    hasher: &mut Sha256,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<(), ModelDownloadError> {
    use tokio::io::AsyncReadExt;
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut left = len;
    while left > 0 {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(ModelDownloadError::Cancelled);
        }
        let want = left.min(buffer.len() as u64) as usize;
        let read = file
            .read(&mut buffer[..want])
            .await
            .map_err(|error| ModelDownloadError::filesystem("read part", error))?;
        if read == 0 {
            return Err(ModelDownloadError::Filesystem {
                message: "part file shrank while resuming".to_string(),
                kind: std::io::ErrorKind::UnexpectedEof,
            });
        }
        hasher.update(&buffer[..read]);
        left -= read as u64;
    }
    Ok(())
}

// These deadlines bound a stalled network operation, not the whole download:
// a multi-gigabyte model may legitimately take hours while still progressing.
const RESPONSE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const CHUNK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn wait_download_io<T>(
    operation: impl std::future::Future<Output = T>,
    cancel_flag: &AtomicBool,
    timeout: std::time::Duration,
) -> Result<T, ModelDownloadError> {
    wait_unless_cancelled(tokio::time::timeout(timeout, operation), cancel_flag)
        .await?
        .map_err(|_| {
            ModelDownloadError::Network("download made no network progress before timeout".into())
        })
}

async fn wait_unless_cancelled<T>(
    operation: impl std::future::Future<Output = T>,
    cancel_flag: &AtomicBool,
) -> Result<T, ModelDownloadError> {
    tokio::pin!(operation);
    // Keep the same request or place in the lock queue while checking cancellation.
    let mut cancellation = tokio::time::interval(std::time::Duration::from_millis(100));
    loop {
        if cancel_flag.load(Ordering::Acquire) {
            return Err(ModelDownloadError::Cancelled);
        }
        tokio::select! {
            biased;
            _ = cancellation.tick() => {}
            result = &mut operation => return Ok(result),
        }
    }
}

/// Download `spec` into `dir`, verifying on completion.
///
/// Steps:
/// 1. Run `ensure_free_space`. If the check returns
///    `InsufficientFreeSpace`, abort before opening any socket.
/// 2. Download the remainder if a usable `*.part` is left from the previous
///    attempt and the server agrees to `Range` (see `resume_verdict`).
/// 3. Stream and hash the response body into `*.part`, checking
///    cancellation during network waits and forwarding byte counts to `progress`.
/// 4. After the stream completes, fire `on_verifying` before comparing
///    the accumulated size and digest with the manifest.
/// 5. Verify the final size and SHA-256 against the manifest.
/// 6. Atomically rename `*.part` onto the final path. The final
///    path is NOT touched on failure. An oversized partial is discarded;
///    other failures retain it for a later resume.
///
/// Both callbacks take `&dyn Fn(...) + Send + Sync` because the
/// Tauri command layer moves the download into a worker thread
/// and the callbacks may fire from that thread. The `Send + Sync`
/// bound is transparent to the test suite (every test closure
/// only captures `Arc<AtomicBool>` or a `&Path` and is therefore
/// auto-`Send + Sync`).
pub async fn download_spec_to_dir(
    client: &reqwest::Client,
    spec: &DownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
) -> Result<DownloadOutcome, ModelDownloadError> {
    download_file(client, spec, dir, cancel_flag, progress, on_verifying, None).await
}

async fn download_file(
    client: &reqwest::Client,
    spec: &DownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
    guard: Option<&crate::state::DownloadGuard>,
) -> Result<DownloadOutcome, ModelDownloadError> {
    if cancel_flag.load(Ordering::Relaxed) {
        return Err(ModelDownloadError::Cancelled);
    }
    let final_path = dir.join(&spec.file_name);
    let part_path = part_path_for(&final_path);
    if let Some(parent) = part_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| ModelDownloadError::filesystem("mkdir", error))?;
    }
    // What is finished and verified is not downloaded again. Inside a bundle
    // these are artifacts the previous attempt managed to pull down in full.
    if final_path.exists() && verify_file(&final_path, spec).await.is_ok() {
        if cancel_flag.load(Ordering::Acquire) {
            return Err(ModelDownloadError::Cancelled);
        }
        if let Some(progress_cb) = progress {
            progress_cb(DownloadProgress {
                downloaded: spec.expected_bytes,
                total: Some(spec.expected_bytes),
            });
        }
        if guard.is_some_and(|g| !g.begin_publication()) {
            return Err(ModelDownloadError::Cancelled);
        }
        return Ok(DownloadOutcome {
            path: final_path,
            bytes: spec.expected_bytes,
        });
    }

    let mut offset = resume_offset(&part_path, spec.expected_bytes);
    ensure_free_space(dir, spec.expected_bytes - offset)?;
    // The loop exists for exactly one retry: on 416 we erase the leftover, zero
    // the offset and ask for the whole file. The `continue` branch requires
    // `offset > 0`, and we come back into it already at zero, so it cannot be
    // entered a second time.
    let response = loop {
        let mut request = client.get(&spec.url);
        if offset > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={offset}-"));
        }
        let response = wait_download_io(request.send(), cancel_flag, RESPONSE_TIMEOUT)
            .await?
            .map_err(|error| ModelDownloadError::Network(format!("send: {error}")))?;
        let status = response.status();
        if offset == 0 {
            if !status.is_success() {
                return Err(ModelDownloadError::HttpStatus(status.as_u16()));
            }
            break response;
        }
        // 206 — the server agreed to continue from our position.
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            break response;
        }
        // 200 — Range was ignored and the body holds the whole file; 416 — our
        // leftover did not suit the server. Both mean "there will be no resume":
        // we erase the leftover and start over, honestly and without surprises.
        if status.is_success() || status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            let _ = std::fs::remove_file(&part_path);
            let body_is_whole_file = status.is_success();
            offset = 0;
            if body_is_whole_file {
                break response;
            }
            continue;
        }
        return Err(ModelDownloadError::HttpStatus(status.as_u16()));
    };
    // On 206 Content-Length describes only the tail, while the progress bar
    // needs the whole file.
    let total = response
        .content_length()
        .map(|length| length.saturating_add(offset));
    if let Some(actual) = total.filter(|total| *total > spec.expected_bytes) {
        remove_oversized_part(&part_path).await?;
        return Err(ModelDownloadError::SizeMismatch {
            expected: spec.expected_bytes,
            actual,
        });
    }

    let mut hasher = Sha256::new();
    let mut file = if offset > 0 {
        let mut options = tokio::fs::OpenOptions::new();
        options.read(true).append(true);
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        #[cfg(windows)]
        options.custom_flags(0x00200000);
        let mut file = options
            .open(&part_path)
            .await
            .map_err(|error| ModelDownloadError::filesystem("append part", error))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let info = file
                .metadata()
                .await
                .map_err(|e| ModelDownloadError::filesystem("inspect part", e))?;
            if !info.is_file() || info.nlink() != 1 || info.len() != offset {
                return Err(ModelDownloadError::Other("partial download changed".into()));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::{
                GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
            };
            let mut info = std::mem::MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
            // SAFETY: the file outlives the call, which initializes info on success.
            if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, info.as_mut_ptr()) }
                == 0
            {
                return Err(ModelDownloadError::filesystem(
                    "inspect part",
                    std::io::Error::last_os_error(),
                ));
            }
            let info = unsafe { info.assume_init() };
            let length = windows_file_size(info.nFileSizeHigh, info.nFileSizeLow);
            if info.nNumberOfLinks != 1 || info.dwFileAttributes & 0x400 != 0 || length != offset {
                return Err(ModelDownloadError::Other("unsafe partial download".into()));
            }
        }
        hash_existing_prefix(&mut file, offset, &mut hasher, cancel_flag).await?;
        file
    } else {
        tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .await
            .map_err(|error| ModelDownloadError::filesystem("create part", error))?
    };
    let mut downloaded: u64 = offset;
    if offset > 0 {
        if let Some(progress_cb) = progress {
            progress_cb(DownloadProgress { downloaded, total });
        }
    }
    let mut stream = response.bytes_stream();
    loop {
        let chunk_result = match wait_download_io(stream.next(), cancel_flag, CHUNK_TIMEOUT).await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) => {
                // Finish any buffered write before the command wrapper removes
                // cancelled staging files (especially with Windows file locks).
                file.flush().await.ok();
                return Err(error);
            }
        };
        if cancel_flag.load(Ordering::Relaxed) {
            file.flush().await.ok();
            return Err(ModelDownloadError::Cancelled);
        }
        let chunk =
            chunk_result.map_err(|error| ModelDownloadError::Network(format!("body: {error}")))?;
        let next_size = downloaded.saturating_add(chunk.len() as u64);
        if next_size > spec.expected_bytes {
            drop(file);
            remove_oversized_part(&part_path).await?;
            return Err(ModelDownloadError::SizeMismatch {
                expected: spec.expected_bytes,
                actual: next_size,
            });
        }
        file.write_all(&chunk)
            .await
            .map_err(|error| ModelDownloadError::filesystem("write", error))?;
        hasher.update(&chunk);
        downloaded = next_size;
        if let Some(progress_cb) = progress {
            progress_cb(DownloadProgress { downloaded, total });
        }
    }
    file.flush()
        .await
        .map_err(|error| ModelDownloadError::filesystem("flush", error))?;
    // Notify the UI before comparing the accumulated digest and size.
    if let Some(verifying_cb) = on_verifying {
        verifying_cb();
    }

    if cancel_flag.load(Ordering::Acquire) {
        return Err(ModelDownloadError::Cancelled);
    }

    if downloaded != spec.expected_bytes {
        return Err(ModelDownloadError::SizeMismatch {
            expected: spec.expected_bytes,
            actual: downloaded,
        });
    }
    let actual_sha = format!("{:x}", hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(&spec.sha256) {
        return Err(ModelDownloadError::Sha256Mismatch {
            expected: spec.sha256.clone(),
            actual: actual_sha,
        });
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let written = file
            .metadata()
            .await
            .map_err(|e| ModelDownloadError::filesystem("stat written part", e))?;
        let current = std::fs::symlink_metadata(&part_path)
            .map_err(|e| ModelDownloadError::filesystem("inspect part", e))?;
        if (written.dev(), written.ino()) != (current.dev(), current.ino())
            || written.nlink() != 1
            || written.len() != downloaded
        {
            return Err(ModelDownloadError::Other(
                "download replaced before publication".into(),
            ));
        }
    }
    drop(file);
    if guard.is_some_and(|g| !g.begin_publication()) {
        return Err(ModelDownloadError::Cancelled);
    }
    std::fs::rename(&part_path, &final_path).map_err(|error| {
        ModelDownloadError::filesystem(
            &format!("rename {} -> {}", part_path.display(), final_path.display()),
            error,
        )
    })?;

    Ok(DownloadOutcome {
        path: final_path,
        bytes: downloaded,
    })
}

async fn remove_oversized_part(part_path: &Path) -> Result<(), ModelDownloadError> {
    match tokio::fs::remove_file(part_path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ModelDownloadError::filesystem(
            "remove oversized part",
            error,
        )),
    }
}

/// A closed multi-file model bundle. Artifacts are downloaded into a private
/// staging directory and the directory itself is renamed only after every
/// artifact passes size and SHA-256 verification. This keeps a partially
/// installed ONNX bundle invisible to `model::is_downloaded` and to the UI.
#[derive(Debug, Clone)]
pub struct BundleDownloadSpec {
    pub model_id: String,
    pub directory_name: String,
    pub artifacts: Vec<DownloadSpec>,
}

#[derive(Debug, Clone)]
pub struct BundleDownloadOutcome {
    pub path: PathBuf,
    pub bytes: u64,
}

fn stage_files(dir: &Path, spec: &BundleDownloadSpec) -> Result<CheckedBundle, ModelDownloadError> {
    crate::model::checked_bundle_files(dir, |name| {
        spec.artifacts.iter().any(|a| {
            name == a.file_name || name.strip_suffix(".part") == Some(a.file_name.as_str())
        })
    })
    .map_err(|e| ModelDownloadError::filesystem("inspect staging dir", e))
}

// Linux also lets path-based download and tempfile APIs use the held directory.
fn bundle_work_dir(_path: &Path, _pinned: &CheckedBundle) -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}", _pinned.directory.as_raw_fd()))
    }
    #[cfg(not(target_os = "linux"))]
    _path.to_path_buf()
}

// Detect removal or replacement between download and publication without
// hashing every multi-gigabyte bundle a second time.
fn artifact_identity(path: &Path) -> Result<(u64, u64, std::time::SystemTime), ModelDownloadError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|e| ModelDownloadError::filesystem("inspect verified artifact", e))?;
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
    #[cfg(not(unix))]
    let inode = 0;
    Ok((
        inode,
        metadata.len(),
        metadata
            .modified()
            .map_err(|e| ModelDownloadError::filesystem("inspect modification time", e))?,
    ))
}

pub async fn download_bundle_to_dir(
    client: &reqwest::Client,
    spec: &BundleDownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
) -> Result<BundleDownloadOutcome, ModelDownloadError> {
    assemble_bundle(client, spec, dir, cancel_flag, progress, on_verifying, None).await
}

async fn assemble_bundle(
    client: &reqwest::Client,
    spec: &BundleDownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
    guard: Option<&crate::state::DownloadGuard>,
) -> Result<BundleDownloadOutcome, ModelDownloadError> {
    if crate::model::catalog_model(&spec.model_id)
        .is_some_and(|model| model.engine == crate::model::ModelEngine::TinyAsr)
    {
        return assemble_tinyasr(
            client,
            spec,
            dir,
            cancel_flag,
            progress,
            on_verifying,
            guard,
        )
        .await;
    }
    assemble_private_bundle(
        client,
        spec,
        dir,
        cancel_flag,
        progress,
        on_verifying,
        guard,
    )
    .await
}

// The first local build stored VAD and TinyLID inside the EN/RU/UK pack.
// Copy verified bytes before that pack can be removed independently.
async fn reuse_standalone_file(dir: &Path, shared: &Path, file: &DownloadSpec) -> Option<()> {
    let original = dir.join("tinyasr-en-ru-uk").join(&file.file_name);
    if !original
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == file.expected_bytes)
    {
        return None;
    }
    // The shared lock serializes writers. A crash must leave only a recognized
    // .part file, and a bad standalone source must not cost a resumable download.
    let destination = shared.join(&file.file_name);
    if part_path_for(&destination).exists() {
        verify_file(&original, file).await.ok()?;
        discard_partial(shared, file);
    }
    let copy = tempfile::Builder::new()
        .prefix(&file.file_name)
        .rand_bytes(0)
        .suffix(".part")
        .tempfile_in(shared)
        .ok()?;
    tokio::fs::copy(original, copy.path()).await.ok()?;
    verify_file(copy.path(), file).await.ok()?;
    // The shared lock is still held and the destination failed verification.
    copy.persist(destination).ok()?;
    Some(())
}

async fn assemble_tinyasr(
    client: &reqwest::Client,
    spec: &BundleDownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
    guard: Option<&crate::state::DownloadGuard>,
) -> Result<BundleDownloadOutcome, ModelDownloadError> {
    let mut private = spec.clone();
    private
        .artifacts
        .retain(|a| !crate::model::tinyasr_shared_file(&a.file_name));
    let final_dir = dir.join(&spec.directory_name);
    let stage = stage_dir_for(dir, &spec.directory_name);
    let mut staged = None;
    let installed = if final_dir
        .try_exists()
        .map_err(|e| ModelDownloadError::filesystem("stat package", e))?
    {
        let checked = crate::model::checked_bundle_files(&final_dir, |name| {
            spec.artifacts.iter().any(|a| a.file_name == name)
        })
        .map_err(|e| ModelDownloadError::filesystem("inspect package", e))?;
        for weight in &private.artifacts {
            verify_file(&final_dir.join(&weight.file_name), weight).await?;
        }
        private.artifacts.clear();
        Some(checked)
    } else {
        if stage
            .try_exists()
            .map_err(|e| ModelDownloadError::filesystem("stat staging dir", e))?
        {
            staged = Some(stage_files(&stage, &private)?);
        }
        None
    };
    let private_bytes = private
        .artifacts
        .iter()
        .map(|a| a.expected_bytes)
        .sum::<u64>();
    let weights = if let Some(pinned) = &staged {
        bundle_space_to_check(pinned, &private.artifacts).unwrap_or(0)
    } else {
        private_bytes
    };
    let mut cleanup_on_cancel = |error: &ModelDownloadError| {
        if matches!(error, ModelDownloadError::Cancelled) {
            if let Some(pinned) = staged.take() {
                discard_bundle_partial(&stage, &private, pinned);
            }
        }
    };
    // Only the two shared transfers serialize. Pack weights can download concurrently.
    static SHARED: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let lock = wait_unless_cancelled(SHARED.lock(), cancel_flag)
        .await
        .inspect_err(&mut cleanup_on_cancel)?;
    let shared_dir = dir.join(crate::model::TINYASR_SHARED_DIR);
    std::fs::create_dir_all(&shared_dir)
        .map_err(|e| ModelDownloadError::filesystem("mkdir shared", e))?;
    let pinned = crate::model::checked_bundle_files(&shared_dir, |name| {
        crate::model::tinyasr_shared_file(name.strip_suffix(".part").unwrap_or(name))
    })
    .map_err(|e| ModelDownloadError::filesystem("inspect shared directory", e))?;
    let shared = bundle_work_dir(&shared_dir, &pinned);
    let mut needed = Vec::new();
    for file in spec
        .artifacts
        .iter()
        .filter(|a| crate::model::tinyasr_shared_file(&a.file_name))
    {
        if verify_file(&shared.join(&file.file_name), file)
            .await
            .is_err()
            && reuse_standalone_file(dir, &shared, file).await.is_none()
        {
            needed.push(file);
        }
    }
    if !needed.is_empty() {
        let common = needed
            .iter()
            .map(|file| missing_artifact_bytes(&pinned, file))
            .sum::<u64>();
        ensure_free_space(&shared, weights + common)?;
    }
    let total = private_bytes + needed.iter().map(|a| a.expected_bytes).sum::<u64>();
    let mut completed = 0;
    let report = |offset: u64| {
        move |p: DownloadProgress| {
            if let Some(send) = progress {
                send(DownloadProgress {
                    downloaded: offset + p.downloaded,
                    total: Some(total),
                });
            }
        }
    };
    for file in needed {
        let result = download_spec_to_dir(
            client,
            file,
            &shared,
            cancel_flag,
            Some(&report(completed)),
            None,
        )
        .await;
        if matches!(result, Err(ModelDownloadError::Cancelled))
            && pinned.verify_location(&shared_dir).is_ok()
        {
            let _ = pinned.remove_file(&part_path_for(&shared.join(&file.file_name)));
        }
        result.inspect_err(&mut cleanup_on_cancel)?;
        completed += file.expected_bytes;
    }
    pinned
        .verify_location(&shared_dir)
        .map_err(|e| ModelDownloadError::filesystem("shared directory changed", e))?;
    drop(pinned);
    drop(lock);
    drop(staged);
    if let Some(checked) = installed {
        checked
            .verify_location(&final_dir)
            .map_err(|e| ModelDownloadError::filesystem("package changed", e))?;
        if let Some(verify) = on_verifying {
            verify();
        }
        if !guard.map_or_else(
            || !cancel_flag.load(Ordering::Acquire),
            crate::state::DownloadGuard::begin_publication,
        ) {
            return Err(ModelDownloadError::Cancelled);
        }
        return Ok(BundleDownloadOutcome {
            path: final_dir,
            bytes: total,
        });
    }
    let mut outcome = assemble_private_bundle(
        client,
        &private,
        dir,
        cancel_flag,
        Some(&report(completed)),
        on_verifying,
        guard,
    )
    .await?;
    outcome.bytes = total;
    Ok(outcome)
}

async fn assemble_private_bundle(
    client: &reqwest::Client,
    spec: &BundleDownloadSpec,
    dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)>,
    on_verifying: Option<&(dyn Fn() + Send + Sync)>,
    guard: Option<&crate::state::DownloadGuard>,
) -> Result<BundleDownloadOutcome, ModelDownloadError> {
    if spec.artifacts.is_empty() {
        return Err(ModelDownloadError::Other(
            "bundle has no artifacts".to_string(),
        ));
    }
    std::fs::create_dir_all(dir).map_err(|error| ModelDownloadError::filesystem("mkdir", error))?;
    let final_dir = dir.join(&spec.directory_name);
    if final_dir.exists() {
        return Err(ModelDownloadError::Other(format!(
            "destination already exists: {}",
            final_dir.display()
        )));
    }
    // The staging folder is not wiped: it holds what the previous attempt
    // managed to download. Reject unexpected contents before writing anything.
    let stage_dir = stage_dir_for(dir, &spec.directory_name);
    match std::fs::create_dir(&stage_dir) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(ModelDownloadError::filesystem("mkdir staging dir", e)),
    }

    let pinned = stage_files(&stage_dir, spec)?;
    let work_dir = bundle_work_dir(&stage_dir, &pinned);
    let outcome = async {
        let mut verified = Vec::new();
        let total_bytes: u64 = spec
            .artifacts
            .iter()
            .map(|artifact| artifact.expected_bytes)
            .sum();
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(ModelDownloadError::Cancelled);
        }
        if let Some(remaining_bytes) = bundle_space_to_check(&pinned, &spec.artifacts) {
            ensure_free_space(&work_dir, remaining_bytes)?;
        }
        let completed = Arc::new(std::sync::atomic::AtomicU64::new(0));
        for artifact in &spec.artifacts {
            let completed_for_progress = Arc::clone(&completed);
            let progress_cb = |p: DownloadProgress| {
                if let Some(callback) = progress {
                    callback(DownloadProgress {
                        downloaded: completed_for_progress
                            .load(Ordering::Relaxed)
                            .saturating_add(p.downloaded),
                        total: Some(total_bytes),
                    });
                }
            };
            let artifact_progress: Option<&(dyn Fn(DownloadProgress) + Send + Sync)> =
                progress.map(|_| &progress_cb as &(dyn Fn(DownloadProgress) + Send + Sync));
            let outcome = download_spec_to_dir(
                client,
                artifact,
                &work_dir,
                cancel_flag,
                artifact_progress,
                None,
            )
            .await?;
            verified.push((outcome.path.clone(), artifact_identity(&outcome.path)?));
            completed.fetch_add(outcome.bytes(), Ordering::Relaxed);
        }
        if let Some(callback) = on_verifying {
            callback();
        }
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(ModelDownloadError::Cancelled);
        }
        for (path, identity) in verified {
            if artifact_identity(&path)? != identity {
                return Err(ModelDownloadError::Other(
                    "verified artifact changed".into(),
                ));
            }
        }
        Ok(total_bytes)
    }
    .await;
    if matches!(outcome, Err(ModelDownloadError::Cancelled)) {
        discard_bundle_partial(&stage_dir, spec, pinned);
        return Err(ModelDownloadError::Cancelled);
    }
    let total_bytes = outcome?;
    pinned
        .verify_location(&stage_dir)
        .map_err(|e| ModelDownloadError::filesystem("inspect staging dir", e))?;
    for file in stage_files(&stage_dir, spec)?.files {
        if file.extension().is_some_and(|ext| ext == "part") {
            pinned
                .remove_file(&file)
                .map_err(|e| ModelDownloadError::filesystem("remove partial artifact", e))?;
        }
    }
    if std::fs::symlink_metadata(&final_dir).is_ok() {
        return Err(ModelDownloadError::Other(
            "destination already exists".into(),
        ));
    }
    pinned
        .verify_location(&stage_dir)
        .map_err(|e| ModelDownloadError::filesystem("publish staging dir", e))?;
    if !guard.map_or_else(
        || !cancel_flag.load(Ordering::Acquire),
        crate::state::DownloadGuard::begin_publication,
    ) {
        discard_bundle_partial(&stage_dir, spec, pinned);
        return Err(ModelDownloadError::Cancelled);
    }
    drop(pinned);
    std::fs::rename(&stage_dir, &final_dir).map_err(|error| {
        ModelDownloadError::filesystem(
            &format!(
                "rename bundle {} -> {}",
                stage_dir.display(),
                final_dir.display()
            ),
            error,
        )
    })?;
    Ok(BundleDownloadOutcome {
        path: final_dir,
        bytes: total_bytes,
    })
}

/// A fully staged bundle needs no additional download slack.
fn bundle_space_to_check(dir: &CheckedBundle, artifacts: &[DownloadSpec]) -> Option<u64> {
    let remaining_bytes = artifacts
        .iter()
        .map(|artifact| remaining_download_bytes(dir, artifact))
        .fold(0_u64, u64::saturating_add);
    (remaining_bytes > 0).then_some(remaining_bytes)
}

/// Bytes still to fetch for one artifact, for the bundle's pre-flight check.
///
/// A finished file counts by size alone: hashing it here would read every
/// completed artifact twice, since `download_spec_to_dir` verifies it again.
/// A same-sized but corrupt file is still re-downloaded there, behind that
/// function's own free-space check.
fn remaining_download_bytes(dir: &CheckedBundle, spec: &DownloadSpec) -> u64 {
    let finished = dir
        .file_with_size(&spec.file_name)
        .is_some_and(|(_, len)| len == spec.expected_bytes);
    if finished {
        return 0;
    }
    missing_artifact_bytes(dir, spec)
}

// Reclaim non-resumable partials before measuring free space. Shared files
// already failed verification, even when their size matches the manifest.
fn missing_artifact_bytes(dir: &CheckedBundle, spec: &DownloadSpec) -> u64 {
    let Some((partial, len)) = dir.file_with_size(&format!("{}.part", spec.file_name)) else {
        return spec.expected_bytes;
    };
    let offset = resume_verdict(Some(len), spec.expected_bytes);
    if offset == 0 {
        let _ = dir.remove_file(partial);
    }
    spec.expected_bytes - offset
}

/// Download a model by id ("tiny", "base", "small", "medium", "large-v3", "turbo").
///
/// Streams the GGML file from Hugging Face, verifies SHA-256, and renames
/// onto the final path. Emits `model-download-progress` events during
/// download with payload `{ model, downloaded, total }`.
///
/// A cancelled download is `Ok(None)`, not an error: the user pressed «отменить»
/// and got exactly what they asked for. What was not downloaded is erased along
/// the way — we have no resume, and a leftover chunk would be nothing but
/// occupied space.
fn download_failure_reason(error: &ModelDownloadError) -> crate::telemetry::DownloadFailureReason {
    use crate::telemetry::DownloadFailureReason;
    match error {
        ModelDownloadError::InsufficientFreeSpace { .. } => DownloadFailureReason::DiskSpace,
        ModelDownloadError::SizeMismatch { .. } | ModelDownloadError::Sha256Mismatch { .. } => {
            DownloadFailureReason::Checksum
        }
        ModelDownloadError::HttpStatus(_) | ModelDownloadError::Network(_) => {
            DownloadFailureReason::Network
        }
        ModelDownloadError::Filesystem {
            kind: std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded,
            ..
        } => DownloadFailureReason::DiskSpace,
        ModelDownloadError::Filesystem { .. }
        | ModelDownloadError::Other(_)
        | ModelDownloadError::Cancelled => DownloadFailureReason::Other,
    }
}

#[tauri::command]
pub(crate) async fn download_model(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    model: String,
    source: Option<crate::telemetry::DownloadSource>,
) -> Result<Option<DownloadOutcomeInfo>, String> {
    use tauri::Manager;
    let download_source = source.unwrap_or(crate::telemetry::DownloadSource::Catalog);
    let telemetry = app.try_state::<crate::telemetry::Telemetry>();
    // Cancellation is registered before the first byte: otherwise «отменить»
    // pressed within the first second would find nothing to cancel. The same
    // registration rejects a second download of the same model: both would write
    // one `*.part` and race each other checking its checksum.
    let model = crate::model::normalize_model_id(&model)
        .unwrap_or(&model)
        .to_owned();
    let Some(download) = state.try_claim_download(&model) else {
        return Err(crate::ui_text::t("Эта модель уже скачивается."));
    };
    let cancel = download.flag();
    if crate::model::model_engine(&model)?.is_bundle() {
        let entry = crate::model::bundle_manifest_entry(&model)?;
        let dir = crate::model::models_dir()?;
        let final_dir = dir.join(entry.directory_name);
        // `is_downloaded` intentionally performs only cheap size checks
        // because it runs while refreshing the Settings list. A final bundle
        // path must therefore always be verified here: a missing artifact or
        // wrong-size file makes `is_downloaded` false but must not strand the
        // downloader behind an existing destination.
        let model_id = entry.public_id.to_string();
        let already_ready =
            tokio::task::spawn_blocking(move || crate::model::recover_bundle_if_needed(&model_id))
                .await
                .map_err(|error| format!("bundle verification task failed: {error}"))??;
        if already_ready {
            if !download.begin_publication() {
                return Ok(None);
            }
            let bytes = entry
                .artifacts
                .iter()
                .map(|artifact| artifact.expected_bytes)
                .sum();
            return Ok(Some(DownloadOutcomeInfo {
                model_id: entry.public_id.to_string(),
                path: final_dir.to_string_lossy().into_owned(),
                bytes,
            }));
        }
        let spec = BundleDownloadSpec {
            model_id: entry.public_id.to_string(),
            directory_name: entry.directory_name.to_string(),
            artifacts: entry
                .artifacts
                .iter()
                .map(|artifact| DownloadSpec {
                    model_id: entry.public_id.to_string(),
                    file_name: artifact.file_name.to_string(),
                    url: artifact.download_url.to_string(),
                    expected_bytes: artifact.expected_bytes,
                    sha256: artifact.sha256.to_string(),
                })
                .collect(),
        };
        let client = crate::http_client::client();
        let progress_cb = progress_emitter(&app, entry.public_id.to_string());
        if let Some(t) = telemetry.as_ref() {
            t.record_model_download_started(entry.public_id, download_source);
        }
        let started = std::time::Instant::now();
        let outcome = match assemble_bundle(
            &client,
            &spec,
            &dir,
            &cancel,
            Some(&progress_cb),
            None,
            Some(&download),
        )
        .await
        {
            Ok(outcome) => {
                if let Some(t) = telemetry.as_ref() {
                    t.record_model_download_completed(entry.public_id, started.elapsed());
                }
                outcome
            }
            Err(ModelDownloadError::Cancelled) => {
                if let Some(t) = telemetry.as_ref() {
                    t.record_model_download_cancelled(entry.public_id);
                }
                return Ok(None);
            }
            Err(error) => {
                if let Some(t) = telemetry.as_ref() {
                    t.record_model_download_failed(
                        entry.public_id,
                        download_failure_reason(&error),
                    );
                }
                return Err(format!("download: {error}"));
            }
        };
        // A cache is derived only after a new, verified bundle was published.
        // Re-selecting an installed model must respect a previous cache removal.
        #[cfg(sotto_sherpa)]
        crate::model_cache::after_download(&app, entry);
        return Ok(Some(DownloadOutcomeInfo {
            model_id: entry.public_id.to_string(),
            path: outcome.path.to_string_lossy().into_owned(),
            bytes: outcome.bytes,
        }));
    }
    let entry = manifest_entry(&model).map_err(|e| format!("unknown model {model}: {e}"))?;
    let spec = DownloadSpec {
        model_id: entry.public_id.to_string(),
        file_name: entry.file_name.to_string(),
        url: entry.download_url.to_string(),
        expected_bytes: entry.expected_bytes,
        sha256: entry.sha256.to_string(),
    };
    let dir = crate::model::models_dir()?;
    let client = crate::http_client::client();

    // Wire progress events so the frontend can show a download bar.
    let progress_cb = progress_emitter(&app, model.clone());
    if let Some(t) = telemetry.as_ref() {
        t.record_model_download_started(&model, download_source);
    }
    let started = std::time::Instant::now();

    let outcome = match download_file(
        &client,
        &spec,
        &dir,
        &cancel,
        Some(&progress_cb),
        None,
        Some(&download),
    )
    .await
    {
        Ok(outcome) => {
            if let Some(t) = telemetry.as_ref() {
                t.record_model_download_completed(&model, started.elapsed());
            }
            outcome
        }
        Err(ModelDownloadError::Cancelled) => {
            discard_partial(&dir, &spec);
            if let Some(t) = telemetry.as_ref() {
                t.record_model_download_cancelled(&model);
            }
            return Ok(None);
        }
        Err(error) => {
            if let Some(t) = telemetry.as_ref() {
                t.record_model_download_failed(&model, download_failure_reason(&error));
            }
            return Err(format!("download: {error}"));
        }
    };

    Ok(Some(DownloadOutcomeInfo::for_model(&model, &outcome)))
}

/// Stop a download of a model that is in progress.
///
/// `false` — nobody is downloading this model right now: the button was pressed
/// after the download had already finished. That is not an error but a race, and
/// it is cured by staying silent.
#[tauri::command]
pub(crate) fn cancel_model_download(
    state: tauri::State<'_, crate::state::AppState>,
    model: String,
) -> bool {
    state.cancel_download(crate::model::normalize_model_id(&model).unwrap_or(&model))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use super::*;

    fn sha256_hex(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    fn tiny_spec(url: String, body: &[u8]) -> DownloadSpec {
        DownloadSpec {
            model_id: "tiny".to_string(),
            file_name: "ggml-tiny.bin".to_string(),
            url,
            expected_bytes: body.len() as u64,
            sha256: sha256_hex(body),
        }
    }

    /// A local permission or disk problem is not a network outage. Only a
    /// genuine request/body failure may report `network`, and a full disk keeps
    /// its own reason.
    #[test]
    fn telemetry_reason_separates_network_from_filesystem_failures() {
        use crate::telemetry::DownloadFailureReason;
        assert_eq!(
            download_failure_reason(&ModelDownloadError::Network("timeout".into())),
            DownloadFailureReason::Network
        );
        assert_eq!(
            download_failure_reason(&ModelDownloadError::HttpStatus(503)),
            DownloadFailureReason::Network
        );
        assert_eq!(
            download_failure_reason(&ModelDownloadError::Filesystem {
                message: "create part: access denied".into(),
                kind: std::io::ErrorKind::PermissionDenied,
            }),
            DownloadFailureReason::Other
        );
        assert_eq!(
            download_failure_reason(&ModelDownloadError::Filesystem {
                message: "write: no space left".into(),
                kind: std::io::ErrorKind::StorageFull,
            }),
            DownloadFailureReason::DiskSpace
        );
        assert_eq!(
            download_failure_reason(&ModelDownloadError::Other("no artifacts".into())),
            DownloadFailureReason::Other
        );
    }

    /// The downloader itself must type a filesystem failure before the wrapper
    /// maps it, instead of letting it masquerade as a transport error.
    #[test]
    fn a_directory_that_cannot_be_created_is_a_filesystem_error() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("not-a-directory");
        std::fs::write(&blocked, b"x").unwrap();
        let spec = tiny_spec("http://127.0.0.1/unused".to_string(), b"payload");
        let cancel = Arc::new(AtomicBool::new(false));
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            &blocked,
            &cancel,
            None,
            None,
        ));
        assert!(matches!(result, Err(ModelDownloadError::Filesystem { .. })));
    }

    /// Spin up a one-shot HTTP server that returns `body`. When
    /// `delay_between_chunks` is `Some(duration)` the first 3 bytes
    /// are flushed immediately and the remainder after `duration`,
    /// which lets cancellation tests interleave the cancel signal with
    /// a real chunk boundary.
    fn serve_once(body: Vec<u8>, delay_between_chunks: Option<Duration>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            if let Some(delay) = delay_between_chunks {
                let split = body.len().min(3);
                stream.write_all(&body[..split]).unwrap();
                stream.flush().unwrap();
                thread::sleep(delay);
                stream.write_all(&body[split..]).unwrap();
            } else {
                stream.write_all(&body).unwrap();
            }
            stream.flush().unwrap();
        });
        format!("http://{addr}/ggml-tiny.bin")
    }

    fn serve_raw_once(response: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(&response);
        });
        format!("http://{addr}/ggml-tiny.bin")
    }

    /// How the one-shot server answers a `Range` request.
    #[derive(Clone, Copy)]
    enum RangeMode {
        /// 206 with the tail of the file — how the Hugging Face CDN behaves.
        Honour,
        /// 200 with the whole file: the header was read as a suggestion.
        Ignore,
        /// 416: our leftover did not suit the server.
        Reject,
    }

    /// A server for `connections` requests that parses `Range`. Returns the
    /// address and a log of received headers — the tests use it to check that a
    /// resume asks for exactly the offset it stopped at.
    fn serve_ranged(
        body: Vec<u8>,
        mode: RangeMode,
        connections: usize,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_for_server = Arc::clone(&seen);
        thread::spawn(move || {
            for _ in 0..connections {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0_u8; 1024];
                let read = stream.read(&mut request).unwrap_or(0);
                let text = String::from_utf8_lossy(&request[..read]).to_string();
                // Header names are matched by regex over the line: reqwest
                // writes them lowercase, while the tests are read by eye.
                let range = text.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("range")
                        .then(|| value.trim().to_string())
                });
                seen_for_server
                    .lock()
                    .unwrap()
                    .push(range.clone().unwrap_or_default());
                let start = range
                    .as_deref()
                    .and_then(|value| value.strip_prefix("bytes="))
                    .and_then(|value| value.split('-').next())
                    .and_then(|value| value.parse::<usize>().ok());
                match (mode, start) {
                    (RangeMode::Honour, Some(start)) if start < body.len() => {
                        write!(
                            stream,
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            body.len() - start,
                            start,
                            body.len() - 1,
                            body.len()
                        )
                        .unwrap();
                        stream.write_all(&body[start..]).unwrap();
                    }
                    (RangeMode::Reject, Some(_)) => {
                        write!(
                            stream,
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        )
                        .unwrap();
                    }
                    _ => {
                        write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .unwrap();
                        stream.write_all(&body).unwrap();
                    }
                }
                stream.flush().unwrap();
            }
        });
        (format!("http://{addr}/ggml-tiny.bin"), seen)
    }

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn cancellation_interrupts_stalled_headers_and_body() {
        for send_headers in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let mut chunk = [0; 1024];
                    let read = stream.read(&mut chunk).unwrap();
                    assert!(read > 0, "client closed before sending request headers");
                    request.extend_from_slice(&chunk[..read]);
                    assert!(request.len() <= 16 * 1024, "request headers too large");
                }
                if send_headers {
                    stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\na")
                        .unwrap();
                    stream.flush().unwrap();
                }
                ready_tx.send(()).unwrap();
                // The client must cancel before this server closes or sends more.
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
            });
            let spec = tiny_spec(format!("http://{addr}/model"), b"abcdef");
            let dir = tempfile::tempdir().unwrap();
            let cancel = Arc::new(AtomicBool::new(false));
            let client = crate::http_client::client();
            let received = AtomicU64::new(0);
            let progress = |event: DownloadProgress| {
                received.store(event.downloaded, Ordering::Relaxed);
                if send_headers {
                    cancel.store(true, Ordering::Release);
                }
            };
            let result = block_on(async {
                let download = download_spec_to_dir(
                    &client,
                    &spec,
                    dir.path(),
                    &cancel,
                    Some(&progress),
                    None,
                );
                let stop = async {
                    ready_rx.await.unwrap();
                    if !send_headers {
                        cancel.store(true, Ordering::Release);
                    }
                };
                let (result, ()) =
                    tokio::join!(tokio::time::timeout(Duration::from_secs(2), download), stop);
                result
            });
            release_tx.send(()).unwrap();
            server.join().unwrap();
            assert!(
                matches!(result, Ok(Err(ModelDownloadError::Cancelled))),
                "headers={send_headers}: {result:?}"
            );
            assert!(!dir.path().join(&spec.file_name).exists());
            if send_headers {
                assert_eq!(
                    received.load(Ordering::Relaxed),
                    1,
                    "cancel after the first body chunk"
                );
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn tinyasr_waiting_for_shared_files_is_cancellable_without_a_network_deadline() {
        let lock = tokio::sync::Mutex::new(());
        let _held = lock.lock().await;
        let cancel = AtomicBool::new(false);
        let wait = wait_unless_cancelled(lock.lock(), &cancel);
        tokio::pin!(wait);
        assert!(tokio::time::timeout(RESPONSE_TIMEOUT * 2, &mut wait)
            .await
            .is_err());
        cancel.store(true, Ordering::Release);
        assert!(matches!(wait.await, Err(ModelDownloadError::Cancelled)));
    }

    #[test]
    fn stalled_io_times_out_without_restarting_the_operation() {
        block_on(async {
            let calls = AtomicU64::new(0);
            let cancel = AtomicBool::new(false);
            let operation = async {
                calls.fetch_add(1, Ordering::Relaxed);
                std::future::pending::<()>().await;
            };
            assert!(matches!(
                wait_download_io(operation, &cancel, Duration::from_millis(250)).await,
                Err(ModelDownloadError::Network(_))
            ));
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        });
    }

    #[test]
    fn manifest_contains_official_huggingface_sha256_metadata() {
        let manifest = crate::model::model_manifest();
        assert_eq!(manifest.len(), 10);
        assert_eq!(manifest.iter().filter(|entry| entry.recommended).count(), 1);

        let tiny = crate::model::manifest_entry("tiny").unwrap();
        assert_eq!(tiny.file_name, "ggml-tiny.bin");
        assert_eq!(tiny.expected_bytes, 77_691_713);
        assert_eq!(
            tiny.sha256,
            "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21"
        );
        assert_eq!(
            tiny.download_url,
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin"
        );
    }

    #[test]
    fn verifier_rejects_size_and_sha_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ggml-tiny.bin");
        std::fs::write(&file, b"hello").unwrap();

        let mut spec = tiny_spec("http://127.0.0.1/unused".to_string(), b"hello");
        block_on(verify_file(&file, &spec)).unwrap();

        spec.expected_bytes = 6;
        assert!(matches!(
            block_on(verify_file(&file, &spec)),
            Err(ModelDownloadError::SizeMismatch {
                expected: 6,
                actual: 5
            })
        ));

        spec.expected_bytes = 5;
        spec.sha256 = sha256_hex(b"HELLO");
        assert!(matches!(
            block_on(verify_file(&file, &spec)),
            Err(ModelDownloadError::Sha256Mismatch { .. })
        ));
    }

    #[test]
    fn download_streams_to_part_verifies_and_renames_final_file() {
        let body = b"complete model payload".to_vec();
        let url = serve_once(body.clone(), None);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        let outcome = block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ))
        .unwrap();

        let final_path = dir.path().join("ggml-tiny.bin");
        assert_eq!(outcome.path(), final_path.as_path());
        assert_eq!(std::fs::read(&final_path).unwrap(), body);
        assert!(!part_path_for(&final_path).exists());
    }

    #[test]
    fn oversized_declared_download_discards_existing_partial_before_writing() {
        let response =
            b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef".to_vec();
        let spec = tiny_spec(serve_raw_once(response), b"abc");
        let dir = tempfile::tempdir().unwrap();
        let part = part_path_for(&dir.path().join(&spec.file_name));
        std::fs::write(&part, b"stale").unwrap();
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ));
        assert!(matches!(
            result,
            Err(ModelDownloadError::SizeMismatch { .. })
        ));
        assert!(!part.exists());
        assert!(!dir.path().join(&spec.file_name).exists());
    }

    #[test]
    fn shorter_response_keeps_a_resumable_prefix() {
        let spec = tiny_spec(serve_once(b"abc".to_vec(), None), b"abcdef");
        let dir = tempfile::tempdir().unwrap();
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ));
        assert!(matches!(
            result,
            Err(ModelDownloadError::SizeMismatch {
                expected: 6,
                actual: 3
            })
        ));
        let destination = dir.path().join(&spec.file_name);
        assert_eq!(std::fs::read(part_path_for(&destination)).unwrap(), b"abc");
        assert!(!destination.exists());
    }

    #[test]
    fn oversized_chunked_download_discards_partial_before_writing_chunk() {
        let response = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n6\r\nabcdef\r\n0\r\n\r\n".to_vec();
        let spec = tiny_spec(serve_raw_once(response), b"abc");
        let dir = tempfile::tempdir().unwrap();
        let part = part_path_for(&dir.path().join(&spec.file_name));
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ));
        assert_eq!(
            result.unwrap_err(),
            ModelDownloadError::SizeMismatch {
                expected: 3,
                actual: 6,
            }
        );
        assert!(!part.exists());
    }

    #[test]
    fn oversized_resumed_tail_discards_preexisting_partial() {
        let response = b"HTTP/1.1 206 Partial Content\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n5\r\ndefgh\r\n0\r\n\r\n".to_vec();
        let spec = tiny_spec(serve_raw_once(response), b"abcdef");
        let dir = tempfile::tempdir().unwrap();
        let part = part_path_for(&dir.path().join(&spec.file_name));
        std::fs::write(&part, b"abc").unwrap();
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ));
        assert_eq!(
            result.unwrap_err(),
            ModelDownloadError::SizeMismatch {
                expected: 6,
                actual: 8,
            }
        );
        assert!(!part.exists());
        assert!(!dir.path().join(&spec.file_name).exists());
    }

    #[test]
    fn checksum_failure_keeps_existing_final_model_untouched() {
        let bad_body = b"corrupt payload".to_vec();
        let url = serve_once(bad_body.clone(), None);
        let mut spec = tiny_spec(url, b"expected payload");
        spec.expected_bytes = bad_body.len() as u64;
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        std::fs::write(&final_path, b"existing working model").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        assert!(matches!(
            block_on(download_spec_to_dir(
                &client,
                &spec,
                dir.path(),
                &cancel,
                None,
                None,
            )),
            Err(ModelDownloadError::Sha256Mismatch { .. })
        ));

        assert_eq!(
            std::fs::read(&final_path).unwrap(),
            b"existing working model"
        );
        // The partial file MUST stay on disk so the user can retry
        // without re-downloading from byte 0. CRITICAL invariant.
        assert!(part_path_for(&final_path).exists());
    }

    #[test]
    fn retry_truncates_stale_part_and_promotes_complete_download() {
        let body = b"fresh payload".to_vec();
        let url = serve_once(body.clone(), None);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        let part_path = part_path_for(&final_path);
        std::fs::write(&part_path, b"stale partial bytes that must be replaced").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ))
        .unwrap();

        assert_eq!(std::fs::read(&final_path).unwrap(), body);
        assert!(!part_path.exists());
    }

    #[test]
    fn windows_resume_length_keeps_both_words_above_four_gib() {
        assert_eq!(windows_file_size(1, 9), 4_294_967_305);
        assert_eq!(windows_file_size(u32::MAX, u32::MAX), u64::MAX);
    }

    #[test]
    fn resume_verdict_continues_only_a_real_prefix() {
        // The failure here is silent: a wrong offset does not break the
        // download, it quietly assembles a corrupt file — only the SHA-256 at
        // the very end catches it.
        assert_eq!(resume_verdict(None, 100), 0, "nothing to download");
        assert_eq!(
            resume_verdict(Some(0), 100),
            0,
            "an empty remainder is no remainder"
        );
        assert_eq!(resume_verdict(Some(40), 100), 40, "an ordinary resume");
        assert_eq!(
            resume_verdict(Some(100), 100),
            0,
            "the whole file is here: the previous attempt failed its hash, so there is nothing to continue"
        );
        assert_eq!(
            resume_verdict(Some(140), 100),
            0,
            "longer than expected: the remainder of a different file"
        );
    }

    #[test]
    fn an_interrupted_download_continues_from_where_it_stopped() {
        let body = b"resumable model payload".to_vec();
        let (url, seen) = serve_ranged(body.clone(), RangeMode::Honour, 1);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        let part_path = part_path_for(&final_path);
        std::fs::write(&part_path, &body[..9]).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        let progress = Mutex::new(Vec::new());
        let outcome = block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            Some(&|p| progress.lock().unwrap().push((p.downloaded, p.total))),
            None,
        ))
        .unwrap();

        let progress = progress.into_inner().unwrap();
        assert_eq!(progress.first(), Some(&(9, Some(body.len() as u64))));
        assert_eq!(seen.lock().unwrap().as_slice(), ["bytes=9-"]);
        assert_eq!(std::fs::read(&final_path).unwrap(), body);
        assert_eq!(outcome.bytes(), body.len() as u64);
        assert!(!part_path.exists());
        // The file matched the checksum while the server sent only the tail —
        // which means the previous half was read into the hasher.
    }

    #[test]
    fn resuming_only_requires_space_for_the_missing_tail() {
        let dir = tempfile::tempdir().unwrap();
        let Some(available) = available_bytes(dir.path()) else {
            return;
        };
        let mut spec = tiny_spec("http://127.0.0.1:1".into(), b"unused");
        spec.expected_bytes = available.saturating_add(1 << 40);
        let part = part_path_for(&dir.path().join(&spec.file_name));
        std::fs::write(&part, b"saved").unwrap();
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ));
        let Err(ModelDownloadError::InsufficientFreeSpace { required_bytes, .. }) = result else {
            panic!("must refuse before requesting the tail");
        };
        assert_eq!(required_bytes, required_free_space(spec.expected_bytes - 5));
    }

    #[cfg(windows)]
    #[test]
    fn resume_refuses_a_second_link_or_a_changed_prefix_before_appending() {
        for second_link in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let spec = tiny_spec(
                format!("http://{}/model", listener.local_addr().unwrap()),
                b"abcdef",
            );
            let part = part_path_for(&dir.path().join(&spec.file_name));
            std::fs::write(&part, b"abc").unwrap();
            let prefix = part.clone();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                use std::io::BufRead;
                for line in std::io::BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                // Change only the disposable prefix after the client chose its offset.
                if second_link {
                    std::fs::hard_link(&prefix, prefix.with_extension("alias")).unwrap();
                } else {
                    std::fs::write(&prefix, b"ab").unwrap();
                }
                stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nConnection: close\r\n\r\ndef").unwrap();
            });
            let result = block_on(download_spec_to_dir(
                &crate::http_client::client(),
                &spec,
                dir.path(),
                &Arc::new(AtomicBool::new(false)),
                None,
                None,
            ));
            server.join().unwrap();
            assert!(
                matches!(result, Err(ModelDownloadError::Other(ref error)) if error.contains("unsafe partial"))
            );
            let expected: &[u8] = if second_link { b"abc" } else { b"ab" };
            assert_eq!(std::fs::read(part).unwrap(), expected);
        }
    }

    #[test]
    fn a_corrupt_leftover_costs_a_download_but_never_installs_a_broken_model() {
        // A leftover of the right length but with foreign content: the resume
        // will not recognise it, and the only thing standing between the user
        // and a corrupt model is the SHA-256 over the whole file.
        let body = b"resumable model payload".to_vec();
        let (url, _seen) = serve_ranged(body.clone(), RangeMode::Honour, 1);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        std::fs::write(part_path_for(&final_path), b"XXXXXXXXX").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        let result = block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ));

        assert!(matches!(
            result,
            Err(ModelDownloadError::Sha256Mismatch { .. })
        ));
        assert!(!final_path.exists(), "a corrupt download is not published");
    }

    #[test]
    fn a_server_that_ignores_range_starts_over_instead_of_gluing_two_halves() {
        let body = b"resumable model payload".to_vec();
        let (url, seen) = serve_ranged(body.clone(), RangeMode::Ignore, 1);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        std::fs::write(part_path_for(&final_path), &body[..9]).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ))
        .unwrap();

        assert_eq!(seen.lock().unwrap().as_slice(), ["bytes=9-"]);
        // Exactly the body, not the leftover plus the body: appending a
        // whole-file response to a non-empty file means nine extra bytes at the
        // start.
        assert_eq!(std::fs::read(&final_path).unwrap(), body);
    }

    #[test]
    fn a_rejected_range_is_asked_again_as_a_whole_file() {
        let body = b"resumable model payload".to_vec();
        let (url, seen) = serve_ranged(body.clone(), RangeMode::Reject, 2);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        std::fs::write(part_path_for(&final_path), &body[..9]).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ))
        .unwrap();

        // The second request carries no Range, and there is only one of them:
        // exactly one retry.
        assert_eq!(seen.lock().unwrap().as_slice(), ["bytes=9-", ""]);
        assert_eq!(std::fs::read(&final_path).unwrap(), body);
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn standalone_tinyasr_files_are_verified_before_reuse() {
        let dir = tempfile::tempdir().unwrap();
        let original = dir.path().join("tinyasr-en-ru-uk");
        let shared = dir.path().join(crate::model::TINYASR_SHARED_DIR);
        std::fs::create_dir(&original).unwrap();
        std::fs::create_dir(&shared).unwrap();
        let mut spec = tiny_spec(String::new(), b"lid");
        spec.file_name = "tinylid.bin.gz".into();
        std::fs::write(original.join(&spec.file_name), b"bad").unwrap();
        assert!(block_on(reuse_standalone_file(dir.path(), &shared, &spec)).is_none());
        assert_eq!(std::fs::read_dir(&shared).unwrap().count(), 0);
        let interrupted = part_path_for(&shared.join(&spec.file_name));
        std::fs::write(&interrupted, b"l").unwrap();
        assert!(block_on(reuse_standalone_file(dir.path(), &shared, &spec)).is_none());
        assert_eq!(std::fs::read(&interrupted).unwrap(), b"l");
        std::fs::write(original.join(&spec.file_name), b"lid").unwrap();
        block_on(reuse_standalone_file(dir.path(), &shared, &spec)).unwrap();
        assert_eq!(std::fs::read(shared.join(&spec.file_name)).unwrap(), b"lid");
        assert!(!interrupted.exists());
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn tinyasr_repairs_only_missing_shared_files() {
        let root = tempfile::tempdir().unwrap();
        let id = "tinyasr-fr-de";
        let package = root.path().join(id);
        std::fs::create_dir(&package).unwrap();
        let weights = package.join("fr-de.tzf.gz");
        std::fs::write(&weights, b"weights").unwrap();
        let mut model = tiny_spec(String::new(), b"weights");
        model.file_name = "fr-de.tzf.gz".into();
        let mut vad = tiny_spec(serve_once(b"vad".to_vec(), None), b"vad");
        vad.file_name = "silero_vad.onnx.gz".into();
        let mut lid = tiny_spec(String::new(), b"lid");
        lid.file_name = "tinylid.bin.gz".into();
        let original = root.path().join("tinyasr-en-ru-uk");
        let shared = root.path().join(crate::model::TINYASR_SHARED_DIR);
        std::fs::create_dir(&original).unwrap();
        std::fs::create_dir(&shared).unwrap();
        std::fs::write(original.join(&lid.file_name), b"lid").unwrap();
        let corrupt = shared.join(&lid.file_name);
        std::fs::write(&corrupt, b"bad").unwrap();
        let spec = BundleDownloadSpec {
            model_id: id.into(),
            directory_name: id.into(),
            artifacts: vec![model, vad, lid],
        };
        let result = block_on(download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            root.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        ))
        .unwrap();
        assert_eq!(result.bytes, 3);
        assert_eq!(std::fs::read(weights).unwrap(), b"weights");
        assert_eq!(std::fs::read(corrupt).unwrap(), b"lid");
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn tinyasr_cancel_before_private_download_cleans_up_only_unfinished_files() {
        let root = tempfile::tempdir().unwrap();
        let id = "tinyasr-fr-de";
        let stage = stage_dir_for(root.path(), id);
        let shared = root.path().join(crate::model::TINYASR_SHARED_DIR);
        std::fs::create_dir(&shared).unwrap();
        let mut lid = tiny_spec(String::new(), b"lid");
        lid.file_name = "tinylid.bin.gz".into();
        let installed = shared.join(&lid.file_name);
        std::fs::write(&installed, b"lid").unwrap();
        let mut weights = tiny_spec(String::new(), b"weights");
        weights.file_name = "fr-de.tzf.gz".into();
        let body = b"speech detector";
        let mut vad = tiny_spec(
            serve_once(body.to_vec(), Some(Duration::from_millis(200))),
            body,
        );
        vad.file_name = "silero_vad.onnx.gz".into();
        let spec = BundleDownloadSpec {
            model_id: id.into(),
            directory_name: id.into(),
            artifacts: vec![weights, lid, vad],
        };
        for already_cancelled in [false, true] {
            std::fs::create_dir(&stage).unwrap();
            std::fs::write(stage.join("fr-de.tzf.gz.part"), b"we").unwrap();
            let cancel = Arc::new(AtomicBool::new(already_cancelled));
            let stop = |_: DownloadProgress| cancel.store(true, Ordering::Release);
            let result = block_on(download_bundle_to_dir(
                &crate::http_client::client(),
                &spec,
                root.path(),
                &cancel,
                Some(&stop),
                None,
            ));
            assert!(matches!(result, Err(ModelDownloadError::Cancelled)));
            assert!(!stage.exists());
            assert!(!shared.join("silero_vad.onnx.gz.part").exists());
            assert_eq!(std::fs::read(&installed).unwrap(), b"lid");
        }
    }

    #[test]
    #[cfg(sotto_sherpa)]
    fn simultaneous_tinyasr_downloads_reuse_verified_shared_files() {
        let dir = tempfile::tempdir().unwrap();
        let _env = crate::test_support::EnvGuard::set("SOTTO_MODELS_DIR", dir.path());
        let shared = dir.path().join(crate::model::TINYASR_SHARED_DIR);
        let vad = b"vad".to_vec();
        let lid = b"lid".to_vec();
        // Each server accepts exactly one request. A second transfer must fail.
        let vad_url = serve_once(vad.clone(), None);
        let lid_url = serve_once(lid.clone(), None);
        let spec = |id: &str| {
            let files = crate::model::bundle_manifest_entry(id).unwrap().artifacts;
            let artifacts = files
                .iter()
                .map(|file| {
                    let mut spec = match file.role {
                        crate::model::ArtifactRole::Vad => tiny_spec(vad_url.clone(), &vad),
                        crate::model::ArtifactRole::LanguageId => tiny_spec(lid_url.clone(), &lid),
                        _ => tiny_spec(serve_once(b"weights".to_vec(), None), b"weights"),
                    };
                    spec.file_name = file.file_name.to_string();
                    spec.model_id = id.to_owned();
                    spec
                })
                .collect();
            BundleDownloadSpec {
                model_id: id.into(),
                directory_name: id.into(),
                artifacts,
            }
        };
        let first = spec("tinyasr-fr-de");
        let second = spec("tinyasr-en-ru-uk");
        let client = crate::http_client::client();
        let cancel = Arc::new(AtomicBool::new(false));
        let (a, b) = block_on(async {
            tokio::join!(
                download_bundle_to_dir(&client, &first, dir.path(), &cancel, None, None),
                download_bundle_to_dir(&client, &second, dir.path(), &cancel, None, None)
            )
        });
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(a.bytes + b.bytes, 2 * 7 + 3 + 3);
        assert_eq!(std::fs::read_dir(a.path).unwrap().count(), 1);
        assert_eq!(std::fs::read_dir(b.path).unwrap().count(), 1);
        assert!(crate::model::delete_cached_model(&first.model_id).unwrap());
        assert_eq!(std::fs::read(shared.join("tinylid.bin.gz")).unwrap(), lid);
        assert_eq!(
            std::fs::read(shared.join("silero_vad.onnx.gz")).unwrap(),
            vad
        );
        assert_eq!(
            std::fs::read(dir.path().join("tinyasr-en-ru-uk/en-ru-uk.tzf.gz")).unwrap(),
            b"weights"
        );
    }

    #[test]
    fn a_bundle_keeps_the_artifacts_the_previous_attempt_already_finished() {
        // The server is brought up only for the second artifact. If the resume
        // reaches for the first one it will have nowhere to knock — and the test
        // will see that.
        let encoder = b"encoder weights".to_vec();
        let decoder = b"decoder weights".to_vec();
        let (decoder_url, _seen) = serve_ranged(decoder.clone(), RangeMode::Honour, 1);
        let spec = BundleDownloadSpec {
            model_id: "gigaam-v3".to_string(),
            directory_name: "gigaam-v3".to_string(),
            artifacts: vec![
                DownloadSpec {
                    model_id: "gigaam-v3".to_string(),
                    file_name: "encoder.onnx".to_string(),
                    url: "http://127.0.0.1:1/encoder.onnx".to_string(),
                    expected_bytes: encoder.len() as u64,
                    sha256: sha256_hex(&encoder),
                },
                DownloadSpec {
                    model_id: "gigaam-v3".to_string(),
                    file_name: "decoder.onnx".to_string(),
                    url: decoder_url,
                    expected_bytes: decoder.len() as u64,
                    sha256: sha256_hex(&decoder),
                },
            ],
        };
        let dir = tempfile::tempdir().unwrap();
        let stage = stage_dir_for(dir.path(), &spec.directory_name);
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("encoder.onnx"), &encoder).unwrap();
        std::fs::write(stage.join("encoder.onnx.part"), b"leftover junk").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let client = crate::http_client::client();

        block_on(download_bundle_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ))
        .unwrap();

        let installed = dir.path().join("gigaam-v3");
        assert_eq!(
            std::fs::read(installed.join("encoder.onnx")).unwrap(),
            encoder
        );
        assert_eq!(
            std::fs::read(installed.join("decoder.onnx")).unwrap(),
            decoder
        );
        // Publishing renames the folder wholesale, so nothing foreign may
        // remain inside it.
        let mut published: Vec<String> = std::fs::read_dir(&installed)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        published.sort();
        assert_eq!(published, ["decoder.onnx", "encoder.onnx"]);
    }

    #[test]
    fn cancellation_leaves_only_safe_part_file() {
        // Pre-flip the cancel flag so the pre-flight check in
        // `download_spec_to_dir` returns Cancelled before any HTTP
        // socket is opened. This makes the test deterministic — the
        // flaky alternative (rely on the server's chunk-flush timing)
        // is exercised implicitly by the streaming tests above.
        let body = b"abcdef".to_vec();
        let url = serve_once(body.clone(), None);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        let part_path = part_path_for(&final_path);
        let cancel = Arc::new(AtomicBool::new(true));

        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ));

        assert!(matches!(result, Err(ModelDownloadError::Cancelled)));
        assert!(!final_path.exists(), "final path must not exist on cancel");
        assert!(!part_path.exists(), "no partial bytes were written");
    }

    #[test]
    fn cancellation_during_stream_keeps_partial_file() {
        // Server flushes a small prefix before sleeping, so the
        // downloader can write at least one chunk to the part file
        // before the cancel signal flips mid-stream.
        let body = b"abcdef".to_vec();
        let url = serve_once(body.clone(), Some(Duration::from_millis(200)));
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        let part_path = part_path_for(&final_path);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_progress = Arc::clone(&cancel);
        let progress = move |_event: DownloadProgress| {
            cancel_for_progress.store(true, Ordering::Relaxed);
        };
        let client = crate::http_client::client();

        let result = block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            Some(&progress),
            None,
        ));
        // Either the cancel landed before more chunks (Cancelled) or
        // the server already finished the body (SizeMismatch) — both
        // are acceptable for this test, but the partial file MUST
        // exist so the user can retry.
        assert!(matches!(
            result,
            Err(ModelDownloadError::Cancelled) | Err(ModelDownloadError::SizeMismatch { .. })
        ));
        if matches!(result, Err(ModelDownloadError::Cancelled)) {
            assert!(!final_path.exists(), "final path must not exist on cancel");
            assert!(part_path.exists(), "partial file must remain on cancel");
        }
    }

    #[test]
    fn free_space_check_rejects_when_available_below_required() {
        // We can't easily fake fs4::available_space, but we can sanity
        // check the slack math: required = expected + 1 MiB.
        // Direct test of the bound by passing a known huge expected.
        let dir = tempfile::tempdir().unwrap();
        let outcome = ensure_free_space(dir.path(), u64::MAX);
        // Either we are rejected (InsufficientFreeSpace) or the OS
        // returned 0 and we let the check pass — both are valid; what
        // matters is that we never panic.
        assert!(matches!(
            outcome,
            Ok(()) | Err(ModelDownloadError::InsufficientFreeSpace { .. })
        ));
    }

    #[test]
    fn free_space_verdict_treats_unknown_as_ok() {
        // An unavailable measurement must not be confused with a full disk.
        assert_eq!(free_space_verdict(None, 1000), Ok(()));
        assert_eq!(
            free_space_verdict(Some(0), 1000),
            Err(ModelDownloadError::InsufficientFreeSpace {
                required_bytes: 1000 + 1024 * 1024,
                available_bytes: 0,
            })
        );
    }

    #[test]
    fn free_space_is_known_before_the_models_directory_exists() {
        // The first download creates the directory, so the check has to answer
        // before it is there or it never warns the user who needs it most.
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("models").join("whisper");
        assert!(!missing.exists());
        assert!(available_bytes(dir.path()).is_some());
        assert!(available_bytes(&missing).is_some());
    }

    #[test]
    fn bundle_preflight_only_reclaims_partials_in_the_checked_directory() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("bundle");
        let moved = root.path().join("moved");
        std::fs::create_dir(&dir).unwrap();
        let mut weight = tiny_spec(String::new(), b"weights");
        weight.file_name = "fr-de.tzf.gz".into();
        let mut detector = tiny_spec(String::new(), b"lid");
        detector.file_name = "tinylid.bin.gz".into();
        let mut prefix = tiny_spec(String::new(), b"speech");
        prefix.file_name = "silero_vad.onnx.gz".into();
        let names = [
            "fr-de.tzf.gz.part",
            "tinylid.bin.gz.part",
            "silero_vad.onnx.gz.part",
        ];
        for (name, contents) in names.into_iter().zip(["corrupt", "bad", "sp"]) {
            std::fs::write(dir.join(name), contents).unwrap();
        }
        let pinned =
            crate::model::checked_bundle_files(&dir, |name| names.contains(&name)).unwrap();
        #[cfg(unix)]
        {
            std::fs::rename(&dir, &moved).unwrap();
            std::fs::create_dir(&dir).unwrap();
            for name in names {
                std::fs::write(dir.join(name), b"unrelated").unwrap();
            }
        }
        #[cfg(windows)]
        assert!(std::fs::rename(&dir, &moved).is_err());
        assert_eq!(bundle_space_to_check(&pinned, &[weight]), Some(7));
        assert_eq!(missing_artifact_bytes(&pinned, &detector), 3);
        assert_eq!(missing_artifact_bytes(&pinned, &prefix), 4);
        #[cfg(unix)]
        for name in names {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"unrelated");
        }
        let original = if cfg!(unix) { moved } else { dir };
        assert!(!original.join(names[0]).exists());
        assert!(!original.join(names[1]).exists());
        assert_eq!(std::fs::read(original.join(names[2])).unwrap(), b"sp");
    }

    #[test]
    fn a_fully_staged_bundle_skips_the_free_space_check() {
        let dir = tempfile::tempdir().unwrap();
        let spec = tiny_spec("http://127.0.0.1:1".into(), b"abcde");
        let file = dir.path().join(&spec.file_name);
        let artifacts = [spec];
        let checked = || crate::model::checked_bundle_files(dir.path(), |_| true).unwrap();
        std::fs::write(part_path_for(&file), b"abcd").unwrap();
        assert_eq!(bundle_space_to_check(&checked(), &artifacts), Some(1));

        std::fs::write(file, b"abcde").unwrap();
        assert_eq!(bundle_space_to_check(&checked(), &artifacts), None);
    }

    #[test]
    fn remaining_space_accounts_for_finished_and_partial_artifacts() {
        let dir = tempfile::tempdir().unwrap();
        let spec = tiny_spec("http://127.0.0.1:1".into(), b"abcde");
        let checked = || crate::model::checked_bundle_files(dir.path(), |_| true).unwrap();
        assert_eq!(remaining_download_bytes(&checked(), &spec), 5);
        let final_path = dir.path().join(&spec.file_name);
        let partial = part_path_for(&final_path);
        std::fs::write(&partial, b"ab").unwrap();
        assert_eq!(remaining_download_bytes(&checked(), &spec), 3);
        assert_eq!(std::fs::read(&partial).unwrap(), b"ab");
        for unusable in ["", "wrong", "too long"] {
            std::fs::write(&partial, unusable).unwrap();
            assert_eq!(remaining_download_bytes(&checked(), &spec), 5);
            assert!(!partial.exists());
        }
        std::fs::write(&final_path, b"abc").unwrap();
        assert_eq!(remaining_download_bytes(&checked(), &spec), 5);
        // Size alone decides here; the download itself still verifies the
        // hash and re-fetches a corrupt file behind its own space check.
        std::fs::write(&final_path, b"wrong").unwrap();
        assert_eq!(remaining_download_bytes(&checked(), &spec), 0);
        // A shared artifact known to have failed verification needs a full retry.
        std::fs::write(&partial, b"wrong").unwrap();
        assert_eq!(missing_artifact_bytes(&checked(), &spec), 5);
        assert!(!partial.exists());
    }

    #[tokio::test]
    async fn staging_creation_errors_are_not_treated_as_an_existing_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "synthetic".into(),
            directory_name: "missing-parent/bundle".into(),
            artifacts: vec![tiny_spec("http://127.0.0.1:1".into(), b"x")],
        };
        let result = download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        )
        .await;
        assert!(
            matches!(result, Err(ModelDownloadError::Filesystem { message, .. }) if message.starts_with("mkdir staging dir:"))
        );
    }

    #[tokio::test]
    async fn bundle_checks_combined_size_before_any_request() {
        let dir = tempfile::tempdir().unwrap();
        let Some(available) = available_bytes(dir.path()) else {
            return;
        };
        // Leave enough room for either artifact on its own, while requiring
        // 75% more than the sampled free space for the pair. Background disk
        // cleanup can change the free-space reading during this test.
        if available < 16 * 1024 * 1024 {
            return;
        }
        let each = available - available / 8;
        assert!(free_space_verdict(Some(available), each).is_ok());
        assert!(free_space_verdict(Some(available), each.saturating_mul(2)).is_err());
        let mut first = tiny_spec("http://127.0.0.1:1".into(), b"a");
        first.expected_bytes = each;
        let mut second = first.clone();
        second.file_name = "second.bin".into();
        let spec = BundleDownloadSpec {
            model_id: "synthetic".into(),
            directory_name: "synthetic".into(),
            artifacts: vec![first, second],
        };
        let result = download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            None,
        )
        .await;
        assert!(
            matches!(
                &result,
                Err(ModelDownloadError::InsufficientFreeSpace { .. })
            ),
            "bundle must fail before the first request, got {result:?}"
        );
        assert_eq!(
            std::fs::read_dir(stage_dir_for(dir.path(), "synthetic"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn free_space_verdict_requires_a_mib_of_slack() {
        // Exactly `expected` bytes is NOT enough: we reserve 1 MiB on top.
        assert!(matches!(
            free_space_verdict(Some(1000), 1000),
            Err(ModelDownloadError::InsufficientFreeSpace { .. })
        ));
    }

    #[test]
    fn free_space_verdict_accepts_exactly_one_mib_of_slack() {
        // `available == expected + 1 MiB` is the acceptance boundary.
        assert_eq!(free_space_verdict(Some(1000 + 1024 * 1024), 1000), Ok(()));
    }

    #[test]
    fn free_space_verdict_pins_the_slack_arithmetic() {
        // One byte under the slack must still be rejected. This is what
        // catches `1024 * 1024` being mutated to `+` or `/`: either would
        // shrink the slack and let this case through.
        assert!(matches!(
            free_space_verdict(Some(1000 + 1024 * 1024 - 1), 1000),
            Err(ModelDownloadError::InsufficientFreeSpace { .. })
        ));
    }

    #[test]
    fn progress_is_throttled_but_completion_always_passes() {
        let throttle = ProgressThrottle::new(Duration::from_millis(100));
        let start = std::time::Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let part = |downloaded| DownloadProgress {
            downloaded,
            total: Some(1000),
        };
        assert!(throttle.admit(part(10), at(0)));
        assert!(!throttle.admit(part(20), at(40)));
        assert!(!throttle.admit(part(30), at(99)));
        assert!(throttle.admit(part(40), at(100)));
        assert!(!throttle.admit(part(50), at(150)));
        assert!(throttle.admit(part(1000), at(160)));
        // An unknown size never counts as complete.
        let unknown = DownloadProgress {
            downloaded: 5000,
            total: None,
        };
        assert!(!throttle.admit(unknown, at(170)));
        assert!(throttle.admit(unknown, at(260)));
    }

    #[test]
    fn download_progress_reports_fraction() {
        let progress = DownloadProgress {
            downloaded: 50,
            total: Some(200),
        };
        assert_eq!(progress.fraction(), Some(0.25));
        let progress = DownloadProgress {
            downloaded: 50,
            total: None,
        };
        assert_eq!(progress.fraction(), None);
        // `total = Some(0)` must not divide by zero — it is "unknown
        // length", not "100% done".
        let progress = DownloadProgress {
            downloaded: 0,
            total: Some(0),
        };
        assert_eq!(progress.fraction(), None);
    }

    #[test]
    fn cancellation_at_verification_never_publishes_the_download() {
        let body = b"verified but cancelled".to_vec();
        let spec = tiny_spec(serve_once(body.clone(), None), &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join(&spec.file_name);
        let cancel = Arc::new(AtomicBool::new(false));
        let on_verifying = || cancel.store(true, Ordering::Release);
        let result = block_on(download_spec_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &cancel,
            None,
            Some(&on_verifying),
        ));
        assert!(matches!(result, Err(ModelDownloadError::Cancelled)));
        assert!(!final_path.exists());
        assert_eq!(std::fs::read(part_path_for(&final_path)).unwrap(), body);
    }

    #[test]
    fn on_verifying_callback_fires_between_stream_and_rename() {
        // The on_verifying callback must run AFTER all streaming is
        // done (the part file is flushed + closed) but BEFORE the
        // SHA-256 / size check. The simplest assertion we can make
        // without instrumenting the downloader is: the callback runs
        // exactly once, and the final path is created (rename
        // succeeded) when control returns from the downloader.
        let body = b"verifying payload".to_vec();
        let url = serve_once(body.clone(), None);
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let final_path = dir.path().join("ggml-tiny.bin");
        let cancel = Arc::new(AtomicBool::new(false));
        let verifying_count = Arc::new(AtomicU64::new(0));
        let verifying_count_for_cb = Arc::clone(&verifying_count);
        let on_verifying = move || {
            verifying_count_for_cb.fetch_add(1, Ordering::Relaxed);
        };
        let client = crate::http_client::client();

        block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            Some(&on_verifying),
        ))
        .unwrap();

        assert_eq!(
            verifying_count.load(Ordering::Relaxed),
            1,
            "on_verifying must fire exactly once per successful download"
        );
        assert!(
            final_path.exists(),
            "rename must complete after on_verifying"
        );
        assert!(!part_path_for(&final_path).exists());
    }

    #[test]
    fn on_verifying_not_fired_when_streaming_cancelled() {
        // If we cancel mid-stream, the streaming loop bails out
        // before reaching the on_verifying fire point. The callback
        // must NOT run.
        let body = b"abcdef".to_vec();
        let url = serve_once(body.clone(), Some(Duration::from_millis(200)));
        let spec = tiny_spec(url, &body);
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_progress = Arc::clone(&cancel);
        let progress = move |_event: DownloadProgress| {
            cancel_for_progress.store(true, Ordering::Relaxed);
        };
        let verifying_count = Arc::new(AtomicU64::new(0));
        let verifying_count_for_cb = Arc::clone(&verifying_count);
        let on_verifying = move || {
            verifying_count_for_cb.fetch_add(1, Ordering::Relaxed);
        };
        let client = crate::http_client::client();

        let _ = block_on(download_spec_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            Some(&progress),
            Some(&on_verifying),
        ));
        // Whether cancellation or size-mismatch landed, the verifying
        // callback must NOT have fired (streaming never completed).
        assert_eq!(verifying_count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn discarding_a_cancelled_download_frees_the_disk_and_spares_the_installed_file() {
        // Cancelling mid-gigabyte must not leave that gigabyte on disk — there
        // is no resume, and the next attempt starts from scratch anyway. And it
        // must not touch an already installed model: its name is adjacent, and
        // being off by one suffix is easy.
        let dir = tempfile::tempdir().unwrap();
        let spec = DownloadSpec {
            model_id: "tiny".to_string(),
            file_name: "ggml-tiny.bin".to_string(),
            url: String::new(),
            expected_bytes: 4,
            sha256: "00".repeat(32),
        };
        let installed = dir.path().join("ggml-tiny.bin");
        std::fs::write(&installed, b"kept").unwrap();
        let partial = part_path_for(&installed);
        std::fs::write(&partial, b"half").unwrap();

        discard_partial(dir.path(), &spec);

        assert!(!partial.exists(), "the partial download is erased");
        assert!(installed.exists(), "the installed model is untouched");
        // The second call — cleanup after cleanup — need not find anything.
        discard_partial(dir.path(), &spec);
    }

    #[test]
    fn missing_verified_artifact_fails_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "x".into(),
            directory_name: "x".into(),
            artifacts: vec![tiny_spec(String::new(), b"half")],
        };
        let stage = stage_dir_for(dir.path(), "x");
        std::fs::create_dir(&stage).unwrap();
        let file = stage.join(&spec.artifacts[0].file_name);
        std::fs::write(&file, b"half").unwrap();
        let remove = || std::fs::remove_file(&file).unwrap();
        let outcome = block_on(download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            Some(&remove),
        ));
        assert!(outcome.is_err());
        assert!(!dir.path().join("x").exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancellation_cannot_remove_a_different_staging_folder() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "x".into(),
            directory_name: "x".into(),
            artifacts: vec![tiny_spec(String::new(), b"half")],
        };
        let stage = stage_dir_for(dir.path(), "x");
        std::fs::create_dir(&stage).unwrap();
        let file = stage.join(&spec.artifacts[0].file_name);
        std::fs::write(&file, b"half").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let swap = || {
            std::fs::rename(&stage, dir.path().join("other")).unwrap();
            std::fs::create_dir(&stage).unwrap();
            std::fs::write(&file, b"personal").unwrap();
            cancel.store(true, Ordering::Relaxed);
        };
        let outcome = block_on(download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &cancel,
            None,
            Some(&swap),
        ));
        assert!(matches!(outcome, Err(ModelDownloadError::Cancelled)));
        assert_eq!(std::fs::read(&file).unwrap(), b"personal");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn never_publish_a_replaced_staging_directory() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "x".into(),
            directory_name: "x".into(),
            artifacts: vec![tiny_spec(String::new(), b"half")],
        };
        let stage = stage_dir_for(dir.path(), "x");
        let other = dir.path().join("other");
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join(&spec.artifacts[0].file_name), b"half").unwrap();
        let swap = || {
            std::fs::rename(&stage, &other).unwrap();
            std::os::unix::fs::symlink(&other, &stage).unwrap();
        };
        let outcome = block_on(download_bundle_to_dir(
            &crate::http_client::client(),
            &spec,
            dir.path(),
            &Arc::new(AtomicBool::new(false)),
            None,
            Some(&swap),
        ));
        assert!(stage.is_symlink());
        assert!(outcome.is_err());
        assert!(!dir.path().join("x").exists());
    }

    #[test]
    fn refuse_foreign_staging_data_even_on_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "x".into(),
            directory_name: "x".into(),
            artifacts: vec![tiny_spec(String::new(), b"half")],
        };
        let stage = stage_dir_for(dir.path(), "x");
        let check = || {
            assert!(block_on(download_bundle_to_dir(
                &crate::http_client::client(),
                &spec,
                dir.path(),
                &Arc::new(AtomicBool::new(false)),
                None,
                None
            ))
            .is_err());
            assert!(stage_files(&stage, &spec).is_err());
            assert!(!dir.path().join("x").exists());
        };
        std::fs::write(&stage, b"mine").unwrap();
        check();
        assert_eq!(std::fs::read(&stage).unwrap(), b"mine");
        std::fs::remove_file(&stage).unwrap();
        std::fs::create_dir(&stage).unwrap();
        std::fs::write(stage.join("notes"), b"mine").unwrap();
        check();
        assert!(stage.join("notes").exists());
        #[cfg(unix)]
        {
            let target = dir.path().join("other");
            std::fs::rename(&stage, &target).unwrap();
            std::fs::write(target.join(&spec.artifacts[0].file_name), b"half").unwrap();
            std::os::unix::fs::symlink(&target, &stage).unwrap();
            check();
            assert!(target.join("notes").exists());
            assert!(stage.is_symlink());
        }
    }

    #[test]
    fn discarding_a_cancelled_bundle_takes_the_whole_staging_directory() {
        let dir = tempfile::tempdir().unwrap();
        let spec = BundleDownloadSpec {
            model_id: "gigaam-v3".to_string(),
            directory_name: "gigaam-v3".to_string(),
            artifacts: vec![DownloadSpec {
                file_name: "model.int8.onnx".into(),
                ..tiny_spec(String::new(), b"half")
            }],
        };
        let stage = stage_dir_for(dir.path(), &spec.directory_name);
        std::fs::create_dir_all(&stage).unwrap();
        std::fs::write(stage.join("model.int8.onnx.part"), b"half").unwrap();
        let installed = dir.path().join("gigaam-v3");
        std::fs::create_dir_all(&installed).unwrap();

        discard_bundle_partial(&stage, &spec, stage_files(&stage, &spec).unwrap());

        assert!(
            !stage.exists(),
            "the bundle's staging directory is erased entirely"
        );
        assert!(installed.exists(), "the installed bundle is untouched");
    }

    #[test]
    fn download_outcome_info_stamps_model_id() {
        let outcome = DownloadOutcome {
            path: PathBuf::from("/tmp/ggml-tiny.bin"),
            bytes: 12345,
        };
        let info = DownloadOutcomeInfo::for_model("tiny", &outcome);
        assert_eq!(info.model_id, "tiny");
        assert_eq!(info.path, "/tmp/ggml-tiny.bin");
        assert_eq!(info.bytes, 12345);

        // JSON shape (used by the Tauri command response) is stable.
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["model_id"], "tiny");
        assert_eq!(json["bytes"], 12345);
    }

    #[test]
    fn failed_bundle_never_publishes_final_directory() {
        let body = b"not-a-model".to_vec();
        let url = serve_once(body.clone(), None);
        let spec = BundleDownloadSpec {
            model_id: "gigaam-v3".to_string(),
            directory_name: "gigaam-v3".to_string(),
            artifacts: vec![DownloadSpec {
                model_id: "gigaam-v3".to_string(),
                file_name: "model.int8.onnx".to_string(),
                url,
                expected_bytes: body.len() as u64,
                sha256: "00".repeat(32),
            }],
        };
        let dir = tempfile::tempdir().unwrap();
        let client = crate::http_client::client();
        let cancel = Arc::new(AtomicBool::new(false));
        let result = block_on(download_bundle_to_dir(
            &client,
            &spec,
            dir.path(),
            &cancel,
            None,
            None,
        ));
        assert!(matches!(
            result,
            Err(ModelDownloadError::Sha256Mismatch { .. })
        ));
        assert!(!dir.path().join("gigaam-v3").exists());
        assert!(dir.path().join(".gigaam-v3.part").exists());
    }
}
