# Sotto command line

`sotto` is a local CLI for searching saved dictations, checking dictionaries, previewing local formatting changes, and exporting importable JSON drafts. It never launches the GUI, loads speech models, sends telemetry, or contacts the network.

## Use the installed command

Windows x64 and macOS arm64 builds bundle `sotto`. Open a fresh terminal after setup (Windows) or first launch (macOS) and run `sotto --help`.

- **Windows:** installed at `<install-dir>\bin\sotto.exe` and added to the user `PATH` (removed on move/uninstall only if Setup added it). Verify with `(Get-Command sotto).Source`. In [portable mode](portable.md), run `.\bin\sotto.exe --help` from the extracted folder (`PATH` is untouched).
- **macOS:** on first launch from `/Applications` or `~/Applications`, Sotto symlinks `Sotto.app/Contents/Helpers/sotto` into `/opt/homebrew/bin`, `/usr/local/bin`, or `~/.local/bin` without overwriting existing commands or modifying shell profiles. Check with `command -v sotto`. If `~/.local/bin/sotto` exists but the shell cannot find it, run `export PATH="$HOME/.local/bin:$PATH"` in that terminal. You can also run `/Applications/Sotto.app/Contents/Helpers/sotto --help` directly. Remove any dangling link manually if you trash the app.

## Build from source

Requires the [native prerequisites](development.md#prerequisites). From `desktop/`:

```sh
bun run build:cli            # add --release for an optimized build
./src-tauri/target/debug/bin/sotto --help   # Windows: .\src-tauri\target\debug\bin\sotto.exe --help
```

## Choose a profile

By default `sotto` reads the current user's [data directory](privacy.md#where-data-is-stored) (or sibling `data/` when `portable.flag` sits beside the executable or one level above `bin/`). Pass `--data-dir DIR` once to read both `config.json` and `sotto.db` from an isolated directory (required when using `SOTTO_DATA_DIR` / `SOTTO_CONFIG_DIR` overrides).

## Commands

Run `sotto <subcommand> --help` for full option details.

### Read history

Scope queries narrowly — transcripts can contain private text that terminals or agents may log.

```sh
sotto history --since 7d --search "гедхаб" --limit 5
sotto history --since 1767225600 --until 1767312000 --model gigaam-v4 --limit 10
```

Opens SQLite read-only (in WAL mode SQLite may create `-wal`/`-shm` files beside `sotto.db`; leave them intact) and enforces configured retention limits. Returns `id`, `timestamp`, `language`, `transcription_model`, `raw_text`, `formatted_text`, `final_text` (each capped at 4,000 Unicode chars with `truncated` flag), omitting prompts, pipelines, recordings, credentials, and sensitive/non-standard model IDs.

### Inspect, preview, and draft dictionary changes

```sh
sotto dictionaries
sotto dictionaries --set development --search GitHub
sotto check --set development --text "открой гедхаб"
sotto preview --word GitHub --text "открой гедхаб" --text "у дома"
sotto preview --find "опен код" --replace OpenCode --id 123 --id 456
sotto draft --word GitHub --out /tmp/sotto-names.json
sotto draft --find "опен код" --replace OpenCode --out /tmp/sotto-rules.json
```

- `dictionaries` lists sets and terms (paginated at 100 via `--offset`; colliding personal IDs get a `personal:` prefix).
- `check` reports active term count, spelling conflicts, hint-only terms, invalid rules, and tests a single set on `--text`.
- `preview` runs the local formatter twice (saved settings vs. proposed addition) on up to 10 `--text` strings or `--id` history originals (max 16,000 chars), testing local correction only (no Whisper hints or LLM).
- `draft` writes a new standalone import JSON outside the repo (never overwrites existing files or edits `config.json`), enforcing [dictionary limits](dictionaries.md#spelling-and-limits), duplicate/conflict checks, and rejecting BOMs or legacy `mixed_vocabulary` profiles. Import the file via **Processing → Text → Dictionaries** ([Add from file](dictionaries.md#import-and-export-dictionary-sets)) or **Replacements and templates → Import** ([replacement import](dictionaries.md#import-replacement-rules)).

## JSON output and exit codes

Data commands print one UTF-8 JSON object with `"version": 1` to stdout (exit `0`). Errors print `{"version":1,"error":"<code>"}` to stderr with empty stdout (exit `2` for `usage`, exit `1` for runtime errors such as `config_unavailable`, `data_dir_required`, `history_unavailable`, `source_unavailable`, `duplicate`, `conflict`, or `mixed_vocabulary`).
