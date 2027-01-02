//! Updating the app from its own window (Windows and Linux): the Update
//! button of the notice in the status bar, and the "Update KGet" window.
//!
//! The work is done by [`kget::app_update`], in a process of its own that
//! outlives the app: this file shows its events and gives it two orders,
//! "install" ([`kget::app_update::INSTALL`]) and cancel, which is closing its
//! stdin. Nothing is downloaded before a click on Update.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;
use kget::app_update::{INSTALL, LastUpdate, Support};
use serde::{Deserialize, Serialize};

use super::Colors;

const STOPPED: &str = "The update stopped. This version still works.";

/// What the update process says.
#[derive(Debug, Clone, PartialEq)]
enum Said {
    Version(String),
    /// From 0 to 1; `None` while the file is checked
    Progress(Option<f32>),
    Ready(String),
    UpToDate,
    Error {
        code: String,
        message: String,
    },
    /// The process is gone
    Ended,
}

impl Said {
    /// From a line of its stdout; other events are not for this window.
    fn parse(line: &str) -> Option<Self> {
        let event: serde_json::Value = serde_json::from_str(line).ok()?;
        let text = |name: &str| event[name].as_str().unwrap_or_default().to_string();
        Some(match event["event"].as_str()? {
            "update" => Said::Version(text("latest")),
            "progress" => Said::Progress(event["percent"].as_f64().map(|p| (p / 100.0) as f32)),
            "phase" => Said::Progress(None),
            "update_ready" => Said::Ready(text("version")),
            "completed" => Said::UpToDate,
            "error" => Said::Error {
                code: text("code"),
                message: text("message"),
            },
            _ => return None,
        })
    }
}

/// The update process, or one played by a test.
struct Run {
    /// Closed to cancel
    orders: Option<Box<dyn Write + Send>>,
    said: mpsc::Receiver<Said>,
}

impl Run {
    fn start() -> std::io::Result<Self> {
        let mut child = kget::app_update::start(true)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        let (Some(stdin), Some(stdout)) = (stdin, stdout) else {
            return Err(std::io::Error::other("the update has no pipes"));
        };
        Ok(Self::follow(stdin, stdout, move || {
            let _ = child.wait();
        }))
    }

    /// Reads on a thread until `events` closes, then `wait`s for the end.
    fn follow(
        orders: impl Write + Send + 'static,
        events: impl Read + Send + 'static,
        wait: impl FnOnce() + Send + 'static,
    ) -> Self {
        let (tx, said) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(events).lines() {
                let Ok(line) = line else { break };
                if let Some(event) = Said::parse(&line) {
                    let _ = tx.send(event);
                }
            }
            wait();
            let _ = tx.send(Said::Ended);
        });
        Self {
            orders: Some(Box::new(orders)),
            said,
        }
    }
}

/// What the window shows.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// This KGet is updated by something else
    ByHand {
        command: Option<String>,
        message: String,
    },
    Downloading {
        fraction: Option<f32>,
    },
    Ready,
    /// "install" was sent and the app is closing
    Restarting,
    /// Until the process is gone
    Cancelling,
    UpToDate,
    Failed {
        title: String,
        message: String,
        /// Not an error: something to do, or that the person chose
        calm: bool,
    },
    /// Windows has to restart to put the last files in place
    RestartWindows,
}

/// `update_restart`: until Windows restarts, the open app can still be the
/// old one, and must not offer the version that is already installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct WaitsForRestart {
    version: String,
    /// Unix seconds
    updated_at: u64,
}

impl WaitsForRestart {
    /// `uptime`: seconds since the system started, if known.
    fn still(&self, now: u64, uptime: Option<u64>) -> bool {
        uptime.is_some_and(|up| now.saturating_sub(up) <= self.updated_at)
    }
}

