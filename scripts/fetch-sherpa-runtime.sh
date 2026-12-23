#!/bin/sh
# `sherpa-onnx-sys` downloads its native archive over the network and extracts
# it without checking a hash. Fetch it here instead, verify it against
# scripts/sherpa-runtime.lock, and let the caller point SHERPA_ONNX_LIB_DIR at
# the result — the build script then downloads nothing. See AGENTS.md:
# downloaded assets stay verified.
#
# Usage: fetch-sherpa-runtime.sh [target-key] [cache-directory]
set -eu

target=${1:-osx-arm64-static}
script_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
lock_file="$script_dir/sherpa-runtime.lock"

version=$(awk '$1 == "version" { print $2 }' "$lock_file")
archive=$(awk -v key="$target" '$1 == key { print $2 }' "$lock_file")
expected=$(awk -v key="$target" '$1 == key { print $3 }' "$lock_file")
[ -n "$version" ] || { echo "No version in $lock_file" >&2; exit 1; }
[ -n "$archive" ] || { echo "No entry for target '$target' in $lock_file" >&2; exit 1; }

cache_dir=${2:-}
if [ -z "$cache_dir" ]; then
  cache_dir="${CARGO_TARGET_DIR:-$script_dir/../desktop/src-tauri/target}/sherpa-runtime"
fi
mkdir -p "$cache_dir"
cache_dir=$(CDPATH='' cd -- "$cache_dir" && pwd)

archive_path="$cache_dir/$archive"
runtime_name="${archive%.tar.bz2}"

if [ ! -f "$archive_path" ]; then
  url="https://github.com/k2-fsa/sherpa-onnx/releases/download/v$version/$archive"
  echo "Downloading $url" >&2
  # Into a temporary name first: an interrupted download must not be mistaken
  # for a cached archive on the next run.
  curl -fsSL --retry 3 -o "$archive_path.partial" "$url"
  mv "$archive_path.partial" "$archive_path"
fi

actual=$(shasum -a 256 "$archive_path" | cut -d' ' -f1)
if [ "$actual" != "$expected" ]; then
  # Remove it: leaving an archive that failed verification on disk invites a
  # later run to pick it up from the cache branch above.
  rm -f "$archive_path"
  echo "Checksum mismatch for $archive: expected $expected, got $actual" >&2
  exit 1
fi
echo "Verified $archive ($expected)" >&2

# The arm64 Sherpa archive contains the UDOT kernels, but its ORT build
# cannot detect the CPU features. Reuse the version pinned by GigaAM.
ort_zip=
if [ "$target" = osx-arm64-static ] && [ "${SOTTO_MAC_CPUINFO:-0}" = 1 ]; then
  apple_pin() {
    /usr/bin/plutil -extract "onnxruntime.osx-arm64-static.$1" raw -o - "$script_dir/native-components.json"
  }
  ort_version=$(apple_pin version)
  ort_file=$(apple_pin cpuInfo.file)
  ort_sha=$(apple_pin cpuInfo.sha256)
  library_sha=$(apple_pin cpuInfo.librarySha256)
  [ "$ort_file" = "onnxruntime-osx-arm64-static_lib-$ort_version.zip" ] &&
    echo "$ort_version" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' &&
    echo "$ort_sha" | grep -Eq '^[0-9a-f]{64}$' &&
    echo "$library_sha" | grep -Eq '^[0-9a-f]{64}$' ||
    { echo "Invalid Apple Silicon ONNX Runtime pin" >&2; exit 1; }

  # Share the download with the pinned GigaAM build, except for custom caches.
  ort_dir="$cache_dir"
  if [ -z "${2:-}" ]; then
    ort_dir="$cache_dir/../gigaam-runtime/build"
    mkdir -p "$ort_dir"
  fi
  ort_zip="$ort_dir/$ort_file"
  if [ ! -f "$ort_zip" ]; then
    ort_url="https://github.com/csukuangfj/onnxruntime-libs/releases/download/v$ort_version/$ort_file"
    echo "Downloading $ort_url" >&2
    partial=$(mktemp "$ort_zip.XXXXXXXX")
    trap 'rm -f "$partial"' EXIT INT TERM
    curl -fsSL --retry 3 -o "$partial" "$ort_url"
    [ "$(shasum -a 256 "$partial" | cut -d' ' -f1)" = "$ort_sha" ] ||
      { echo "Checksum mismatch for $ort_file" >&2; exit 1; }
    mv "$partial" "$ort_zip"
    trap - EXIT INT TERM
  fi
  if [ -L "$ort_zip" ] || [ "$(shasum -a 256 "$ort_zip" | cut -d' ' -f1)" != "$ort_sha" ]; then
    rm -f "$ort_zip"
    echo "Checksum mismatch for $ort_file" >&2
    exit 1
  fi
  runtime_name="$runtime_name-cpuinfo-$library_sha"
