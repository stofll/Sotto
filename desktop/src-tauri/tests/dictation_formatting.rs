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
fn joined_decimal_residue_requires_a_separator_digits_and_a_unit() {
    let mut cfg = json!({"language":"ru","text_formatting":{
        "normalize_russian_numbers":true,"voice_punctuation":true,
        "capitalize_sentences":false,"final_punctuation":false
    }});
    for (input, expected) in [
        ("0,ы006 мм", "0,006 мм"),
        ("0,елых004 мм", "0,004 мм"),
        ("0, целых007 мм", "0,007 мм"),
        ("минус 0,ых03 мм", "-0,03 мм"),
        ("0,ы06 миллиметра запятая далее", "0,06 мм, далее"),
        ("0,ы06", "0,ы06"),
        ("0,ы06 образец", "0,ы06 образец"),
        ("0, я 05 мм", "0, я 05 мм"),
        ("0,л008 мм", "0,л008 мм"),
        ("0, я6 мм", "0, я6 мм"),
        ("0, зая15 мм", "0, зая15 мм"),
        ("0точка6 мм", "0точка6 мм"),
        ("2тчка4 мм", "2тчка4 мм"),
        ("6ть мм", "6ть мм"),
        ("О17 мм", "О17 мм"),
        ("0, зая07 мм", "0, зая07 мм"),
        ("0 елы007 мм", "0 елы007 мм"),
        ("0,еых005 мм", "0,еых005 мм"),
        ("0,ы07 мм, далее", "0,07 мм, далее"),
        ("0,ы07 ммм далее", "0,ы07 далее"),
        ("0, 05 мм", "0, 05 мм"),
        ("15 мм", "15 мм"),
        ("артикул X0,ы06 см", "артикул X0,ы06 см"),
        ("`0,ы05 мм`", "`0,ы05 мм`"),
    ] {
        assert_pipeline(&cfg, input, expected);
    }
    cfg["text_formatting"]["normalize_russian_numbers"] = json!(false);
    assert_pipeline(&cfg, "0,ы006 мм", "0,ы006 мм");
}

#[test]
fn joined_tenths_require_an_explicit_whole_part() {
    let mut cfg = json!({"language":"ru","text_formatting":{
        "normalize_russian_numbers":true,"voice_punctuation":true,"normalize_dimensions":true,
        "capitalize_sentences":false,"final_punctuation":false
    }});
    for (input, expected) in [
        ("одна целая семьдесятых миллиметра", "1,7 мм"),
        ("минус ноль целых шестьдесятых мм", "-0,6 мм"),
        (
            "размер две целых три десятых на четыре целых восемьдесятых миллиметров",
            "размер 2,3 х 4,8 мм",
        ),
        ("три целых восемьдесятых запятая далее", "3,8, далее"),
        ("в начале семидесятых", "в начале семидесятых"),
        ("пятьдесятых миллиметра", "пятьдесятых миллиметра"),
        ("целых семьдесятых", "целых семьдесятых"),
        ("две целых семьсотых", "две целых семьсотых"),
    ] {
        assert_pipeline(&cfg, input, expected);
    }
    cfg["text_formatting"]["normalize_russian_numbers"] = json!(false);
    assert_pipeline(
        &cfg,
        "ноль целых шестьдесятых мм",
        "ноль целых шестьдесятых мм",
    );
}

#[test]
fn fractional_digits_survive_word_and_mixed_recognizer_output() {
    for voice in [false, true] {
        let cfg = json!({"language":"ru","text_formatting":{
            "normalize_russian_numbers":true,"voice_punctuation":voice,
            "normalize_dimensions":true,"capitalize_sentences":false,"final_punctuation":false
        }});
        for (input, expected) in [
            ("ноль целых один пять миллиметра", "0,15 мм"),
            ("две целых три семь миллиметра", "2,37 мм"),
            ("минус одна целая три три миллиметра", "-1,33 мм"),
            ("две целых 3 семь на три целых 4 2 мм", "2,37 х 3,42 мм"),
            ("две целых три сотых миллиметра", "2,03 мм"),
            ("две целых три семь сотых", "две целых три семь сотых"),
            ("две целых три", "две целых три"),
            ("две целых 12 34", "две целых 12 34"),
            ("три семь миллиметров", "три семь миллиметров"),
        ] {
            assert_pipeline(&cfg, input, expected);
        }
    }
}

