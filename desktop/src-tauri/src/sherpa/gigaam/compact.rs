//! Platform-specific graph recipes. Each output digest pins the entire ONNX
//! graph, including every external filename, byte offset and tensor length.
//! Never trust those fields solely on the strength of the local cache index.
use super::{load_library, native_path};
use crate::model::BundleArtifactManifestEntry;
use sha2::{Digest, Sha256};
use std::ffi::c_char;
use std::path::Path;

pub(super) type Export =
    unsafe extern "C" fn(*const u8, usize, usize, *const c_char, *const c_char, i32) -> i32;

#[derive(Clone, Copy)]
pub(crate) struct Compact {
    pub bytes: u64,
    pub digest: &'static str,
    matrices: usize,
}

#[cfg(windows)]
fn qualified_cpu(brand: &str, process_mask: usize, system_mask: usize) -> bool {
    process_mask == system_mask
        && process_mask.count_ones() == 16
        && brand.trim() == "AMD Ryzen 7 5800X 8-Core Processor"
}

// Windows exports keep the original constant inputs. Expanding the Apple
// matrix inputs would also change prepacking and needs separate validation.
#[cfg(windows)]
pub(crate) fn windows_recipe(source: &BundleArtifactManifestEntry) -> Option<Compact> {
    let (bytes, digest) = match source.sha256 {
        // parakeet-tdt-v3
        "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247" => (
            875_318,
            "f77913e30d0e4fb9a1dee07a706b4fa84fe5e3f88e275fa2d714acb3e0617f8b",
        ),
        // parakeet-ultra
        "181382735a719c75076d13658dc4418de4b566aef39935ca0f8f55da16928f4e" => (
            892_349,
            "7e03de8f74ca1aa5c67fa3044413f708b2a5208cc0525d21e4cc1bdd251e8551",
        ),
        // gigaam-v4
        "0f61ec8ca69517cb68e24531c5000053b80ab84cf7071cc294571edfae493462" => (
            2_135_650,
            "e109af35e5318cb4155e5fbad37aa7349e4da3e785b01bc4427698c04b4b4b0b",
        ),
        // gigaam-multilingual-v2
        "0c460231ed0d57e2f6251601d5459dd05cf55ab6a50b55ae2de9333f5bf58d3d" => (
            1_477_736,
            "a5dff4298a8ec8a31cc356510950b67aaf2e56aff32e70948c1e6e52fb6a0c1a",
        ),
        _ => return None,
    };
    Some(Compact {
        matrices: 0,
        bytes,
        digest,
    })
}

#[cfg(windows)]
pub(crate) fn recipe(source: &BundleArtifactManifestEntry) -> Option<Compact> {
    static QUALIFIED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let candidate = windows_recipe(source)?;
    let supported = QUALIFIED.get_or_init(|| {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask};

        // available_parallelism can report all logical CPUs under a restricted affinity mask.
        let (mut process_mask, mut system_mask) = (0, 0);
        // SAFETY: the current process pseudo-handle is valid and both outputs are writable.
        if unsafe {
            GetProcessAffinityMask(GetCurrentProcess(), &mut process_mask, &mut system_mask)
        } == 0
        {
            return false;
        }
        let mut system = sysinfo::System::new();
        system.refresh_cpu_all();
        system.cpus().first().is_some_and(|cpu| {
            qualified_cpu(cpu.brand(), process_mask, system_mask)
                && std::thread::available_parallelism().is_ok_and(|n| n.get() == 16)
        })
    });
    supported.then_some(candidate)
}

