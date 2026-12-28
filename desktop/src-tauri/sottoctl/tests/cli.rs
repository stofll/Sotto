use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::{tempdir, TempDir};

struct Profile(TempDir);

impl Profile {
    fn new(config: Value) -> Self {
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("config.json"), config.to_string()).unwrap();
        Self(dir)
    }

    fn db(&self) -> Connection {
        let db = Connection::open(self.0.path().join("sotto.db")).unwrap();
        db.execute_batch(include_str!("../../src/migrations/v1.sql"))
            .unwrap();
        db.execute_batch(include_str!("../../src/migrations/v3.sql"))
            .unwrap();
        db.execute_batch(include_str!("../../src/migrations/v11.sql"))
            .unwrap();
        db
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_sottoctl"))
            .arg("--data-dir")
            .arg(self.0.path())
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
        let response: Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
        assert_eq!(response["version"], 1);
        response
    }

    fn error(&self, args: &[&str], code: &str) {
        let out = self.run(args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        let error: Value = serde_json::from_slice(&out.stderr).expect("JSON on stderr");
        assert_eq!(error["version"], 1);
        assert_eq!(error["error"], code);
        assert!(!error.to_string().contains("PRIVATE"));
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn insert(db: &Connection, id: i64, time: i64, raw: &str, model: &str) {
    db.execute(
        "INSERT INTO history (id, timestamp, raw_text, formatted_text, text, length, language,
        transcription_model, recording_file, system_prompt, processing_stats_json, ai_processing_json)
        VALUES (?1, ?2, ?3, 'Локально', 'Final', 5, 'ja', ?4, 'PRIVATE.wav', 'PRIVATE', '{}', '{}')",
        rusqlite::params![id, time, raw, model],
    ).unwrap();
}

#[test]
fn help_and_version_use_the_public_command_name() {
    let p = Profile::new(json!({}));
    for (args, expected) in [
        (vec!["--help"], "Usage: sotto "),
        (vec!["history", "--help"], "Usage: sotto history "),
        (
            vec!["--version"],
            concat!("sotto ", env!("CARGO_PKG_VERSION")),
        ),
    ] {
        let out = p.run(&args);
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(expected), "{text}");
    }
}

#[cfg(windows)]
#[test]
fn portable_cli_in_bin_uses_the_app_profile_unless_overridden() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    let data = root.path().join("data");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&data).unwrap();
    fs::write(root.path().join("portable.flag"), "").unwrap();
    let cli = bin.join("sotto.exe");
    fs::copy(env!("CARGO_BIN_EXE_sottoctl"), &cli).unwrap();
    let mut command = Command::new(cli);
    // Block any fallback to the user's installed profile.
    command.env("SOTTO_DATA_DIR", root.path()).arg("check");
    let out = command.output().unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"],
        "config_unavailable"
    );
    let other = Profile::new(json!({}));
    fs::write(data.join("config.json"), "{}").unwrap();
    assert!(command.output().unwrap().status.success());
    fs::remove_file(data.join("config.json")).unwrap();
    let out = command
        .arg("--data-dir")
        .arg(other.0.path())
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn history_filters_retained_rows_before_limiting_and_never_searches_prompts() {
    let p = Profile::new(json!({"history_max_entries":3, "api_key":"PRIVATE"}));
    let t = now() - 60;
    let db = p.db();
    insert(&db, 1, t, "не виден", "stt");
    insert(&db, 2, t, "ПрИвЕт 世界", "stt");
    insert(&db, 3, t, "привет", "other");
    insert(&db, 4, t + 10, "new", "stt");
    let result = p.ok(&[
        "history",
        "--search",
        "ПРИВЕТ",
        "--model",
        "stt",
        "--since",
        "2h",
        "--limit",
        "1",
    ]);
    assert_eq!(
        result["entries"],
        json!([{
            "id":2, "timestamp":t as f64, "language":"ja", "transcription_model":"stt",
            "raw_text":"ПрИвЕт 世界", "formatted_text":"Локально", "final_text":"Final", "truncated":false
        }])
    );
    for query in ["PRIVATE", "не виден", "%", "stt"] {
        assert_eq!(p.ok(&["history", "--search", query])["entries"], json!([]));
    }
    for query in ["локально", "FINAL"] {
        let rows = p.ok(&[
            "history",
            "--until",
            &(t + 10).to_string(),
            "--search",
            query,
        ]);
        assert_eq!(rows["entries"][0]["id"], 3);
        assert_eq!(rows["entries"].as_array().unwrap().len(), 2);
    }
    assert_eq!(
        p.ok(&["history", "--since", &(t + 1).to_string()])["entries"][0]["id"],
        4
    );
}

