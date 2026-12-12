use serde_json::{json, Value};
use sotto_lib::formatter::{
    apply_replacement_rules, format_transcription_with_config_value, format_with_config_value,
    preview_format,
};

fn assert_pipeline(config: &Value, input: &str, expected: &str) {
    assert_eq!(format_with_config_value(config, input), expected);
    assert_eq!(
        format_transcription_with_config_value(config, input),
        expected
    );
    assert_eq!(preview_format(input, config).unwrap().formatted, expected);
    assert_eq!(format_with_config_value(config, expected), expected);
}

#[test]
fn russian_formula_dictation_writes_operators_without_evaluating() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true
    }});
    for (input, expected) in [
        ("два плюс два", "2 + 2"),
        ("Два плюс два.", "2 + 2"),
        ("два умножить на три", "2 × 3"),
        ("8 на 8", "8 × 8"),
        ("минус пять минус два", "-5 − 2"),
        ("-5 плюс два", "-5 + 2"),
        ("пять плюс -2", "5 + -2"),
        ("5 × −3,5 плюс +2", "5 × −3,5 + +2"),
        ("2+3 плюс четыре", "2 + 3 + 4"),
        ("2−3 плюс четыре", "2 − 3 + 4"),
        ("Шесть разделить на два равно три", "6 ÷ 2 = 3"),
        ("Два плюс три умножить на четыре", "2 + 3 × 4"),
        ("Два плюс два плюс два плюс два", "2 + 2 + 2 + 2"),
        ("Ноль запятая пять плюс два", "0,5 + 2"),
        ("Ноль запятая девять девять плюс один", "0,99 + 1"),
        ("Запиши два плюс три", "Запиши 2 + 3."),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn division_accepts_recognizer_pauses_and_mixed_notation() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true
    }});
    for (input, expected) in [
        ("2 × 3, поделить на 50", "2 × 3 ÷ 50"),
        ("2×3,разделить на 50", "2 × 3 ÷ 50"),
        ("Два умножить на три, поделить на пятьдесят", "2 × 3 ÷ 50"),
        ("6 поделить на 2", "6 ÷ 2"),
        ("6 делить на 2", "6 ÷ 2"),
        ("6 поделить на 2 получается 3 + 2", "6 ÷ 2 = 3 + 2"),
        ("6 ÷ 2, получается три", "6 ÷ 2 = 3"),
        (
            "6 поделить на 2, получается удобно",
            "6 ÷ 2, получается удобно.",
        ),
        ("Купил два, плюс три яблока", "Купил два, плюс три яблока."),
        ("6 получается 2", "6 получается 2."),
        ("Время 6:20, поделить на 2", "Время 6:20, поделить на 2."),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn formula_dictation_preserves_exact_ordinary_fractions() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true
    }});
    for (input, expected) in [
        ("Три четверти", "3/4"),
        ("Одна вторая", "1/2"),
        ("Две третьих", "2/3"),
        ("Пять восьмых", "5/8"),
        ("Минус три четверти", "-3/4"),
        ("Три четверти плюс одна вторая", "3/4 + 1/2"),
        ("3/4 плюс два", "3/4 + 2"),
        ("-3/4 плюс одна вторая", "-3/4 + 1/2"),
        ("Два плюс 3/4", "2 + 3/4"),
        ("2,5 плюс три четверти", "2,5 + 3/4"),
        ("Три четверти мм", "Три четверти мм."),
        ("3/4 мм", "3/4 мм."),
        ("Две третьих части", "Две третьих части."),
        ("Три вторая", "Три вторая."),
        ("Дата 1/2/2026", "Дата 1/2/2026."),
        ("`3/4 плюс два`", "`3/4 плюс два`"),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn formula_dictation_preserves_dimensions_and_prose() {
    let mut config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true,
        "normalize_dimensions": true,
        "normalize_russian_numbers": true,
        "punctuation_mode": "none"
    }});
    for (input, expected) in [
        ("8 на 8 мм", "8 х 8 мм"),
        ("Размер 8 на 8", "Размер 8 х 8"),
        ("Перешли с 5 на 8", "Перешли с 5 на 8"),
        (
            "На участке 8 на 8 растёт трава",
            "На участке 8 на 8 растёт трава",
        ),
        ("Плюс пять градусов", "+5 градусов"),
        ("2 плюс два с половиной", "2 плюс два с половиной"),
        ("`2 плюс 2` в примере", "`2 плюс 2` в примере"),
    ] {
        assert_pipeline(&config, input, expected);
    }
    config["text_formatting"]["normalize_formulas"] = json!(false);
    assert_pipeline(&config, "8 на 8", "8 на 8");
    config["text_formatting"]["normalize_formulas"] = json!(true);
    config["text_formatting"]["enabled"] = json!(false);
    assert_pipeline(&config, "8 на 8", "8 на 8");
    config["text_formatting"]["enabled"] = json!(true);
    config["language"] = json!("en");
    assert_pipeline(&config, "8 на 8", "8 на 8");
    config["language"] = json!("auto");
    assert_pipeline(&config, "8 на 8", "8 × 8");
}

