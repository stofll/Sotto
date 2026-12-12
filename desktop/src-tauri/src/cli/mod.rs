use crate::formatter::FormatterConfig;
use clap::{value_parser, Arg, ArgAction, ArgGroup, ArgMatches, Command};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

mod history;
mod proposal;
mod vocabulary;

type Result<T> = std::result::Result<T, &'static str>;

struct Profile {
    config: Value,
    database: PathBuf,
}

// In a portable installation the CLI lives in bin/ below the desktop executable.
fn portable_profile_dir() -> Option<PathBuf> {
    crate::portable::data_dir().or_else(|| {
        if !cfg!(windows) {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        if !dir.file_name()?.eq_ignore_ascii_case("bin") {
            return None;
        }
        crate::portable::data_dir_in(dir.parent()?)
    })
}

impl Profile {
    fn load(dir: Option<&PathBuf>) -> Result<Self> {
        const ID: &str = "com.sotto.app";
        let (config_dir, data_dir) = if let Some(dir) = dir.cloned().or_else(portable_profile_dir) {
            (dir.clone(), dir)
        } else {
            // A development override may point to a database with a different retention policy.
            if ["SOTTO_DATA_DIR", "SOTTO_CONFIG_DIR"]
                .iter()
                .any(|key| std::env::var_os(key).is_some())
            {
                return Err("data_dir_required");
            }
            (
                dirs::config_dir().ok_or("config_unavailable")?.join(ID),
                dirs::data_local_dir()
                    .ok_or("history_unavailable")?
                    .join(ID),
            )
        };
        let bytes =
            std::fs::read(config_dir.join("config.json")).map_err(|_| "config_unavailable")?;
        let config = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .filter(Value::is_object)
            .ok_or("config_unavailable")?;
        Ok(Self {
            config,
            database: data_dir.join("sotto.db"),
        })
    }
}

fn non_blank(value: &str) -> Result<String> {
    if value.trim().is_empty() {
        return Err("usage");
    }
    Ok(value.to_owned())
}

fn command() -> Command {
    // Keep both positions, but reject two profile selectors instead of silently
    // accepting the last occurrence of a global clap option.
    let data_dir = Arg::new("data-dir")
        .long("data-dir")
        .value_parser(value_parser!(PathBuf))
        .value_name("DIR")
        .help("Read config.json and sotto.db together from DIR");
    let set = Arg::new("set").long("set").value_name("ID");
    let text = Arg::new("text").long("text").value_name("TEXT");
    let change = |name| {
        Command::new(name)
            .arg(Arg::new("word").long("word").help("Personal term"))
            .arg(
                Arg::new("find")
                    .long("find")
                    .requires("replace")
                    .help("Literal whole word or phrase, requires --replace"),
            )
            .arg(
                Arg::new("replace")
                    .long("replace")
                    .requires("find")
                    .conflicts_with("word")
                    .help("Exact replacement text"),
            )
            .group(
                ArgGroup::new("proposal")
                    .args(["word", "find"])
                    .required(true),
            )
    };
    Command::new("sotto")
        .bin_name("sotto")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Inspect local Sotto data. Results are UTF-8 JSON.")
        .arg(data_dir.clone())
        .subcommand_required(true)
        .subcommand(history::command())
        .subcommand(
            Command::new("dictionaries")
                .about("List sets or inspect terms in one set")
                .arg(set.clone())
                .arg(
                    Arg::new("search")
                        .long("search")
                        .requires("set")
                        .value_parser(non_blank)
                        .help("Literal substring in a term"),
                )
                .arg(
                    Arg::new("offset")
                        .long("offset")
                        .default_value("0")
                        .value_parser(value_parser!(usize)),
                ),
        )
        .subcommand(
            Command::new("check")
                .about("Check saved dictionaries and rules, or test a single set")
                .arg(set.requires("text"))
                .arg(text.clone().requires("set")),
        )
        .subcommand(
            change("preview")
                .about("Compare local formatting with and without a proposed change")
                .arg(
                    text.action(ArgAction::Append)
                        .help("Sample input (repeatable)"),
                )
                .arg(
                    Arg::new("id")
                        .long("id")
                        .action(ArgAction::Append)
                        .value_parser(value_parser!(i64).range(1..))
                        .help("Retained raw dictation ID (repeatable)"),
                )
                .group(ArgGroup::new("source").args(["text", "id"]).required(true)),
        )
        .subcommand(
            change("draft")
                .about("Write a new reviewable JSON import without editing settings")
                .arg(
                    Arg::new("out")
                        .long("out")
                        .value_name("FILE.json")
                        .required(true)
                        .value_parser(value_parser!(PathBuf))
                        .help("New file for the proposed change only"),
                ),
        )
        .mut_subcommands(|cmd| cmd.arg(data_dir.clone()))
}

// Object.entries enumerates canonical JS array indices first. Classify the
// original keys before trimming and keep blank searches for editor validation.
fn legacy_editor_rules(config: &Value) -> Result<Vec<crate::formatter::ReplacementRule>> {
    let Some(map) = config.get("replacements").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let mut entries: Vec<_> = map.iter().collect();
    entries.sort_by_key(|(key, _)| {
        key.parse::<u32>()
            .ok()
            .filter(|n| n.to_string() == **key)
            .unwrap_or(u32::MAX)
    });
    entries
        .into_iter()
        .map(|(find, replace)| {
            serde_json::from_value(json!({"find":find, "replace":replace}))
                .map_err(|_| "invalid_formatting")
        })
        .collect()
}

fn execute(root: &ArgMatches) -> Result<Value> {
    let (name, args) = root.subcommand().ok_or("usage")?;
    let dir = match (root.get_one("data-dir"), args.get_one("data-dir")) {
        (Some(_), Some(_)) => return Err("usage"),
        (first, second) => first.or(second),
    };
    if name == "history" {
        return history::list(dir, args);
    }
    if name == "preview"
        && ["id", "text"].iter().any(|key| {
            args.get_raw(key)
                .is_some_and(|samples| samples.len() > proposal::MAX_SAMPLES)
        })
    {
        return Err("usage");
    }
    let mut profile = Profile::load(dir)?;
    crate::dictionaries::migrate(&mut profile.config);
    let mut settings: FormatterConfig =
        serde::Deserialize::deserialize(&profile.config).map_err(|_| "invalid_formatting")?;
    // Only the rules editor loads the legacy map. A personal word import
    // leaves it dormant, exactly as it is during live dictation.
    let uses_editor =
        name == "check" || (matches!(name, "preview" | "draft") && args.contains_id("find"));
    if uses_editor && settings.replacement_rules.is_empty() {
        settings.replacement_rules = legacy_editor_rules(&profile.config)?;
    }
    settings.language = Some(crate::speech_language::effective_language(&profile.config));
    match name {
        "dictionaries" => vocabulary::list(&settings.text_formatting, args),
        "check" => vocabulary::check(settings, args),
        "preview" | "draft" => proposal::apply(&profile, settings, name, args),
        _ => Err("usage"),
    }
}

pub(super) fn run() -> ExitCode {
    let result = match command().try_get_matches() {
        Ok(args) => execute(&args),
        Err(err) if !err.use_stderr() => {
            let _ = err.print();
            return ExitCode::SUCCESS;
        }
        // Parser diagnostics may contain search terms or paths.
        Err(_) => Err("usage"),
    };
    match result {
        Ok(value) => {
            if writeln!(io::stdout().lock(), "{value}").is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(code) => {
            let _ = writeln!(io::stderr().lock(), "{}", json!({"version":1,"error":code}));
            if code == "usage" {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
