# Local models

## Choose a model

Open **Models**, filter by speech language, download one model and select it. Try the same short recording with two models to compare spelling and speed on your computer. All work offline on [supported desktops](platforms.md).

| Need | Start with |
| --- | --- |
| Russian with punctuation | GigaAM v3, or v4 for Russian and English |
| English only | Whisper base.en or Parakeet TDT v2 |
| Several languages | Whisper turbo or GigaAM Multilingual v2. For dictionary hints, use Whisper or Qwen3 ASR. |
| Small download | TinyASR if your languages share a pack |
| Words while speaking in v0.5.2 | Zipformer small (ru), Parakeet unified (en) or Nemotron 3.5 (28 languages). Choose an overlay with draft text. |

Sizes below match the app's approximate catalog labels. RAM is an estimate for the model alone. Leave headroom for the OS, audio and decoding buffers.

## Local engines

- **Whisper** (`whisper.cpp`): catalog GGML `.bin` files plus compatible user-supplied `.bin` files in the models directory. Supports optional GPU acceleration (Vulkan on Windows, Metal on macOS). With automatic language detection, supported builds reuse the first encoded window for decoding; if a Vulkan graph fails mid-request, Sotto retries once on CPU (switching runtime status to CPU until reload without changing your saved preference).
- **sherpa-onnx**: a closed catalog of verified bundles on Windows x64, macOS arm64, and Linux x86_64 (glibc), running on ONNX Runtime CPU. Arbitrary ONNX files are ignored because incompatible graphs can crash inside C++ FFI.
- **[TinyASR](https://github.com/dkaraush/tinyasr)** (CPU) offers [38 INT4 language packs](https://huggingface.co/TelegramMessenger/TinyASR) in one catalog card. Search by language in the pack selector, then download or select a pack. Auto chooses a language within the active pack for each recording. File transcription uses only the offline decoder. The library and models are GPL-3.0-or-later.

**TinyASR in [v0.5.2](https://github.com/stofll/Sotto/releases/tag/v0.5.2)** returns text after stop. **On main after v0.5.2**, a live pass runs when the overlay uses a draft, word count or speaking rate. Stop always runs a full transcription, even if the draft missed audio.

Wait for the current TinyASR dictation to finish before switching models. Select a TinyASR pack to choose its dialect or script in Speech Language. If Auto picks the wrong language for short commands, select the language explicitly. The catalog filter and cloud transcription use the base language (for example, `ar` for `ar-EG`). Switching to cloud transcription preserves the saved local variant.

## Whisper catalog

Multilingual models support language detection. The `.en` variants accept English only. F16 and Q8_0 describe the shipped weights. Most labels use whole MiB displayed as MB, while large-v3 uses decimal GB.

| Model | Weights | Download | RAM (MiB) |
| --- | --- | --- | --- |
| Whisper tiny | F16 | 75 MB | 410 |
| Whisper base | F16 | 142 MB | 614 |
| Whisper small | F16 | 466 MB | 1434 |
| Whisper medium | Q8_0 | 785 MB | 2355 |
| Whisper large-v3 | F16 | 3.1 GB | 6144 |
| Whisper turbo | Q8_0 | 834 MB | 1741 |
| Whisper tiny.en | Q8_0 | 42 MB | 307 |
| Whisper base.en | Q8_0 | 78 MB | 410 |
| Whisper small.en | Q8_0 | 252 MB | 1024 |
| Whisper medium.en | Q8_0 | 785 MB | 2355 |

## TinyASR packs

Each row is one download. The first includes shared detectors (about 5.8 MB). Later downloads reuse them. Allow about 192 MiB RAM per active pack. Search by language name in the app. Codes below include selectable dialects and scripts.

| Pack | Speech languages | First download |
| --- | --- | --- |
| EN / RU / UK | en, ru, uk | 39 MB |
| AM | am | 43 MB |
| AR | ar, ar-EG, apc, afb, ar-IQ, ar-MA, ar-DZ, ar-TN, ar-LY, ar-SD, ar-YE, ar-MR | 37 MB |
| BE | be | 43 MB |
| BG / SR / HR / BS / SL / MK | bg, sr, sr-Latn, hr, bs, sl, mk | 43 MB |
| BN | bn | 42 MB |
| EL | el | 42 MB |
| EN / ES / IT / PT | en, es, it, pt | 38 MB |
| EN / FA | en, fa | 36 MB |
| EN / KM | en, km | 36 MB |
| FA | fa | 42 MB |
| FR / DE | fr, de | 38 MB |
| GU / BN / PA / SI / OR / AS | gu, bn, pa, si, or, as | 44 MB |
| HE | he | 44 MB |
| HI / MR / UR | hi, hi-Deva, mr, mr-Deva, ur | 38 MB |
| HU / FI / ET | hu, fi, et | 44 MB |
| ID / MS | id, ms | 37 MB |
| JA | ja, ja-Hira, ja-Kana | 45 MB |
| KA / HY | ka, hy | 43 MB |
| KK / KY | kk, ky | 44 MB |
| KO | ko | 44 MB |
| KU | kmr, ckb | 43 MB |
| LT / LV | lt, lv | 43 MB |
| MN | mn | 43 MB |
| MY | my | 42 MB |
| NL / SV / NO / DA / IS / AF | nl, sv, no, nn, da, is, af | 44 MB |
| PL / CS / SK | pl, cs, sk | 38 MB |
| RO / SQ | ro, sq | 43 MB |
| TA / TE / KN / ML | ta, te, kn, ml | 45 MB |
| TG | tg | 43 MB |
| TH / LO | th, lo | 43 MB |
| TK | tk | 43 MB |
| TR / AZ | tr, az | 37 MB |
| TT / BA | tt, ba | 44 MB |
| UZ | uz, uz-Latn, uz-Cyrl, en | 40 MB |
| VI | vi | 43 MB |
| YUE | yue | 46 MB |
| ZH | zh, zh-Hant | 43 MB |

## Sherpa families

The engine is chosen from each bundle's manifest in `desktop/src-tauri/src/model.rs`, not from filenames.

| Family | Model | Engine | Languages | Size | RAM (MiB) |
| --- | --- | --- | --- | --- | --- |
| GigaAM | GigaAM v3 | NeMo CTC (punctuated) | ru | 214 MB | 512 |
| GigaAM | GigaAM v4 | NeMo CTC (punctuated) | ru, en | 231 MB | 768 |
| GigaAM | GigaAM Multilingual v2 | RNN-T | 21 languages (incl. ru/en) | 773 MB | 2048 |
| GigaAM | GigaAM Multilingual / Large | NeMo CTC (lowercase) | ru, en, kk, ky, uz | 214 / 564 MB | 768 / 1536 |
| Omnilingual | Omnilingual 300M | Omnilingual CTC | 1600+ languages | 348 MB | 922 |
| Nemotron | Nemotron 3.5 | streaming transducer | 28 languages (incl. ru/en) | 651 MB | 1434 |
| Canary | Canary 180M Flash | Canary | en | 198 MB | 614 |
| Moonshine | Moonshine base | Moonshine | en | 274 MB | 819 |
| SenseVoice | SenseVoice small | SenseVoice | zh, en, ja, ko, yue | 229 MB | 717 |
| Zipformer | Zipformer / Zipformer small | transducer / streaming | ru | 70 / 27 MB | 410 / 307 |
| Parakeet | Parakeet unified | streaming transducer | en | 632 MB | 1434 |
| Parakeet | Parakeet TDT v2 / v3 / Ultra | transducer | en / 25 languages / 25 languages | 631 / 639 / 600 MB | 1434 / 1434 / 1536 |
| Qwen3 | Qwen3 ASR 0.6B | Qwen3 ASR | 30 languages (incl. ru/en; no uk) | 941 MB | 4096 |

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