#[cfg(not(windows))]
pub(crate) fn recipe(source: &BundleArtifactManifestEntry) -> Option<Compact> {
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return None;
    }
    let (matrices, bytes, digest) = match source.sha256 {
        // GigaAM v3 keeps its original constant inputs.
        "d5fea8df94263c285e54b21e5774b707c707192d3bdbeffd7b1eb07fb6743b35" => (
            0,
            685567,
            "e42fa7d5b59be7d0db01b87ae89625ff2f391aefaa901a92f0c69e81709f9bd3",
        ),
        // GigaAM v4
        "0f61ec8ca69517cb68e24531c5000053b80ab84cf7071cc294571edfae493462" => (
            136,
            2139548,
            "26ba0d94600692accaf3cbdbe5e3c00ef601c9c688f6b07b63d70c6ceabc325b",
        ),
        // GigaAM Multilingual v2
        "0c460231ed0d57e2f6251601d5459dd05cf55ab6a50b55ae2de9333f5bf58d3d" => (
            238,
            1481981,
            "6c0b4a4d2d1b3913d7958db1469686f408d6c87ab78c15599886211a632a24b9",
        ),
        // Parakeet TDT v3
        "acfc2b4456377e15d04f0243af540b7fe7c992f8d898d751cf134c3a55fd2247" => (
            217,
            886139,
            "7ab19638bd4b5f3a23a6c2d7b6344aec4bbe16c823270dce2af712bd8aa28ab5",
        ),
        // Parakeet Ultra
        "181382735a719c75076d13658dc4418de4b566aef39935ca0f8f55da16928f4e" => (
            218,
            903428,
            "457745045c60b290b682f003fca54ebab6d662df8a25e789e4c02544e2daf8bd",
        ),
        _ => return None,
    };
    Some(Compact {
        matrices,
        bytes,
        digest,
    })
}

// Only the varint and length-delimited fields of these pinned ModelProto,
// GraphProto and TensorProto messages are used. Skip tensor bodies in place.
fn integer(input: &mut &[u8]) -> Option<usize> {
    let mut value = 0;
    for shift in (0..63).step_by(7) {
        let byte = input.split_off_first()?;
        value |= usize::from(byte & 127).checked_shl(shift)?;
        if byte & 128 == 0 {
            return Some(value);
        }
    }
    None
}

fn field<'a>(input: &mut &'a [u8]) -> Option<(usize, &'a [u8])> {
    let tag = integer(input)?;
    let len = match tag & 7 {
        0 => {
            let mut rest = *input;
            integer(&mut rest)?;
            input.len() - rest.len()
        }
        2 => integer(input)?,
        _ => return None,
    };
    Some((tag, input.split_off(..len)?))
}

fn varint(mut value: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    while value >= 128 {
        bytes.push(value as u8 | 128);
        value >>= 7;
    }
    bytes.push(value as u8);
    bytes
}

fn message(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut bytes = vec![tag];
    bytes.extend(varint(content.len()));
    bytes.extend_from_slice(content);
    bytes
}

// Give only the quantized matrix multiplications overridable inputs. Keeping
// convolution weights constant preserves the decoder's numerical path.
fn matrix_inputs(mut graph: &[u8], expected: usize) -> Option<Vec<u8>> {
    let mut extra = Vec::new();
    let mut count = 0;
    while !graph.is_empty() {
        let (tag, mut tensor) = field(&mut graph)?;
        // GraphProto.initializer
        if tag != 42 {
            continue;
        }
        let mut dims = Vec::new();
        let mut name = &[][..];
        let mut dtype = 0;
        let mut size = 0;
        while !tensor.is_empty() {
            let (key, mut value) = field(&mut tensor)?;
            match key {
                8 => dims.push(integer(&mut value)?),
                16 => dtype = integer(&mut value)?,
                66 => name = value,
                74 => size = value.len(),
                _ => (),
            }
        }
        if !matches!(dtype, 2 | 3) || dims.len() != 2 {
            continue;
        }
        if name.is_empty() || dims[0].checked_mul(dims[1])? != size {
            return None;
        }
        let mut shape = Vec::new();
        for dim in dims {
            let mut dimension = vec![8];
            dimension.extend(varint(dim));
            shape.extend(message(10, &dimension));
        }
        let mut tensor_type = vec![8, dtype as u8];
        tensor_type.extend(message(18, &shape));
        let mut info = message(10, name);
        info.extend(message(18, &message(10, &tensor_type)));
        extra.extend(message(90, &info)); // GraphProto.input
        count += 1;
    }
    (count == expected).then_some(extra)
}

