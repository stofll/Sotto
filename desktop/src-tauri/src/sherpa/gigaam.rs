use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;

#[cfg(windows)]
use libloading::os::windows::{
    Library, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
#[cfg(unix)]
use libloading::Library;

use super::{check_threads, path_string, LANG_AUTO};
use crate::model::{ArtifactRole, BundleFiles};

type Create = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    i32,
    *mut c_char,
    usize,
) -> *mut c_void;
type Decode = unsafe extern "C" fn(
    *mut c_void,
    *const f32,
    i32,
    *const c_char,
    *mut c_char,
    usize,
) -> *const c_char;
type Destroy = unsafe extern "C" fn(*mut c_void);

type ExportOrt = unsafe extern "C" fn(*const c_char, *const c_char, i32) -> i32;
fn native_path(path: &Path) -> Result<CString, String> {
    CString::new(path.to_str().ok_or("Invalid model path")?)
        .map_err(|_| "Invalid model path".into())
}

fn export_symbol(source_sha: &str) -> &'static [u8] {
    // Each matrix layout applies only to one verified artifact revision.
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        match source_sha {
            "0f61ec8ca69517cb68e24531c5000053b80ab84cf7071cc294571edfae493462" => {
                return b"SottoExportGigaamV4Ort\0";
            }
            "0c460231ed0d57e2f6251601d5459dd05cf55ab6a50b55ae2de9333f5bf58d3d" => {
                return b"SottoExportGigaamMultilingualOrt\0";
            }
            "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247" => {
                return b"SottoExportParakeetTdtOrt\0";
            }
            "181382735a719c75076d13658dc4418de4b566aef39935ca0f8f55da16928f4e" => {
                return b"SottoExportParakeetUltraOrt\0";
            }
            _ => {}
        }
    }
    b"SottoExportOrt\0"
}

pub(crate) fn export_ort(
    input: &Path,
    output: &Path,
    threads: i32,
    source_sha: &str,
) -> Result<(), String> {
    let library = load_library()?;
    let input = native_path(input)?;
    let output = native_path(output)?;
    // Both paths outlive the synchronous ORT export.
    let export = unsafe { library.get::<ExportOrt>(export_symbol(source_sha)) }
        .map_err(|e| e.to_string())?;
    if unsafe { export(input.as_ptr(), output.as_ptr(), threads) } != 1 {
        return Err("ORT export failed".into());
    }
    Ok(())
}

pub(super) struct Recognizer {
    handle: NonNull<c_void>,
    decode: Decode,
    destroy: Destroy,
    _library: Library,
}

impl Recognizer {
    pub(super) fn open(files: &BundleFiles, threads: i32) -> Result<Self, String> {
        check_threads(threads)?;
        let library = load_library()?;
        let load_error = |error| format!("SHERPA_GIGAAM_RUNTIME_API: {error}");
        // The three signatures match the exports in native/gigaam/bridge.cc.
        let create = unsafe {
            *library
                .get::<Create>(b"SottoGigaamCreate\0")
                .map_err(load_error)?
        };
        let decode = unsafe {
            *library
                .get::<Decode>(b"SottoGigaamDecode\0")
                .map_err(load_error)?
        };
        let destroy = unsafe {
            *library
                .get::<Destroy>(b"SottoGigaamDestroy\0")
                .map_err(load_error)?
        };
        let model_path = |role| {
            CString::new(path_string(files.path(role)?)?)
                .map_err(|error| format!("SHERPA_INVALID_PATH: {error}"))
        };
        let encoder = model_path(ArtifactRole::Encoder)?;
        let advance = model_path(ArtifactRole::Decoder)?;
        let tokenizer = model_path(ArtifactRole::Tokens)?;
        let mut error = [0; 1024];
        // The paths live through the call. The bridge keeps its own native state.
        let handle = unsafe {
            create(
                encoder.as_ptr(),
                advance.as_ptr(),
                tokenizer.as_ptr(),
                threads,
                error.as_mut_ptr(),
                error.len(),
            )
        };
        let handle = NonNull::new(handle).ok_or_else(|| native_error("CREATE", &error))?;
        Ok(Self {
            handle,
            decode,
            destroy,
            _library: library,
        })
    }

    pub(super) fn transcribe(
        &mut self,
        sample_rate: u32,
        samples: &[f32],
        language: Option<&str>,
    ) -> Result<String, String> {
        if sample_rate != 16_000 {
            return Err(format!("SHERPA_INVALID_SAMPLE_RATE: {sample_rate}"));
        }
        let language = CString::new(language.unwrap_or(LANG_AUTO))
            .map_err(|error| format!("SHERPA_GIGAAM_LANGUAGE: {error}"))?;
        let mut error = [0; 1024];
        // The caller validates the slice length. The result is owned by the
        // recognizer until its next decode, so copy it before returning.
        let text = unsafe {
            (self.decode)(
                self.handle.as_ptr(),
                samples.as_ptr(),
                samples.len() as i32,
                language.as_ptr(),
                error.as_mut_ptr(),
                error.len(),
            )
        };
        if text.is_null() {
            return Err(native_error("DECODE", &error));
        }
        Ok(unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned())
    }
}

fn load_library() -> Result<Library, String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let path = runtime_path(&executable).ok_or("No executable directory")?;
    load_from(&path).map_err(|error| format!("SHERPA_GIGAAM_RUNTIME: {error}"))
}

/// The library path used by the loader and the benchmark fingerprint.
#[cfg(windows)]
pub fn runtime_path(executable: &Path) -> Option<PathBuf> {
    Some(executable.parent()?.join("sotto-gigaam-runtime.dll"))
}