#[test]
fn history_since_includes_the_boundary_and_counts_whole_hours() {
    let p = Profile::new(json!({}));
    let db = p.db();
    let boundary = now() - 1800;
    insert(&db, 1, boundary - 3600, "older", "small.en");
    insert(&db, 2, boundary, "recent", "small.en");
    for since in [boundary.to_string(), "1h".to_owned()] {
        let result = p.ok(&["history", "--since", &since]);
        let rows = result["entries"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], 2);
        assert_eq!(rows[0]["transcription_model"], "small.en");
    }
}

#[test]
fn history_respects_age_and_is_bounded_even_when_retention_is_unlimited() {
    let p = Profile::new(json!({"history_retention_days":1,"history_max_entries":0}));
    let db = p.db();
    insert(&db, 1, now() - 90_000, "expired", "x");
    for id in 2..=105 {
        insert(&db, id, now(), "ok", "x");
    }
    insert(&db, 106, now(), &"音".repeat(5000), "x");
    let result = p.ok(&["history"]);
    assert_eq!(result["entries"].as_array().unwrap().len(), 20);
    assert_eq!(result["entries"][0]["truncated"], true);
    assert_eq!(
        result["entries"][0]["raw_text"]
            .as_str()
            .unwrap()
            .chars()
            .count(),
        4000
    );
    assert_eq!(
        p.ok(&["history", "--search", "expired"])["entries"],
        json!([])
    );
    for args in [
        ["--limit", "101"],
        ["--limit", "0"],
        ["--since", "NaN"],
        ["--search", " "],
        ["--model", ""],
    ] {
        p.error(&["history", args[0], args[1]], "usage");
    }
}

#[test]
fn no_creation_migration_or_fallback_on_unreadable_profile() {
    let p = Profile::new(json!({}));
    let path = p.0.path().join("sotto.db");
    p.error(&["history"], "history_unavailable");
    assert!(!path.exists());
    let db = Connection::open(&path).unwrap();
    db.execute_batch(include_str!("../../src/migrations/v1.sql"))
        .unwrap();
    drop(db);
    let original = fs::read(&path).unwrap();
    p.error(&["history"], "history_unavailable");
    assert_eq!(fs::read(path).unwrap(), original);
    let config = p.0.path().join("config.json");
    fs::write(&config, "PRIVATE").unwrap();
    p.error(&["history"], "config_unavailable");
    fs::remove_file(&config).unwrap();
    p.error(&["history"], "config_unavailable");
    assert!(!config.exists());
}