#[test]
fn removal_modes_override_final_period_and_keep_numeric_notation() {
    let long_sentence = "Сначала мы осмотрели все детали и сверили размеры с чертежом потом аккуратно сложили инструменты и закрыли мастерскую до следующей смены";
    let mut split_config = json!({"language": "ru", "text_formatting": {
        "split_sentences": true,
        "final_punctuation": true
    }});
    assert!(format_with_config_value(&split_config, long_sentence).contains(". Потом "));
    for mode in ["no_sentence_breaks", "none"] {
        split_config["text_formatting"]["punctuation_mode"] = json!(mode);
        assert_pipeline(&split_config, long_sentence, long_sentence);
    }

    for (mode, expected) in [
        (
            "no_sentence_breaks",
            "Размеры: 8,8 мм Затем, возможно Проверим",
        ),
        ("none", "Размеры 8,8 мм Затем возможно Проверим"),
    ] {
        let config = json!({"language": "ru", "text_formatting": {
            "punctuation_mode": mode,
            "split_sentences": true,
            "split_paragraphs": true,
            "final_punctuation": true
        }});
        assert_pipeline(
            &config,
            "Размеры: 8,8 мм. Затем, возможно... Проверим?",
            expected,
        );
    }
}

#[test]
fn punctuation_cleanup_preserves_existing_line_breaks() {
    for (mode, comma, period) in [
        ("automatic", ", ", ". "),
        ("no_sentence_breaks", ", ", ""),
        ("none", "", ""),
    ] {
        let config = json!({"language": "ru", "text_formatting": {
            "punctuation_mode": mode,
            "capitalize_sentences": false,
            "final_punctuation": false
        }});
        for line_break in ["\n", "\r\n", "\u{2028}", "\u{2029}"] {
            assert_pipeline(
                &config,
                &format!("первая строка{line_break}, вторая строка{line_break}. третья строка"),
                &format!("первая строка{line_break}{comma}вторая строка{line_break}{period}третья строка"),
            );
        }
        let trailing_comma = if mode == "none" { "" } else { "," };
        assert_pipeline(
            &config,
            "первая строка,\n, вторая строка",
            &format!("первая строка{trailing_comma}\n{comma}вторая строка"),
        );
    }
}

#[test]
fn removal_modes_have_an_independent_casing_choice_and_allow_empty_output() {
    let mut config = json!({"language": "ru", "text_formatting": {
        "punctuation_mode": "none",
        "capitalize_sentences": false,
        "final_punctuation": true
    }});
    assert_pipeline(&config, "Размеры: 8,8 мм. Готово!", "размеры 8,8 мм готово");
    assert_pipeline(
        &config,
        "Очаг в левой доле. Следующей проблемой является отек. Москва и МРТ и FLAIR.",
        "очаг в левой доле следующей проблемой является отек Москва и МРТ и FLAIR",
    );
    assert_pipeline(&config, ".,?!…", "");
    config["text_formatting"]["enabled"] = json!(false);
    assert_pipeline(
        &config,
        "Размеры: 8,8 мм. Готово!",
        "Размеры: 8,8 мм. Готово!",
    );
}

#[test]
fn replacement_matches_keep_priority_over_local_punctuation() {
    let config = json!({"language": "ru", "text_formatting": {
        "punctuation_mode": "none",
        "capitalize_sentences": false
    }, "replacement_rules": [{
        "find": "имя:пример", "replace": "Name:Example", "match": "phrase"
    }, {
        "find": "знак вопроса", "replace": "?", "match": "phrase"
    }]});
    // Explicit outputs are not recursively processed inside one local pass.
    let input = "имя:пример. знак вопроса";
    assert_eq!(format_with_config_value(&config, input), "Name:Example ?");
    assert_eq!(
        format_transcription_with_config_value(&config, input),
        "Name:Example ?"
    );
    assert_eq!(
        preview_format(input, &config).unwrap().formatted,
        "Name:Example ?"
    );
}

