//! Console entry point. Share the native readers without linking the desktop runtime.

mod cli;
mod dictionaries;
#[allow(dead_code, unused_imports)]
mod formatter;
#[allow(dead_code)]
mod model;
mod mutex_recover;
mod portable;
#[allow(dead_code)]
#[path = "history/query.rs"]
mod query;
mod redaction;
mod speech_language;
#[allow(dead_code)]
mod spelling;
mod text_protection;
#[allow(dead_code)]
mod ui_text;

fn main() -> std::process::ExitCode {
    cli::run()
}