#[test]
fn inspect_sets_and_check_disabled_terms_without_dumping_configuration() {
    let p = Profile::new(json!({
        "text_formatting":{
            "enabled_presets":["development"],
            "dictionary_sets":[{"id":"mine","name":"Names","description":"PRIVATE","enabled":false,"words":["GitHub","Zoom"]}]
        },
        "replacement_rules":[{"find":"bad","replace":"PRIVATE"}],
        "ai_processing":{"system_prompt":"PRIVATE"}
    }));
    let sets = p.ok(&["dictionaries"]);
    assert!(!sets.to_string().contains("PRIVATE"));
    assert!(!sets.to_string().contains("GitHub"));
    let sets = sets["sets"].as_array().unwrap();
    assert!(sets
        .iter()
        .any(|s| s["id"] == "development" && s["enabled"] == true && s["builtin"] == true));
    assert!(sets
        .iter()
        .any(|s| s["id"] == "mine" && s["enabled"] == false && s["count"] == 2));
    let words = p.ok(&["dictionaries", "--set", "mine", "--search", "giT"]);
    assert_eq!(words["words"], json!(["GitHub"]));
    let check = p.ok(&["check", "--set", "mine", "--text", "гедхаб"]);
    assert_eq!(check["matches"][0]["to"], "GitHub");
    assert_eq!(p.ok(&["check"])["unsupported_words"], json!(["Zoom"]));
    p.error(
        &["check", "--set", "missing", "--text", "foo"],
        "set_not_found",
    );
    assert!(!p.0.path().join("sotto.db").exists());
}

#[test]
fn preview_uses_two_independent_passes_over_the_selected_original() {
    let config = json!({
        "language":"ru","text_formatting":{"enabled":false},
        "history_max_entries":2,
        "replacement_rules":[{"find":"сайт","replace":"портал"}]
    });
    let p = Profile::new(config.clone());
    let db = p.db();
    insert(&db, 1, now(), "private", "x");
    insert(&db, 2, now(), "сайт гедхаб", "x");
    insert(&db, 3, now(), "", "x");
    let result = p.ok(&["preview", "--id", "2", "--word", "GitHub"]);
    let row = &result["rows"][0];
    assert_eq!(row["id"], 2);
    assert_eq!(row["before"], "портал гедхаб");
    assert_eq!(row["after"], "портал GitHub");
    assert_eq!(row["changed"], true);
    assert!(!result.to_string().contains("Final"));
    p.error(
        &["preview", "--id", "1", "--id", "2", "--word", "GitHub"],
        "source_unavailable",
    );
    p.error(
        &["preview", "--id", "3", "--word", "GitHub"],
        "source_unavailable",
    );
    p.error(&["preview", "--word", "GitHub"], "usage");
    let current: Value =
        serde_json::from_slice(&fs::read(p.0.path().join("config.json")).unwrap()).unwrap();
    assert_eq!(current, config);
    assert_eq!(fs::read_dir(p.0.path()).unwrap().count(), 2);
}

#[test]
fn preview_appends_literal_replacement_and_observes_pause_and_word_boundaries() {
    let p = Profile::new(json!({
        "language":"en","text_formatting":{"enabled":false},
        "replacement_rules":[{"find":"name","replace":"a|b"},{"find":"done","replace":"again"}]
    }));
    let result = p.ok(&[
        "preview",
        "--find",
        "a|b",
        "--replace",
        "done",
        "--text",
        "name A|B",
        "--text",
        "a b xa|by",
    ]);
    let rows = &result["rows"];
    assert_eq!(rows[0]["before"], "a|b A|B");
    assert_eq!(rows[0]["after"], "done done");
    assert_eq!(rows[1]["changed"], false);
    let p = Profile::new(json!({"replacements_paused":true}));
    let result = p.ok(&[
        "preview",
        "--find",
        "東京",
        "--replace",
        "Tokyo",
        "--text",
        "東京",
    ]);
    assert_eq!(result["replacements_paused"], true);
    assert_eq!(result["rows"][0]["changed"], false);
}