#[test]
fn numeric_sentence_start_does_not_capitalize_dimensions_or_units() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_russian_numbers": true,
        "normalize_dimensions": true
    }});
    assert_pipeline(&config, "тридцать пять на тридцать пять мм", "35 х 35 мм.");
    assert_pipeline(&config, "пять миллиграммов", "5 мг.");
    assert_pipeline(&config, "один. следующий пункт", "1. Следующий пункт.");
}

#[test]
fn dimension_formatting_preserves_transitions_between_values() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_russian_numbers": true,
        "normalize_dimensions": true
    }});
    for (input, expected) in [
        ("перешли с 5 на 8 мм", "Перешли с 5 на 8 мм."),
        ("сменили со 100 на 120 мм", "Сменили со 100 на 120 мм."),
        ("перешли с 5,5 на 8,5 мм", "Перешли с 5,5 на 8,5 мм."),
        ("перешли с 5 на8 мм", "Перешли с 5 на8 мм."),
        ("перешли с 5 на 8 на 10 мм", "Перешли с 5 на 8 на 10 мм."),
        (
            "область размерами с 12 на 7 на 2 см",
            "Область размерами с 12 х 7 х 2 см.",
        ),
        ("взяли деталь 5 на 8 на 3 мм", "Взяли деталь 5 х 8 х 3 мм."),
        (
            "область размерами с 12 на7 на2 см",
            "Область размерами с 12 х 7 х 2 см.",
        ),
        ("взяли корпус с 5 × 8 мм", "Взяли корпус с 5 х 8 мм."),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn duplicate_removal_preserves_code_digits_before_operator_words() {
    for formulas in [true, false] {
        let config = json!({"language": "ru", "text_formatting": {
            "normalize_formulas": formulas,
            "normalize_russian_numbers": true
        }});
        for input in ["Код 4 4 4 плюс 4.", "Телефон 0 0 7 плюс 1."] {
            assert_pipeline(&config, input, input);
        }
    }
}

#[test]
fn filler_removal_preserves_millimetres_after_a_pause() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true
    }});
    for input in [
        "Толщина 3/4, мм умножить на 2.",
        "Толщина три четверти, мм умножить на 2.",
    ] {
        assert_pipeline(&config, input, input);
    }
    assert_pipeline(&config, "3/4, ммм, умножить на 2.", "3/4 × 2");
    let mut config = config;
    config["text_formatting"]["punctuation_mode"] = json!("none");
    assert_pipeline(&config, "Толщина 3/4, мм.", "Толщина 3/4 мм");
}

#[test]
fn duplicate_removal_collapses_repeated_math_signs() {
    for formulas in [true, false] {
        let mut config = json!({"language": "ru", "text_formatting": {
            "normalize_formulas": formulas,
            "capitalize_sentences": false,
            "final_punctuation": false
        }});
        for sign in ["+", "-", "−", "*", "×", "/", "÷", "=", "^"] {
            assert_pipeline(
                &config,
                &format!("6 {sign} {sign} 2"),
                &format!("6 {sign} 2"),
            );
        }
        assert_pipeline(&config, "6 × × × 2", "6 × 2");
        assert_pipeline(&config, "6 / / −2", "6 / −2");
        for input in [
            "6 − −2",
            "6 + +2",
            "6 − (−2)",
            "\x606 ÷ ÷ 2\x60",
            "diff / /",
        ] {
            assert_pipeline(&config, input, input);
        }
        config["text_formatting"]["remove_duplicates"] = json!(false);
        assert_pipeline(&config, "6 + + 2", "6 + + 2");
    }
}

#[test]
fn duplicate_removal_respects_line_breaks_between_signs() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_formulas": true,
        "final_punctuation": false
    }});
    for line_break in ["\n", "\r\n", "\r", "\u{2028}", "\u{2029}"] {
        let input = format!("6 +{line_break}+ 2");
        assert_pipeline(&config, &input, &input);
    }
}

#[test]
fn removing_sentence_punctuation_keeps_formula_boundaries() {
    for mode in ["no_sentence_breaks", "none"] {
        let config = json!({"language": "ru", "text_formatting": {
            "normalize_formulas": true,
            "punctuation_mode": mode
        }});
        assert_pipeline(
            &config,
            "6 поделить на два равно три. Два плюс два.",
            "6 ÷ 2 = 3\n2 + 2",
        );
        assert_pipeline(&config, "3/4 × 2? 8 × 8.", "3/4 × 2\n8 × 8");
        assert_pipeline(&config, "6 ÷ 2.\n\n2 + 2.", "6 ÷ 2\n\n2 + 2");
        assert_pipeline(&config, "4 + 4! 8 на 8. 3/4.", "4 + 4\n8 × 8\n3/4");
        assert_pipeline(&config, "\x602 + 2. 8 × 8\x60", "\x602 + 2. 8 × 8\x60");
        assert_pipeline(&config, "Готово. Проверим.", "Готово Проверим");
    }
}