#[test]
fn spoken_fractions_keep_place_value_without_guessing_a_missing_separator() {
    for mode in ["none", "automatic", "no_sentence_breaks"] {
        let cfg = json!({"language":"ru","text_formatting":{"punctuation_mode":mode,
            "voice_punctuation":true,"normalize_russian_numbers":true,"normalize_dimensions":true,
            "capitalize_sentences":false,"final_punctuation":false,"remove_duplicates":true}});
        for (input, expected) in [
            ("ноль ноль пять миллиметров", "ноль ноль пять миллиметров"),
            (
                "минус ноль ноль пять миллиметров",
                "минус ноль ноль пять миллиметров",
            ),
            ("ноль целых 05 миллиметров", "0,05 мм"),
            ("минус ноль целых ноль ноль пять", "-0,005"),
            (
                "ноль целых ноль ноль пять на ноль целых ноль ноль шесть миллиметров",
                "0,005 х 0,006 мм",
            ),
            ("ноль целых ноль пять миллиметров", "0,05 мм"),
            ("минус один целых ноль ноль пять миллиметров", "-1,005 мм"),
            ("пять тысячных миллиметра", "0,005 мм"),
            ("пять тысяч миллиметров", "5000 мм"),
            ("один запятая пять миллиметров", "1,5 мм"),
            ("пятнадцать миллиметров", "15 мм"),
            ("ноль целых пять десятых миллиметра", "0,5 мм"),
            ("ноль целых пять сотых миллиметра", "0,05 мм"),
        ] {
            assert_pipeline(&cfg, input, expected);
        }
    }
}

#[test]
fn filler_removal_keeps_units_after_spoken_halves() {
    for normalize in [false, true] {
        let config = json!({"language":"ru", "text_formatting":{
            "normalize_russian_numbers":normalize, "voice_punctuation":true,
            "punctuation_mode":"none","capitalize_sentences":false,"final_punctuation":false
        }});
        for input in [
            "минус полтора мм",
            "полторы мм",
            "два с половиной мм",
            "половина мм",
            "три с четвертью мм",
        ] {
            assert_pipeline(&config, input, input);
        }
        assert_pipeline(&config, "думаю мм дальше", "думаю дальше");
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
fn voice_audit_separate_complete_fractions_and_lettered_lists() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
        "normalize_russian_numbers":true,"punctuation_mode":"none","capitalize_sentences":false}});
    for (input, expected) in [
        (
            "ноль целых пять десятых запятая одна целая две десятых",
            "0,5, 1,2",
        ),
        (
            "ноль целых пять десятых запятая десять процентов",
            "0,5, 10 %",
        ),
        ("тридцать запятая ноль целых пять десятых", "30, 0,5"),
        ("вот что нужно двоеточие вода", "вот что нужно: вода"),
        ("деньги есть тире всё хорошо", "деньги есть — всё хорошо"),
        ("это не точка, это запятая", "это не точка это запятая"),
        ("нажмите клавишу дефис", "нажмите клавишу дефис"),
        (
            "двоеточие ставится после слова запятая а тире между словами",
            "двоеточие ставится после слова, а тире между словами",
        ),
        (
            "названы знаками препинания запятая а не командами",
            "названы знаками препинания, а не командами",
        ),
        ("слово тире состоит из букв", "слово тире состоит из букв"),
        ("точка В связи с этим", ". В связи с этим"),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn voice_audit_sentence_starts_do_not_look_like_names() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false,"final_punctuation":true}});
    for (input, expected) in [
        ("готово точка В связи с этим", "готово. В связи с этим."),
        ("готово точка С этого момента", "готово. С этого момента."),
        ("готово точка А затем", "готово. А затем."),
        ("готово точка нужно проверить", "готово. Нужно проверить."),
        ("готово точка Нужна проверка", "готово. Нужна проверка."),
        (
            "готово точка “следующая фраза”",
            "готово. “Следующая фраза”.",
        ),
        ("он сказал „готово точка“", "он сказал „готово.“"),
        ("он сказал ‹готово точка›", "он сказал ‹готово.›"),
        ("готово точка \"далее\"", "готово. \"Далее\"."),
        (
            "слово тире состоит из четырёх букв",
            "слово тире состоит из четырёх букв.",
        ),
        ("готово ᲄочка далее", "готово ᲄочка далее."),
        (
            "расскажи какой- дефис то случай",
            "расскажи какой-то случай.",
        ),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn voice_audit_multibyte_spaces_between_commands_remain_valid_utf8() {
    for space in ["\u{a0}", "\u{202f}", "\u{2002}"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false},
            "replacement_rules":[{"find":r"слово\s*","match":"regex","replace":space},
            {"find":"блок","replace":"— норма","kind":"template"},{"find":"хвост","replace":""}]});
        let result =
            format_transcription_with_config_value(&cfg, "вау запятая слово тире блок хвост");
        assert_eq!(result.trim_end(), "вау — норма");
    }
}

