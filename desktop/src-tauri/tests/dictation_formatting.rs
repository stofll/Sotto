use serde_json::{json, Value};
use sotto_lib::formatter::{
    format_transcription_with_config_value, format_with_config_value, preview_format,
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
    assert_pipeline(&config, "Размеры: 8,8 мм. Готово!", "размеры 8,8 мм Готово");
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