#[test]
fn duplicate_removal_preserves_comma_separated_code_digits() {
    let config = json!({"language": "ru", "text_formatting": {
        "capitalize_sentences": false,
        "final_punctuation": false
    }});
    assert_pipeline(
        &config,
        "код: восемь, восемь, восемь",
        "код: восемь, восемь, восемь",
    );
    assert_eq!(
        format_with_config_value(&config, "восемь, восемь, восемь"),
        "восемь, восемь"
    );
    assert_eq!(
        format_with_config_value(&config, "код: восемь,\nвосемь, восемь, восемь"),
        "код: восемь,\nвосемь, восемь"
    );
}

#[test]
fn spoken_decimal_keeps_zeroes_across_recognizer_commas() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_russian_numbers": true
    }});
    for (input, expected) in [
        (
            "Калибровка: минус ноль, запятая, 0, 0, 6 миллилитра",
            "Калибровка: -0,006 мл.",
        ),
        ("Поправка: -2, запятая, 04 см", "Поправка: -2,04 см."),
        ("Отметка 0 запятая007 мм", "Отметка 0,007 мм."),
        ("Глубина 0 запятая 00 семь мм", "Глубина 0,007 мм."),
        ("Величины: 1 запятая 5, 7 и 12", "Величины: 1,5, 7 и 12."),
        ("Величины: 1, запятая, 5, 7 и 12", "Величины: 1,5, 7 и 12."),
        (
            "Значение 8,8 мм, код 8/8 мм",
            "Значение 8,8 мм, код 8/8 мм.",
        ),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn dimension_formats_a_pause_before_an_explicit_third_axis() {
    let config = json!({"language": "ru", "text_formatting": {
        "normalize_dimensions": true
    }});
    for (input, expected) in [
        (
            "Размеры корпуса: 18 на 7, на 4 см",
            "Размеры корпуса: 18 х 7 х 4 см.",
        ),
        ("Размеры узла 7 на 7, на 7 мм", "Размеры узла 7 х 7 х 7 мм."),
        (
            "Размеры корпуса 18 на 7, 4 см",
            "Размеры корпуса 18 на 7, 4 см.",
        ),
        (
            "Размеры корпуса 18 на 7, на 4 м на 2 см",
            "Размеры корпуса 18 на 7, на 4 м на 2 см.",
        ),
        (
            "Размеры корпуса 18 на 7, на 4 на 2 см",
            "Размеры корпуса 18 на 7, на 4 на 2 см.",
        ),
        ("Перешли с 18 на 7, на 4 см", "Перешли с 18 на 7, на 4 см."),
        (
            "Настроить на 18, на 7, на 4 см",
            "Настроить на 18, на 7, на 4 см.",
        ),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn voice_tochka_inserts_period_and_capitalizes_even_in_no_punctuation_chat_mode() {
    let config = json!({"language": "ru", "text_formatting": {
        "punctuation_mode": "none",
        "capitalize_sentences": false,
        "voice_punctuation": true
    }});
    for (input, expected) in [
        (
            "очаг в лобной доле точка следующей проблемой является отек",
            "очаг в лобной доле. Следующей проблемой является отек",
        ),
        (
            "это моя точка зрения точка следующий вывод",
            "это моя точка зрения. Следующий вывод",
        ),
        ("пальпируется болевая точка", "пальпируется болевая точка"),
        ("исследование завершено точка", "исследование завершено."),
    ] {
        // Explicit spoken punctuation is not idempotent under `punctuation_mode: "none"`,
        // just like replacement rules that emit punctuation after local removal.
        assert_eq!(
            format_with_config_value(&config, input),
            expected,
            "{input}"
        );
        assert_eq!(
            format_transcription_with_config_value(&config, input),
            expected,
            "{input}"
        );
        assert_eq!(
            preview_format(input, &config).unwrap().formatted,
            expected,
            "{input}"
        );
    }

    // Even when automatic punctuation already ended the raw text with a period
    // and `final_punctuation` is false, an explicit spoken «точка» keeps its period.
    let auto_no_dot = json!({"language": "ru", "text_formatting": {
        "punctuation_mode": "automatic",
        "capitalize_sentences": true,
        "final_punctuation": false,
        "voice_punctuation": true
    }});
    assert_eq!(
        format_with_config_value(&auto_no_dot, "Исследование завершено, точка."),
        "Исследование завершено."
    );
    assert_eq!(
        format_with_config_value(&auto_no_dot, "Исследование завершено."),
        "Исследование завершено"
    );
}

#[test]
fn multi_variant_rules_and_multiline_templates_preserve_layout() {
    let template = "ПРОТОКОЛ МРТ\n\n  Область: головной мозг.\n\nЗаключение:\n  Без очагов";
    let config = json!({
        "language": "ru",
        "text_formatting": {
            "normalize_dimensions": true,
            "normalize_russian_numbers": true,
            "capitalize_sentences": true,
            "final_punctuation": true
        },
        "replacement_rules": [
            {
                "id": "flair",
                "split_variants": true,
                "find": "флэр | флейр | флеир",
                "replace": "FLAIR",
                "match": "word"
            },
            {
                "id": "proto1",
                "split_variants": true,
                "find": "протокол номер один | первый протокол",
                "replace": template,
                "match": "word",
                "kind": "template"
            }
        ]
    });
    assert_pipeline(
        &config,
        "очаг на флейр и флэр и флеир размерами 47, на 35 мм",
        "Очаг на FLAIR и FLAIR и FLAIR размерами 47 х 35 мм.",
    );
    assert_eq!(
        format_with_config_value(&config, "протокол номер один"),
        template
    );
    assert_eq!(
        format_with_config_value(&config, "первый протокол"),
        template
    );
    assert_eq!(
        format_transcription_with_config_value(&config, "протокол номер один"),
        template
    );
}

#[test]
fn deletion_rule_with_commas_and_multiline_template_preserves_spans_without_panic() {
    let template = "Область осмотра (`FLAIR`):\n  - без очагов\n  - контуры ровные";
    let config = json!({
        "language": "ru",
        "text_formatting": {
            "capitalize_sentences": true,
            "final_punctuation": true
        },
        "replacement_rules": [
            {
                "id": "del",
                "find": "да",
                "replace": "",
                "match": "word"
            },
            {
                "id": "tpl",
                "find": "протокол",
                "replace": template,
                "match": "word",
                "kind": "template"
            }
        ]
    });
    let expected = format!("Пожалуйста, {template}");
    assert_eq!(
        format_with_config_value(&config, "да, пожалуйста, протокол"),
        expected
    );
    assert_eq!(
        format_transcription_with_config_value(&config, "да, пожалуйста, протокол"),
        expected
    );
    assert_eq!(
        preview_format("да, пожалуйста, протокол", &config)
            .unwrap()
            .formatted,
        expected
    );
}

#[test]
fn large_rule_list_preserves_chaining_and_protection() {
    let mut rules: Vec<Value> = (0..1500)
        .map(|i| {
            json!({
                "id": format!("r{i}"),
                "find": format!("термин{i}"),
                "replace": format!("TERM_{i}"),
                "match": "word"
            })
        })
        .collect();
    rules.push(json!({
        "id": "chain1",
        "split_variants": true,
        "find": "альфа | аляфа",
        "replace": "бета",
        "match": "word"
    }));
    rules.push(json!({
        "id": "chain2",
        "find": "бета",
        "replace": "ГАММА",
        "match": "word"
    }));
    let config = json!({
        "language": "ru",
        "replacement_rules": rules
    });
    assert_pipeline(
        &config,
        "проверка аляфа и термин1234",
        "Проверка ГАММА и TERM_1234.",
    );
}

#[test]
fn pause_before_unit_preserves_deltas_and_ranges() {
    let config = json!({"language":"ru", "text_formatting":{"normalize_dimensions":true}});
    assert_pipeline(&config, "узел 5 на 2, мм меньше", "Узел 5 на 2, мм меньше.");
    assert_pipeline(&config, "от 2 до 5 на 2, мм", "От 2 до 5 на 2, мм.");
    assert_pipeline(&config, "на площади 47 на 35, мм", "На площади 47 х 35 мм.");
}

#[test]
fn template_survives_nested_rule() {
    for replacement in ["FLAIR", "длинный термин"] {
        let config = json!({"language":"ru", "replacement_rules":[
            {"id":"tpl","find":"протокол","replace":"заключение\n  флейр без изменений","kind":"template"},
            {"id":"term","find":"флейр","replace":replacement}
        ]});
        let expected = format!("заключение\n  {replacement} без изменений");
        assert_eq!(
            format_transcription_with_config_value(&config, "протокол"),
            expected
        );
        assert_eq!(
            preview_format("протокол", &config).unwrap().formatted,
            expected
        );
    }
}

#[test]
fn spoken_period_overrides_recognizer_marks() {
    let config = json!({"language":"ru","text_formatting":{"voice_punctuation":true}});
    for mark in ["!", "?", "…", "...", "?!"] {
        assert_pipeline(&config, &format!("всё точка{mark} дальше"), "Всё. Дальше.");
    }
}

#[test]
fn repeated_dimensions_with_pauses_keep_every_axis() {
    let cfg = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    for input in [
        "размеры тридцать пять, на тридцать пять, на тридцать пять миллиметров",
        "размеры 35 на, 35 на, 35 мм",
    ] {
        assert_pipeline(&cfg, input, "Размеры 35 х 35 х 35 мм.");
    }
    assert_pipeline(
        &cfg,
        "размеры 8, на 8, на 8, на 8 мм",
        "Размеры 8, на 8, на 8, на 8 мм.",
    );
}

#[test]
fn masked_initials_and_codes_keep_case() {
    for mode in ["none", "no_sentence_breaks"] {
        let cfg = json!({"language":"ru","text_formatting":{"punctuation_mode":mode,"capitalize_sentences":false}});
        assert_pipeline(
            &cfg,
            "Готово. А. С. Пушкин. В. И. Иванов. С4. В12. О2. Том2. Потом.",
            "готово А. С. Пушкин В. И. Иванов С4 В12 О2 Том2 потом",
        );
    }
}

#[test]
fn template_ending_distinguishes_spoken_and_recognized_periods() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true},"replacement_rules":[{"id":"proto","find":"протокол номер один","replace":"ПРОТОКОЛ\n  Без очагов","match":"word","kind":"template"}]});
    for (input, expected) in [
        ("Протокол номер один.", "ПРОТОКОЛ\n  Без очагов"),
        ("ȿ протокол номер один", "Ȿ ПРОТОКОЛ\n  Без очагов"),
        ("протокол номер один точка", "ПРОТОКОЛ\n  Без очагов."),
        (
            "протокол номер один. Далее",
            "ПРОТОКОЛ\n  Без очагов. Далее.",
        ),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected);
    }
}