// Append to the graph, leaving all original raw_data offsets unchanged.
fn expand(bytes: &mut Vec<u8>, matrices: usize) -> Option<usize> {
    if matrices == 0 {
        return Some(bytes.len());
    }
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        let (tag, graph) = field(&mut rest)?;
        // ModelProto.graph
        if tag != 58 {
            continue;
        }
        let end = bytes.len() - rest.len();
        let start = end - graph.len();
        let extra = matrix_inputs(graph, matrices)?;
        let len = varint(graph.len() + extra.len());
        if len.len() != varint(graph.len()).len() {
            return None;
        }
        bytes[start - len.len()..start].copy_from_slice(&len);
        bytes.splice(end..end, extra);
        return Some(end);
    }
    None
}

impl Compact {
    pub fn export(
        self,
        source: &BundleArtifactManifestEntry,
        input: &Path,
        output: &Path,
    ) -> Result<(), String> {
        use std::io::Read;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(source.expected_bytes as usize + 16384)
            .map_err(|_| "CACHE_EXPORT")?;
        std::fs::File::open(input)
            .and_then(|f| f.take(source.expected_bytes + 1).read_to_end(&mut bytes))
            .map_err(|_| "CACHE_IO")?;
        if bytes.len() as u64 != source.expected_bytes
            || format!("{:x}", Sha256::digest(&bytes)) != source.sha256
        {
            return Err("CACHE_ORIGINAL".into());
        }
        let end = expand(&mut bytes, self.matrices).ok_or("CACHE_EXPORT")?;
        let library = load_library()?;
        let name = native_path(Path::new(source.file_name))?;
        let path = native_path(output)?;
        // The compiler borrows the verified model buffer and paths synchronously.
        let export = unsafe { library.get::<Export>(b"SottoExportCompact\0") }
            .map_err(|_| "CACHE_EXPORT")?;
        // The adapter and compiler can share the first ORT environment.
        let threads = super::super::inference_threads("gigaam-multilingual-v2");
        if unsafe {
            export(
                bytes.as_ptr(),
                bytes.len(),
                end,
                name.as_ptr(),
                path.as_ptr(),
                threads,
            )
        } != 1
        {
            return Err("CACHE_EXPORT".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn windows_qualification_excludes_other_processors_and_reduced_thread_counts() {
        let brand = "AMD Ryzen 7 5800X 8-Core Processor";
        assert!(qualified_cpu(brand, 0xffff, 0xffff));
        assert!(!qualified_cpu(brand, 0x55, 0xffff));
        assert!(!qualified_cpu(brand, 0xf, 0xf));
        assert!(!qualified_cpu(brand, 0, 0));
        assert!(!qualified_cpu(
            "AMD Ryzen 7 5800X3D 8-Core Processor",
            0xffff,
            0xffff
        ));
        assert!(!qualified_cpu("", 0xffff, 0xffff));
    }

    #[test]
    fn matrix_inputs_keep_original_weight_offsets_and_reject_incomplete_shapes() {
        // A 2x2 uint8 initializer named W, followed by model metadata.
        let tensor = [8, 2, 8, 2, 16, 2, 66, 1, b'W', 74, 4, 99, 98, 97, 96];
        let mut graph = message(42, &tensor);
        let mut bytes = message(58, &graph);
        let end = bytes.len();
        let original = bytes[2..].to_vec();
        bytes.extend([8, 5]);
        assert_eq!(expand(&mut bytes, 1), Some(end));
        assert_eq!(bytes[2..end], original);
        assert!(bytes.ends_with(&[8, 5]));
        assert!(bytes[end..].starts_with(&[90, 19, 10, 1, b'W']));
        assert!(matrix_inputs(&graph, 2).is_none());
        graph.pop();
        assert!(matrix_inputs(&graph, 1).is_none());
        assert!(expand(&mut vec![58, 255], 1).is_none());
    }
}