#[test]
fn voice_audit_deletion_joins_words_only_with_cleanup_enabled() {
    let mut cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
        "capitalize_sentences":false,"final_punctuation":false},
        "replacement_rules":[{"find":"очень","match":"regex","replace":""},
            {"find":"блок","kind":"template","replace":"  Раздел\n  Текст  "}]});
    let format = |input| format_with_config_value(&cfg, input);
    assert_eq!(
        format("это очень важно запятая но не срочно"),
        "это важно, но не срочно"
    );
    assert_eq!(format("это очень очень важно"), "это важно");
    assert_eq!(
        format("это очень важно блок"),
        "это важно   Раздел\n  Текст  "
    );
    assert_eq!(
        format("мы закончили работу\nточка завтра в 09:00 стартуем"),
        "мы закончили работу\nточка завтра в 09:00 стартуем"
    );
    cfg["text_formatting"]["enabled"] = json!(false);
    assert_eq!(
        format_with_config_value(&cfg, "это очень важно"),
        "это  важно"
    );
}

#[test]
fn voice_audit_spaces_and_repeated_signs_after_deletion() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false},
        "replacement_rules":[{"find":"хвост","replace":""},{"find":"новость","kind":"template","replace":"Вчера — "}]});
    for (input, expected) in [
        ("итог запятая хвост тире далее", "итог — далее."),
        ("готово запятая хвост, далее", "готово, далее."),
        ("новость тире далее", "Вчера — далее."),
        ("готово точка хвост. далее", "готово. Далее."),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn voice_audit_commands_exposed_by_removals_and_templates() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"capitalize_sentences":false},
        "replacement_rules":[{"find":"хвост","replace":""},{"find":"адрес","kind":"template","replace":"Адрес: "},
        {"find":"конец","kind":"template","replace":"-конец"},{"find":"начало","match":"word","replace":"старт,"}]});
    for (input, expected) in [
        ("готово точка хвост.", "готово."),
        ("итог запятая хвост запятая далее", "итог, далее."),
        ("итог запятая хвост точка", "итог."),
        ("итог точка хвост запятая далее", "итог, далее."),
        ("текст хвост тире завершён", "текст — завершён."),
        ("слово дефис конец", "слово-конец"),
        ("адрес двоеточие далее", "Адрес: далее."),
        ("начало запятая далее", "старт, далее."),
        ("адрес двоеточие", "Адрес: "),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn voice_audit_recognizer_attached_hyphens() {
    for mode in ["automatic", "none", "no_sentence_breaks"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,"punctuation_mode":mode,
            "capitalize_sentences":false,"final_punctuation":false}});
        for (input, expected) in [
            ("Точка запятой.", ";"),
            ("точка запятой", ";"),
            ("Дочка.", "дочка"),
            ("север дефис-запад", "север-запад"),
            ("результат тире-норма", "результат — норма"),
            ("точка-тире", "точка-тире"),
            ("тут тире-минус", "тут тире-минус"),
            ("слово дефис-пробел", "слово дефис-пробел"),
        ] {
            assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
        }
    }
}