#[test]
fn draft_is_a_new_import_only_and_preserves_every_existing_file() {
    let p = Profile::new(json!({"text_formatting":{"custom_words":["Manual"]},
        "replacement_rules":[{"find":"PRIVATE","replace":"manual","usage_count":45}]}));
    let config = p.0.path().join("config.json");
    let original = fs::read(&config).unwrap();
    let out = p.0.path().join("draft.json");
    let path = out.to_str().unwrap();
    let reply = p.ok(&["draft", "--word", "東京駅", "--out", path]);
    assert!(!reply.to_string().contains(path));
    let bytes = fs::read(&out).unwrap();
    let words: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        words,
        json!({"version":1,"name":"Sotto","description":"","words":["東京駅"]})
    );
    p.error(
        &["draft", "--word", "Other", "--out", path],
        "output_unavailable",
    );
    assert_eq!(fs::read(&out).unwrap(), bytes);
    let rule = p.0.path().join("rule.JSON");
    p.ok(&[
        "draft",
        "--find",
        "эм|си",
        "--replace",
        "MC",
        "--out",
        rule.to_str().unwrap(),
    ]);
    let rules: Value = serde_json::from_slice(&fs::read(rule).unwrap()).unwrap();
    assert_eq!(
        rules,
        json!({"replacement_rules":[{"find":"эм|си","replace":"MC","match":"word","split_variants":false}]})
    );
    p.error(
        &["draft", "--word", "More", "--out", config.to_str().unwrap()],
        "output_unavailable",
    );
    assert_eq!(fs::read(&config).unwrap(), original);
}

#[test]
fn invalid_duplicate_and_conflicting_proposals_leave_no_draft() {
    let p = Profile::new(json!({
        "text_formatting":{"custom_words":["Sotto"]},
        "replacement_rules":[{"find":"альфа | Alfa","split_variants":true,"replace":"Alpha"},
                             {"find":"beta","replace":"Beta"},{"find":"old","replace":"value","enabled":false}]
    }));
    let path = p.0.path().join("draft.json");
    let out = path.to_str().unwrap();
    for (word, code) in [
        ("Sotto", "duplicate"),
        ("sOtTo", "conflict"),
        ("bad\nword", "invalid_word"),
        (
            "one two three four five six seven eight nine",
            "invalid_word",
        ),
    ] {
        p.error(&["draft", "--word", word, "--out", out], code);
    }
    for (find, replace, code) in [
        ("Альфа", "Other", "conflict"),
        ("beta", "Beta", "duplicate"),
        ("BETA", "Other", "conflict"),
        ("old", "value", "conflict"),
        ("abc", "abc", "invalid_rule"),
        ("x", "  ", "invalid_rule"),
    ] {
        p.error(
            &["draft", "--find", find, "--replace", replace, "--out", out],
            code,
        );
    }
    p.error(
        &[
            "draft",
            "--word",
            "name",
            "--find",
            "x",
            "--replace",
            "y",
            "--out",
            out,
        ],
        "usage",
    );
    assert!(!path.exists());
}

#[test]
fn legacy_rules_match_the_import_editor_and_do_not_override_structured_rules() {
    let p =
        Profile::new(json!({"text_formatting":{"enabled":false},"replacements":{"alpha":"Beta"}}));
    p.error(
        &[
            "preview",
            "--find",
            "ALPHA",
            "--replace",
            "Different",
            "--text",
            "alpha",
        ],
        "conflict",
    );
    let result = p.ok(&[
        "preview",
        "--find",
        "Beta",
        "--replace",
        "Gamma",
        "--text",
        "alpha",
    ]);
    assert_eq!(result["rows"][0]["before"], "Beta");
    assert_eq!(result["rows"][0]["after"], "Gamma");
    let structured = Profile::new(json!({"text_formatting":{"enabled":false},
        "replacement_rules":[{"find":"other","replace":"test"}],"replacements":{"alpha":"Beta"}}));
    let result = structured.ok(&[
        "preview",
        "--find",
        "alpha",
        "--replace",
        "Alternative",
        "--text",
        "alpha",
    ]);
    assert_eq!(result["rows"][0]["before"], "alpha");
}

#[test]
fn reads_a_committed_wal_snapshot_without_waiting_for_the_app_writer() {
    let p = Profile::new(json!({"history_retention_days":0,"history_max_entries":0}));
    let db = p.db();
    db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    insert(&db, 1, 100, "committed", "stt");
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    insert(&db, 2, now(), "pending", "stt");
    let result = p.ok(&["history", "--limit", "1"]);
    assert_eq!(result["entries"][0]["raw_text"], "committed");
    db.execute_batch("COMMIT").unwrap();
    assert_eq!(
        p.ok(&["history", "--limit", "1"])["entries"][0]["raw_text"],
        "pending"
    );
}

