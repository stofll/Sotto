# Windows model cache verification

Use this procedure to evaluate changes to the Windows x64 CPU path in a single cross-platform PR. See [model behavior](models.md), [native setup](development.md), [testing](testing.md) and [benchmarks](benchmarks.md). Windows x64 checks compact graphs locally for the five bundles listed in [Models](models.md). Other bundles retain manual ORT preparation. Use the following checks before extending the list.

## Establish a baseline

Use PowerShell with the [Windows prerequisites](development.md), the repository's Bun and Rust versions, and a clean checkout. Use the same terminal for native builds and tests. Record the commit, OS build, CPU, core count, RAM, power mode, runtime version, thread count and exact model revisions outside the checkout. Compare builds on the same host with the same model and audio hashes.

From the root, run `bun install --cwd desktop --frozen-lockfile` and `bun run --cwd desktop build`. Follow the Windows PowerShell block in [Development](development.md) to prepare verified DLLs. From `desktop/src-tauri`, run `cargo test --locked --lib model_cache::` and `cargo test --locked --lib sherpa::`. Prepare Release in the same shell before taking timings.

```powershell
cargo build --locked --release -p sherpa-onnx-sys
if ($LASTEXITCODE -ne 0) { throw "Release runtime build failed" }
./prepare-native-libs.ps1 -BuildProfile release
cargo test --locked --release --lib round_trip_native_cache --no-run
if ($LASTEXITCODE -ne 0) { throw "Release test build failed" }
```

Use a read-only source directory containing verified bundles under their catalog IDs and a separate directory of synthetic speech WAVs. If no bundles are available, [the model benchmark](benchmarks.md) can download the selected models into its isolated models directory. Its throughput scores do not measure cache restores.

Run the following in a fresh test shell prepared as above. Set `SOTTO_TEST_MODELS_DIR` to the absolute path of the source directory and `SOTTO_TEST_CACHE_WAV` to a non-silent Russian clip. The test copies each bundle to a temporary directory before deliberately damaging test files. Use a disposable data directory for each invocation.

```powershell
if (!(Test-Path -LiteralPath $env:SOTTO_TEST_MODELS_DIR -PathType Container)) { throw "Set the fixture root" }
if (!(Test-Path -LiteralPath $env:SOTTO_TEST_CACHE_WAV -PathType Leaf)) { throw "Set the WAV path" }
$run = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString())
New-Item -ItemType Directory -Path $run | Out-Null
$models = 'parakeet-tdt-v3','parakeet-ultra','gigaam-v4','gigaam-v3','gigaam-multilingual-v2'
foreach ($id in $models) {
    $env:SOTTO_TEST_SHERPA_MODEL = $id
    $env:SOTTO_DATA_DIR = Join-Path $run $id
    New-Item -ItemType Directory -Path $env:SOTTO_DATA_DIR | Out-Null
    $log = Join-Path $run "$id.log"
    cargo test --locked --release --lib round_trip_native_cache -- --ignored --nocapture 2>&1 | Tee-Object -FilePath $log
    if ($LASTEXITCODE -ne 0) { throw "Cache test failed for $id" }
    if (@(Select-String -Path $log -Pattern '^RESTORE ').Count -ne 8) { throw "Missing restore pairs for $id" }
}
Write-Output $run
```

Each `RESTORE` row contains model ID, threads, pair number, cache enabled, load microseconds, total microseconds through the first transcript and graph bytes. Four pairs alternate the order with the same source files. The uncached leg hides the isolated index. The test requires nonempty, matching text and exercises damaged graph and damaged source handling. The test also migrates a full ORT cache and repairs same-size damage when a compact recipe is active. Check the graph bytes to distinguish a compact run from a manual ORT run. Use the segmented recognition path for long recordings beyond the model’s single-pass limit. Close the test shell before launching the desktop application.

## Compare one change at a time