/// The library path used by the loader and the benchmark fingerprint.
#[cfg(target_os = "macos")]
pub fn runtime_path(executable: &Path) -> Option<PathBuf> {
    let directory = executable.parent()?;
    let filename = "libsotto-gigaam-runtime.dylib";
    if directory.ends_with("Contents/MacOS") {
        Some(directory.parent()?.join("Frameworks").join(filename))
    } else {
        Some(directory.join(filename))
    }
}

#[cfg(target_os = "linux")]
pub fn runtime_path(executable: &Path) -> Option<PathBuf> {
    let directory = executable.parent()?;
    // Both the Debian installation and the AppImage mount have a usr/bin.
    // Cargo stages the adapter beside development, example and test binaries.
    let filename = "libsotto-gigaam-runtime.so";
    if directory.ends_with("usr/bin") {
        Some(directory.parent()?.join("lib/sotto").join(filename))
    } else {
        Some(directory.join(filename))
    }
}

// Share the DLL beside Sotto and keep the working directory out of the search.
#[cfg(windows)]
const RUNTIME_SEARCH_FLAGS: u32 =
    LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;

#[cfg(windows)]
fn load_from(path: &Path) -> Result<Library, libloading::Error> {
    unsafe { Library::load_with_flags(path, RUNTIME_SEARCH_FLAGS) }
}

#[cfg(unix)]
fn load_from(path: &Path) -> Result<Library, libloading::Error> {
    unsafe { Library::new(path) }
}

impl Drop for Recognizer {
    fn drop(&mut self) {
        // The DLL is still loaded while Drop runs.
        unsafe { (self.destroy)(self.handle.as_ptr()) };
    }
}

fn native_error(operation: &str, error: &[c_char]) -> String {
    // The buffer starts zeroed and the bridge writes with snprintf.
    let message = unsafe { CStr::from_ptr(error.as_ptr()) }.to_string_lossy();
    format!("SHERPA_GIGAAM_{operation}: {message}")
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn packaged_adapter_stays_under_the_executable_prefix() {
    for root in ["/", "/tmp/.mount_Sotto"] {
        let prefix = Path::new(root).join("usr");
        assert_eq!(
            runtime_path(&prefix.join("bin/Sotto")).unwrap(),
            prefix.join("lib/sotto/libsotto-gigaam-runtime.so")
        );
    }
}

#[cfg(test)]
#[test]
fn selective_export_only_targets_supported_quantized_graphs() {
    let v4: &[u8] = b"SottoExportGigaamV4Ort\0";
    let multilingual: &[u8] = b"SottoExportGigaamMultilingualOrt\0";
    let tdt: &[u8] = b"SottoExportParakeetTdtOrt\0";
    let ultra: &[u8] = b"SottoExportParakeetUltraOrt\0";
    let ordinary: &[u8] = b"SottoExportOrt\0";
    let runtime = load_library().unwrap();
    for (model, selected, symbol) in [
        ("gigaam-v4", ArtifactRole::Model, v4),
        (
            "gigaam-multilingual-v2",
            ArtifactRole::Encoder,
            multilingual,
        ),
        ("gigaam-v3", ArtifactRole::Model, ordinary),
        ("parakeet-tdt-v2-en", ArtifactRole::Encoder, ordinary),
        ("parakeet-tdt-v3", ArtifactRole::Encoder, tdt),
        ("parakeet-ultra", ArtifactRole::Encoder, ultra),
    ] {
        let files = crate::model::bundle_manifest_entry(model)
            .unwrap()
            .artifacts;
        assert!(files.iter().any(|file| file.role == selected));
        for file in files {
            let expected = if cfg!(all(target_os = "macos", target_arch = "aarch64"))
                && file.role == selected
            {
                symbol
            } else {
                ordinary
            };
            assert_eq!(
                export_symbol(file.sha256),
                expected,
                "{model} {:?}",
                file.role
            );
            unsafe { runtime.get::<ExportOrt>(expected) }.unwrap();
        }
    }
    assert_eq!(export_symbol("unknown"), ordinary);
}

#[cfg(test)]
#[test]
fn built_runtime_exports_the_recognizer_api() {
    let library = load_library().unwrap();
    unsafe {
        library.get::<ExportOrt>(b"SottoExportOrt\0").unwrap();
        library.get::<Create>(b"SottoGigaamCreate\0").unwrap();
        library.get::<Decode>(b"SottoGigaamDecode\0").unwrap();
        library.get::<Destroy>(b"SottoGigaamDestroy\0").unwrap();
    }
}

#[cfg(all(test, windows))]
#[test]
fn runtime_lookup_is_limited_to_the_application_and_system32() {
    for directory in [
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    ] {
        assert_eq!(RUNTIME_SEARCH_FLAGS & directory, directory);
    }
    assert_eq!(RUNTIME_SEARCH_FLAGS.count_ones(), 2);
}

#[cfg(all(test, windows))]
#[test]
fn cargo_profile_contains_the_portable_runtime_notices() {
    let profile = Path::new(env!("OUT_DIR")).ancestors().nth(3).unwrap();
    let license = profile.join("GIGAAM-RUNTIME-LICENSE.txt");
    let contents = std::fs::read_to_string(&license)
        .unwrap_or_else(|error| panic!("Missing portable runtime license at {license:?}: {error}"));
    assert!(contents.contains("Apache License"));
    assert!(contents.contains("Mark Borgerding"));
    assert!(contents.contains("Microsoft Corporation"));
}
