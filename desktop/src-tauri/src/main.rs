#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "windows/cli_path.rs"]
mod cli_path;

fn main() {
    // Installer operations must complete without initializing the desktop runtime.
    #[cfg(windows)]
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(std::ffi::OsStr::to_str)
    {
        Some("--purge-user-data") => std::process::exit(sotto_lib::purge_user_data()),
        Some("--register-cli-path") => std::process::exit(cli_path::update(true)),
        Some("--unregister-cli-path") => std::process::exit(cli_path::update(false)),
        _ => {}
    }
    sotto_lib::run();
}
