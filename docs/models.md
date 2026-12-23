# Local models

Local recognition runs on two engines, and the difference between them is visible to the user, so the catalog spells it out.

* **Whisper** via `whisper.cpp`: catalog GGML `.bin` files and user-provided `.bin` files placed in the models directory.

  A user-supplied file must be compatible with `whisper.cpp`; the app checks the extension and size but cannot determine the architecture of an arbitrary GGML file before loading it.

  Multilingual builds (`tiny`, `base`, `small`, `medium`, `large-v3`, `turbo`) and English-only ones (`*.en`) sit side by side in the catalog; the language is a property of the model, not part of its name.

  With automatic language detection, Sotto reuses the first window that Whisper already encoded to identify the language. This saves one encoder pass per transcription on supported builds. Later windows still use their own audio. The result is local to that call and adds no disk cache. Selecting a language explicitly and using English-only models already avoid the detection pass.

  On Vulkan builds with the pinned backend, Sotto creates compute pipelines when a model first needs them. Opening Whisper no longer waits for unused pipelines. The first transcription and switching to a different model can still involve shader compilation. Sotto keeps no additional shader cache on disk.

  If a Vulkan graph fails during language detection, encoding or decoding, Sotto tries the same recording once on CPU unless the request was cancelled. When the CPU model opens successfully, runtime status reports CPU and subsequent requests use it until the model is reloaded. Your saved device preference stays unchanged.

* **sherpa-onnx** runs a closed set of bundles on Windows x64, macOS arm64 and Linux x86_64 (glibc), each with its own family and its own language list. Arbitrary ONNX files are deliberately not picked up: an incompatible graph can throw inside the C++ FFI and crash the process.

## Sherpa families

During microphone dictation with a CTC model, Sotto skips punctuation-only results and isolated `о`, `у`, `м` or `t` only when the voice activity detector finds no speech and the entire recording is silent at 16-bit precision. These letters can appear on silent recordings. Even a quiet signal above that threshold preserves the transcript when the detector misses speech. Digits and other single letters pass this check. File transcription, Whisper and cloud recognition do not use this filter.

The engine is selected from the manifest, not from the file name: `ModelEngine` knows which artifact roles each family requires, and the tests use the same knowledge to check manifest completeness.

For offline Zipformer and Parakeet TDT and Ultra, the catalog selects the decoder family before loading. This avoids opening the encoder twice to identify the model. The NeMo decoder still reads the TDT flag and feature dimensions from the verified encoder. No additional copy of the model is stored.

Streaming Zipformer small uses the same shortcut with four or eight workers. Its pinned encoder declares the Zipformer2 architecture. Other worker counts retain automatic detection because two-worker trials showed slower recognition despite faster loading.

| Family | Model | Engine | Languages | Size |
|---|---|---|---|---|
| GigaAM | GigaAM v3 | NeMo CTC | ru | 214 MB |
| GigaAM | GigaAM v4 | NeMo CTC | ru, en | 231 MB |
| GigaAM | GigaAM Multilingual v2 | RNN-T | 21 languages, including ru/en | 773 MB |
| GigaAM | GigaAM Multilingual | NeMo CTC | ru, en, kk, ky, uz | 214 MB |
| GigaAM | GigaAM Multilingual Large | NeMo CTC | ru, en, kk, ky, uz | 564 MB |
| Omnilingual | Omnilingual 300M | Omnilingual CTC | multilingual, 1600+ | 348 MB |
| Nemotron | Nemotron 3.5 | streaming transducer | multilingual list | 651 MB |
| Canary | Canary 180M Flash | Canary | en | 198 MB |
| Moonshine | Moonshine base | Moonshine | en | 274 MB |
| SenseVoice | SenseVoice small | SenseVoice | zh, en, ja, ko, yue | 229 MB |
| Zipformer | Zipformer | transducer | ru | 70 MB |
| Zipformer | Zipformer small | streaming transducer | ru | 27 MB |
| Parakeet | Parakeet unified | streaming transducer | en | 632 MB |
| Parakeet | Parakeet TDT v2 | transducer | en | 631 MB |
| Parakeet | Parakeet TDT v3 | transducer | multilingual list | 639 MB |
| Parakeet | Parakeet Ultra | transducer | same 25 languages as TDT v3 | 600 MB |
| Qwen3 | Qwen3 ASR 0.6B | Qwen3 ASR | 30 languages, including ru/en; no uk | 941 MB |

All of them run on the CPU provider of ONNX Runtime. The CPU/GPU switch only applies to Whisper, and the UI does not show it for sherpa models.