#[test]
fn failures_and_help_do_not_disclose_arguments_or_create_files() {
    let p = Profile::new(json!({"text_formatting":{"dictionary_sets":"PRIVATE"}}));
    for args in [
        vec![],
        vec!["--PRIVATE"],
        vec!["history", "--limit", "PRIVATE"],
        vec!["preview", "--word", "PRIVATE", "--id", "1", "--text", "foo"],
    ] {
        p.error(&args, "usage");
    }
    let help = p.run(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("history"));
    p.error(&["check"], "invalid_formatting");
    assert_eq!(fs::read_dir(p.0.path()).unwrap().count(), 1);
}

#[test]
fn active_budget_and_unsupported_sample_sizes_are_rejected_without_writing() {
    let terms = (0..5000).map(|i| format!("term{i}")).collect::<Vec<_>>();
    let p = Profile::new(json!({"text_formatting":{"custom_words":terms}}));
    let out = p.0.path().join("draft.json");
    p.error(
        &["draft", "--word", "Another", "--out", out.to_str().unwrap()],
        "dictionary_limit",
    );
    assert!(!out.exists());
    let p = Profile::new(json!({}));
    let mut args = vec!["preview", "--word", "FooBar"];
    for _ in 0..11 {
        args.extend(["--text", "foo"]);
    }
    p.error(&args, "usage");
    p.error(
        &["preview", "--id", "1", "--word", "FooBar"],
        "history_unavailable",
    );
    assert!(!p.0.path().join("sotto.db").exists());
}

#[test]
fn history_only_emits_bounded_model_identifiers_and_language_tags() {
    let p = Profile::new(json!({}));
    let db = p.db();
    for (i, model) in [
        r"C:\PRIVATE\model.bin",
        "/PRIVATE/model",
        "https://PRIVATE/voice?key=test",
        "sk-PRIVATE",
        "org/sk-PRIVATE",
        "token_PRIVATE",
        "../PRIVATE",
        &"X".repeat(100_000),
    ]
    .iter()
    .enumerate()
    {
        insert(&db, i as i64 + 1, now(), "sample", model);
    }
    db.execute("UPDATE history SET language='PRIVATE/path'", [])
        .unwrap();
    insert(&db, 9, now(), "ok", "org/ExactCase-v3.1");
    db.execute("UPDATE history SET language='zh-Hant-TW' WHERE id=9", [])
        .unwrap();
    let result = p.ok(&["history"]);
    let rows = result["entries"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0]["transcription_model"], "org/ExactCase-v3.1");
    assert_eq!(rows[0]["language"], "zh-Hant-TW");
    assert!(rows[1..]
        .iter()
        .all(|r| r["transcription_model"].is_null() && r["language"].is_null()));
    assert!(!result.to_string().contains("PRIVATE"));
}

#[test]
fn literal_filters_preserve_spaces_and_never_join_distinct_stages() {
    let p = Profile::new(json!({}));
    let db = p.db();
    insert(&db, 1, now(), "bobby", "small");
    insert(&db, 2, now(), "is bob here", "other");
    insert(&db, 3, now(), "bob", "small");
    let result = p.ok(&["history", "--search", " BOB "]);
    assert_eq!(result["entries"].as_array().unwrap().len(), 1);
    assert_eq!(result["entries"][0]["id"], 2);
    assert_eq!(
        p.ok(&["history", "--model", " small "])["entries"],
        json!([])
    );
    assert_eq!(
        p.ok(&["history", "--search", "Final\nЛокально"])["entries"],
        json!([])
    );
}

