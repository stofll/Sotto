# Numbers, dimensions, and punctuation

Under **Processing → Text → Cleanup**, **Russian numbers as digits**, **Format dimensions**, **Formula dictation**, and **Spoken "точка" period command** are independent off-by-default options active for **Russian** and **Auto** dictation languages. They run locally in dictation, file transcription, and the text preview.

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

**Spoken "точка" period command** turns standalone spoken «точка» into a literal `.` and capitalizes the next word even in removal modes, while leaving idioms like «точка зрения» unchanged.

## Replacements and optional LLM fidelity

Enabled replacement rules protect their matches from number/punctuation steps and run afterward ([Dictionaries](dictionaries.md)). When optional LLM formatting is active, accepted LLM output passes through the chosen punctuation-removal mode last.

The LLM fidelity check verifies signed decimals, measurements, ranges, compound units, and dimension shapes (accepting spoken/symbol equivalents like `12 на 7 на 2 см → 12 х 7 х 2 см`, while rejecting altered values or units such as `−1,5 → 1,5` or `мл/ч → мл/мин`). Rejected answers fall back to local text and remain inspectable under **History → LLM variant**.
