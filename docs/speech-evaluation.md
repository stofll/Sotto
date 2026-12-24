# Local speech evaluation

The `--eval` mode of `model_benchmark` evaluates prepared audio and fixed text locally using Sotto's recognizers and formatter without launching the desktop app, touching the microphone, contacting providers, or writing history.

Keep personal recordings, transcripts, manifests, annotations, and reports outside Git (or in the Git-ignored `tools/speech-eval/` directory). Output files are created exclusively and never overwritten.

## Running evaluations

Build the CPU runner from `desktop/src-tauri` after [native setup](development.md): `cargo build --release --locked --example model_benchmark`. Evaluation verifies existing catalog weights without downloading them.

```powershell
$runner = '.\desktop\src-tauri\target\release\examples\model_benchmark.exe'
& $runner --eval --mode stt --dataset $dataset --split development --source google/fleurs --language ru --model gigaam-v3 --models-dir $models --config "$results\formatter-config.json" --output "$results\asr-ru.jsonl"
& $runner --eval --mode format --dataset $dataset --split development --config "$results\formatter-config.json" --output "$results\format.jsonl"
& $runner --eval --mode regressions --dataset $dataset --input desktop/src-tauri/tests/fixtures/formatter/cases.json --split development --config "$results\formatter-config.json" --output "$results\regressions.jsonl"
python scripts/speech_eval.py --dataset $dataset --results "$results\asr-ru.jsonl" --output "$results\asr-ru-report.json"
```

Key flags (run `--help` on the runner and scripts for the full list):

- `manifest.jsonl` rows carry `id`, `source`, `split` (`development` / `holdout`), `language`, `audio` (16 kHz PCM16 mono WAV with `path`, `sha256`, `duration_seconds`), `observed`, and `reference`. Never edit the frozen manifest; pass reviewed private references via `--annotations reviewed.jsonl` and human output judgements via `--reviews output-reviews.jsonl`.
- `--hints empty` (default) keeps a vocabulary-free baseline; `--hints config` feeds the active dictionary to Whisper and Qwen3. Formatter configs must contain only language/formatting settings, never credentials.
- Experimental STT overrides: `--fragment-seconds N` (Parakeet Ultra only, up to catalog limit) and `--beam-size N` (1–8, Whisper and Parakeet Ultra only).
- Upstream PyTorch comparison: `python scripts/gigaam_benchmark.py --model gigaam-v4|gigaam-multilingual-v2 --dataset $dataset --input "$results/short-ru.jsonl" --weights "$models/<dir>" --split development --output "$results/out.jsonl"` (Python 3.11+ offline with pinned Hugging Face snapshot weights).

Each JSONL run records Git/source/executable/model/config fingerprints and flushes per record. Never splice runs from different binaries or configs.

## Scoring and paired comparison

`scripts/speech_eval.py` reports raw and normalized WER/CER (preserving `ё`, digits, negations, and apostrophes), flags `negation_changes` and `numeric_changes` for human review, and computes coverage-aware quality metrics (missing judgements remain `null`, never `0`). Human review rows bind to `run_sha256` and `output_sha256` so judgements cannot silently carry across outputs.

Compare two scored reports built against the same manifest, split, annotation overlay, and hardware:

```powershell
python scripts/compare_speech_eval.py --baseline "$results\baseline-report.json" --candidate "$results\candidate-report.json" --output "$results\paired-progress.json"
```

**Development/holdout policy:** select hypotheses and add synthetic regression cases on `development`, freeze code and config, then evaluate `holdout` once. Reject regressing candidates instead of tuning against the same holdout. Multi-model agreement (`scripts/speech_eval_annotation.py`) generates `status=proposed` drafts only — never ground truth.

## Local audio review page

For private audio review of disputed spans, build the standalone UI from `desktop/`:

```powershell
bun x --bun tsc -p ../scripts/speech_eval_web/tsconfig.json
bun x --bun vite build --config ../scripts/speech_eval_web/vite.config.mjs --configLoader native
bun ./node_modules/.bin/oxlint -c ./.oxlintrc.json ../scripts/speech_eval_web/src.tsx ../scripts/speech_eval_web/i18n.ts
```

Run the loopback-only server from the repository root (`Ctrl+C` to stop):

```powershell
python scripts/speech_eval_web.py --dataset $dataset --catalog "$results\annotation-catalog.json" --seed "$results\reviewed.jsonl" --reviews "$results\web-reviews" --assets tools/speech-eval/annotation-site/dist --port 8765
```

Saving writes atomic revisions to `reviews.json` and exports `annotations-web.jsonl` (complete saves approve ASR text; partial saves approve resolved fragments only). Copy the overlay to an immutable cycle snapshot before scoring.

## Tool checks

After changing the evaluator, scorer, or review UI, run:

```bash
python3 -m unittest discover -s scripts -p '*speech_eval*.py'
cd desktop/src-tauri && cargo test --locked --example model_benchmark
```
