#!/usr/bin/env bash
# Check the installed Debian tree or the extracted AppImage, without a build cache.
set -euo pipefail

prefix=$(realpath -- "${1:?expected the package usr directory}")
adapter="$prefix/lib/sotto/libsotto-gigaam-runtime.so"
# linuxdeploy flattens shared dependencies into usr/lib in the AppImage.
runtime="$prefix/lib/sotto"
if [[ "$prefix" != /usr && -f "$prefix/lib/libsherpa-onnx-c-api.so" ]]; then
  runtime="$prefix/lib"
fi
test -s "$prefix/share/doc/sotto/GIGAAM-RUNTIME-LICENSE.txt"
for binary in "$prefix/bin/Sotto" "$adapter" "$runtime/libsherpa-onnx-c-api.so" "$runtime/libonnxruntime.so"; do
  dynamic=$(readelf -d "$binary")
  if grep -Ei 'R(UN)?PATH.*(/home/|/target/)' <<< "$dynamic"; then
    echo "Unexpected build path in $binary" >&2
    exit 1
  fi
done

# Check actual loader resolution without the Cargo environment, including
# transitive dependencies. Starting the window alone never loads the adapter.
python3 - "$prefix/bin/Sotto" "$runtime" "$adapter" <<'PY'
import ctypes
from pathlib import Path
import subprocess
import sys

binary, runtime, adapter = map(Path, sys.argv[1:])

def check_dependencies(path, names):
    dependencies = subprocess.check_output(["ldd", path], text=True)
    for name in names:
        resolved = next(
            (line.partition(" => ")[2].rsplit(" (", 1)[0].strip()
             for line in dependencies.splitlines() if line.strip().startswith(name + " => ")),
            None,
        )
        if not resolved or Path(resolved).resolve() != runtime / name:
            sys.exit(f"Unexpected {name} dependency for {path}: {resolved}")


check_dependencies(binary, ["libsherpa-onnx-c-api.so", "libonnxruntime.so"])
check_dependencies(adapter, ["libonnxruntime.so"])
ctypes.CDLL(runtime / "libsherpa-onnx-c-api.so")
library = ctypes.CDLL(adapter)
for symbol in ("SottoGigaamCreate", "SottoGigaamDecode", "SottoGigaamDestroy", "SottoExportOrt"):
    getattr(library, symbol)
PY