#[test]
fn voice_audit_numeric_signs_and_trailing_comma() {
    for mode in ["automatic", "none", "no_sentence_breaks"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
            "normalize_russian_numbers":true,"normalize_dimensions":true,
            "punctuation_mode":mode,"capitalize_sentences":false,"final_punctuation":false}});
        for (input, expected) in [
            ("сдвиг двоеточие - 5 мм", "сдвиг: - 5 мм"),
            ("сдвиг двоеточие - 5 миллиметров", "сдвиг: - 5 мм"),
            ("сдвиг двоеточие - 5,6 мм", "сдвиг: - 5,6 мм"),
            ("сдвиг двоеточие - 5/7", "сдвиг: - 5/7"),
            ("сдвиг двоеточие –5 мм", "сдвиг: –5 мм"),
            ("ноль запятая ноль пять запятая далее", "0,05, далее"),
            ("один запятая пять запятая", "1,5,"),
            (
                "значение двоеточие ноль запятая пять запятая повторить",
                "значение: 0,5, повторить",
            ),
            ("5 запятая 2 запятая далее", "5,2, далее"),
            ("один запятая два запятая три", "один, два, три"),
        ] {
            assert_eq!(
                format_transcription_with_config_value(&cfg, input),
                expected,
                "{mode}: {input}"
            );
        }
    }
}

#[test]
fn voice_audit_literal_discussion_of_marks() {
    let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
        "punctuation_mode":"none","capitalize_sentences":false}});
    for text in [
        "поставьте дефис между словами",
        "уберите дефис из слова",
        "поставьте двоеточие после слова",
        "поставь тире",
        "чем отличается двоеточие от тире",
        "чем отличается запятая от тире",
        "лишняя точка с запятой",
        "здесь нужна точка с запятой",
        "эта точка с запятой здесь лишняя",
        "в этом слове лишний дефис",
        "это важная точка в договоре",
        "последняя точка маршрута",
        "это точка на карте",
        "точка А находится справа",
        "в конце стоит точка",
        "в слове есть дефис",
        "запятая нужна после слова",
        "тире ставится между подлежащим и сказуемым",
        "это не точка а запятая",
        "это не тире а дефис",
    ] {
        assert_eq!(format_with_config_value(&cfg, text), text, "{text}");
    }
    for (input, expected) in [
        ("первая, точка далее", "первая. Далее"),
        ("готово точка следующий раздел", "готово. Следующий раздел"),
        ("север дефис запад", "север-запад"),
        (
            "это всё что нужно точка следующий раздел",
            "это всё что нужно. Следующий раздел",
        ),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn voice_audit_unicode_and_replaced_quotes() {
    for mode in ["automatic", "none", "no_sentence_breaks"] {
        let mut cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
            "punctuation_mode":mode,"capitalize_sentences":false,"final_punctuation":false}});
        for input in ["точка\u{a0}с\u{a0}запятой", "точка\u{202f}с\u{202f}запятой"]
        {
            assert_eq!(format_with_config_value(&cfg, input), ";");
        }
        for command in [
            "точка",
            "запятая",
            "двоеточие",
            "точка с запятой",
            "дефис",
            "тире",
        ] {
            for (open, close) in [("„", "“"), ("‹", "›"), ("«", "»"), ("“", "”")] {
                let input = format!("скажи {open}{command}{close}");
                let expected = if mode == "none" {
                    format!("скажи {command}")
                } else {
                    input.clone()
                };
                assert_eq!(format_with_config_value(&cfg, &input), expected, "{input}");
            }
        }
        cfg["replacement_rules"] = json!([{"find":"[«»]","match":"regex","replace":"\""}]);
        assert_eq!(
            format_with_config_value(&cfg, "скажи «точка»"),
            "скажи \"точка\""
        );
        assert_eq!(
            format_with_config_value(&cfg, "он сказал «готово точка»"),
            "он сказал \"готово.\""
        );
    }
}

