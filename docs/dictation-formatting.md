# Numbers, dimensions and punctuation

Open **Processing → Text** and expand **Cleanup** to choose local formatting. **Russian numbers as digits**, **Format dimensions** and **Formula dictation** are independent, off-by-default options. They operate on recognized text locally. Dictation, file transcription and the local text preview use the same formatter.

For a first Russian measurement test, select Russian as the dictation language, enable **Cleanup**, **Russian numbers as digits** and **Format dimensions**, then choose the punctuation mode you want. Test in the text preview before using the settings in another application's input field. The number parser also accepts **Auto**; an explicit different language leaves its input unchanged.

## Russian numbers as digits

This option converts complete cardinal expressions, signed values and explicit decimal phrases. It abbreviates a recognized measurement unit following the value without changing the unit or rescaling the number.

| Recognized text | Local result before sentence styling |
| --- | --- |
| `тридцать пять миллиметров` | `35 мм` |
| `одна тысяча двести тридцать четыре` | `1234` |
| `восемь целых пять десятых миллиметра` | `8,5 мм` |
| `ноль запятая ноль пять миллиграмма` | `0,05 мг` |
| `0, запятая, 0, 0, 8` | `0,008` |
| `+1, запятая, 01 см` | `+1,01 см` |
| `минус ноль запятая пять` | `-0,5` |
| `8,8 мм` | `8,8 мм` |

Supported cardinal scales are thousands, millions and billions. Spoken decimal denominators cover tenths, hundredths and thousandths. After an explicit `запятая`, fractional digits can be written out or appear as digits. The formatter accepts joined forms such as `запятая008` and recognizer commas around the spoken marker. When the fractional sequence starts with a zero, it also keeps repeated single digits across comma pauses. Repetition cleanup preserves digit sequences after cues such as `код`, `телефон`, `версия` and `релиз`, including «релиз новый ноль четыре четыре» and «релиз, ноль четыре четыре». Both fours are retained without guessing version separators. Recognized units include millimetres, centimetres, metres, micrometres, milligrams, micrograms, grams, kilograms, millilitres, litres and percentages.

This is a strict grammar, not a general language model. Unsupported case forms, ordinals, incomplete fractions, mixed or malformed numeric phrases, and expressions such as `два с половиной` stay as recognized. It does not infer a date, rewrite a telephone number, convert units or repair a value that the recognizer omitted. For example, `двадцать третьего` remains words instead of becoming an incorrect partial number.

## Dimensions

**Format dimensions** handles two or three non-negative axes separated by an explicit `на`, `х`, `x` or `×`, and writes the separator as Cyrillic `х`. A length unit at the end, or an immediately preceding cue such as `размерами`, is required. If recognition joins `на` to the following value, Sotto also accepts forms such as `8 на8 мм` with an explicit length unit. Compact identifiers such as `8x8мм` stay unchanged. This option parses the numbers inside a dimension even when general number conversion is off.

| Recognized text | Local result before sentence styling |
| --- | --- |
| `размерами тридцать пять на тридцать пять миллиметров` | `размерами 35 х 35 мм` |
| `восемь на восемь на три миллиметра` | `8 х 8 х 3 мм` |
| `размеры корпуса: 18 на 7, на 4 см` | `размеры корпуса: 18 х 7 х 4 см` |
| `47, на 35 мм` / `47 на 35, мм` | `47 х 35 мм` |
| `8,8 на 3,5 мм` | `8,8 х 3,5 мм` |
| `8 на8 мм` | `8 х 8 мм` |
| `размеры восемь на восемь` | `размеры 8 х 8` |
| `8,8 мм` | `8,8 мм` |
| `8/8 мм` | `8/8 мм` |
| `перешли с 5 на 8 мм` | `перешли с 5 на 8 мм` |
| `перешли с 5 на 8 на 10 мм` | `перешли с 5 на 8 на 10 мм` |
| `размер 0 запятая007 на 2 мм` | `размер 0,007 х 2 мм` |
| `умножить восемь на восемь` with only dimensions enabled | unchanged |

Recognizer pause commas between axes or immediately before a final length unit (`47, на 35 мм`, `47 на 35, мм`, `47 на, 35 мм`) are accepted when a single length unit ends the chain. Comparative deltas such as `узел 5, на 2 мм, меньше`, offsets such as `метка 47, на 35 мм от края`, ranges such as `от 2 до 5, на 2 мм`, four axes, mixed units such as `8 на 8, мм, на 8 см`, a missing final unit after an intermediate unit, negative dimensions and unsupported numeric phrases retain their original structure. If general number conversion is also enabled, independently valid numerical values can still become digits while their original separators and units remain.

`8,8 мм` denotes a decimal, and slash notation such as `8/8 мм` can denote a fraction. Sotto preserves these written values, including when a preceding word mentions a size. Inspect the raw recognition text in history when a dimension or fractional digit is missing.

## Formula dictation

Turn on **Formula dictation** under **Cleanup** with Russian or Auto as the dictation language. Sotto writes spoken operators and their numeric operands as a formula without evaluating it. The switches for numbers and dimensions can be set independently. A line containing only a formula is written without a final period.

| Recognized text | Local result before sentence styling |
| --- | --- |
| `два плюс два` | `2 + 2` |
| `два умножить на три` | `2 × 3` |
| `8 на 8` | `8 × 8` |
| `минус пять минус два` | `-5 − 2` |
| `шесть поделить на два получается три` | `6 ÷ 2 = 3` |
| `2 × 3, поделить на 50` | `2 × 3 ÷ 50` |
| `три четверти` | `3/4` |
| `3/4 плюс одна вторая` | `3/4 + 1/2` |