Offline Sherpa models decode long recordings in consecutive fragments; Whisper windows long audio itself, and streaming models keep one stream for the whole recording. Fragments last at most 25 seconds, or two minutes for Parakeet TDT v3 and Ultra: they punctuate a fragment only with its sentence context, and their memory grows quadratically with length (TDT fails outright on ten minutes). TDT v2 keeps 25 seconds because it drops repeated phrases from longer windows. Canary, Moonshine and SenseVoice also keep 25 seconds, within the utterance length they were trained on; their seams have not been evaluated on real English or Chinese dictation. The trade-off applies to dictation as well: a recording longer than the limit is joined from independent fragments, and one that starts mid-sentence may come back without punctuation or capitalization. Sotto prefers a speech-detector pause near four fifths of the limit; continuous speech falls back to a nearby low-energy boundary. All samples are retained without overlap, so joining results does not remove intentional repeated words. Short recordings take the single-pass path. This applies to microphone and file transcription, and cancellation is checked between fragments; an in-progress native decode still has to finish. A boundary without a pause can cut a word, so segmentation does not guarantee perfect long-form recognition.

File transcription therefore runs on every catalog model.

On Apple Silicon with at least fourteen available CPU threads, GigaAM v3 and GigaAM Multilingual v2 use twelve threads and GigaAM v4 uses nine. Parakeet TDT v3 and Ultra use thirteen threads with at least fifteen available. Other configurations keep the usual eight-thread ceiling. GigaAM v3 and v4 limit active waiting between operations. Version 3 also avoids copying weights into a second packed layout. Version 4 retains convolution packing because disabling it can change the transcript.

Parakeet TDT v3 and Ultra on Apple Silicon use the same limit on active waiting. With a prepared graph they also use the parallel execution plan for faster loading. This trades some throughput for a shorter delay before the first result.

On Apple Silicon, the Multilingual v2 encoder and decoder share one CPU pool with active waiting disabled. The encoder uses the parallel execution plan to reduce startup time, with one inter-operator thread to avoid a second worker waiting for the result.

On Windows, Sotto limits how long idle CPU workers compete with active workers when recognition alternates between neural networks. This applies to multithreaded offline Parakeet, Nemotron with four or eight workers, and Moonshine, streaming Parakeet and streaming Zipformer small with eight workers. Other worker counts retain the default scheduling where measurements were inconclusive.

Sherpa reads this setting from a temporary file during model loading. Sotto removes the file once the recognizer opens. It contains only runtime settings, and the optional model cache is independent of this setting.

During microphone dictation longer than 25 seconds, GigaAM v3, v4, Multilingual and Multilingual Large can process completed fragments while recording continues. This uses the loaded model and may increase CPU use during recording. It does not show a live draft or write partial transcripts to disk.

At stop, Sotto checks the final recording boundaries and reuses only matching fragments from that session and model. Trimming the start, changing a boundary or missing a background decode can leave more work for the final pass. Cancellation discards partial results. A native decode already in progress finishes before the engine can start another one.

For NeMo CTC versions of GigaAM, when an unfinished fragment is followed by a capitalized Russian word, Sotto rechecks up to four seconds of audio on each side of the boundary using the same local model. If two words on each side match uniquely and their surrounding punctuation agrees, only the boundary punctuation and the next word's initial case can change. Words, existing sentence endings, initials, uppercase abbreviations and technical text are preserved. A disagreement or a failed recheck keeps the original join; cancellation discards the complete transcription. These short rechecks add processing time to long recordings and do not infer paragraph topics or repair missing words.