/// Seconds since Windows started. A shutdown with fast startup does not
/// count, and does not put the files in place either.
fn uptime() -> Option<u64> {
    #[cfg(windows)]
    {
        // SAFETY: no arguments, and it cannot fail.
        let ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
        Some(ms / 1000)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn waits_path() -> Option<PathBuf> {
    let dir = kget::config::config_dir().ok()?;
    Some(dir.join("update-restart.json"))
}

fn read_waits(path: &Path) -> Option<WaitsForRestart> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// What the app has to do after a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Ask {
    Nothing,
    /// The new version is put in place once the app is gone
    Quit,
}

pub(super) struct Updater {
    version: String,
    support: Option<Support>,
    asked_support: Option<mpsc::Receiver<Support>>,
    run: Option<Run>,
    step: Option<Step>,
    waits: Option<WaitsForRestart>,
    /// For the status bar, once
    news: Option<String>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            version: String::new(),
            support: None,
            asked_support: None,
            run: None,
            step: None,
            waits: None,
            news: None,
        }
    }

    /// When the app opens: how the update that closed it ended.
    pub fn app_opened(&mut self) {
        if let Some(path) = waits_path()
            && let Some(waits) = read_waits(&path)
        {
            if waits.still(super::unix_now(), uptime()) {
                self.waits = Some(waits);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
        if let Some(last) = kget::app_update::last_result() {
            self.ended(last);
        }
    }

    /// `updated` says whether it worked; the code only says more about it.
    fn ended(&mut self, last: LastUpdate) {
        self.version = last.version.clone();
        let code = last.code.as_deref().unwrap_or_default();
        if !last.updated {
            self.step = Some(failed(code, &last.message, &last.version));
        } else if code == "update_restart" {
            let waits = WaitsForRestart {
                version: last.version,
                updated_at: super::unix_now(),
            };
            if let Some(path) = waits_path()
                && let Ok(json) = serde_json::to_vec(&waits)
            {
                let _ = std::fs::write(path, json);
            }
            self.waits = Some(waits);
            self.step = Some(Step::RestartWindows);
        } else {
            self.step = None;
            self.news = Some(if code == "update_old_daemon" {
                format!(
                    "KGet was updated to {}, but the downloads still run in the old version. To \
                     change it, run kget daemon stop or restart the computer.",
                    last.version
                )
            } else {
                format!("KGet was updated to {}", last.version)
            });
        }
    }

    /// Whether to tell about `version`: not if it only waits for Windows.
    pub fn offers(&self, version: &str) -> bool {
        self.waits.as_ref().is_none_or(|w| w.version != version)
    }

    /// Find out what this installation can do about the new version: on
    /// Linux the package manager is asked, so not on the window's thread.
    pub fn found(&mut self, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(kget::app_update::support());
            ctx.request_repaint();
        });
        self.asked_support = Some(rx);
    }

    /// The button beside the notice; nothing until its text is known.
    pub fn button(&mut self, ui: &mut egui::Ui, version: &str) {
        if let Some(rx) = &self.asked_support
            && let Ok(support) = rx.try_recv()
        {
            self.support = Some(support);
            self.asked_support = None;
        }
        let text = match &self.support {
            None => return,
            Some(Support::Button) => "Update",
            Some(_) => "How to Update",
        };
        let idle = self.run.is_none();
        if ui
            .add_enabled(idle, egui::Button::new(text).small())
            .clicked()
        {
            self.version = version.to_string();
            self.click(Run::start);
        }
    }

    fn click(&mut self, start: impl FnOnce() -> std::io::Result<Run>) {
        // Never two at a time: they would replace the same files.
        if self.run.is_some() {
            return;
        }
        if let Some(Support::Command { command, message }) = &self.support {
            self.step = Some(Step::ByHand {
                command: command.clone(),
                message: message.clone(),
            });
            return;
        }
        self.step = Some(match start() {
            Ok(run) => {
                self.run = Some(run);
                Step::Downloading { fraction: None }
            }
            Err(e) => failed("", &format!("Could not start the update: {e}"), ""),
        });
    }

    fn poll(&mut self) {
        while let Some(run) = &self.run {
            match run.said.try_recv() {
                Ok(said) => self.hear(said),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.hear(Said::Ended),
            }
        }
    }

    fn hear(&mut self, said: Said) {
        let downloading = matches!(self.step, Some(Step::Downloading { .. }));
        match said {
            Said::Ended => {
                self.run = None;
                match self.step {
                    Some(Step::Cancelling) => self.step = None,
                    // This app did not close in time, so it reads the result.
                    Some(Step::Restarting) => match kget::app_update::last_result() {
                        Some(last) => self.ended(last),
                        None => self.step = Some(failed("", STOPPED, "")),
                    },
                    Some(Step::Downloading { .. } | Step::Ready) => {
                        self.step = Some(failed("", STOPPED, ""))
                    }
                    _ => {}
                }
            }
            // Said before it knew of the cancellation.
            _ if !downloading => {}
            Said::Version(version) => self.version = version,
            Said::Progress(fraction) => self.step = Some(Step::Downloading { fraction }),
            Said::Ready(version) => {
                self.version = version;
                self.step = Some(Step::Ready);
            }
            Said::UpToDate => self.step = Some(Step::UpToDate),
            Said::Error { code, message } => {
                self.step = Some(failed(&code, &message, &self.version))
            }
        }
    }

    /// Closing its stdin is the order: a killed process leaves files behind.
    fn cancel(&mut self) {
        match &mut self.run {
            Some(run) => {
                run.orders = None;
                self.step = Some(Step::Cancelling);
            }
            None => self.step = None,
        }
    }

    fn install(&mut self) -> Ask {
        let orders = self.run.as_mut().and_then(|run| run.orders.as_mut());
        let sent = orders.is_some_and(|orders| {
            writeln!(orders, "{INSTALL}")
                .and_then(|_| orders.flush())
                .is_ok()
        });
        if sent {
            self.step = Some(Step::Restarting);
            Ask::Quit
        } else {
            self.step = Some(failed("", STOPPED, ""));
            Ask::Nothing
        }
    }

    pub fn take_news(&mut self) -> Option<String> {
        self.news.take()
    }

    /// The window, while there is something to show. `stopping`: downloads
    /// of this app that the restart interrupts.
    pub fn show(&mut self, ctx: &egui::Context, c: &Colors, stopping: usize) -> Ask {
        self.poll();
        if self.run.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let Some(step) = self.step.clone() else {
            return Ask::Nothing;
        };
        let (mut open, mut ask) = (true, Ask::Nothing);
        egui::Window::new("Update KGet")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ask = self.contents(ui, c, &step, stopping);
            });
        if !open {
            match step {
                // Nothing can be taken back any more.
                Step::Restarting | Step::Cancelling => {}
                Step::Downloading { .. } | Step::Ready => self.cancel(),
                _ => self.step = None,
            }
        }
        ask
    }

    fn contents(&mut self, ui: &mut egui::Ui, c: &Colors, step: &Step, stopping: usize) -> Ask {
        let version = self.version.clone();
        let wrapped = |ui: &mut egui::Ui, text: String, color| {
            ui.add(egui::Label::new(egui::RichText::new(text).color(color)).wrap());
        };
        let mut ask = Ask::Nothing;
        match step {
            Step::ByHand { command, message } => {
                wrapped(ui, message.clone(), c.text_primary);
                if let Some(command) = command {
                    ui.add_space(6.0);
                    let command_text = egui::RichText::new(command).monospace();
                    ui.add(egui::Label::new(command_text).wrap());
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if let Some(command) = command
                        && ui.button("Copy").clicked()
                    {
                        ui.ctx().copy_text(command.clone());
                    }
                    self.close_button(ui);
                });
            }
            Step::Downloading { fraction } => {
                ui.label(match fraction {
                    Some(_) => format!("Downloading KGet {version}"),
                    None => format!("Preparing KGet {version}"),
                });
                ui.add_space(6.0);
                match fraction {
                    Some(f) => {
                        ui.add(egui::ProgressBar::new(*f).show_percentage());
                    }
                    None => {
                        ui.spinner();
                    }
                }
                ui.add_space(8.0);
                if ui.button("Cancel").clicked() {
                    self.cancel();
                }
            }
            Step::Ready => {
                ui.label(format!("KGet {version} is ready to be installed."));
                ui.add_space(4.0);
                let note = match stopping {
                    0 => "KGet closes and opens again. The system may ask for permission.".into(),
                    n => format!(
                        "KGet closes and opens again. The system may ask for permission. {} \
                         stopped: Resume continues what was downloaded.",
                        if n == 1 {
                            "1 download is".to_string()
                        } else {
                            format!("{n} downloads are")
                        }
                    ),
                };
                wrapped(ui, note, c.text_secondary);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Restart to Update").clicked() {
                        ask = self.install();
                    }
                    if ui.button("Cancel").clicked() {
                        self.cancel();
                    }
                });
            }
            Step::Restarting => {
                ui.label("Closing KGet to update it…");
            }
            Step::Cancelling => {
                ui.label("Cancelling…");
            }
            Step::UpToDate => {
                ui.label("KGet is up to date.");
                ui.add_space(8.0);
                self.close_button(ui);
            }
            Step::Failed {
                title,
                message,
                calm,
            } => {
                let color = if *calm { c.text_primary } else { c.error };
                wrapped(ui, title.clone(), color);
                if !message.is_empty() {
                    ui.add_space(4.0);
                    wrapped(ui, message.clone(), c.text_secondary);
                }
                ui.add_space(8.0);
                self.close_button(ui);
            }
            Step::RestartWindows => {
                ui.label(format!("KGet was updated to {version}."));
                ui.add_space(4.0);
                let note = "Restart Windows to finish: until then, the old version may still open.";
                wrapped(ui, note.into(), c.text_secondary);
                ui.add_space(8.0);
                self.close_button(ui);
            }
        }
        ask
    }

    fn close_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Close").clicked() {
            self.step = None;
        }
    }
}