A bare `на` becomes multiplication only in a standalone expression. With **Format dimensions** on, `8 на 8 мм` and `размер 8 на 8` retain the dimension separator `х`. Ordinary phrases such as `перешли с 5 на 8` retain their words and meaning.

The parser accepts `делить на`, `поделить на` and `разделить на`, including a recognition comma before a spoken multiplication or division. `Получается` writes an equals sign when a complete numeric expression precedes it and a numeric operand follows. Fractions with spoken denominators from two to nine work as standalone expressions or as operands, as do written fractions such as `3/4`. Explicit decimal phrases use the existing decimal grammar.

**Remove hesitations and repeats** collapses consecutive copies of a standalone sign, such as `6 + + 2` → `6 + 2` and `6 ÷ ÷ 2` → `6 ÷ 2`. A sign attached to a value stays in place, as in `6 − −2`.

With formula dictation on, both punctuation removal modes put adjacent formulas on separate lines when the recognizer separated them with sentence punctuation. For example, `два плюс два. восемь на восемь` becomes `2 + 2` and `8 × 8` on separate lines.

## Punctuation policy

The **Punctuation** selector is separate from sentence capitalization. It removes punctuation from recognized text locally; it does not switch off punctuation inside the speech model.

| Mode | Behavior |
| --- | --- |
| **Automatic** | Keeps the existing cleanup, sentence style and optional sentence/paragraph splitting. |
| **No periods, ? or !** | Removes ordinary sentence periods, question marks, exclamation marks and ellipses. Keeps commas, colons and semicolons. |
| **No punctuation** | Also removes prose commas, colons, semicolons, quotation marks and detached prose dashes. |

Both removal modes preserve decimal separators, times and ratios, numeric ranges and signs, common abbreviation periods and initials, hyphens within words, apostrophes within names or contractions, and brackets that may carry mathematical grouping. Backtick code, links, email addresses, paths and dotted technical names stay protected. These protections are conservative; the setting is not a parser for every notation or programming language.

Punctuation cleanup preserves existing line breaks within the text, including breaks immediately before punctuation. Automatic sentence splitting, automatic paragraph grouping and the final-period step do not run in a removal mode, so they cannot put sentence breaks back. The casing control becomes **Aa / aa**. In **aa** mode, ordinary Russian words after a removed sentence break are also lowercased using the bundled dictionary, while recognized Russian proper names, acronyms, initials, mixed-case terms and Latin words keep their case. For ambiguous spellings such as `Вера` and `Лев`, the formatter keeps the original capital letter. The dictionary cannot distinguish every name from a common noun. Returning to **Automatic** restores the previously selected final-period preference.

Under **Cleanup**, the opt-in **Spoken “точка” period command** switch (off by default, active for Russian and Auto) turns a standalone spoken «точка» into a literal period and capitalizes the following word even when punctuation removal is active. The command overrides nearby sentence marks from the recognizer. For example, `готово? точка следующий раздел` becomes `Готово. Следующий раздел.` with automatic capitalization and a final period. Common phrases such as «болевая точка», «точка зрения» and «точка фиксации» stay unchanged.

An input made entirely of removable punctuation deliberately becomes empty, including in dictation and file transcription. Switching **Cleanup** off disables these new automatic options, while dictionary correction and explicitly enabled replacements retain their existing independent behavior.

## Replacements and optional LLM processing

An enabled replacement rule protects its actual input matches from local number and punctuation processing. Replacement output is applied after these automatic steps, so a local rule can explicitly supply punctuation. Paused, disabled or invalid rules do not protect matches. See [Dictionaries and replacements](dictionaries.md) for importing and managing those rules.

When optional LLM processing is enabled for dictation, files or history retries, accepted answers pass through the chosen punctuation-removal policy as a final step. A delayed answer uses the settings captured when its request began. This final policy can also remove punctuation that a replacement supplied earlier. The separate AI prompt-testing tools continue to show the AI's result rather than applying the local dictation policy.

The LLM fidelity check compares signed decimal values, explicit dimension shapes, and recognized measurements, including ranges and compound units. It rejects changes such as `−1,5 → 1,5`, `1,5 мл/ч → 1,5 мл/мин`, `1–5 ЕД → 15 ЕД` or `с 5 на 8 мм → с 5 х 8 мм`. It also rejects added measurements or dimensions that lack a counterpart in the input. Sotto can recognize spoken equivalents in Russian. Equivalent decimal separators, supported unit spellings and nonbreaking spaces are accepted. The check accepts equivalent dimensions such as `размерами с 12 на 7 на 2 см → размерами с 12 х 7 х 2 см` and `размер восемь на 8 мм → размер 8 х 8 мм`. A rejected answer falls back to the local text and remains visible as a rejected variant in history.

## Testing a new configuration

1. Use the local preview with the examples above, including both `8,8 мм` and `восемь на восемь миллиметров`. Confirm the two meanings remain distinct.
2. Test each number switch separately, then together. Verify that disabling **Cleanup** restores the recognized text apart from active dictionaries and explicit replacements.
3. Try all punctuation modes with a decimal, a time, a URL, an abbreviation and backtick code. Check the final-period and casing choices after switching back to **Automatic**.
4. Dictate the same short examples on the target operating system and inspect raw, locally formatted and final text in history. Recognition accuracy, clipboard delivery and native UI behavior require this real application check.
5. If an LLM is configured, check accepted output and history retry. An answer that changes the shape of a measurement should keep the local text with a number-change fallback reason.
