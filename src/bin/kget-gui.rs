//! `kget-gui`: the egui desktop app as its own executable.
//!
//! Release builds ship it next to the `kget` CLI on Linux and Windows, so the
//! CLI stays small for terminal users. It only exists with `--features gui`
//! (see `required-features` in Cargo.toml). The window itself lives in
//! `src/gui.rs`, shared with `kget --gui`; add GUI features there, not here.

// On Windows, a GUI-subsystem executable opens no console window. Output still
// reaches a terminal or pipe that started it with redirected handles (CI does).
#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented
    )
)]

use clap::Parser;
use kget::config::Config;

#[path = "../gui.rs"]
mod gui;

/// KGet desktop app (egui). Downloads run in this process; use the `kget`
/// CLI for scripts, the daemon and the terminal UI.
#[derive(Parser)]
#[command(name = "kget-gui", version)]
struct Args {}

fn main() {
    let _args = Args::parse();
    let result = Config::load()
        .map_err(|e| format!("Could not load the configuration: {e}"))
        .and_then(|config| gui::run(config).map_err(|e| format!("Could not open the window: {e}")));
    if let Err(msg) = result {
        eprintln!("Error: {msg}");
        // With no console (double-click on Windows, a desktop launcher on
        // Linux), stderr is invisible, so also show the error in a dialog.
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("KGet")
            .set_description(&msg)
            .show();
        std::process::exit(1);
    }
}