#[test]
fn spoken_periods_respect_closers_and_sentence_boundaries() {
    for final_period in [true, false] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"final_punctuation":final_period}});
        for (input, expected) in [
            ("Он сказал «готово точка»", "Он сказал «готово.»"),
            ("(готово точка)", "(Готово.)"),
        ] {
            assert_eq!(format_with_config_value(&cfg, input), expected);
        }
    }
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false}});
    for (input, expected) in [
        ("слово «точка» в тексте", "слово «точка» в тексте."),
        (
            "очаг не выявлен точка\nроста нет",
            "очаг не выявлен.\nРоста нет.",
        ),
        ("готово точка точка зрения", "готово. Точка зрения."),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected);
    }
}

#[test]
fn legacy_pipes_are_literal_until_variants_are_enabled() {
    for mode in ["word", "phrase"] {
        let mut cfg = json!({"replacement_rules":[{"find":"a|b","match":mode,"replace":"X"}]});
        assert_pipeline(&cfg, "a b a|b", "A b X.");
        cfg["replacement_rules"][0]["split_variants"] = json!(true);
        assert_pipeline(&cfg, "a b", "X X.");
    }
    let cfg = json!({"replacements": {"a|b": "X"}});
    assert_eq!(
        apply_replacement_rules("a b a|b", Some(&cfg), false).0,
        "a b X"
    );
}