#[test]
fn invalid_arguments_fail_before_loading_any_profile() {
    let p = Profile::new(json!({}));
    let other = Profile::new(json!({}));
    fs::remove_file(p.0.path().join("config.json")).unwrap();
    for args in [
        vec!["history", "--since", "bad"],
        vec!["history", "--since", "500", "--until", "400"],
        vec!["history", "--search", " "],
        vec!["history", "--model", " "],
        vec!["dictionaries", "--set", "mine", "--search", " "],
        vec!["check", "--data-dir", other.0.path().to_str().unwrap()],
    ] {
        let out = p.run(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"],
            "usage"
        );
    }
    let out = Command::new(env!("CARGO_BIN_EXE_sottoctl"))
        .args(["check", "--data-dir"])
        .arg(other.0.path())
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn personal_terms_can_enable_fuzzy_correction_of_a_builtin_spelling() {
    let p =
        Profile::new(json!({"language":"ru","text_formatting":{"enabled_presets":["ai_voice"]}}));
    let result = p.ok(&["preview", "--word", "Codex", "--text", "запусти кодекс"]);
    assert_eq!(result["rows"][0]["before"], "Запусти кодекс.");
    assert_eq!(result["rows"][0]["after"], "Запусти Codex.");
    let out = p.0.path().join("personal.json");
    p.ok(&["draft", "--word", "Codex", "--out", out.to_str().unwrap()]);
    assert!(out.exists());
}

#[test]
fn internal_draft_id_does_not_conflict_with_saved_sets() {
    let p = Profile::new(json!({"text_formatting":{"dictionary_sets":[
        {"id":"sotto-draft","name":"One","enabled":true,"words":["Manual"]},
        {"id":"sotto-draft-","name":"Two","enabled":false,"words":[]}
    ]}}));
    p.ok(&["preview", "--word", "GitHub", "--text", "гедхаб"]);
    p.error(
        &["preview", "--word", "Manual", "--text", "manual"],
        "duplicate",
    );
}

#[test]
fn dictation_language_follows_model_constraints_except_for_cloud_and_explicit_choices() {
    let p = Profile::new(json!({"ui_language":"ru","model":"small.en"}));
    let args = [
        "preview",
        "--find",
        "hello world",
        "--replace",
        "Example",
        "--text",
        "hello um world",
    ];
    let result = p.ok(&args);
    assert_eq!(result["language"], "en");
    assert_eq!(result["rows"][0]["after"], "Example.");
    for (config, lang) in [
        (
            json!({"ui_language":"ru","model":"small.en","ai_processing":{"pipeline_mode":"cloud"}}),
            "ru",
        ),
        (json!({"language":"auto","model":"small.en"}), "auto"),
        (json!({"language":" ja ","model":"small.en"}), "ja"),
    ] {
        assert_eq!(Profile::new(config).ok(&args)["language"], lang);
    }
    #[cfg(sotto_sherpa)]
    {
        let p = Profile::new(
            json!({"ui_language":"en","model":"gigaam-v3","text_formatting":{"normalize_dimensions":true}}),
        );
        let result = p.ok(&[
            "preview",
            "--find",
            "47 на 35 мм",
            "--replace",
            "47 х 35 мм",
            "--text",
            "47 на 35 мм",
        ]);
        assert_eq!(result["language"], "ru");
        assert_eq!(result["rows"][0]["changed"], false);
        let p = Profile::new(json!({"ui_language":"ru","model":"sense-voice"}));
        assert_eq!(p.ok(&args)["language"], "zh");
        let p = Profile::new(json!({"ui_language":"ru","model":"tinyasr-fr-de"}));
        assert_eq!(p.ok(&args)["language"], "auto");
    }
}

#[test]
fn legacy_map_is_only_used_by_the_rules_editor_and_keeps_js_numeric_order() {
    let p = Profile::new(json!({"language":"ru","text_formatting":{"enabled":false},
        "replacements":{"гедхаб":"OTHER","2":"10","10":"20"}}));
    let word = p.ok(&["preview", "--word", "GitHub", "--text", "открой гедхаб"]);
    assert_eq!(word["rows"][0]["before"], "открой гедхаб");
    assert_eq!(word["rows"][0]["after"], "открой GitHub");
    let rule = p.ok(&["preview", "--find", "20", "--replace", "30", "--text", "2"]);
    assert_eq!(rule["rows"][0]["before"], "20");
    assert_eq!(rule["rows"][0]["after"], "30");
    p.error(
        &[
            "preview",
            "--find",
            "гедхаб",
            "--replace",
            "GitHub",
            "--text",
            "гедхаб",
        ],
        "conflict",
    );
}

#[test]
fn literal_pipe_is_distinct_from_split_variants_with_or_without_spaces() {
    for find in ["A|B", "A | B"] {
        let p = Profile::new(json!({"text_formatting":{"enabled":false},
            "replacement_rules":[{"find":find,"replace":"old","split_variants":true,"enabled":false}]}));
        let result = p.ok(&[
            "preview",
            "--find",
            "A|B",
            "--replace",
            "new",
            "--text",
            "A|B",
        ]);
        assert_eq!(result["rows"][0]["after"], "new");
        p.error(
            &[
                "preview",
                "--find",
                "a",
                "--replace",
                "other",
                "--text",
                "a",
            ],
            "conflict",
        );
    }
}

#[test]
fn unicode_case_equivalents_conflict_even_when_lowercase_differs() {
    let p = Profile::new(
        json!({"language":"el","replacement_rules":[{"find":"ος","replace":"first"}]}),
    );
    let out = p.0.path().join("proposed.json");
    p.error(
        &[
            "draft",
            "--find",
            "οσ",
            "--replace",
            "second",
            "--out",
            out.to_str().unwrap(),
        ],
        "conflict",
    );
    assert!(!out.exists());
}

#[test]
fn import_incompatible_bom_cannot_create_a_draft() {
    let p = Profile::new(json!({}));
    let out = p.0.path().join("proposed.json");
    let path = out.to_str().unwrap();
    for word in [
        "\u{feff}",
        "one\u{feff}two three four five six seven eight nine",
    ] {
        p.error(&["draft", "--word", word, "--out", path], "invalid_word");
    }
    p.error(
        &[
            "draft",
            "--find",
            "\u{feff}Alfa",
            "--replace",
            "Alfa",
            "--out",
            path,
        ],
        "invalid_rule",
    );
    assert!(!out.exists());
}

#[test]
fn check_includes_editor_duplicates_and_contains_no_ops() {
    let p = Profile::new(json!({"replacement_rules":[
        {"find":"alpha","replace":"first"},{"find":"ALPHA","replace":"second"},
        {"find":"A|B","split_variants":true,"replace":"one"},
        {"find":"b | a","split_variants":true,"replace":"two"},
        {"find":"A|B","replace":"literal"},
        {"find":"same","match":"contains","replace":"same"}
    ]}));
    assert_eq!(p.ok(&["check"])["invalid_rule_count"], 3);
}

#[test]
fn replace_without_find_cannot_be_ignored_by_a_word_proposal() {
    let p = Profile::new(json!({}));
    let out = p.0.path().join("draft.json");
    p.error(
        &[
            "draft",
            "--word",
            "NoClip",
            "--replace",
            "Changed",
            "--out",
            out.to_str().unwrap(),
        ],
        "usage",
    );
    assert!(!out.exists());
    fs::remove_file(p.0.path().join("config.json")).unwrap();
    p.error(
        &[
            "preview",
            "--replace",
            "Changed",
            "--word",
            "NoClip",
            "--text",
            "sample",
        ],
        "usage",
    );
}

#[test]
fn history_rejects_assignments_embedded_keys_and_relative_filenames() {
    let p = Profile::new(json!({}));
    let db = p.db();
    for (i, id) in [
        "secret:PRIVATE",
        "password:PRIVATE",
        "APIKey:PRIVATE",
        "org/gpt:sk-proj-PRIVATE123456789012345",
        "models/PRIVATE.wav",
        "recordings/PRIVATE.3gp",
        "models/PRIVATE.7z",
        "sk_PRIVATE_fixture",
        "model-sk-proj-PRIVATE123456789012345",
        "model/PRIVATE.bin",
    ]
    .into_iter()
    .enumerate()
    {
        insert(&db, i as i64 + 1, now(), "sample", id);
    }
    let rows = p.ok(&["history"]);
    assert_eq!(rows["entries"].as_array().unwrap().len(), 10);
    assert!(!rows.to_string().contains("PRIVATE"));
}

#[test]
fn legacy_key_classification_precedes_trimming_and_blanks_remain_invalid() {
    let p = Profile::new(
        json!({"text_formatting":{"enabled":false},"replacements":{" 2 ":"10","10":"20"," ":"x"}}),
    );
    assert_eq!(p.ok(&["check"])["invalid_rule_count"], 1);
    let result = p.ok(&["preview", "--find", "20", "--replace", "30", "--text", "2"]);
    assert_eq!(result["rows"][0]["before"], "10");
    assert_eq!(result["rows"][0]["after"], "10");
}

#[test]
fn existing_editor_whitespace_cannot_bypass_duplicate_checks() {
    let p = Profile::new(
        json!({"text_formatting":{"custom_words":["\u{feff}alpha","\u{85}GitHub"]},
        "replacement_rules":[{"find":"\u{feff}alpha","replace":"old"}]}),
    );
    let out = p.0.path().join("proposed.json");
    let path = out.to_str().unwrap();
    p.error(&["draft", "--word", "alpha", "--out", path], "duplicate");
    p.error(&["draft", "--word", "GitHub", "--out", path], "duplicate");
    p.error(
        &[
            "draft",
            "--find",
            "alpha",
            "--replace",
            "new",
            "--out",
            path,
        ],
        "conflict",
    );
    assert!(!out.exists());
}

#[test]
fn check_trims_editor_whitespace_before_comparing_variants() {
    let p = Profile::new(json!({"replacement_rules":[
        {"find":"\u{feff}alpha|alpha","split_variants":true,"replace":"one"},
        {"find":"Beta|\u{feff}beta","split_variants":true,"replace":"two"},
        {"find":"Gamma|\u{feff}gamma","split_variants":true,"case_sensitive":true,"replace":"three"}
    ]}));
    assert_eq!(p.ok(&["check"])["invalid_rule_count"], 2);
}

#[test]
fn mixed_legacy_and_set_vocabulary_cannot_be_lost_by_an_import() {
    let p = Profile::new(json!({"text_formatting":{"custom_words":["GitHub"],
        "dictionary_sets":[{"id":"mine","name":"Mine","enabled":true,"words":["Tauri"]}]}}));
    let out = p.0.path().join("proposed.json");
    p.error(
        &["draft", "--word", "Sotto", "--out", out.to_str().unwrap()],
        "mixed_vocabulary",
    );
    p.error(
        &["preview", "--word", "Sotto", "--text", "гедхаб"],
        "mixed_vocabulary",
    );
    assert!(!out.exists());
    p.ok(&[
        "draft",
        "--find",
        "term",
        "--replace",
        "fixed",
        "--out",
        out.to_str().unwrap(),
    ]);
}

#[test]
fn colliding_personal_and_builtin_ids_stay_individually_addressable() {
    let p = Profile::new(json!({"text_formatting":{"dictionary_sets":[
        {"id":"development","name":"Mine","enabled":true,"words":["Personal"]},
        {"id":"personal:development","name":"Other","enabled":true,"words":["Second"]}
    ]}}));
    let listed = p.ok(&["dictionaries"]);
    let ids: std::collections::HashSet<_> = listed["sets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), listed["total"].as_u64().unwrap() as usize);
    assert_eq!(
        p.ok(&["dictionaries", "--set", "personal:development"])["words"],
        json!(["Personal"])
    );
    assert_eq!(
        p.ok(&["dictionaries", "--set", "personal:personal:development"])["words"],
        json!(["Second"])
    );
    assert_eq!(
        p.ok(&["check", "--set", "development", "--text", "гедхаб"])["matches"][0]["to"],
        "GitHub"
    );
}