fi
lib_dir="$cache_dir/$runtime_name/lib"

# A directory that exists is not a directory that is complete: an extraction
# killed halfway leaves one behind, and accepting it hands Cargo a runtime with
# libraries missing. Require actual files.
lib_dir_is_populated() {
  if [ -n "$ort_zip" ]; then
    [ -d "$1" ] && [ ! -L "$1" ] && [ -f "$1/libsherpa-onnx-core.a" ] &&
      [ -f "$1/libonnxruntime.a" ] && [ ! -L "$1/libonnxruntime.a" ] &&
      [ "$(shasum -a 256 "$1/libonnxruntime.a" | cut -d' ' -f1)" = "$library_sha" ]
  elif [ "$target" = linux-x64-shared ]; then
    [ -d "$1" ] && [ ! -L "$1" ] && [ ! -L "$1/libonnxruntime.so" ] &&
      [ ! -L "$1/libsherpa-onnx-c-api.so" ] &&
      (cd "$1" && shasum -a 256 -c "$script_dir/linux-runtime.sha256" >/dev/null 2>&1)
  else
    [ -d "$1" ] && [ -n "$(ls -A "$1" 2>/dev/null)" ]
  fi
}

if ! lib_dir_is_populated "$lib_dir"; then
  # Extract into a staging directory and move it into place only once it looks
  # complete, so an interrupted run leaves no half-tree to be cached.
  staging="$cache_dir/.extract-$$"
  rm -rf "$staging"
  mkdir -p "$staging"
  trap 'rm -rf "$staging"' EXIT INT TERM
  tar -xjf "$archive_path" -C "$staging"
  if [ -n "$ort_zip" ]; then
    unzip -p "$ort_zip" "${ort_file%.zip}/lib/libonnxruntime.a" > "$staging/${archive%.tar.bz2}/lib/libonnxruntime.a"
  fi
  lib_dir_is_populated "$staging/${archive%.tar.bz2}/lib" ||
    { echo "No lib directory with files in $archive" >&2; exit 1; }
  # `:?` guards the one rm whose path could collapse to `/`: the others are
  # rooted at "$staging", which carries a name of its own.
  rm -rf "${cache_dir:?}/${runtime_name:?}"
  mv "$staging/${archive%.tar.bz2}" "$cache_dir/$runtime_name"
  rm -rf "$staging"
  trap - EXIT INT TERM
fi
lib_dir_is_populated "$lib_dir" ||
  { echo "No lib directory with files in $archive" >&2; exit 1; }

echo "Native runtime ready in $lib_dir" >&2
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "SHERPA_ONNX_LIB_DIR=$lib_dir" >> "$GITHUB_ENV"
fi
# Progress goes to stderr, the path to stdout, so a caller can capture it:
#   export SHERPA_ONNX_LIB_DIR=$(sh scripts/fetch-sherpa-runtime.sh)
echo "$lib_dir"