#[test]
fn template_case_and_execution_order_follow_the_saved_editor_settings() {
    let mut cfg = json!({"replacement_rules":[
        {"find":"alpha","replace":"BETA"},
        {"find":"beta | gamma","split_variants":true,"replace":"Head\n  Body","preserve_case":true}
    ]});
    assert_eq!(format_with_config_value(&cfg, "alpha"), "HEAD\n  BODY");
    cfg["replacement_rules"][1]["preserve_case"] = json!(false);
    assert_eq!(format_with_config_value(&cfg, "alpha"), "Head\n  Body");
    cfg["replacement_rules"].as_array_mut().unwrap().reverse();
    assert_eq!(format_with_config_value(&cfg, "alpha"), "BETA.");
}

#[test]
fn legacy_contains_keeps_literal_pipe() {
    let cfg = json!({"replacement_rules":[{"id":"literal","find":"a|b","match":"contains","replace":"X"}]});
    assert_eq!(format_with_config_value(&cfg, "ab a|b"), "Ab X.");
}

#[test]
fn command_context_survives_removal_of_recognizer_punctuation() {
    for mode in ["no_sentence_breaks", "none"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false,"punctuation_mode":mode}});
        for (input, expected) in [
            ("А. С. Пушкин.", "А. С. Пушкин"),
            (
                "слово «точка» в тексте",
                if mode == "none" {
                    "слово точка в тексте"
                } else {
                    "слово «точка» в тексте"
                },
            ),
            (
                "Готово. 'Потом'",
                if mode == "none" {
                    "готово потом"
                } else {
                    "готово 'потом'"
                },
            ),
            ("Тут точка. Роста нет", "тут. Роста нет"),
            ("Одна. Точка. Далее", "одна. Далее"),
            ("готово точка точка", "готово."),
        ] {
            assert_eq!(
                format_with_config_value(&cfg, input),
                expected,
                "{mode}: {input}"
            );
        }
    }
}