#[test]
fn voice_audit_edits_at_command_boundaries() {
    let mut cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
        "capitalize_sentences":false,"final_punctuation":true},
        "replacement_rules":[{"find":"хвост","replace":""},{"find":"шаблон","kind":"template","replace":"вывод:"},
        {"find":"протокол","kind":"template","replace":"готово,"},{"find":"знак","replace":";"}]});
    for (input, expected) in [
        ("далее двоеточие хвост", "далее:"),
        ("ввод тире хвост", "ввод —"),
        ("готово точка хвост", "готово."),
        ("итог хвост точка", "итог."),
        ("тест запятая хвост", "тест,"),
        ("хвост запятая далее", ", далее."),
        ("шаблон двоеточие норма", "вывод: норма."),
        ("протокол запятая", "готово,"),
        ("знак", ";"),
        ("до запятая хвост после", "до, после."),
    ] {
        assert_eq!(
            format_transcription_with_config_value(&cfg, input),
            expected,
            "{input}"
        );
    }
    cfg["replacement_rules"] = json!([{"find":r"\s+норма$","match":"regex","replace":""}]);
    assert_eq!(
        format_with_config_value(&cfg, "вывод двоеточие норма"),
        "вывод:"
    );
    cfg["replacement_rules"] = json!([{"find":":$","match":"regex","replace":","}]);
    assert_eq!(format_with_config_value(&cfg, "вывод двоеточие"), "вывод,");
}

#[test]
fn voice_audit_technical_text_survives_removal() {
    for voice in [false, true] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":voice,"punctuation_mode":"none","capitalize_sentences":false}});
        for text in [
            "MAC AA:BB:CC:DD:EE:FF",
            "доб. 89",
            "порт 8080 и 0a:11:22:ff:00:ab",
        ] {
            assert_eq!(format_with_config_value(&cfg, text), text);
        }
    }
}

#[test]
fn spoken_commands_require_cleanup_opt_in_and_russian_or_auto() {
    for (language, formatting) in [
        ("en", json!({"voice_punctuation":true})),
        ("ru", json!({"voice_punctuation":true,"enabled":false})),
        ("auto", json!({"voice_punctuation":false})),
        ("ru", json!({})),
    ] {
        let cfg = json!({"language":language,"text_formatting":formatting});
        for word in [
            "точка",
            "запятая",
            "двоеточие",
            "точка с запятой",
            "дефис",
            "тире",
        ] {
            let result = format_transcription_with_config_value(&cfg, word);
            assert_eq!(result.trim_end_matches('.').to_lowercase(), word);
        }
    }
}

#[test]
fn spoken_commands_work_alone_at_the_start_and_between_words() {
    for mode in ["automatic", "no_sentence_breaks", "none"] {
        for final_dot in [true, false] {
            let cfg = json!({"language":"ru","text_formatting":{
                "voice_punctuation":true,"punctuation_mode":mode,
                "capitalize_sentences":false,"final_punctuation":final_dot
            }});
            for (command, mark, left, right) in [
                ("Точка", ".", "готово.", ". Далее"),
                ("Запятая", ",", "готово,", ", далее"),
                ("Двоеточие", ":", "готово:", ": далее"),
                ("Точка с запятой", ";", "готово;", "; далее"),
                ("Дефис", "-", "готово-", "-далее"),
                ("Тире", "—", "готово —", "— далее"),
            ] {
                let end = if mode == "automatic" && final_dot {
                    "."
                } else {
                    ""
                };
                for (input, expected) in [
                    (command.to_string(), mark.to_string()),
                    (format!(" {command}. "), mark.to_string()),
                    (format!("готово {command}."), left.to_string()),
                    (format!("{command} далее"), format!("{right}{end}")),
                    (
                        format!("готово {command} далее"),
                        format!("{}{}{end}", left, right.strip_prefix(mark).unwrap()),
                    ),
                ] {
                    for actual in [
                        format_with_config_value(&cfg, &input),
                        format_transcription_with_config_value(&cfg, &input),
                        preview_format(&input, &cfg).unwrap().formatted,
                    ] {
                        assert_eq!(actual, expected, "{mode}, final={final_dot}, {input}");
                    }
                }
            }
        }
    }
}

