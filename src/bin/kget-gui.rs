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
use std::io::IsTerminal;

#[path = "../gui.rs"]
mod gui;

/// KGet desktop app (egui). Downloads run in this process; use the `kget`
/// CLI for scripts, the daemon and the terminal UI.
#[derive(Parser)]
#[command(name = "kget-gui", version)]
struct Args {
    /// URL, file or `kget://` link to put in the URL field (also what the
    /// system passes when a file is dropped on the app or a kget:// link is
    /// opened)
    url: Option<String>,

    /// Print diagnostics (version, OS, config folder, helper tools) and exit,
    /// like `kget --doctor`
    #[arg(long)]
    doctor: bool,
}

fn main() {
    let args = match Args::try_parse() {
        Ok(args) => args,
        // --help and --version print to the terminal and exit 0.
        Err(e) if !e.use_stderr() => e.exit(),
        Err(e) => fail(
            &kget::queue::redact_urls_in_text(&e.render().to_string()),
            e.exit_code(),
        ),
    };
    if args.doctor {
        match Config::load() {
            Ok(config) => kget::cli::print_doctor(&config),
            Err(e) => fail(&format!("Error: could not load the configuration: {e}"), 1),
        }
        return;
    }
    let url = match args.url.as_deref().map(kget::protocol::resolve_kget_link) {
        None => None,
        Some(Ok(url)) => Some(url),
        Some(Err(msg)) => fail(&format!("Error: {msg}"), 2),
    };
    let result = Config::load()
        .map_err(|e| format!("Could not load the configuration: {e}"))
        .and_then(|config| {
            gui::run(config, url).map_err(|e| format!("Could not open the window: {e}"))
        });
    // A rule's command started by the app does not outlive it.
    kget::process::kill_running();
    if let Err(msg) = result {
        fail(&format!("Error: {msg}"), 1);
    }
}

/// Prints `msg`, and when stderr is not a terminal also shows it in a dialog:
/// with no console (double-click on Windows, a desktop launcher on Linux)
/// stderr is invisible. In a terminal the dialog would only block it. On
/// Linux the dialog needs `zenity`; without it only stderr gets the message.
fn fail(msg: &str, code: i32) -> ! {
    eprintln!("{msg}");
    if !std::io::stderr().is_terminal() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("KGet")
            .set_description(msg.trim_end())
            .show();
    }
    std::process::exit(code);
}
