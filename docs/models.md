# Local models

Sotto recognizes speech locally using three engines:

- **Whisper** (`whisper.cpp`): catalog GGML `.bin` files plus compatible user-supplied `.bin` files in the models directory. Supports optional GPU acceleration (Vulkan on Windows, Metal on macOS). With automatic language detection, supported builds reuse the first encoded window for decoding; if a Vulkan graph fails mid-request, Sotto retries once on CPU (switching runtime status to CPU until reload without changing your saved preference).
- **sherpa-onnx**: a closed catalog of verified bundles on Windows x64, macOS arm64, and Linux x86_64 (glibc), running on ONNX Runtime CPU. Arbitrary ONNX files are ignored because incompatible graphs can crash inside C++ FFI.
- **[TinyASR](https://github.com/dkaraush/tinyasr)** (CPU) offers [38 INT4 language packs](https://huggingface.co/TelegramMessenger/TinyASR) in one catalog card. Search by language in the pack selector, then download or select a pack. Auto chooses a language within the active pack for each recording. At the start of dictation, Sotto enables live recognition only if the active overlay shows a draft, word count or speaking rate. When you stop, Sotto always transcribes the full recording, even if the draft missed audio. File transcription uses only the offline decoder. The library and models are GPL-3.0-or-later.

Wait for the current TinyASR dictation to finish before switching models. Select a TinyASR pack to choose its dialect or script in Speech Language. If Auto picks the wrong language for short commands, select the language explicitly. The catalog filter and cloud transcription use the base language (for example, `ar` for `ar-EG`). Switching to cloud transcription preserves the saved local variant.

## Sherpa families

The engine is chosen from each bundle's manifest in `desktop/src-tauri/src/model.rs`, not from filenames.

| Family | Model | Engine | Languages | Size |
| --- | --- | --- | --- | --- |
| GigaAM | GigaAM v3 | NeMo CTC (punctuated) | ru | 214 MB |
| GigaAM | GigaAM v4 | NeMo CTC (punctuated) | ru, en | 231 MB |
| GigaAM | GigaAM Multilingual v2 | RNN-T | 21 languages (incl. ru/en) | 773 MB |
| GigaAM | GigaAM Multilingual / Large | NeMo CTC (lowercase) | ru, en, kk, ky, uz | 214 / 564 MB |
| Omnilingual | Omnilingual 300M | Omnilingual CTC | 1600+ languages | 348 MB |
| Nemotron | Nemotron 3.5 | streaming transducer | multilingual list | 651 MB |
| Canary | Canary 180M Flash | Canary | en | 198 MB |
| Moonshine | Moonshine base | Moonshine | en | 274 MB |
| SenseVoice | SenseVoice small | SenseVoice | zh, en, ja, ko, yue | 229 MB |
| Zipformer | Zipformer / Zipformer small | transducer / streaming | ru | 70 / 27 MB |
| Parakeet | Parakeet unified | streaming transducer | en | 632 MB |
| Parakeet | Parakeet TDT v2 / v3 / Ultra | transducer | en / 25 languages / 25 languages | 631 / 639 / 600 MB |
| Qwen3 | Qwen3 ASR 0.6B | Qwen3 ASR | 30 languages (incl. ru/en; no uk) | 941 MB |

Key behavior and limits:

- **Closed language lists:** unsupported model/language pairs are rejected before FFI rather than producing garbage (`None` in the manifest means unrestricted).
- **Streaming live preview:** Among Sherpa models, only `SherpaStreamingTransducer` models (`Zipformer small`, `Parakeet unified`, `Nemotron 3.5`) display live draft text in the overlay. Sotto appends 0.6 s of silence padding at the same sample rate before closing a stream so look-ahead decoders do not drop the final word. If live preview drops audio, Sotto runs a full final pass on stop.
- **Long recordings & file transcription:** offline Sherpa models split long audio at pause or low-energy boundaries without sample overlap (25 s max, or 120 s for Parakeet TDT v3 and Ultra; GigaAM CTC models can also decode completed 25 s fragments in the background during dictation and recheck Russian punctuation seams). Every catalog model supports file transcription.
- **Vocabulary hints:** Whisper and Qwen3 receive enabled dictionary terms as recognition hints (Qwen3 takes the leading whole terms fitting 1,024 UTF-8 bytes). Other Sherpa models use dictionaries only for post-recognition local correction.
- **Silence filter:** during microphone dictation with CTC models, completely silent 16-bit recordings with no VAD speech skip isolated punctuation or `о`/`у`/`м`/`t` artifacts.
- **Model notes:** Parakeet unified uses the 1120 ms buffered export (existing 560 ms installs must be re-downloaded). Parakeet Ultra is a separate CC-BY-4.0 export, not interchangeable with TDT v3. Qwen3 int8 is optional and can omit repeated phrases or make word errors on Russian speech.

## Verification and faster loading cache

Every downloaded catalog file is verified against pinned SHA-256 hashes in `model.rs`, assembled in a staging directory, and published atomically. Stalled downloads time out after 30 s without headers or 60 s without data and resume on retry; explicit cancellation cleans staging files.

On Windows x64 and macOS arm64, Sotto automatically prepares a compact ONNX cache (+0.65–2.04 MiB, referencing original weights) for GigaAM v3, GigaAM v4, GigaAM Multilingual v2, Parakeet TDT v3, and Parakeet Ultra after download or in the background at startup. Sotto verifies the original weights, compact graph digest, and a synthetic probe transcript before switching; incompatible or damaged caches fall back to original weights and stop retrying for that device profile.

For all 17 Sherpa bundles on Windows x64, macOS arm64, and Linux x86_64, **Models → … → Prepare cache / Remove cache** lets you manage caches manually (full ORT graphs take roughly the size of one model graph; cancelling or removing disables auto-preparation until re-prepared or re-downloaded). Whisper has no ONNX cache.

## Speed hints, memory, and disk space

- **Speed bars:** model cards display a three-tier comparative CPU throughput bar (`RTF ≤ 0.25`, `≤ 1.0`, `> 1.0`; hatched when unmeasured) from `desktop/src-tauri/src/model_reference.json` for the selected speech language (falling back to `auto`). Multilingual Whisper `auto` is ~1.5–2× slower than an explicit language. These bars do not rate accuracy, GPU speed, or live-preview latency (see [Benchmarks](benchmarks.md)).
- **Disk space check:** cards disable download with "Not enough space" when free filesystem space is below the remaining download size plus 1 MiB.
- **Memory & idle unload:** local and hybrid modes load the selected model on startup and unload it after 5 minutes of inactivity by default (`0` disables idle unload); switching to cloud releases the resident local model once active work finishes. The next dictation restores the model in parallel with capture (Whisper allocates decoding state on first inference).

## Models directory

Default paths: `%LOCALAPPDATA%\sotto\models` on Windows, system cache (`~/Library/Caches/sotto/models` on macOS, `$XDG_CACHE_HOME/sotto/models` on Linux), overridable via `SOTTO_MODELS_DIR`.

- Custom Whisper `.bin` files placed directly here appear as user models (files matching built-in Whisper IDs are omitted; a file sharing a Sherpa bundle name is selectable as `local:<name>`).
- Sherpa and TinyASR bundles live in subfolders named after their catalog ID (`gigaam-v3/`, `tinyasr-en-ru-uk/`, etc.). When a catalog entry is re-pinned, the old folder shows as not downloaded and the next download replaces it.
- The first TinyASR download includes Silero VAD and TinyLID. All packs reuse these files in `tinyasr-shared/`. Removing a pack keeps the shared files for future downloads. Repairs keep verified pack weights and can restore missing or damaged detectors from a verified standalone EN/RU/UK pack.
- The legacy `whisper-desktop/models` cache is no longer auto-migrated; copy `.bin` files manually if needed.

## Native Sherpa libraries

`scripts/fetch-sherpa-runtime.ps1` / `.sh` verifies Sherpa archives against `scripts/sherpa-runtime.lock` (plus `scripts/linux-runtime.sha256` on Linux and `scripts/native-components.json` for macOS `SOTTO_MAC_CPUINFO=1` static ONNX Runtime 1.28.2). For local Cargo setup commands, see [Development](development.md#prepare-native-dependencies-for-direct-cargo-checks).

Windows bundles four Sherpa DLLs plus the GigaAM Multilingual v2 adapter beside `Sotto.exe`; macOS links Sherpa statically and bundles the adapter in `Sotto.app/Contents/Frameworks`; Linux packages ship shared Sherpa + ONNX Runtime libraries under `usr/lib/sotto` (static Linux 1.13.8 archives abort on Ubuntu 22.04).