#[test]
fn spoken_commands_obey_context_boundaries_and_last_command_wins() {
    for dedupe in [false, true] {
        let cfg = json!({"language":"auto","text_formatting":{"voice_punctuation":true,
            "punctuation_mode":"none","capitalize_sentences":false,"remove_duplicates":dedupe,
            "normalize_russian_numbers":true}});
        for (input, expected) in [
            ("слева, запятая, справа", "слева, справа"),
            ("результат: двоеточие норма", "результат: норма"),
            ("север — дефис запад", "север-запад"),
            ("первое, точка, с запятой, второе", "первое; второе"),
            ("первое точка. С запятой", "первое. С запятой"),
            ("готово точка\nс запятой", "готово.\nС запятой"),
            ("привет запятая запятая мир", "привет, мир"),
            ("слово дефис дефис слово", "слово-слово"),
            ("готово запятая точка далее", "готово. Далее"),
            ("готово точка запятая далее", "готово, далее"),
            ("слева точка точка с запятой справа", "слева; справа"),
            ("готово точка точка зрения", "готово. Точка зрения"),
            ("слово «запятая» в тексте", "слово запятая в тексте"),
            ("«точка с запятой»", "точка с запятой"),
            ("файл config.json запятая далее", "файл config.json, далее"),
            ("один запятая пять", "1,5"),
            ("ноль запятая ноль пять", "0,05"),
            ("вывод двоеточие норма точка далее", "вывод: норма. Далее"),
        ] {
            assert_eq!(
                format_transcription_with_config_value(&cfg, input),
                expected,
                "{input}"
            );
        }
        for text in [
            "точка доступа активна",
            "болевая точка",
            "точка зрения автора",
            "точка-тире",
            "лишняя запятая",
            "здесь нужна запятая",
            "здесь нужно двоеточие",
            "поставь запятую",
            "знак называется точка с запятой",
            "знак препинания точка с запятой",
            "слово пишется через дефис",
            "здесь должен стоять дефис",
            "длинное тире",
            "чем отличается дефис от тире",
            "v2.0.1 192.168.0.1 https://пример.рф/точка config.json",
            r"C:\данные\точка.txt",
            "`точка с запятой`",
            "1.5 1,5 8–10 мм",
        ] {
            assert_eq!(format_with_config_value(&cfg, text), text);
        }
    }
}

#[test]
fn spoken_commands_preserve_abbreviations_without_repeating_the_period() {
    for mode in ["automatic", "no_sentence_breaks", "none"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
            "punctuation_mode":mode,"capitalize_sentences":false,"final_punctuation":false}});
        for (input, expected) in [
            ("500 руб. запятая доставка", "500 руб., доставка"),
            ("500 руб. точка далее", "500 руб. Далее"),
        ] {
            assert_eq!(
                format_with_config_value(&cfg, input),
                expected,
                "{input}, {mode}"
            );
        }
    }
}

#[test]
fn spoken_commands_distinguish_detached_dashes_from_signs_and_hyphens() {
    for mode in ["automatic", "no_sentence_breaks", "none"] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
            "punctuation_mode":mode,"capitalize_sentences":false,"final_punctuation":false}});
        for (input, expected) in [
            ("север - дефис запад", "север-запад"),
            ("вывод - тире норма", "вывод — норма"),
            ("температура двоеточие -5", "температура: -5"),
            ("температура двоеточие - 5", "температура: - 5"),
            ("готово точка - запятая далее", "готово, далее"),
            ("север дефис - запад", "север-запад"),
            (
                "это всё что нужно точка следующий раздел",
                "это всё что нужно. Следующий раздел",
            ),
            (
                "это всё что нужно. Запятая далее",
                "это всё что нужно, далее",
            ),
            ("температура запятая минус", "температура, минус"),
            ("это точка-тире", "это точка-тире"),
        ] {
            assert_eq!(
                format_with_config_value(&cfg, input),
                expected,
                "{input}, {mode}"
            );
        }
    }
}

#[test]
fn spoken_commands_keep_user_and_model_endings_separate() {
    let mut cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true},
        "replacement_rules":[{"find":"хвост +","match":"regex","replace":""}]});
    for (input, expected) in [
        ("готово запятая", "Готово,"),
        ("готово двоеточие", "Готово:"),
        ("готово запятая далее", "Готово, далее."),
        ("хвост готово запятая", "Готово,"),
        ("хвост готово тире", "Готово —"),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
    cfg["replacement_rules"] = json!([{"find":"$","match":"regex","replace":" далее"}]);
    assert_eq!(
        format_with_config_value(&cfg, "готово запятая"),
        "Готово, далее."
    );
    cfg["replacement_rules"] = json!([{"find":"точка","replace":"точечка"}]);
    cfg["replacements_paused"] = true.into();
    assert_eq!(format_with_config_value(&cfg, "точка"), ".");
}

