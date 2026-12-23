#!/bin/sh
# ONNX Runtime must be embedded, with only system libraries loaded dynamically.
set -eu
binary=${1:?usage: check-macos-native-libs.sh /path/to/Sotto}
dependencies=$(otool -L "$binary")
printf '%s\n' "$dependencies"
first_dependency=2
# otool prints a dylib's own install name before its dependencies.
case "$binary" in *.dylib) first_dependency=3 ;; esac
if printf '%s\n' "$dependencies" | tail -n +"$first_dependency" | grep -Eiv '^[[:space:]]*(/usr/lib/|/System/Library/)' ; then
  echo 'Unexpected non-system dynamic dependency in the macOS binary' >&2
  exit 1
fi

# The pinned ORT builds differ in this diagnostic even after stripping symbols.
# Check the main executable separately from the independently linked adapter.
if [ "${SOTTO_MAC_CPUINFO:-0}" = 1 ] && [ "${binary##*/}" = Sotto ]; then
  if ! LC_ALL=C grep -aFq 'Failed to initialize PyTorch cpuinfo library' "$binary"; then
    echo 'Missing cpuinfo-enabled ONNX Runtime in Sotto' >&2
    exit 1
  fi
fi
