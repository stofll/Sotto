# Numbers, dimensions, and punctuation

Under **Processing → Text → Cleanup**, **Russian numbers as digits**, **Format dimensions**, **Formula dictation**, and **Spoken punctuation** are independent off-by-default options active for **Russian** and **Auto** dictation languages. They run locally in dictation, file transcription, and the text preview.

## Russian numbers as digits

Converts complete spoken cardinals (up to billions), signed values, explicit decimal phrases (tenths/hundredths/thousandths or `запятая` + digits), and abbreviates trailing units (`мм`, `см`, `м`, `мкм`, `мг`, `мкг`, `г`, `кг`, `мл`, `л`, `%`).

| Recognized text | Local result |
| --- | --- |
| `тридцать пять миллиметров` | `35 мм` |
| `восемь целых пять десятых миллиметра` | `8,5 мм` |
| `ноль запятая ноль пять миллиграмма` | `0,05 мг` |
| `0, запятая, 0, 0, 8` / `+1, запятая, 01 см` | `0,008` / `+1,01 см` |
| `минус ноль запятая пять` | `-0,5` |

This is a strict grammar: ordinals (`двадцать третьего`), unsupported cases, `два с половиной`, dates, and phone numbers stay unchanged. Repetition cleanup preserves repeated digits after cues like `код`, `телефон`, `версия`, and `релиз`.

## Dimensions

**Format dimensions** formats 2–3 non-negative axes separated by `на`/`х`/`x`/`×` using Cyrillic `х`, requiring either a trailing length unit or a preceding cue like `размерами` (works even when general number conversion is off).

| Recognized text | Local result |
| --- | --- |
| `размерами тридцать пять на тридцать пять миллиметров` | `размерами 35 х 35 мм` |
| `восемь на восемь на три миллиметра` | `8 х 8 х 3 мм` |
| `47, на 35 мм` / `8 на8 мм` | `47 х 35 мм` / `8 х 8 мм` |
| `размеры восемь на восемь` | `размеры 8 х 8` |
| `8,8 мм` / `8/8 мм` / `перешли с 5 на 8 мм` | unchanged |

Comparative deltas (`на 2 мм меньше`), offsets, ranges (`от 2 до 5`), 4+ axes, mixed units, negative values, and compact identifiers (`8x8мм`) stay untouched.

## Formula dictation

Writes spoken operators and numeric operands (including decimals and fractions with denominators 2–9) without evaluating them, omitting a trailing period on standalone formula lines:

| Recognized text | Local result |
| --- | --- |
| `два плюс два` / `минус пять минус два` | `2 + 2` / `-5 − 2` |
| `два умножить на три` / `8 на 8` | `2 × 3` / `8 × 8` |
| `шесть поделить на два получается три` | `6 ÷ 2 = 3` |
| `3/4 плюс одна вторая` | `3/4 + 1/2` |

Bare `на` becomes `×` only in standalone expressions (when **Format dimensions** is on, `8 на 8 мм` keeps `х`). Adjacent sentence-separated formulas are placed on separate lines when punctuation removal is active.

## Punctuation policy

The **Punctuation** selector strips punctuation locally after recognition (it does not alter the speech model):

| Mode | Behavior |
| --- | --- |
| **Automatic** | Keeps normal cleanup, sentence style, and optional sentence/paragraph splitting. |
| **No periods, ? or !** | Strips sentence-ending `.`, `?`, `!`, and ellipses; keeps commas, colons, and semicolons. |
| **No punctuation** | Also strips prose commas, colons, semicolons, quotes, and detached dashes. |

Removal modes preserve decimals, times/ratios, numeric ranges, abbreviations/initials, word hyphens, apostrophes, brackets, line breaks, and protected code/URLs/paths, and skip sentence/paragraph splitting. In **aa** casing mode, ordinary Russian words after removed sentence breaks are lowercased using the bundled dictionary (preserving proper names, acronyms, and ambiguous names like `Вера`/`Лев`).

## Spoken punctuation (unreleased)

**Spoken punctuation** expands the **Spoken "точка" period command** setting. If you already enabled it, all six Russian commands will work after updating. Say a command by itself to insert a single sign at the cursor, or include it at the start or inside a phrase.

| Say | Sign | Example with automatic punctuation off |
|---|---|---|
| точка | `.` | `готово точка далее` → `готово. Далее` |
| запятая | `,` | `запятая но завтра дождь` → `, но завтра дождь` |
| двоеточие | `:` | `вывод двоеточие норма` → `вывод: норма` |
| точка с запятой | `;` | `слева точка с запятой справа` → `слева; справа` |
| дефис | `-` | `север дефис запад` → `север-запад` |
| тире | `—` | `результат тире норма` → `результат — норма` |

The local formatter keeps spoken signs in all punctuation modes. Only a spoken period capitalizes the next sentence within the recording. The last of several adjacent commands wins. Sotto preserves quoted names, common expressions such as «точка зрения», and decimals handled by **Russian numbers as digits**. A new recording leaves text already in the editor untouched, including any previous trailing space.

With **Russian numbers as digits**, a trailing command can follow a decimal (`ноль запятая ноль ноль пять запятая далее` → `0,005, далее`). If a model drops the separator, try `одна целая пять десятых` for `1,5` or `ноль целых ноль пять` for `0,05`. Always check the value and unit. From `15 мм` alone Sotto cannot tell whether you said `15` or `1,5`.

With voice punctuation enabled in Russian or Auto, TinyASR EN/RU/UK and Nemotron retry an empty result once for recordings up to two seconds long. Only a standalone punctuation command can replace the empty result. The retry runs locally after recording stops. It leaves the original audio and the live preview unchanged.

An entire recording or file containing just one spoken punctuation command skips automatic LLM formatting. For a semicolon alone, Sotto also accepts `точка запятой` when the recognizer drops `с`. Phrases containing other text still follow the selected LLM profile and its output punctuation policy.

## Replacements and optional LLM fidelity

Enabled replacement rules protect their matches from number/punctuation steps and run afterward ([Dictionaries](dictionaries.md)). When optional LLM formatting is active, accepted LLM output passes through the chosen punctuation-removal mode last.

The LLM fidelity check verifies signed decimals, measurements, ranges, compound units, and dimension shapes (accepting spoken/symbol equivalents like `12 на 7 на 2 см → 12 х 7 х 2 см`, while rejecting altered values or units such as `−1,5 → 1,5` or `мл/ч → мл/мин`). Rejected answers fall back to local text and remain inspectable under **History → LLM variant**.
