# Dictionaries, replacements, and local cleanup

Open **Processing → Text** to configure local post-processing. Everything runs locally on a background worker with no cloud or LLM required, and the live **Preview** runs the exact same pipeline as dictation and file transcription.

## Dictionaries vs. replacement rules

- **Dictionaries** (**Dictionaries**) store names, brands, and specialist terms. Sotto matches distorted recognition fragments conservatively (via reviewed variants or phonetic similarity) and sends enabled terms as recognition hints to Whisper and Qwen3.
- **Replacements and templates** (**Replacements and templates**) perform exact substitutions (`word`, `phrase`, `contains`, or Rust `regex`) and always take priority over dictionaries and automatic cleanup. Use them for fixed conversions, ordinary words that dictionaries deliberately preserve, or multiline reusable blocks (**Templates**, which preserve line breaks/indentation and skip auto-capitalization and trailing periods).

Rules and templates execute in one sequential list (**Order** tab). New `word`/`phrase` rules support `|` to separate search variants (`кубер | кубернетес`; toggle per rule via **⋯ → Options → Split on |**). **Word** mode handles punctuation terms like `C++` when bounded by non-word characters; **Case** (`preserve_case`) matches `ALPHA`/`Alpha`/`alpha`.

## Built-in and personal dictionary sets

Built-in sets (**Development**, **AI and voice**, **Apps and work**) are read-only and ship disabled by default (inspect any set by clicking its name; **Check a word** tests that set alone, enabled or not). Built-in terms correct only through reviewed recognition variants so ambiguous ordinary words (such as «мета», «клод», «курсор», «обсидиан») stay untouched.

Use **Create** or **Create copy** (to customize a built-in set safely across app updates). New sets and copies save disabled; toggle their switch to activate. Personal terms support both reviewed variants and conservative fuzzy matching. Multiple enabled sets merge cleanly without order-dependent behavior; if enabled personal sets contain different casings of the same term, Sotto asks you to pick one explicit spelling before saving.

## Import and export dictionary sets

- **Import** creates a new disabled draft from UTF-8 `.txt` (max 2 MiB, one term per line, commas/spaces inside a term preserved, exact duplicates skipped) or `.json` (max 16 MiB). **Edit → Add from file** merges into an existing personal set's draft. Nothing persists until **Save**.
- **Export** saves any built-in or personal set in the versioned schema below (local IDs, enabled state, and spelling choices are never exported; unknown fields are rejected on import):

```json
{
  "version": 1,
  "name": "Imaging terms",
  "description": "Terms used in reports",
  "words": ["FLAIR", "МР-ангиография", "Claude Code"]
}
```

## Import replacement rules

**Import** accepts `{"replacement_rules": [...]}`, a bare JSON array of rule objects, or a legacy `{"find": "replace"}` map (UTF-8 JSON, max 2 MiB). Required fields: non-empty `find` and string `replace` (empty string deletes the match). Optional defaults: `match: "word"`, `enabled: true`, `case_sensitive: false`, `preserve_case: false`, `kind: "rule"` (`"template"` for multiline templates), `split_variants: false`.

All rules (including disabled ones) are validated with Rust's regex compiler before entering the draft; invalid files cannot be partly applied. Exact duplicates are skipped; conflicting search+mode keys let you keep existing or replace in-place (preserving rule position). If saved settings changed while you hold an unsaved draft, Save is blocked — export the draft, reload, and re-import to reconcile conflicts.

## Spelling and limits

- **Limits:** max 128 characters and 8 words per new/edited user term; max **5,000** distinct active user terms across enabled personal sets (case-insensitive; built-in sets do not count). Disabled sets may store more. The budget bounds local fuzzy-matching cost ([benchmarks.md](benchmarks.md#user-dictionary-scaling)). Existing oversized dictionaries stay readable until reduced.
- **Priority & protection:** explicit replacement rules > user terms > built-in terms. Backtick code spans/fences, URLs, emails, paths, and dotted technical names (`Cargo.toml`) stay protected from automatic cleanup and fuzzy matching.
- **Matching constraints:** fuzzy matching never overwrites valid Russian spelling-dictionary words, never absorbs function words at phrase edges, preserves Russian inflections on Cyrillic and Latin stems, leaves ambiguous ties unchanged, and requires exact phonetic matches for 4-character non-acronym terms. Terms too short for local correction are flagged in the editor but still stored for Whisper hints. Exact reviewed aliases and edge-case rules are defined in `desktop/src-tauri/src/formatter/` and covered by `tests/fixtures/formatter/cases.json`.
- **Hints vs. correction:** Whisper tokenizes its prompt within a finite context window (and Qwen3 caps hints at 1,024 UTF-8 bytes), while GigaAM and other Sherpa models do not consume vocabulary prompts (Sherpa transducer biasing requires slower `modified_beam_search` and `bpe.vocab`, which upstream Parakeet/Nemotron exports do not ship). Always test recognition hints with real audio, not just text preview.

## Local spelling, punctuation, and paragraphs

Comma and space cleanup run whenever **Cleanup** is on. Turning **Cleanup** off disables both steps. Dictionaries and explicit replacements remain active.

If incidental cleanup empties the entire transcript, dictation and file delivery keep the raw text; explicit deletion rules, silence hallucinations, and ellipsis-only / punctuation-only inputs deliberately produce an empty result.

- **Sentence style (`Aa` / `aa`):** `aa` lowercases an ordinary sentence-initial capital (preserving acronyms, mixed-case terms, and code). Both `Aa` and `aa` trim a trailing period (preserving `?`, `!`, ellipses, abbreviations, and code).
- **Correct spelling (Russian, on by default):** offline Hunspell dictionary (`desktop/src-tauri/resources/spelling/SOURCES.md`), active only when dictation language is explicitly **Russian** (skipped on **Auto**). Repairs only unambiguous single-edit mechanical typos (repeated letters, ≥7-letter transpositions, trailing «э», missing hyphens in «кое-»/«-то»/«-либо»/«-нибудь», and a small reviewed exception list), bounded to 4–24 letter words and 128 unknown words per pass.
- **Remove pause ellipses (off by default):** converts `...`/`…` to a space mid-phrase or a period before a capitalized same-alphabet word, while preserving code, paths, and numeric ranges (`1...5`).
- **Split text into paragraphs (off by default):** heuristic sentence grouping (~250 chars / 2+ sentences or ~180 chars / 4+ sentences, ≥60 chars in the last paragraph); avoid when dictating into single-line fields or terminals. **Split long sentences** is a separate off-by-default conjunction heuristic.
- **Numbers, dimensions, formulas, and punctuation removal:** see [Numbers and punctuation](dictation-formatting.md).

## Verbal tics

Under **Processing → Text → Cleanup**, **Remove verbal tics** deletes filler words rather than respelling them. Open **List** to toggle individual words inside built-in language sets (Russian is on by default, excluding ambiguous words like «как бы» and «в общем»; English is off by default because `like`/`well`/`right` are common words) or add custom words/phrases that apply across all languages.

**Remove hesitations and repeats** removes filler sounds and word/phrase loops while preserving negator-to-positive restarts, single letters (`а`, `о`, `и`, `м`), units (`35 мм`), abbreviations (`н. э.`), and protected code. Russian hesitation sounds apply in any dictation; English hesitation sounds (`uh`, `umm`, `hmm`) apply only when dictation language is explicitly **English** (not **Auto**, to avoid German/Dutch words like `er`/`um`).