#[test]
fn spoken_periods_never_double_template_or_recognizer_periods() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true},"replacement_rules":[{"id":"proto","find":"протокол","replace":"ПРОТОКОЛ\n  Без очагов.","kind":"template"}]});
    for (input, expected) in [
        ("он сказал «готово точка».", "Он сказал «готово.»"),
        ("протокол точка", "ПРОТОКОЛ\n  Без очагов."),
        ("готово точка точка", "Готово."),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn fourth_paused_axis_must_not_convert_the_first_three() {
    let cfg = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    assert_pipeline(
        &cfg,
        "размеры 8 на 8 на 8, на 8 мм",
        "Размеры 8 на 8 на 8, на 8 мм.",
    );
}

#[test]
fn dimensions_do_not_lose_axes_across_pause_and_formula_settings() {
    let separators = [" на ", ", на ", " на, ", ", на, "];
    for formulas in [false, true] {
        let cfg = json!({"language":"ru","text_formatting":{
            "normalize_dimensions":true,"normalize_formulas":formulas
        }});
        for first in separators {
            for second in separators {
                let three = format!("Размеры 8{first}8{second}8");
                assert_eq!(
                    format_with_config_value(&cfg, &format!("{three} мм.")),
                    "Размеры 8 х 8 х 8 мм.",
                    "{three}, formulas={formulas}"
                );
                for third in separators {
                    let four = format!("{three}{third}8 мм.");
                    assert_eq!(
                        format_with_config_value(&cfg, &four),
                        four,
                        "formulas={formulas}"
                    );
                }
            }
        }
    }
}

#[test]
fn punctuation_policy_preserves_delivery_fallback_for_removed_fillers() {
    for mode in ["none", "no_sentence_breaks", "automatic"] {
        let config = json!({"language":"en","text_formatting":{
            "remove_fillers":true, "punctuation_mode":mode
        }});
        assert_eq!(
            format_transcription_with_config_value(&config, "umm"),
            "umm",
            "{mode}"
        );
        assert_eq!(format_with_config_value(&config, "umm"), "");
    }
    let config = json!({"language":"ru","text_formatting":{
        "remove_fillers":true, "voice_punctuation":true
    }});
    assert_eq!(
        format_transcription_with_config_value(&config, "эээ"),
        "эээ"
    );
}

#[test]
fn spoken_period_before_appended_text_does_not_override_its_ending() {
    let mut config = json!({"language":"ru","text_formatting":{"voice_punctuation":true},
        "replacement_rules":[{"id":"suffix","find":"$","match":"regex","replace":" Проверено"}]
    });
    assert_eq!(
        format_transcription_with_config_value(&config, "готово точка"),
        "Готово. Проверено."
    );
    config["text_formatting"]["final_punctuation"] = json!(false);
    config["replacement_rules"][0]["replace"] = json!(" Проверено.");
    assert_eq!(
        format_transcription_with_config_value(&config, "готово точка"),
        "Готово. Проверено"
    );
}

#[test]
fn spoken_period_overrides_preceding_recognizer_marks() {
    let config = json!({"language":"ru","text_formatting":{"voice_punctuation":true}});
    for mark in ["?", "!", "…", "...", "?!"] {
        assert_pipeline(
            &config,
            &format!("готово{mark} точка следующий раздел"),
            "Готово. Следующий раздел.",
        );
    }
}

#[test]
fn removed_sentence_marks_lowercase_across_closers() {
    let config = json!({"language":"ru","text_formatting":{
        "punctuation_mode":"no_sentence_breaks","capitalize_sentences":false
    }});
    assert_pipeline(
        &config,
        "«Готово.» Следующей задачей проверим",
        "«готово» следующей задачей проверим",
    );
    assert_pipeline(&config, "(Готово!) Потом Москва", "(готово) потом Москва");
}

#[test]
fn paused_unit_does_not_turn_a_comparison_into_a_dimension() {
    let config = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    for input in [
        "Узел 5, на 2 мм, меньше.",
        "Узел 5 на 2 мм, меньше.",
        "Участок 12, на 3 см, шире.",
    ] {
        assert_pipeline(&config, input, input);
    }
}

#[test]
fn unpaused_dimensions_before_temporal_adverbs_still_convert() {
    let config = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    assert_pipeline(
        &config,
        "Размер 5 на 8 мм уже записан.",
        "Размер 5 х 8 мм уже записан.",
    );
}

#[test]
fn paused_unit_does_not_split_a_mixed_dimension_chain() {
    let config = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    for input in [
        "8 на 8, мм, на 8 см.",
        "8 на 8 мм, на 8 см.",
        "8 на 8, мм, на, 8 см.",
        "8 на 8, мм, х 8 см.",
        "8 на 8, мм, х 8 на 4 см.",
    ] {
        assert_pipeline(&config, input, input);
    }
}

#[test]
fn dimensions_and_offsets_keep_their_distinct_meanings() {
    let config = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    for input in [
        "Поставили метку 47, на 35 мм от края.",
        "Установили датчик 5, на 2 мм справа от метки.",
        "Длина 5 на 2 мм меньше прежней.",
        "Датчик 5 на 2 мм левее метки.",
        "Выставили датчик 35, на 7 мм приподняли корпус.",
    ] {
        assert_pipeline(&config, input, input);
    }
    for (input, expected) in [
        ("Размеры 5 на 8 мм справа.", "Размеры 5 х 8 мм справа."),
        ("Образец 5 x 8 мм меньше.", "Образец 5 х 8 мм меньше."),
        (
            "Размер узла 5, на 8 мм, справа.",
            "Размер узла 5 х 8 мм, справа.",
        ),
    ] {
        assert_pipeline(&config, input, expected);
    }
}

#[test]
fn single_line_templates_preserve_their_own_paragraph_layout() {
    let template = ["Первое", "Второе", "Третье"]
        .map(|word| format!("{word} {}.", "описание ".repeat(18).trim_end()))
        .join(" ");
    let config = json!({"language":"ru","text_formatting":{"split_paragraphs":true},
        "replacement_rules":[{"id":"block","find":"образец","kind":"template","replace":template}]
    });
    // A second pass over plain output no longer has the template's provenance.
    for prefix in ["", "Вступление "] {
        let input = format!("{prefix}образец");
        let expected = format!("{prefix}{template}");
        assert_eq!(format_with_config_value(&config, &input), expected);
        assert_eq!(
            format_transcription_with_config_value(&config, &input),
            expected
        );
        assert_eq!(preview_format(&input, &config).unwrap().formatted, expected);
    }
}

#[test]
fn removing_breaks_keeps_capitalized_names_with_common_noun_spellings() {
    for mode in ["none", "no_sentence_breaks"] {
        let config = json!({"language":"ru","text_formatting":{
            "punctuation_mode":mode,"capitalize_sentences":false,"correct_spelling":false
        }});
        assert_pipeline(
            &config,
            "Москва ждёт. Вера пришла. Лев ответил. Надежда уехала. Орёл рядом. Потом обсудим.",
            "Москва ждёт Вера пришла Лев ответил Надежда уехала Орёл рядом потом обсудим",
        );
    }
}

#[test]
fn review_comparison_with_size_cue() {
    let cfg = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    let input = "Размер 5, на 2 мм меньше прежнего.";
    assert_pipeline(&cfg, input, input);
}

#[test]
fn review_matching_units_with_location() {
    let cfg = json!({"language":"ru","text_formatting":{"normalize_dimensions":true}});
    assert_pipeline(&cfg, "Узел 8 мм на 8 мм справа.", "Узел 8 х 8 мм справа.");
}

#[test]
fn review_spoken_period_survives_dangling_comma_cleanup() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"final_punctuation":false},
        "replacement_rules":[{"id":"add","match":"regex","find":"$","replace":", хвост"},{"id":"remove","find":"хвост","replace":""}]});
    assert_eq!(
        format_transcription_with_config_value(&cfg, "готово точка"),
        "Готово."
    );
}

#[test]
fn review_equal_byte_variants_use_longest_character_match() {
    for find in ["sſ|sss", "sss|sſ"] {
        let rules = json!([{"match":"phrase","find":find,"split_variants":true,"replace":"X"}]);
        assert_eq!(apply_replacement_rules("sss", Some(&rules), false).0, "X");
    }
}
