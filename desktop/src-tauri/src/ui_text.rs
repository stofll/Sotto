//! Localization of the strings that are born in Rust.
//!
//! Russian source strings are keys. Native dictionaries load once per language
//! and are embedded so that tray actions work without a webview.
//! The language is kept in an atomic rather than in Tauri state, because it has
//! to be read from places without an `AppHandle` — the engine thread, say.
//!
//! Log strings and the filler words from `formatter.rs` do NOT belong here: the
//! former are read by a developer, the latter belong to the language of speech.

use std::sync::atomic::{AtomicU8, Ordering};

use serde_json::Value;

const RU: u8 = 0;
const EN: u8 = 1;

static LOCALE: AtomicU8 = AtomicU8::new(RU);

/// The config key. Separate from `language`: that one is about speech.
pub const CONFIG_KEY: &str = "ui_language";

type Catalog = std::collections::HashMap<String, String>;

macro_rules! languages {
    ($($tag:literal),*) => {
        pub(crate) const LOCALES: &[&str] = &["ru", "en", $($tag),*];
        fn catalog(tag: &str) -> Option<&'static Catalog> {
            match tag {
                $($tag => {
                    static STRINGS: std::sync::OnceLock<Catalog> = std::sync::OnceLock::new();
                    Some(STRINGS.get_or_init(|| serde_json::from_str(include_str!(concat!("ui_text/", $tag, ".json"))).expect("validated native locale")))
                },)*
                _ => None,
            }
        }
    }
}

languages!(
    "de", "fr", "es", "it", "pt-BR", "pt-PT", "uk", "pl", "nl", "tr", "cs", "ro", "zh-Hans",
    "zh-Hant", "ja", "ko"
);

pub fn set_from_config(config: &Value) {
    LOCALE.store(
        resolve_locale(config, system_locale().as_deref()),
        Ordering::Relaxed,
    );
}

pub(crate) fn interface_language(config: &Value) -> &'static str {
    LOCALES[resolve_locale(config, system_locale().as_deref()) as usize]
}

pub(crate) fn system_language_wire(tag: &str) -> &'static str {
    let tag = tag
        .split(['.', '@'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut parts = tag.split(['-', '_']);
    let base = parts.next().unwrap_or_default();
    match (base, parts.next()) {
        ("pt", Some("br")) => "pt-BR",
        ("pt", Some("pt")) => "pt-PT",
        ("zh", Some("hant" | "tw" | "hk" | "mo")) => "zh-Hant",
        ("zh", Some("hans" | "cn" | "sg")) => "zh-Hans",
        ("pt", _) => "pt",
        ("zh", _) => "zh",
        _ => LOCALES
            .iter()
            .copied()
            .find(|&code| code == base)
            .unwrap_or("other"),
    }
}

pub(crate) fn supported_locale(code: &str) -> Option<u8> {
    let code = match code {
        "pt" => "pt-BR",
        "zh" => "zh-Hans",
        _ => code,
    };
    LOCALES.iter().position(|&tag| tag == code).map(|i| i as u8)
}

fn resolve_locale(config: &Value, system: Option<&str>) -> u8 {
    config
        .get(CONFIG_KEY)
        .and_then(Value::as_str)
        .and_then(supported_locale)
        .or_else(|| system.and_then(|tag| supported_locale(system_language_wire(tag))))
        .unwrap_or(EN)
}

#[cfg(windows)]
pub(crate) fn system_locale() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

    // LOCALE_NAME_MAX_LENGTH is 85 including the terminating NUL.
    let mut buffer = [0u16; 85];
    // SAFETY: the buffer is live and its real length travels with the
    // pointer, so the callee cannot write past `LOCALE_NAME_MAX_LENGTH`.
    let written = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
    windows_locale_name(&buffer, written)
}

#[cfg(any(windows, test))]
fn windows_locale_name(buffer: &[u16], written: i32) -> Option<String> {
    if written <= 1 {
        return None;
    }
    let units = buffer.get(..written as usize)?;
    Some(String::from_utf16_lossy(&units[..units.len() - 1]))
}