1. Use a build from before Windows compact support as the no-cache and full ORT baseline. Record the original commit before changing the exporter. Repeat the same pairs with a candidate compact build. Confirm which format actually loaded by inspecting graph size, index version and the native timing log. A successful fallback does not establish compact loading.
2. Start with Parakeet TDT v3 and Ultra, then GigaAM v4 and v3. Evaluate Multilingual v2 separately, including the original decoder and tokenizer. Keep thread count and CPU session options constant during the format comparison. Evaluate CPU profiles independently after verifying the format.
3. Check [the adapter](../desktop/src-tauri/native/gigaam/bridge.cc), [weight lookup](../desktop/src-tauri/native/gigaam/compact.h), [graph recipes](../desktop/src-tauri/src/sherpa/gigaam/compact.rs) and [cache lifecycle](../desktop/src-tauri/src/model_cache.rs). Verify the Windows DLL exports, compile API, UTF-16 paths and calling convention. Test non-ASCII paths and spaces. Prove deterministic output across supported CPUs before pinning source and graph digests. Never accept a digest supplied solely by the writable cache index. Check relative filenames, offsets, lengths and weight bytes against the original.
4. Keep unsupported revisions on the standard path. Exercise a legacy ORT cache, interrupted preparation, cancellation while queued, disk exhaustion, a locked file, a stale index, deletion during use, reinstallation and portable relocation. Preserve original weights and manual removal. Test fallback after an incompatible graph and rejection of corrupted source weights.
5. For each configuration, measure preparation wall time and peak memory, graph and temporary bytes, fresh-process launch to first text, idle restore, warm p50/p90 and long recordings. Record working set and private bytes separately at load, after first decode and after repeated unloads. Alternate run order. Record whether the OS file cache was warm. Verify transcript equality on paired inputs, including punctuation and numerals. Investigate every difference before enabling a model.
6. Verify in a clean Windows account or VM with an isolated portable build. Confirm a fresh download, preparation state, activation, restart and `stage=cached_context reason=startup` with `ok=true`. Test idle unloading, first dictation, cancellation, retry and deletion. Check UI labels and keyboard access. A successful first load of original weights while preparation runs is expected. Verify that removing the cache and reselecting the model leaves it absent.
7. Compare at least the available AMD and Intel hosts, including a lower-core device when possible. Document untested hardware. Keep automatic preparation scoped to validated combinations. Run [pre-PR checks](testing.md) and verify that the Apple Silicon and Linux paths still work.

## Automatic upgrade matrix

Run these checks on Windows x64, including a process with restricted CPU affinity. Verify that the remaining bundles retain the manual ORT controls. Use the same scenarios on macOS as a reference. Use disposable profiles in a VM or independent portable installations. An isolated model directory alone does not isolate settings. Keep the data and model paths unchanged between restarts of each case.

| Initial installation | Action | Evidence to collect |
|---|---|---|
| Fresh download | Download through the catalog and separately through onboarding | No migration question. Original usable immediately, compact graph prepared automatically. Restart and confirm a successful cached context. |
| All five models installed | Mix full-size, absent and ready compact caches. Select one model, then launch without opening the catalog. | Initial model load completes first. Background preparation covers inactive models too, one at a time, without prompts or downloads. Compare original weight hashes before and after. |
| Valid full-size ORT | Start with a valid old index and graph | Confirm Windows loads the original model during migration. Verify original weights, compact file digest, matching nonempty probe results and index switch before cleanup. Test Windows file locks, defer removal until unload if necessary and check cleanup at next launch. |
| Stale full-size ORT | Upgrade the app and start it twice | First load can use original weights. Reject the old incompatible index. Check the compact graph on restart. |
| Ready compact caches | Record file identities, timestamps and hashes, then relaunch with each model selected | No export, rewrite or prompt. Confirm cached startup, idle restore and unchanged text. |
| Damaged compact graph | Change bytes without changing length on an inactive test model | Startup detects invalid content and repairs it. Verify digest and subsequent cache hit. Corrupt source weights must fail verification. |
| Incompatible output | Reject a different graph digest, an empty probe or a changed transcript | Preserve the original and skip automatic retries for this profile on restart. Check manual retry, updated profile and reinstallation. |
| Failed migration | Exhaust disk space, lock publication or interrupt the process in separate runs | Old cache and index survive pre-commit failures. Check recovery on both sides of index publication, continued processing of other models and retry after restart. |
| User cancellation or removal | Cancel or remove, restart, select again, then reinstall | No new cache after explicit removal or cancellation. Manual preparation and a fresh download can enable caching again. |

Also test an unsupported model, cloud mode, recording during the queue, profiles with non-ASCII paths and portable relocation. Confirm the existing model card shows preparation and completion, with no new windows or dialogs. Run the cache scenarios in `tests/ui/test_models.py` and the real native round trip in addition to the desktop checks. Keep screenshots and logs in the test results directory outside the checkout.

## Optional historical profile verification

From the repository root, `bun test scripts/onnx-benchmark-profiles.test.mjs` checks the exporter without any archived weights. If an isolated historical benchmark root exists, run `bun scripts/onnx-benchmark-profiles.mjs cpu <root>` with its real path. The [manifest](../scripts/onnx-benchmark-profiles.json) lists the required files and SHA-256 values. The root must contain both `models/` and the referenced `results/` graphs. Missing files mean that the historical worker comparison is unavailable. The application cache tests above remain independent.

The `directml` and `directml-cold` exports require separate experimental assets. These profiles do not enable DirectML in the desktop app. Keep GPU timing, text comparisons and recovery tests separate from CPU cache qualification.
