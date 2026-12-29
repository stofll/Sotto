# Benchmarks

Sotto has three benchmark layers: Criterion microbenchmarks (`desktop/src-tauri/benches/engine_bench.rs`), the explicit CPU model catalog runner (`examples/model_benchmark.rs`), and native runtime timing logs. Component measurements do not establish full stop-to-paste latency, desktop startup, or recognition accuracy.

## Criterion microbenchmarks

Run from `desktop/src-tauri` (see `benches/engine_bench.rs` for the current groups and inputs):

```bash
cargo bench --locked --package sotto --bench engine_bench
cargo bench --locked --package sotto --bench engine_bench -- live_formatter   # filter by group
cargo bench --locked --package sotto --bench engine_bench -- --save-baseline main
cargo bench --locked --package sotto --bench engine_bench -- --baseline main
```

Criterion saves JSON data under `target/criterion/<group>/new/` (`html_reports` and `csv_output` are disabled). Manual investigation thresholds for primitives: `inference_result_clone` > 5 µs, `mutex_recover_lock_overhead` > 10% or 100 ns. CI checks benchmark compilation via `cargo clippy --all-targets`.

## Model catalog speed references

Model card speed bars come from `desktop/src-tauri/src/model_reference.json`, measured on CPU with `model_benchmark` using pinned public speech fixtures (sources and hashes live in `examples/model_benchmark.rs`). Prepare the frontend and verified Sherpa runtime per [Development](development.md), then run from `desktop/src-tauri`:

```bash
cargo run --release --locked --example model_benchmark -- --output target/model-benchmark/cpu-ru.json tiny base small gigaam-v3 zipformer-ru-streaming
# Resume an interrupted run, or run a pilot with already cached weights:
cargo run --release --locked --example model_benchmark -- --no-download --resume --output target/model-benchmark/pilot-cpu-ru.json --language ru tiny gigaam-v3
```

- Output files are created exclusively; `--resume` validates schema, fixtures, hardware, build, and runtime fingerprints before skipping completed cases. Keep raw run files outside Git; only reviewed results go into `src/model_reference.json`.
- Each case runs 1 warm-up + 5 timed passes on 8 CPU threads for explicit language and `auto`. Multilingual Whisper `auto` is ~1.5–2× slower than explicit language because of the detection pass; keep machines and fixture languages separate.
- Speed bars map `RTF = processing_s / audio_s` to High (`≤ 0.25`), Medium (`≤ 1.0`), and Low (`> 1.0`). Upgrading Whisper, Sherpa or TinyASR in lockfiles invalidates that engine's rows until re-measured. Use `--language uk` for the Ukrainian fixture.
- Windows Whisper references require MSVC `/O2` via `scripts/ggml-baseline.cmake` (method `sotto-stt-v2` and later). For corpus accuracy evaluation, see [Local speech evaluation](speech-evaluation.md).

## Native timing logs and model checks

- **Microphone latency:** local logs emit `capture timing`, `stop timing`, `delivery timing`, and `dictation timing` lines per session. Cumulative timings start when Sotto accepts the stop request (`recognized_ms`, `ready_ms`, `delivered_ms`); `inference_ms` isolates the recognition call. Keep logs local because other records can contain private data.
- **Model lifecycle:** logs emit `model timing` stages (request, verification, context creation, first-inference state, unload). Compare fresh processes with isolated `SOTTO_DATA_DIR`, `SOTTO_MODELS_DIR`, and `SOTTO_LOG_DIR`, alternating baseline/candidate order and distinguishing current RSS from process peak RSS.
- **Whisper CPU/GPU verification:** from `desktop/src-tauri`, run `cargo test --locked --test test_whisper_engine whisper_download_load_and_recognize_speech -- --ignored` (CPU) or add `--features gpu-vulkan` / `--features gpu-metal` with `whisper_gpu_recognize_speech -- --ignored --nocapture`. Check the log for active backend fallback. Native CMake self-tests `sotto-check-dots` and `sotto-check-vulkan` live under `desktop/src-tauri/native/whisper/`.
- **Opt-in Whisper Turbo:** configure a static MSVC Vulkan build with `scripts/whisper-turbo-toolchain.cmake` for PACKED. For MIXED, use `scripts/ggml-baseline.cmake` with `-DSOTTO_TURBO_VK=MIXED` and check for `NV flash with KHR GEMM` on compatible hardware. Run `cmake --build <build-dir> --config Release --target sotto-check-turbo` to check the selected attention path, then split attention with cooperative matrices disabled.
- **Sherpa cache restore comparison:** set `SOTTO_TEST_MODELS_DIR`, `SOTTO_TEST_SHERPA_MODEL`, `SOTTO_DATA_DIR` (fresh temp dir), and `SOTTO_TEST_CACHE_WAV`, prepare the release Sherpa runtime, and run `cargo test --release --locked --lib round_trip_native_cache -- --ignored --nocapture`. Compare medians of the alternating cached/uncached `RESTORE` pairs; verify identical transcripts and graph size to confirm compact vs manual ORT cache.

## User dictionary scaling

Run `cargo test --locked --release --lib dictionary_scaling_benchmark -- --ignored --nocapture --test-threads=1` from `desktop/src-tauri` after native setup. It benchmarks synthetic technical and near-neighbor vocabularies from 100 to 10,000 terms on short and 600-word inputs, supporting the 5,000-active-term budget in [Dictionaries](dictionaries.md#spelling-and-limits) without asserting machine-dependent thresholds.

## Rules for before/after comparisons

1. Build both revisions with the same toolchain, profile, features, thread count, and fixture inputs; record Git revisions, lockfiles, hardware, and cache state.
2. Verify functional/transcript equivalence before timing.
3. Run alternating fresh baseline/candidate pairs on an idle machine and report median plus range, never the single fastest run.
4. Label component benchmarks explicitly; never present them as native stop-to-paste or cold-startup proof.