#[cfg(not(windows))]
pub(crate) fn system_locale() -> Option<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .filter(|value| !value.trim().is_empty())
        });
    // Finder-launched applications may have no POSIX locale environment.
    #[cfg(target_os = "macos")]
    if locale.as_deref().is_none_or(|tag| {
        let language = tag.split('.').next().unwrap_or_default();
        ["C", "POSIX", "UTF-8"]
            .iter()
            .any(|name| language.eq_ignore_ascii_case(name))
    }) {
        return objc2_foundation::NSLocale::preferredLanguages()
            .to_vec()
            .into_iter()
            .map(|tag| tag.to_string())
            .find(|tag| supported_locale(system_language_wire(tag)).is_some());
    }
    locale
}

/// Translate a string. The key is the Russian original.
pub fn t(key: &str) -> String {
    translate(key, LOCALE.load(Ordering::Relaxed)).to_string()
}

fn translate(key: &str, locale: u8) -> &str {
    if locale == RU {
        return key;
    }
    catalog(LOCALES[locale as usize])
        .and_then(|strings| strings.get(key).map(String::as_str))
        .or_else(|| en(key))
        .unwrap_or(key)
}

fn en(key: &str) -> Option<&'static str> {
    Some(match key {
        "Выход" => "Quit",
        "Отменить диктовку" => "Cancel dictation",
        "Идёт запись" => "Recording",
        "Запись завершена" => "Recording stopped",
        "Микрофон недоступен. Проверьте вход PipeWire или PulseAudio и выберите микрофон в настройках." => "Microphone unavailable. Check your PipeWire or PulseAudio input and choose a microphone in Settings.",
        "Диктовка Sotto" => "Sotto dictation",
        "Начать или завершить диктовку" => "Start or stop dictation",
        "Сеанс вставки Wayland прерван. Проверьте текст в активном окне и заново разрешите вставку в настройках." => "The Wayland paste session was interrupted. Check the text in the active window and allow paste again in Settings.",
        "Не удалось зарегистрировать AppImage. Проверьте путь и скрытый файл com.sotto.app.AppImage.desktop в каталоге applications." => "Could not register the AppImage. Check its path and the hidden com.sotto.app.AppImage.desktop entry in the applications directory.",
        "Не удалось определить клавишу вставки. Проверьте раскладку."=>"Could not identify the paste key. Check your keyboard layout.",
        "Проверьте текст в активном окне перед повторной вставкой."=>"Check the active window before pasting again.",
        "Проверьте текст в активном окне. При необходимости скопируйте диктовку из истории."=>"Check the active window. If needed, copy the dictation from History.",
        "Не удалось подтвердить доставку. Проверьте активное окно и откройте Sotto для восстановления текста."=>"Could not confirm delivery. Check the active window and open Sotto to recover the text.",
        "Не удалось начать запись. Проверьте микрофон в Sotto."=>"Could not start recording. Check the microphone in Sotto.",
        "Выбранный микрофон недоступен или его имя не уникально. Выберите другой вход или системный микрофон в настройках."=>"The selected microphone is unavailable or has a duplicate name. Choose a different input or the system default in Settings.",
        "Поток микрофона прерван. Проверьте подключение и повторите тест."=>"The microphone stream was interrupted. Check the connection and try the test again.",
        "Диктовка прервана. Проверьте микрофон и модель в Sotto."=>"Dictation was interrupted. Check your microphone and model in Sotto.",
        "Не удалось сохранить диктовку. Текст мог остаться в буфере обмена. Проверьте активное окно и откройте Sotto."=>"Could not save your dictation. The text may still be on the clipboard. Check the active window and open Sotto.",
        "Запрос на вставку Wayland отменён или заменён новым."=>"The Wayland paste request was cancelled or superseded.",
        "Комбинация вставки отправлена. Проверьте, сработал ли Enter."=>"Paste shortcut sent. Check whether Enter worked.",
        "Комбинация вставки отправлена. Enter пропущен. Проверьте активное окно."=>"Paste shortcut sent. Enter was skipped. Check the active window.",
        "Комбинация вставки отправлена. Проверьте, сработал ли Enter, и заново разрешите вставку Wayland."=>"Paste shortcut sent. Check whether Enter worked and grant Wayland paste access again.",
        "Wayland требует сочетание клавиш." => "Choose a keyboard shortcut on Wayland.",
        "Wayland не назначил сочетание. Проверьте разрешение или настройте команду Sotto --toggle-dictation в системе." => "Wayland did not assign a shortcut. Check permissions or bind Sotto --toggle-dictation in system settings.",
        "Wayland не разрешил автоматическую вставку. Скопируйте текст из истории или повторите запрос." => "Wayland did not grant automatic paste. Copy from History or try again.",
        "Разрешите вставку Wayland в настройках Sotto или вставьте текст вручную." => "Allow Wayland paste in Sotto settings or paste manually.",
        "Буфер обмена изменился. Вставка отменена." => "The clipboard changed. Paste was cancelled.",
        "Отпустите клавиши и вставьте текст вручную." => "Release the keys and paste manually.",
        "Активное окно изменилось. Вставьте текст вручную." => "The active window changed. Paste manually.",

        "Не выбран провайдер." => "No provider selected.",
        "LLM не вернула результат." => "The LLM returned nothing.",
        "Вставьте текст для обработки." => "Paste some text to process.",
        "Модель не загружена. Откройте раздел «Модели» и выберите модель." => {
            "No model loaded. Open Models and pick one."
        }
        "Эта модель распознаёт только русскую речь." => {
            "This model transcribes Russian audio only."
        }
        "Эта модель распознаёт только английскую речь." => {
            "This model transcribes English audio only."
        }
        "Эта модель не поддерживает выбранный язык." => {
            "This model does not support the selected language."
        }
        "Эта модель уже скачивается." => "This model is already downloading.",
        "Sotto не смог прочитать буфер обмена и оставил его без изменений." => "Sotto couldn’t read the clipboard and left it unchanged.",
        "Скопируйте диктовку из истории." => "Copy the dictation from History.",
        "Не удалось скопировать текст в буфер обмена." => "Couldn’t copy the text to the clipboard.",
        "Текст скопирован. Проверьте активное окно перед ручной вставкой." => "Text copied. Check the active window before pasting manually.",
        "Не удалось восстановить прежний буфер обмена. Подождите немного, прежде чем копировать диктовку." => {
            "Could not restore the previous clipboard yet. Wait a moment before copying the dictation."
        }
        "Не удалось вставить текст в активное окно." => {
            "Could not paste into the active window."
        }
        "Текст скопирован. Нажмите ⌘V для вставки. Для автоматической вставки разрешите Sotto доступ в настройках универсального доступа macOS." => {
            "Text copied. Press ⌘V to paste. For automatic pasting, allow Sotto in macOS Accessibility settings."
        }
        "Для автоматической вставки разрешите Sotto доступ в настройках универсального доступа macOS." => {
            "For automatic pasting, allow Sotto in macOS Accessibility settings."
        }
        "Не удалось сохранить текст в историю. Он скопирован в буфер обмена." => {
            "Couldn't save the text to the history. It has been copied to the clipboard."
        }
        "Не удалось сохранить текст в историю. Откройте Sotto, чтобы скопировать диктовку." => {
            "Couldn't save the text to the history. Open Sotto to copy the dictation."
        }
        // Transcription of an attached file: the decoder, the gates and the
        // refusals.
        "Аудио" => "Audio",
        "Не удалось открыть диалог выбора файла." => "Could not open the file picker.",
        "Не удалось открыть файл: {p0}" => "Could not open the file: {p0}",
        "В файле нет звуковой дорожки." => "The file has no audio track.",
        "В файле нет звука." => "The file contains no audio.",
        "Не удалось сохранить звук." => "Couldn't save the sound.",
        "В файле не распознана речь." => "No speech was recognised in the file.",
        "Файл длиннее {p0} часов." => "The file is longer than {p0} hours.",
        "Не удалось прочитать звук из файла — возможно, он повреждён." => {
            "Could not read audio from the file — it may be damaged."
        }
        "Не удалось преобразовать частоту дискретизации файла." => {
            "Could not convert the file's sample rate."
        }
        "В файле меняется частота дискретизации. Перекодируйте его в один поток." => {
            "The file changes sample rate partway through. Re-encode it as a single stream."
        }
        "Этот формат не поддерживается. Сконвертируйте файл в wav, mp3 или m4a." => {
            "This format is not supported. Convert the file to wav, mp3 or m4a."
        }
        "Идёт транскрипция файла — дождитесь её окончания." => {
            "A file is being transcribed — wait for it to finish."
        }
        "Модель распознавания не скачана. Скачайте модель в настройках или включите облачное распознавание." => {
            "No speech recognition model has been downloaded. Download one in Settings or enable cloud transcription."
        }
        "Завершите текущую запись." => "Finish the current recording first.",
        "Движок не ответил. Попробуйте ещё раз." => "The engine did not respond. Try again.",
        "Транскрипция отменена." => "Transcription cancelled.",
        "Облачная отправка остановлена: настройки распознавания изменились во время записи." => {
            "Cloud upload stopped: recognition settings changed during the recording."
        }
        // Updates.
        "Портативная версия: скачайте новый ZIP и замените файлы приложения, сохранив папку data." => {
            "Portable version: download the new ZIP and replace the application files, keeping the data folder."
        }
        "В режиме разработки обновления недоступны" => {
            "Updates are unavailable in development builds"
        }
        "обновление больше недоступно" => "the update is no longer available",
        "Ответ сервера обновлений слишком большой." => "The update server response is too large.",
        "Не удалось проверить бета-версии. Проверьте подключение и попробуйте ещё раз." => "Could not check for beta builds. Check your connection and try again.",
        // Feedback report and diagnostics.
        "Не удалось прочитать логи" => "Could not read the logs",
        "Отчёт слишком большой" => "The report is too large",
        "Не удалось сохранить отчёт" => "Could not save the report",
        "Звук не обнаружен. Скажите что-нибудь, проверьте подключение, выбранный микрофон и его громкость. Тишина сама по себе не означает запрет доступа." => {
            "No sound detected. Say something, and check the connection, the selected microphone and its volume. Silence on its own does not mean access was denied."
        }
        "Тест вставки Sotto — " => "Sotto paste test — ",
        "Выберите поле для ввода текста." => "Focus a text field.",
        "Команда вставки отправлена. Проверьте, появился ли в поле текст «{p0}»." => {
            "Paste command sent. Check the field for “{p0}”."
        }
        "Вставка не удалась: {p0}" => "Paste failed: {p0}",
        // macOS Accessibility.
        "Sotto нужен доступ к Специальным возможностям (Accessibility), чтобы автоматически вставлять распознанный текст в активное окно. Откройте «Системные настройки → Конфиденциальность → Специальные возможности» и разрешите доступ для приложения." => {
            "Sotto needs Accessibility access to paste the recognised text into the active window automatically. Open System Settings → Privacy & Security → Accessibility and allow the app."
        }
        "Sotto нужен доступ к Специальным возможностям (Accessibility), чтобы автоматически вставлять распознанный текст в активное окно. Откройте «Системные настройки → Конфиденциальность → Специальные возможности» и разрешите доступ для «{p0}». Это сборка вне «Программ»: система выдаёт доступ именно этому файлу, а если он запущен из терминала — то терминалу. Включённый переключатель у другой копии Sotto здесь не поможет." => {
            "Sotto needs Accessibility access to paste the recognised text into the active window automatically. Open System Settings → Privacy & Security → Accessibility and allow «{p0}». This build is outside Applications: macOS grants access to this exact file, or to the terminal if it was started from one. A switch turned on for another copy of Sotto does not help here."
        }
        // Provider model lists; shown after «Список моделей:».
        "не задан base_url" => "base_url is not set",
        "неизвестный провайдер: {p0}" => "unknown provider: {p0}",
        "запрос не прошёл: {p0}" => "the request failed: {p0}",
        "ключ не подошёл" => "the key was rejected",
        "провайдер не отдаёт список моделей" => "the provider does not list its models",
        "провайдер вернул HTTP {p0}" => "the provider returned HTTP {p0}",
        "ответ не разобрался: {p0}" => "the response could not be parsed: {p0}",
        "ответ провайдера слишком большой" => "provider response is too large",
        "Термин словаря должен содержать не более 128 символов и 8 слов." => {
            "A dictionary term may contain at most 128 characters and 8 words."
        }
        "В активных пользовательских словарях допускается не более 5000 разных терминов." => {
            "Active personal dictionaries may contain at most 5,000 distinct terms."
        }
        "JSON-файл словаря должен быть не больше 16 МиБ." => "The dictionary JSON file must be no larger than 16 MiB.",
        "Некорректный JSON словаря. Ожидаются version, name, description и words." => {
            "Invalid dictionary JSON. Expected version, name, description and words."
        }
        "Эта версия файла словаря не поддерживается." => "This dictionary file version is not supported.",
        "У словаря должно быть название." => "The dictionary must have a name.",
        "Каждый термин словаря должен быть непустой строкой без переносов." => {
            "Each dictionary term must be a non-empty line without line breaks."
        }
        "Не удалось подготовить файл словаря." => "Could not prepare the dictionary file.",
        "Не удалось сохранить файл словаря." => "Could not save the dictionary file.",
        "У правила должно быть заполнено поле поиска." => "The rule must have a search value.",
        "Пустой вариант поиска около «|»." => "Empty search variant next to “|”.",
        "В поле поиска есть повторяющиеся варианты." => "The search field contains duplicate variants.",
        "Текст поиска совпадает с заменой." => "The search text and replacement are identical.",
        "Не удалось проверить правила замены." => "Could not validate the replacement rules.",
        "копирование" => "Copy",
        "вставка" => "Paste",
        "вырезание" => "Cut",
        "отмена действия" => "Undo",
        "выделение всего текста" => "Select All",
        "сохранение" => "Save",
        "открытие файла" => "Open",
        "новый документ или окно" => "New document or window",
        "печать" => "Print",
        "поиск" => "Find",
        "новая вкладка" => "New tab",
        "закрытие вкладки или окна" => "Close tab or window",
        "обновление страницы" => "Reload",
        "повтор действия" => "Redo",
        "переключение приложений" => "Switch applications",
        "блокировка экрана" => "Lock screen",
        "диспетчер задач" => "Task Manager",
        "выход из приложения" => "Quit application",
        "скрытие приложения" => "Hide application",
        "сворачивание окна" => "Minimize window",
        "поиск Spotlight" => "Spotlight search",
        "принудительное завершение приложения" => "Force Quit",
        "Сочетание занято командой «{action}». Выберите другое." => "This shortcut is used for {action}. Choose another.",
        "Right Command доступен только на macOS." => "Right Command is only available on macOS.",
        "Правые модификаторы и кнопки мыши поддерживаются на Windows и macOS." => {
            "Right-side modifiers and mouse buttons are supported on Windows and macOS."
        }
        "Для правых модификаторов и кнопок мыши разрешите Sotto доступ в настройках универсального доступа macOS." => {
            "For right-side modifiers and mouse buttons, allow Sotto in macOS Accessibility settings."
        }
        "Не удалось создать обработчик событий macOS. Проверьте разрешения в Универсальном доступе." => {
            "Could not create the macOS event listener. Check Accessibility permissions."
        }
        "провайдер вернул пустой список" => "the provider returned an empty list",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn russian_is_the_identity() {
        // Other modules test localized errors in parallel; never change the
        // process-wide locale just to exercise translation lookup.
        assert_eq!(translate("Выход", RU), "Выход");
    }

    #[test]
    fn english_translates_known_keys() {
        assert_eq!(translate("Выход", EN), "Quit");
        assert_eq!(
            translate("Не выбран провайдер.", EN),
            "No provider selected."
        );
    }

    #[test]
    fn unknown_key_falls_back_to_the_original() {
        // The worst case is mixed language, not an empty string in the UI.
        assert_eq!(translate("Такого ключа нет", EN), "Такого ключа нет");
    }

    #[test]
    fn windows_locale_uses_only_the_reported_name_without_its_terminator() {
        let buffer: Vec<_> = "en-GB\0unused".encode_utf16().collect();
        assert_eq!(windows_locale_name(&buffer, 0), None);
        assert_eq!(windows_locale_name(&[0], 1), None);
        assert_eq!(windows_locale_name(&buffer, 6).as_deref(), Some("en-GB"));
        assert_eq!(windows_locale_name(&[0], 6), None);
    }

    #[test]
    fn missing_or_unknown_value_uses_supported_system_locale() {
        assert_eq!(resolve_locale(&json!({}), Some("ru-RU")), RU);
        assert_eq!(resolve_locale(&json!({}), Some("en-US")), EN);
        for (system, expected) in [
            ("de-DE", "de"),
            ("pt_BR.UTF-8", "pt-BR"),
            ("pt-PT", "pt-PT"),
            ("zh_TW", "zh-Hant"),
            ("zh", "zh-Hans"),
            ("xx", "en"),
        ] {
            assert_eq!(
                LOCALES[resolve_locale(&json!({}), Some(system)) as usize],
                expected
            );
        }
        assert_eq!(
            resolve_locale(&json!({"ui_language":"de"}), Some("en-US")),
            supported_locale("de").unwrap()
        );
        assert_eq!(
            resolve_locale(&json!({ "ui_language": 42 }), Some("ru-RU")),
            RU
        );
    }

    #[test]
    fn native_catalogs_cover_the_english_table() {
        let keys = translation_keys(include_str!("ui_text.rs"));
        for tag in &LOCALES[2..] {
            let strings = catalog(tag).unwrap();
            assert_eq!(strings.len(), keys.len(), "{tag}");
            for key in &keys {
                let text = &strings[key];
                assert!(!text.trim().is_empty(), "{tag}: {key}");
                let placeholders = |s: &str| {
                    let mut names: Vec<_> = s
                        .split('{')
                        .skip(1)
                        .filter_map(|part| part.split_once('}').map(|(name, _)| name.to_owned()))
                        .collect();
                    names.sort();
                    names
                };
                assert_eq!(placeholders(key), placeholders(text), "{tag}: {key}");
            }
        }
    }

    #[test]
    fn explicit_config_wins_over_the_system_locale() {
        assert_eq!(
            resolve_locale(&json!({ "ui_language": "ru" }), Some("en-US")),
            RU
        );
        assert_eq!(
            resolve_locale(&json!({ "ui_language": "en" }), Some("ru-RU")),
            EN
        );
    }

    /// Every key in the table must occur in the code — otherwise a translation
    /// hangs there as dead weight and drifts from the original unnoticed.
    ///
    /// Both halves are read off disk: the keys from `en()` below, the code from
    /// every `.rs` under `src/`. Hand-written lists of either were the weakness
    /// this replaced — a list of seven keys checked against five named files
    /// missed both a dead translation and every key that moved to a module the
    /// list had never heard of.
    #[test]
    fn every_translated_key_is_used_somewhere() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let table = root.join("ui_text.rs");
        let mut sources = Vec::new();
        collect_rust_sources(&root, &table, &mut sources);
        // Anti-vacuity: a walk that found nothing would pass every assertion
        // below without reading a line of the application.
        assert!(sources.len() > 20, "the source walk found almost no files");

        let keys = translation_keys(&std::fs::read_to_string(&table).unwrap());
        assert!(keys.len() > 20, "the table parser found almost no keys");

        for key in keys {
            assert!(
                sources.iter().any(|source| source.contains(&key)),
                "the translation exists but the string is not in the code: {key}"
            );
        }
    }

    /// A key that exists only as a match arm is dead weight. Comparing the
    /// table path as a string used to miss this on Windows: `PathBuf::push`
    /// spells a separator the concatenation did not, the table stayed in
    /// `sources`, and every key then "occurred" by definition.
    #[test]
    fn a_key_that_only_lives_in_the_table_counts_as_unused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let table = root.join("ui_text.rs");
        std::fs::write(
            &table,
            concat!(
                "fn en(key: &str) -> Option<&'static str> {\n",
                "    Some(match key {\n",
                "        \"DEAD_KEY_ONLY_IN_TABLE\" => \"unused\",\n",
                "        \"USED_KEY\" => \"used\",\n",
                "        _ => return None,\n",
                "    })\n",
                "}\n",
            ),
        )
        .unwrap();
        std::fs::create_dir(root.join("nested")).unwrap();
        std::fs::write(
            root.join("nested").join("lib.rs"),
            "fn f() { let _ = \"USED_KEY\"; }\n",
        )
        .unwrap();

        let mut sources = Vec::new();
        collect_rust_sources(root, &table, &mut sources);
        assert_eq!(sources.len(), 1, "the table itself must not be a source");

        let keys = translation_keys(&std::fs::read_to_string(&table).unwrap());
        assert_eq!(
            keys,
            vec!["DEAD_KEY_ONLY_IN_TABLE".to_string(), "USED_KEY".to_string()]
        );
        assert!(
            !sources
                .iter()
                .any(|source| source.contains("DEAD_KEY_ONLY_IN_TABLE")),
            "a key that lives only in the table must count as unused"
        );
        assert!(sources.iter().any(|source| source.contains("USED_KEY")));
    }

    /// Concatenating `'/'` produces a string `DirEntry::path()` will not
    /// equal on Windows, where `join` inserts `'\\'`. Comparing as `Path`
    /// still excludes the table; comparing as strings would not.
    #[cfg(windows)]
    #[test]
    fn the_table_is_excluded_when_separators_are_spelled_differently() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let table = std::path::PathBuf::from(format!("{}/ui_text.rs", root.display()));
        assert!(
            table.to_string_lossy().contains('/'),
            "self-check: the excluded path must keep the slash DirEntry will not use"
        );
        let mut sources = Vec::new();
        collect_rust_sources(&root, &table, &mut sources);
        let table_text = std::fs::read_to_string(root.join("ui_text.rs")).unwrap();
        assert!(
            !sources.iter().any(|source| source == &table_text),
            "ui_text.rs must not be a source even when excluded via a slash-spelled path"
        );
    }

    /// Every `.rs` file under `src/`, except the one holding the table itself —
    /// there every key occurs by definition.
    fn collect_rust_sources(dir: &std::path::Path, table: &std::path::Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rust_sources(&path, table, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") && path != table {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push(text);
                }
            }
        }
    }

    /// The left-hand sides of the `match` arms in `en()`. The arms are one key
    /// each and carry no escapes, so the line is its own delimiter.
    fn translation_keys(source: &str) -> Vec<String> {
        let start = source
            .find("fn en(")
            .expect("fn en(…) not found in ui_text.rs");
        source[start..]
            .lines()
            .skip(1)
            .take_while(|line| !line.starts_with('}'))
            .filter_map(|line| {
                let rest = line.trim_start().strip_prefix('"')?;
                let (literal, _) = rest.split_once("=>")?;
                Some(literal.trim_end().strip_suffix('"')?.to_string())
            })
            .collect()
    }

    /// Russian text reaches the user only through `t()`; the frontend has the
    /// same check in `check-i18n.mjs`. Speech-language content — the
    /// formatter's and spell checker's vocabulary, prompts, samples — is not
    /// UI text: whole modules are listed below, a single literal is marked with
    /// a `Speech language` comment in the three lines above it. Log strings
    /// are read by developers and stay in English.
    #[test]
    fn russian_text_reaches_the_user_only_through_t() {
        const SPEECH_MODULES: [&str; 8] = [
            "formatter.rs",
            "formatter/numbers.rs",
            "formatter/paragraphs.rs",
            "formatter/term_aliases.rs",
            "formatter/voice_punctuation.rs",
            "ai/fidelity.rs",
            "spelling.rs",
            "ui_text.rs",
        ];
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rust_paths(&src, &mut files);
        let mut offenders = Vec::new();
        for path in files {
            if SPEECH_MODULES.iter().any(|name| path.ends_with(name)) {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            // Test modules assert on the translated strings themselves.
            let code = match source
                .find("#[cfg(test)]\nmod ")
                .or_else(|| source.find("#[cfg(test)]\r\nmod "))
            {
                Some(end) => &source[..end],
                None => &source,
            };
            for (offset, literal) in string_literals(code) {
                if !literal.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')) {
                    continue;
                }
                let before = code[..offset].trim_end();
                if before.ends_with("t(") {
                    continue;
                }
                let context: Vec<&str> = before.lines().rev().take(3).collect();
                if context.iter().any(|line| line.contains("Speech language")) {
                    continue;
                }
                let line = before.lines().count().max(1);
                offenders.push(format!("{}:{line}: {literal}", path.display()));
            }
        }
        assert!(
            offenders.is_empty(),
            "Russian text outside ui_text::t():\n{}",
            offenders.join("\n")
        );
    }

    #[test]
    fn the_literal_scanner_sees_raw_strings_and_skips_comments_and_chars() {
        let source = "// «комментарий»\nlet a = t(\"ключ\");\nlet b = r#\"сырой \"x\"\"#;\nlet c = 'ы';\nlet d = \"a \\\" б\";";
        let literals: Vec<String> = string_literals(source)
            .into_iter()
            .map(|(_, text)| text)
            .collect();
        assert_eq!(literals, ["ключ", "сырой \"x\"", "a \\\" б"]);
    }

    fn collect_rust_paths(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rust_paths(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    /// String literals with the byte offset where each starts. Comments and
    /// char literals are skipped so their quotes do not open a string.
    fn string_literals(source: &str) -> Vec<(usize, String)> {
        let bytes = source.as_bytes();
        let mut found = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    i = source[i..].find('\n').map_or(bytes.len(), |n| i + n);
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i = source[i + 2..]
                        .find("*/")
                        .map_or(bytes.len(), |n| i + n + 4);
                }
                b'\'' => {
                    // A char literal closes within a few bytes; a lifetime
                    // does not, and is stepped over as a plain character.
                    let rest = &source[i + 1..];
                    let close = if rest.starts_with('\\') {
                        rest[2..].find('\'').map(|n| n + 2)
                    } else {
                        rest.char_indices()
                            .nth(1)
                            .filter(|(_, c)| *c == '\'')
                            .map(|(n, _)| n)
                    };
                    i += close.map_or(1, |n| n + 2);
                }
                b'r' if matches!(bytes.get(i + 1), Some(b'"' | b'#'))
                    && (i == 0
                        || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')) =>
                {
                    let hashes = source[i + 1..].bytes().take_while(|b| *b == b'#').count();
                    let open = i + 1 + hashes;
                    if bytes.get(open) != Some(&b'"') {
                        i += 1;
                        continue;
                    }
                    let terminator = format!("\"{}", "#".repeat(hashes));
                    let body = open + 1;
                    let end = source[body..]
                        .find(&terminator)
                        .map_or(bytes.len(), |n| body + n);
                    found.push((i, source[body..end].to_string()));
                    i = end + terminator.len();
                }
                b'"' => {
                    let body = i + 1;
                    let mut j = body;
                    while j < bytes.len() && bytes[j] != b'"' {
                        j += if bytes[j] == b'\\' { 2 } else { 1 };
                    }
                    found.push((i, source[body..j.min(bytes.len())].to_string()));
                    i = j + 1;
                }
                _ => i += 1,
            }
        }
        found
    }
}