Parakeet Ultra is an additional model, not a replacement for TDT v3. The catalog uses the [mldecode int8 export](https://huggingface.co/mldecode/parakeet-ultra-onnx-int8) of [Moondream's model based on NVIDIA Parakeet](https://huggingface.co/moondream/parakeet-ultra), under CC-BY-4.0. Its graphs must remain together; they are not interchangeable with v3. The upstream Photon benchmarks and built-in VAD do not describe this CPU integration: Sotto uses its own segmentation and does not run Photon.

GigaAM Multilingual and Large use the [fussraider exports](https://huggingface.co/fussraider/GigaAM-Multilingual-sherpa-onnx-ctc) of [Sber's MIT-licensed models](https://huggingface.co/ai-sage/GigaAM-Multilingual). They extend language coverage rather than replacing the punctuating Russian v3 model. Their English recognition is weaker than their Russian recognition in the upstream evaluation; compare models on your own speech before changing the default.

GigaAM v4 uses the offline INT8 CTC export with capitalization, punctuation and number formatting in Russian and English. Select it under GigaAM in Models. The recognizer handles both languages through a shared vocabulary. [Pinned v4 CTC export](https://huggingface.co/ai-babai/gigaam-v4-onnx/tree/d39e2a200f596315acef7003d246b65a73e9a327/ctc-e2e)

GigaAM Multilingual v2 uses the offline INT8 RNN-T export. Select a supported language to condition recognition or choose Auto for detection. Both new GigaAM models are downloaded from the catalog on demand and run locally on the CPU. [Pinned Multilingual v2 export](https://huggingface.co/ai-babai/gigaam-multilingual-v2-onnx/tree/4e0da82538e6fc1fd8f27fe012451f83cc034974)

Qwen3 uses the [Sherpa-maintained export](https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25) of [Qwen3-ASR-0.6B](https://huggingface.co/Qwen/Qwen3-ASR-0.6B). An explicit language conditions its decoder; Auto leaves detection to the model. Enabled dictionary terms are passed as recognition hints for each fragment. To leave room for audio and output in the finite context, only the leading whole terms fitting 1,024 UTF-8 bytes are included; the complete dictionary remains available to local text correction. Changing the dictionary does not reload the model. None of these four additions provides live overlay text.

The pinned Qwen3 int8 export makes word errors even on its supplied Russian sample and can omit deliberately repeated phrases, also reproduced when running Sherpa directly. It is an optional alternative, not a recommended replacement for the existing Russian models; upstream full-precision quality numbers do not establish the accuracy of this export.

Quantization is shown by the catalog next to the size: `int8` for sherpa bundles, `q8_0` for some Whisper builds. It explains why a model weighs less than expected, and it lives next to the size rather than in the name.

### Languages are a closed list

A model asked for a language it does not support does not fail — it silently produces garbage. That is why every bundle records its language list in the manifest, and an incompatible model-plus-language pair is rejected before the FFI call, with a clear message.

`None` in this field means a multilingual model with no restrictions.

### Streaming models

Only `SherpaStreamingTransducer` produces text while you speak; the others stay silent until the recording ends. The live preview in the overlay picks a model by exactly this property. "Streaming" is a property of the model on its catalog card, not part of its name. After the recording ends, the final text continues the live preview's stream with the audio it has not decoded yet. When the preview missed a chunk (it may fall behind and drop audio, but the recording may not), the model decodes the whole recording once more instead. Cancelling stops either pass between decode steps.

Parakeet unified uses the 1120 ms buffered-streaming export. It processes larger chunks than the previous 560 ms export, reducing repeated encoder work at the cost of a later first result and less frequent updates. It still recomputes overlapping audio windows, unlike cache-aware Nemotron. The nominal preset is not a measured first-word latency; see [Benchmarks](benchmarks.md) for throughput measurements and their limits. Existing 560 ms installations must be downloaded again through the model catalog; artifact verification rejects the old encoder.

Closing a phrase pads it with 0.6 s of silence before the stream is finished. A cache-aware model decodes a chunk only once the look-ahead behind it has arrived, so a recording that ends on the final syllable loses its last word: «у лукоморье туб» instead of «туб зелёный». The padding stands for the moment of quiet between the last word and the hotkey.

It is fed at the rate the phrase itself came at — handing sherpa a second sample rate aborts the process rather than returning an error.

Nemotron 3.5 is the only streaming model in the catalog that knows both Russian and English, and it detects the language itself: sherpa-onnx does not expose the `prompt_index` input that would pin one.

Its model card says the detected locale is emitted into the transcript as a `<ru-RU>`-shaped tag; through sherpa it is not — checked on Ukrainian, German, Japanese and Spanish samples, none of which produced one.

Its language list holds only what the model card calls transcription-ready and broad-coverage. The eight "adaptation-ready" locales are in its token table but need fine-tuning before they transcribe, so the catalog does not offer them.

### Punctuation

GigaAM v3 comes from the punctuating export upstream publishes alongside the plain one: the same graph, a token table with punctuation marks and capital letters instead of bare lowercase.

GigaAM Multilingual and Large produce lowercase text without punctuation. Parakeet Ultra retains the source Parakeet model's punctuation and casing conventions; Qwen3 and Nemotron 3.5 can also produce punctuated text. Output varies with the model and recording, and optional LLM formatting remains a separate step.

### Artifact verification

Before calling sherpa, every file of a bundle is checked against a closed SHA-256 registry; URLs are pinned to an upstream commit. An incomplete or modified folder does not count as installed.

The loader assembles a bundle in a staging directory and only then atomically publishes the subfolder — an interrupted download leaves no half-installed model, and the download resumes where it stopped.

Only known artifact names and their partial downloads belong in a bundle staging directory. Recovery and deletion stop on unexpected files, nested directories or links. If a folder conflicts, inspect it and move unrelated files to a separate location before retrying. Use a UTF-8 cache path for Sherpa.

A stalled download remains cancellable while waiting for the server or the next data chunk. A connection that does not return response headers within 30 seconds, or sends no new data for 60 seconds, fails with a retryable transport error; the whole download has no fixed duration limit. Network interruptions retain partial progress for retry, while explicit cancellation removes download staging files.

## Optional faster loading

On Windows x64 and Apple Silicon Macs, Sotto automatically prepares a compact cache after downloading GigaAM v3, GigaAM v4, GigaAM Multilingual v2, Parakeet TDT v3 or Parakeet Ultra. The optimized graph references weights in the original model and adds about 0.65–2.04 MiB on disk. No extra download is needed. You can use the original model while preparation runs or if preparation fails.

On Windows, these five models use either a verified compact graph or the original model. Sotto compares the exact, nonempty transcripts from both using the same locally synthesized test signal. The test uses no microphone or saved recordings. Older full-size ORT files are ignored during migration and removed after successful publication.

After the initial model load or startup check, Sotto also checks every installed model in this group, including inactive models. It automatically prepares missing compact caches and replaces full-size or damaged caches in the background. No confirmation is needed. A verified compact cache is reused without rewriting the files.

Sotto verifies the original weights, checks the compact graph and runs a test transcription before switching the cache index. It then removes the old full-size file. If preparation fails before publication, the previous files remain in place. Transient failures are retried on the next launch. An incompatible cache falls back to the original model.

On Windows, a mismatched graph digest or transcript stops automatic retries for that model and device profile. A change to the model, runtime, graph recipe or app version allows another check. Manual preparation and reinstalling the model also allow a retry.

Cancelling preparation or manually removing the cache disables automatic preparation for that installation. You can prepare it again from the model menu or download the model again.

On Windows x64, macOS arm64 and Linux x86_64 (glibc), you can prepare or retry a cache manually for any of the 17 Sherpa bundles. Open **Models**, open the **…** menu on an installed model and choose **Prepare cache**. The confirmation shows the approximate additional disk space. Other models and platforms still require manual preparation. Whisper has no ONNX graph to prepare.

Preparation runs locally in the background, one model at a time. Once the card shows preparation in progress, you can cancel from the same menu until publication begins. A native export or test already in progress finishes before cancellation takes effect. If Sotto closes during preparation, reopening the catalog or retrying preparation clears the interrupted export.

Sotto keeps the downloaded model and tests the optimized graph before publishing it. You can delete another model during preparation. Deleting the model being prepared requires cancelling or finishing preparation first. The cache takes effect on the next load, including the first dictation after idle unloading. It does not change the idle timer or promise faster transcription once the model is loaded.

Outside the compact configuration, the cache needs roughly the size of one graph. For example, GigaAM Multilingual v2 caches its encoder and keeps using its original decoder and tokenizer. The disk cache is independent of the state a streaming model keeps between chunks of audio.

Choose **Remove cache** to free that space without deleting the model. Deleting the model also removes its cache. A mapped file may stay allocated until the current recognizer unloads.

While the engine opens a Sherpa model, deleting that model can return a busy error. Retry when loading finishes. This also applies when Sotto opens the original files after rejecting a cache.

Sotto checks the original bundle and the cached graph before use. A missing, incompatible or damaged cache falls back to the original. If the card says **Outdated cache**, remove it and prepare a new one. An app update or moving a portable installation to a different machine can require a new cache. Caching does not bypass a failed verification of the original model.

## Speed and download availability

Model cards show one thin speed bar with three fixed fills: one third, two thirds, or full. Higher fill means faster reference throughput; missing measurements use hatching. Hover or keyboard focus explains the relative speed without opening a detail panel. The thresholds are processing taking more than the audio duration, up to the audio duration, and at most a quarter of the audio duration. These categories do not rate accuracy or live-preview latency.

The bundled reference catalog uses measurements on a Ryzen 7 5800X CPU with eight threads. Cards use the CPU reference for the exact artifact revision, measured under the language selected in Settings; a language the catalog does not hold falls back to the automatic-detection measurement. The device is always the processor, regardless of the current GPU setting. The reference is a comparative guide, not a predicted duration on the user's hardware. Short prepared-speech samples do not predict all accents, recording lengths or GPU performance.

The language is not cosmetic. In the bundled reference measurements, multilingual Whisper's detection pass for `auto` costs it 1.5–2 times the processing time of an explicit language, and moves `medium` a level down the bar. English-only Whisper models always decode English and skip that pass. The measured Sherpa models, Qwen3 included, do not run it either, and their measurements agree within a few percent. Selecting a language therefore changes what the Whisper cards claim, and the claim follows the setting so the two engine families stay on one honest scale.

The download button remains available when disk space is sufficient or unknown. When known free space is below the full model download size plus the downloader's 1 MiB reserve, the card instead shows “Not enough space”, with required and available disk space on hover or keyboard focus. Free space is checked on the filesystem that will hold the models directory — the nearest existing ancestor answers before the first download creates the directory itself. RAM is not download capacity. Return focus to the app after freeing space to refresh the hint. Already installed models remain selectable. The downloader also performs its own preflight checks because free space may change.

The downloader checks the remaining size of a whole bundle before requesting its first file, and checks again before downloading each file. Verified files and resumable partial downloads reduce the remaining size; zero free bytes means a full disk, while an unavailable measurement permits an attempt. This check does not reserve space against other downloads or applications.

## Model memory and readiness

Local and hybrid mode load the selected downloaded model on startup, while cloud mode skips that automatic load. Switching to cloud releases a resident local model after active dictation or file work gives up the engine; cleanup is checked after engine commands and by the 30-second watchdog. The files remain downloaded.

An explicit local load request after the mode switch cancels that deferred release once the requested files pass the initial availability check. If subsequent verification fails before replacing the resident model, the previous model can stay in memory, subject to the normal idle setting. Returning to local or hybrid mode also synchronizes a retained Whisper model with the current compute-device setting.

The default idle limit is five minutes. Setting it to zero disables idle unloading, while a later switch to cloud still releases unused local weights. The next local dictation restores the model in parallel with capture. A local file job uses its initial configuration for restoration, so changing mode while the file is being decoded does not prevent its local model from being restored.

On Apple Silicon, automatic Sherpa startup queues its verification on the recognition thread. The engine can skip a duplicate load if dictation already brought the same model into memory. For a prepared cache it checks the original files and the graph concurrently, then rechecks the selected model and mode before opening it. Explicit selection and device changes still validate the original bundle before entering the queue.

For an unloaded Sherpa model, Sotto can start verifying the original files and any prepared cache while the microphone opens. The recognizer is created only after capture succeeds. If the device takes too long to open or the engine queue is full, Sotto falls back to the usual restore after capture starts. This can repeat verification on a slow device. Whisper starts restoring after the microphone opens.

All context creation and destruction stays on the engine's owning thread, and bundle verification remains mandatory on load and restore. Model-ready means that the native context is loaded. Whisper allocates its decoding state on the first inference, so model-ready does not include all first-dictation work.

Local diagnostics separate verification, context creation, first state creation, load-request elapsed time, and native destruction; they also record streaming-preview gaps and final full-pass fallbacks for each session. These numeric diagnostics contain no audio or transcript. Native destruction releases Sotto's model objects; operating-system or allocator caches can keep process memory above its pre-load level.

The speech language in Settings applies to cloud recognition as well as local recognition. Auto omits a language hint in the cloud request. A dormant local model does not restrict cloud languages; switching back to local or hybrid mode validates that the selected local model supports the chosen language.

## Models directory

The default location is `%LOCALAPPDATA%/sotto/models` (Linux/macOS use the system cache directory). The path can be overridden with the `SOTTO_MODELS_DIR` environment variable.

The old `whisper-desktop/models` cache is no longer discovered or moved automatically. To reuse those downloads, close Sotto and copy the model files into the current models directory without replacing existing files, or download the models again in the app. The Windows uninstaller still includes the old cache when removing application data.

For Whisper, a compatible `*.bin` file may be placed directly in this directory. For example, a file named `ggml-large-v3-turbo-q5_0.bin` shows up as a user model. Files that match built-in Whisper IDs or aliases are omitted. If a custom file shares a name with a Sherpa bundle, the picker keeps both. For example, `local:gigaam-v3` selects `gigaam-v3.bin` and `gigaam-v3` selects the bundle.

The first Linux startup with the Sherpa catalog preserves a previous file selection when the matching bundle directory is absent. If Sotto cannot inspect model storage, it retries the migration on the next launch. Removing a bundle after migration leaves the selected model ID unchanged.

Such a file is removed from the UI just like downloaded ones, but the confirmation warns about the difference: a catalog model can be downloaded again, while a foreign file cannot be recovered from anywhere.

Each sherpa bundle lives in its own subfolder named after the manifest (`gigaam-v3/`, `parakeet-tdt-v3/`, `nemotron-streaming/`, and so on).

When a catalog entry is re-pinned to different artifacts, the installed folder stops matching the manifest, the model shows as not downloaded, and the next download replaces it — nothing has to be deleted by hand.

## Native Sherpa libraries

The `sherpa-onnx` 1.13.8 crate — the Rust API maintained in the Sherpa-ONNX repository itself — pulls in matching binary Sherpa-ONNX/ONNX Runtime libraries during the Cargo build.

Its build script downloads the archive for the target platform unless `SHERPA_ONNX_LIB_DIR` points at one already on disk, and it does not verify what it downloads. The repository's Cargo configuration deliberately sets the variable to a file path by default; the build script rejects it before any download.

CI and the `bun run tauri dev/build` commands run `scripts/fetch-sherpa-runtime.ps1` (or the `.sh` twin on macOS arm64 and Linux x86_64) before building. The fetch script checks the archive against the SHA-256 pinned in `scripts/sherpa-runtime.lock` and supplies `SHERPA_ONNX_LIB_DIR` to Cargo. A local build for another native target needs its own reviewed archive entry first.

On Apple Silicon, macOS release and CI builds use the static ONNX Runtime 1.28.2 archive already selected by the GigaAM adapter. Its CPU detection enables the UDOT kernel on supported hardware. The separate archive and extracted library are verified against `scripts/native-components.json` before use. This affects the main Sherpa backend across models. Local builds use the standard Sherpa archive by default. Set `SOTTO_MAC_CPUINFO=1` for both runtime preparation and the Tauri build to match the release.

On Linux the fetch script also checks both extracted libraries against [their SHA-256 values](../scripts/linux-runtime.sha256) and restores a damaged cache from the verified archive. Development binaries load private copies under `sotto-runtime` so rebuilding the dependency cannot truncate a library already in use.

For direct Cargo checks, set that variable from the same script — it writes the path to standard output, and everything else to standard error:

```powershell
$env:SHERPA_ONNX_LIB_DIR = ./scripts/fetch-sherpa-runtime.ps1
```

```sh
# Linux x86_64. Use osx-arm64-static instead on Apple Silicon.
SHERPA_ONNX_LIB_DIR="$(sh scripts/fetch-sherpa-runtime.sh linux-x64-shared)" && export SHERPA_ONNX_LIB_DIR
```

Running the script without capturing its output verifies the archive but leaves the variable unset in the calling shell, so a subsequent direct Cargo build fails with a missing-library-directory error.

The development build and Windows tests use the libraries from the Cargo target directory.

The Windows installer includes the four Sherpa runtime DLLs and the GigaAM Multilingual v2 adapter. After installation or update, it copies them beside the executable, where the Windows loader finds them.

On macOS, Sotto links the regular Sherpa runtime into the application and bundles the GigaAM Multilingual v2 adapter in `Sotto.app/Contents/Frameworks`. Each contains a statically linked ONNX Runtime. Sherpa models run on the CPU, and Metal can accelerate Whisper.

The Linux x86_64 Debian package and AppImage include the same offline and streaming models in the catalogue. Download weights from Models as needed. For live text, select Zipformer small, Parakeet unified or Nemotron 3.5 with a compatible speech language.

Both Linux packages supply the Sherpa C API and ONNX Runtime as shared libraries. The static 1.13.8 archives abort during ONNX Runtime initialization on Ubuntu 22.04. Sotto loads the GigaAM Multilingual v2 adapter separately and both engines use the same packaged ONNX Runtime. No system installation of these libraries is required.

Mac CI checks that the Sotto executable and the GigaAM adapter link dynamically only to system libraries. CI on all three platforms runs a load, inference and reopen check for both the regular and the streaming Zipformer.

It can be run from `desktop/src-tauri` with `cargo test --locked --test test_sherpa_runtime -- --ignored`.

The test downloads about 100 MB into a temporary folder, verifies SHA-256, and tests silence and a public Russian speech sample. Verify microphone dictation and file transcription separately in the installed application.
