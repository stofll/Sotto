# Sotto command line

`sottoctl` is a local console tool for reviewing saved dictations and testing dictionary changes. It runs without opening Sotto, loading a speech model, sending telemetry or contacting a provider. The desktop installers do not install it or add it to PATH.

## Build and try it

Use the [pinned Rust toolchain](../rust-toolchain.toml) and the [native compiler for your platform](development.md#prerequisites). Run these commands from the repository root.

```sh
cd desktop/src-tauri
cargo build --locked -p sottoctl
./target/debug/sottoctl --help
```

The executable is `target/debug/sottoctl.exe` on Windows x64 and `target/debug/sottoctl` on macOS arm64. The commands below use the same working directory. The [agent instructions](../skills/sotto-history/SKILL.md) can be used directly from this checkout.

By default, the tool uses the current user's [settings and local database](privacy.md#where-data-is-stored). On Windows, a `portable.flag` beside **sottoctl.exe** selects the adjacent `data` folder. For a separate portable copy, pass its data folder explicitly.

Use `--data-dir DIR` once, either before or after the command, to read both `config.json` and `sotto.db` from one directory. Repeated selectors are rejected and there is no fallback to another profile. With a development override (`SOTTO_DATA_DIR` or the old `SOTTO_CONFIG_DIR`) and no portable marker, specify this directory explicitly so the database and retention settings stay together.

For an isolated trial, use a fresh directory with a UTF-8 `config.json` containing `{}`. Only `history` and `preview --id` need a database. This PowerShell example uses a temporary folder and synthetic text.

```powershell
$demo = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
Set-Content -LiteralPath (Join-Path $demo 'config.json') -Value '{}' -Encoding ASCII
./target/debug/sottoctl --data-dir $demo preview --word GitHub --text "открой гедхаб"
```

## Read history

Only run a history query for the requested period and subject. The results can contain sensitive text. An agent, terminal log or shell history may retain arguments and output even though the CLI itself works locally.

```sh
./target/debug/sottoctl history --since 7d --search "гедхаб" --limit 5
./target/debug/sottoctl history --since 24h --model gigaam-v4 --limit 10
./target/debug/sottoctl history --since 1767225600 --until 1767312000 --limit 3
```

History uses the application's read-only SQLite connection and applies retention limits before filtering. It never creates or migrates a database. Results are ordered by timestamp and then ID, newest first. An empty match returns `entries: []`.

When reading history or previewing a saved ID, [SQLite in WAL mode](https://www.sqlite.org/wal.html#read_only_databases) can create `sotto.db-wal` and `sotto.db-shm` beside an existing database. Leave these files under SQLite's control so the reader can see committed changes while Sotto is running. Dictionary inspection and previews using `--text` never open the database.

- `--since` accepts a positive whole number of rolling hours or days, or an inclusive Unix timestamp in seconds. `--until` is an exclusive Unix timestamp in seconds.
- `--model` matches the exact saved transcription model ID. `--search` matches a literal substring within any one text stage using Unicode lowercase. Both filters preserve leading and trailing spaces and reject blank values. Prompts and model IDs are excluded from text search.
- `--limit` defaults to 20 and accepts 1–100. Each text stage is limited to 4,000 Unicode characters. `truncated` indicates that any stage was shortened. Search uses the original fields before shortening.

Each entry has an `id`, a Unix `timestamp` in seconds, nullable `language` and `transcription_model`, and three distinct strings. `raw_text` is recognition output, `formatted_text` is the recorded local result before any LLM pass, and `final_text` is the saved final version. Older entries can have empty stages.

The CLI omits prompt, pipeline, recording and credential fields. It returns `null` for unexpected language tags and potentially sensitive model IDs. The model field accepts a conservative subset of IDs up to 128 ASCII bytes, including `org/Voice-v2`, `small.en` and numeric versions. IDs with colons, file extensions or recognizable key patterns are suppressed. Dictated text itself is private and can contain sensitive information.

## Inspect and test dictionaries

```sh
./target/debug/sottoctl dictionaries
./target/debug/sottoctl dictionaries --set development --search GitHub
./target/debug/sottoctl check
./target/debug/sottoctl check --set development --text "открой гедхаб"
```

`dictionaries` lists set IDs, names, activation and term counts. Built-in sets use stable IDs and a null name. Use the displayed ID with `--set` to list terms, including disabled sets. A personal ID that collides with a preset or already starts with `personal:` gets a `personal:` prefix in the CLI only. Both lists return up to 100 items with a `total`. Use `--offset 100` for the next page.

`check` reports the effective vocabulary size, spelling conflicts with the selected spelling if any, terms that only serve as recognition hints, invalid rule count and pause state. Invalid rules include repeated editor searches and literal rules that do nothing. Conflict and unsupported term lists show the first 100 items each. With `--set` and `--text` it tests that set alone, enabled or disabled, and reports matched fragments and corrections.

## Compare a change

```sh
./target/debug/sottoctl preview --word GitHub --text "открой гедхаб" --text "у дома"
./target/debug/sottoctl preview --find "опен код" --replace OpenCode --text "запусти опен код"
./target/debug/sottoctl preview --word GitHub --id 123 --id 456
```

Replace the example IDs with IDs from an authorized history query. Supply up to ten `--id` values or up to ten `--text` samples. A missing, expired or empty original stops the entire request. Inputs and outputs over 16,000 characters are rejected. Using IDs keeps the raw transcript out of shell arguments.

Each preview runs the local formatter twice on the same original, first with saved settings and then with the proposed addition. Compare `before`, `after` and `changed` for each row. Neither pass reuses the saved formatted or final version. This tests local correction only. Recognition hints, later LLM changes and unsaved editor changes are outside the preview.

Both passes use the same language selection as Sotto. An explicit dictation language, including Auto, takes priority. Otherwise the interface language is used unless the active local model requires a different language. Cloud recognition ignores the dormant local model. A paused rule list stays paused during preview.

When there are no structured rules, checking or proposing a replacement uses the editor's legacy replacement map in its import order. A word preview uses only the rules applied by live dictation. It never activates an old map.

## Prepare a draft for review

`draft` writes a new `.json` file. Choose a private destination outside the repository. These PowerShell examples use the temporary directory.

```powershell
./target/debug/sottoctl draft --word GitHub --out (Join-Path $env:TEMP 'sotto-names.json')
./target/debug/sottoctl draft --find "опен код" --replace OpenCode --out (Join-Path $env:TEMP 'sotto-rules.json')
```

The file contains only the proposed addition. The command refuses to overwrite an existing destination or write to `config.json`. Desktop settings writes are synchronized within the application process. Keeping CLI changes in separate import files lets the editor reconcile them with the current settings and any manual changes.

- `--word` previews an enabled personal term and checks the [dictionary limits](dictionaries.md#spelling-and-limits). Duplicate and spelling checks cover all personal sets, including disabled ones. A term already in a built-in set can still be added as a personal term to enable fuzzy correction. To extend your set, open **Processing → Text → Dictionaries**, then **Edit → Add from file**, review and save. [Importing a new set](dictionaries.md#import-and-export-dictionary-sets) creates a disabled set.
- `--find` with `--replace` appends a case-insensitive, literal whole-word rule with the supplied replacement spelling. Spaces and `|` are literal. Deletions and multiline templates are excluded. Existing triggers and split variants are checked even on disabled rules. Review interactions with other rules, especially regular expressions, using the preview. In **Processing → Text → Replacements and templates**, choose [Import](dictionaries.md#import-replacement-rules), review, **Add to list** and **Save**.

Terms and search triggers containing a byte-order mark (U+FEFF) are rejected. Remove it before creating a draft so the spelling stays consistent on import.

If a manually combined profile still has words in both the legacy `custom_words` list and the newer `dictionary_sets` format, word proposals stop with `mixed_vocabulary`. Saving a set in the editor clears the legacy list. Preserve those words in a personal set before importing any new terms. History queries and replacement drafts remain available.

## JSON and exit status

Data commands print one UTF-8 JSON object with `version: 1` on stdout and exit 0. Help and version are plain text. An error prints a versioned object such as `{"version":1,"error":"conflict"}` on stderr with no data on stdout. Invalid arguments exit 2 with `usage`. Other failures exit 1.

If you see `config_unavailable`, `data_dir_required` or `history_unavailable`, check the selected profile, file permissions and database compatibility. `source_unavailable` means a requested original is unavailable. For `duplicate` or `conflict`, inspect the existing set or rule before preparing another change. No command clears history or edits saved settings.