/// The engine's message is always shown whole: it says what to do.
fn failed(code: &str, message: &str, version: &str) -> Step {
    let (title, calm) = match code {
        "update_cancelled" => ("The update was cancelled.".to_string(), true),
        "update_scoop_behind" => (
            format!("Scoop does not have KGet {version} yet. Try again tomorrow."),
            true,
        ),
        "update_in_use" => ("KGet is in use, so it was not updated.".to_string(), true),
        "update_app_open" => (
            "KGet did not close, so it was not updated.".to_string(),
            true,
        ),
        _ => ("KGet was not updated.".to_string(), false),
    };
    Step::Failed {
        title,
        message: message.to_string(),
        calm,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// The stdin of a played process: what was written, `None` once closed.
    #[derive(Clone, Default)]
    pub struct Orders(Arc<Mutex<Option<Vec<u8>>>>);

    impl Orders {
        pub fn text(&self) -> Option<String> {
            let bytes = self.0.lock().unwrap().clone()?;
            Some(String::from_utf8(bytes).unwrap())
        }
    }

    struct Pipe(Orders);

    impl Write for Pipe {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let mut open = self.0.0.lock().unwrap();
            open.as_mut().unwrap().extend(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Drop for Pipe {
        fn drop(&mut self) {
            *self.0.0.lock().unwrap() = None;
        }
    }

    /// An update whose process is the test: it speaks through the sender.
    pub fn played() -> (Updater, mpsc::Sender<&'static str>, Orders) {
        let mut updater = Updater::new();
        updater.version = "1.10.0".into();
        updater.support = Some(Support::Button);
        let (say, lines) = mpsc::channel::<&'static str>();
        let orders = Orders(Arc::new(Mutex::new(Some(Vec::new()))));
        let pipe = Pipe(orders.clone());
        let (tx, said) = mpsc::channel();
        updater.click(|| {
            // As `Run::follow`, one line at a time.
            std::thread::spawn(move || {
                for line in lines {
                    Said::parse(line).map(|s| tx.send(s));
                }
                let _ = tx.send(Said::Ended);
            });
            Ok(Run {
                orders: Some(Box::new(pipe)),
                said,
            })
        });
        (updater, say, orders)
    }

    pub const READY: &str = r#"{"v":1,"event":"update_ready","version":"1.10.0"}"#;

    pub fn until(updater: &mut Updater, done: impl Fn(&Updater) -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !done(updater) {
            assert!(std::time::Instant::now() < deadline, "{:?}", updater.step);
            std::thread::sleep(Duration::from_millis(2));
            updater.poll();
        }
    }

    /// Whether this installation can be updated by the button.
    pub fn support(updater: &mut Updater, support: Support) {
        updater.support = Some(support);
    }

    pub fn is_ready(updater: &Updater) -> bool {
        updater.step == Some(Step::Ready)
    }

    /// Shows how an update ended, as when the app opens.
    pub fn end(updater: &mut Updater, updated: bool, code: &str, message: &str) {
        let last = serde_json::json!({
            "version": "1.10.0", "updated": updated, "code": code, "message": message,
        });
        updater.ended(serde_json::from_value(last).unwrap());
    }

    #[test]
    fn the_events_of_the_engine_move_the_window() {
        let (mut updater, say, orders) = played();
        say.send(r#"{"v":1,"event":"progress","percent":50.0}"#)
            .unwrap();
        let half = Some(Step::Downloading {
            fraction: Some(0.5),
        });
        until(&mut updater, |u| u.step == half);
        say.send(r#"{"v":1,"event":"phase","phase":"verifying"}"#)
            .unwrap();
        until(&mut updater, |u| {
            u.step == Some(Step::Downloading { fraction: None })
        });
        say.send(READY).unwrap();
        until(&mut updater, is_ready);
        // Nothing is asked of it before the click.
        assert_eq!(orders.text().as_deref(), Some(""));
        assert_eq!(updater.install(), Ask::Quit);
        assert_eq!(orders.text().as_deref(), Some("install\n"));
        assert_eq!(updater.step, Some(Step::Restarting));
    }

    #[test]
    fn cancel_closes_stdin_and_waits_for_the_process() {
        let (mut updater, say, orders) = played();
        updater.cancel();
        assert_eq!(orders.text(), None);
        // What it says on its way out, and a second click, change nothing.
        say.send(READY).unwrap();
        updater.click(|| panic!("a second update"));
        updater.poll();
        assert_eq!(updater.step, Some(Step::Cancelling));
        drop(say);
        until(&mut updater, |u| u.step.is_none());
        assert!(updater.run.is_none());
    }

    #[test]
    fn a_process_that_ends_early_or_refuses_is_told() {
        let (mut updater, say, _) = played();
        drop(say);
        until(&mut updater, |u| u.run.is_none());
        assert_eq!(updater.step, Some(failed("", STOPPED, "")));

        let (mut updater, say, _) = played();
        say.send(r#"{"v":1,"event":"error","code":"update_no_pkexec","message":"no pkexec"}"#)
            .unwrap();
        drop(say);
        until(&mut updater, |u| u.run.is_none());
        let refused = failed("update_no_pkexec", "no pkexec", "");
        assert_eq!(updater.step, Some(refused));
    }

    /// A real process, with the pipes `kget::app_update::start` gives.
    #[cfg(unix)]
    #[test]
    fn a_real_process_is_read_and_waited_for() {
        use std::process::{Command, Stdio};
        let script = format!("echo '{READY}'; read order; echo \"$order\" > \"$0\"");
        let dir = tempfile::tempdir().unwrap();
        let told = dir.path().join("told");
        let mut child = Command::new("/bin/sh")
            .args(["-c", &script, told.to_str().unwrap()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let mut updater = Updater::new();
        updater.click(|| {
            Ok(Run::follow(stdin, stdout, move || {
                child.wait().unwrap();
            }))
        });
        until(&mut updater, is_ready);
        assert_eq!(updater.install(), Ask::Quit);
        let run = updater.run.take().unwrap();
        assert_eq!(run.said.recv(), Ok(Said::Ended));
        assert_eq!(std::fs::read_to_string(told).unwrap(), "install\n");
    }

    #[test]
    fn a_version_that_waits_for_windows_is_not_offered_again() {
        let _lock = super::super::TEST_CONFIG_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        kget::config::set_config_dir_override(Some(dir.path().to_path_buf()));
        let mut updater = Updater::new();
        assert!(updater.offers("1.10.0"));
        end(&mut updater, true, "update_restart", "restart Windows");
        let saved = read_waits(&waits_path().unwrap());
        kget::config::set_config_dir_override(None);

        assert_eq!(updater.step, Some(Step::RestartWindows));
        assert!(!updater.offers("1.10.0") && updater.offers("1.10.1"));
        // Also after the app is opened again, until Windows restarts.
        let saved = saved.unwrap();
        let at = saved.updated_at;
        assert!(saved.still(at + 100, Some(5000)));
        assert!(!saved.still(at + 100, Some(20)));
        assert!(!saved.still(at + 100, None));
    }

    #[test]
    fn updated_decides_and_the_code_only_explains() {
        let mut updater = Updater::new();
        end(&mut updater, true, "something_new", "fine");
        assert_eq!(updater.step, None);
        assert_eq!(updater.take_news().unwrap(), "KGet was updated to 1.10.0");
        assert_eq!(updater.take_news(), None);

        for (code, is_calm) in [
            ("update_scoop_behind", true),
            ("update_in_use", true),
            ("update_cancelled", true),
            ("update_failed", false),
            ("something_new", false),
        ] {
            end(&mut updater, false, code, "the reason");
            match &updater.step {
                Some(Step::Failed { message, calm, .. }) => {
                    assert_eq!((message.as_str(), *calm), ("the reason", is_calm), "{code}")
                }
                other => panic!("{code}: {other:?}"),
            }
        }
    }

    #[test]
    fn an_installation_updated_by_something_else_gets_its_command() {
        let (mut updater, ..) = played();
        updater.run = None;
        updater.support = Some(Support::Command {
            command: Some("yay -Syu kget-bin".into()),
            message: "Installed from the AUR".into(),
        });
        updater.click(|| panic!("nothing to start"));
        assert!(
            matches!(&updater.step, Some(Step::ByHand { command: Some(c), .. }) if c == "yay -Syu kget-bin")
        );
    }
}