#[test]
fn spoken_commands_respect_replacements_and_templates() {
    for (find, replace, input, expected) in [
        ("точка", "точечка", "точка", "точечка"),
        ("конец", "точка", "конец", "точка"),
        ("знак", ";", "знак", ";"),
        ("точка с запятой", "STOP", "точка с запятой", "STOP"),
        ("с запятой", "X", "готово точка с запятой", "готово точка X"),
        ("подпись", "X", "готово точка подпись", "готово. X"),
        ("точка", "", "точка", ""),
    ] {
        let cfg = json!({"language":"ru","text_formatting":{"voice_punctuation":true,
            "punctuation_mode":"none","capitalize_sentences":false},
            "replacement_rules":[{"find":find,"replace":replace}]});
        assert_eq!(
            format_transcription_with_config_value(&cfg, input),
            expected,
            "{input}"
        );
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

#[test]
fn review_quoted_command_casing_ignores_unrelated_protected_spans() {
    let cfg = json!({"language":"ru","text_formatting":{
        "voice_punctuation":true,"punctuation_mode":"none","capitalize_sentences":false
    }});
    assert_eq!(
        format_with_config_value(&cfg, "готово. «Точка»."),
        "готово точка"
    );
    assert_eq!(
        format_with_config_value(&cfg, "5 мм. «Точка»."),
        "5 мм точка"
    );
}

#[test]
fn review_deleting_word_after_spoken_period_recapitalizes_next_word() {
    let cfg = json!({"language":"ru","text_formatting":{
        "voice_punctuation":true,"capitalize_sentences":false,"final_punctuation":false
    },"replacement_rules":[{"find":"пауза","replace":""}]});
    assert_eq!(
        format_with_config_value(&cfg, "готово точка пауза слово"),
        "готово. Слово"
    );
    assert_eq!(
        format_with_config_value(&cfg, "готово точка пауза пауза слово"),
        "готово. Слово"
    );
    assert_eq!(
        format_with_config_value(&cfg, "точка пауза тире далее"),
        "— далее"
    );
    assert_eq!(
        format_with_config_value(&cfg, "готово\nпауза тире далее"),
        "готово\n— далее"
    );
}

#[test]
fn review_completed_tselykh_decimal_stops_before_spoken_comma_and_next_number() {
    let cfg = json!({"language":"ru","text_formatting":{
        "voice_punctuation":true,"normalize_russian_numbers":true,
        "punctuation_mode":"none","capitalize_sentences":false,"final_punctuation":false
    }});
    for (input, expected) in [
        ("ноль целых ноль пять запятая два", "0,05, 2"),
        ("ноль целых 05 запятая два", "0,05, 2"),
        ("две целых три семь запятая пять", "2,37, 5"),
        ("один запятая два запятая три", "один, два, три"),
        ("две целых три запятая два", "две целых три, два"),
    ] {
        assert_eq!(format_with_config_value(&cfg, input), expected, "{input}");
    }
}

#[test]
fn review_unicode_hyphens_and_two_word_semicolon_replacements_stay_literal() {
    let mut cfg = json!({"language":"ru","text_formatting":{
        "voice_punctuation":true,"punctuation_mode":"none",
        "capitalize_sentences":false,"final_punctuation":false
    }});
    for compound in ["точка\u{2011}тире", "точка\u{2010}тире"] {
        assert_eq!(
            format_with_config_value(&cfg, compound),
            compound,
            "{compound}"
        );
    }
    cfg["replacement_rules"] = json!([{"find":"запятой","replace":"X"}]);
    for input in ["точка запятой", "Точка запятой."] {
        assert_eq!(
            format_transcription_with_config_value(&cfg, input),
            "точка X",
            "{input}"
        );
    }
}
