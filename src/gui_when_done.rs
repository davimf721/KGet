//! "When the queue finishes" window and the shutdown/sleep countdown.
//!
//! The action belongs to the daemon ([`kget::when_done`]): it fires when the
//! daemon's queue finishes, with or without the app open. So the app offers
//! it only when downloads run in the daemon, and only once the daemon has
//! answered with a [`WorkerToGuiMessage::WhenDone`] status (an older daemon
//! has none). A shutdown or sleep counting down shows on top of every tab,
//! with Cancel.
//!
//! [`WorkerToGuiMessage::WhenDone`]: kget::app::WorkerToGuiMessage::WhenDone

use eframe::egui;
use kget::when_done::{WhenDone, WhenDoneAction, WhenDoneStatus, parse_command};

use super::Colors;

/// The choice being edited in the window.
pub struct WhenDoneDialog {
    action: WhenDoneAction,
    /// The program and its arguments as one line, split like a shell
    /// would split words (quotes group, nothing is expanded).
    command: String,
    always: bool,
    countdown_secs: u64,
    error: Option<String>,
}

pub enum WhenDoneOutcome {
    Save(WhenDone),
    Close,
}

impl WhenDoneDialog {
    pub fn open(status: &WhenDoneStatus) -> Self {
        let setting = &status.setting;
        Self {
            action: setting.action,
            command: shlex::try_join(setting.command.iter().map(String::as_str))
                .unwrap_or_else(|_| setting.command.join(" ")),
            always: setting.always,
            countdown_secs: status.countdown_secs,
            error: None,
        }
    }

    /// The setting the window describes, checked like the daemon checks it.
    pub fn setting(&self) -> Result<WhenDone, String> {
        let command = if self.action == WhenDoneAction::Command {
            parse_command(&[self.command.trim().to_string()])?
        } else {
            Vec::new()
        };
        let setting = WhenDone {
            action: self.action,
            command,
            // "Every time" means nothing when nothing happens.
            always: self.always && self.action != WhenDoneAction::Off,
        };
        setting.validate()?;
        Ok(setting)
    }

    pub fn show(&mut self, ctx: &egui::Context, c: &Colors) -> Option<WhenDoneOutcome> {
        let mut open = true;
        let mut outcome = None;
        egui::Window::new("When the queue finishes")
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(
                    "What the KGet daemon does once no download is left queued, running or \
                     paused. It happens even with this app closed.",
                );
                ui.add_space(8.0);
                for (action, label) in [
                    (WhenDoneAction::Off, "Nothing"),
                    (WhenDoneAction::Shutdown, "Shut down the computer"),
                    (WhenDoneAction::Sleep, "Put the computer to sleep"),
                    (WhenDoneAction::Command, "Run a command"),
                ] {
                    ui.radio_value(&mut self.action, action, label);
                }
                if self.action == WhenDoneAction::Command {
                    ui.add_space(4.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.command)
                            .hint_text("/usr/local/bin/notify \"Downloads done\"")
                            .desired_width(f32::INFINITY),
                    );
                    ui.label(
                        egui::RichText::new(
                            "The program and its arguments. It runs without a shell: quotes \
                             group words, and $VAR, | and ; mean nothing.",
                        )
                        .size(11.0)
                        .color(c.text_muted),
                    );
                }
                if self.action.is_power() {
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "It waits {} s first, and you can cancel it.",
                            self.countdown_secs
                        ))
                        .size(11.0)
                        .color(c.text_muted),
                    );
                }
                ui.add_space(6.0);
                ui.add_enabled(
                    self.action != WhenDoneAction::Off,
                    egui::Checkbox::new(&mut self.always, "Every time the queue finishes"),
                )
                .on_hover_text("Otherwise it happens once, then goes back to Nothing");
                if let Some(error) = &self.error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(error).color(c.error));
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        match self.setting() {
                            Ok(setting) => outcome = Some(WhenDoneOutcome::Save(setting)),
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        outcome = Some(WhenDoneOutcome::Close);
                    }
                });
            });
        if !open {
            outcome = Some(WhenDoneOutcome::Close);
        }
        outcome
    }
}

/// One line for the sidebar: `When done: shut down (once)`.
pub fn summary(status: &WhenDoneStatus) -> String {
    match status.setting.action {
        WhenDoneAction::Off => "When done: nothing".into(),
        _ => format!("When done: {}", status.setting.describe()),
    }
}

/// The last time the action fired, if it failed: worth showing.
pub fn last_failure(status: &WhenDoneStatus) -> Option<String> {
    let last = status.last.as_ref().filter(|last| !last.ok)?;
    Some(format!("Last time it failed: {}", last.message))
}

/// Seconds left of a shutdown or sleep counting down, and what it is.
pub fn countdown(status: &WhenDoneStatus, now: u64) -> Option<(&'static str, u64)> {
    let pending = status.pending?;
    let what = if pending.action == WhenDoneAction::Sleep {
        "Going to sleep"
    } else {
        "Shutting down"
    };
    Some((what, pending.at.saturating_sub(now)))
}

/// The countdown window, on top of every tab. True when Cancel is pressed.
pub fn show_countdown(ctx: &egui::Context, c: &Colors, what: &str, secs: u64) -> bool {
    let mut cancel = false;
    egui::Window::new("The download queue finished")
        .id(egui::Id::new("when_done_countdown"))
        .collapsible(false)
        .resizable(false)
        .title_bar(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0])
        .frame(
            egui::Frame::window(&ctx.style())
                .fill(c.card)
                .stroke(egui::Stroke::new(1.0_f32, c.warning)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("{what} in {secs} s"))
                        .strong()
                        .color(c.warning),
                );
                ui.label("The download queue finished.");
                cancel = ui.button("Cancel").clicked();
            });
        });
    cancel
}

#[cfg(test)]
mod tests {
    use super::*;
    use kget::when_done::Pending;

    fn status(setting: WhenDone) -> WhenDoneStatus {
        WhenDoneStatus {
            setting,
            countdown_secs: 60,
            ..Default::default()
        }
    }

    #[test]
    fn the_window_shows_the_setting_and_splits_the_command_like_the_cli() {
        let saved = status(WhenDone {
            action: WhenDoneAction::Command,
            command: vec!["/usr/bin/notify".into(), "two words".into()],
            always: true,
        });
        let mut dialog = WhenDoneDialog::open(&saved);
        assert_eq!(dialog.command, "/usr/bin/notify 'two words'");
        assert_eq!(dialog.setting().unwrap(), saved.setting);

        dialog.command = r#"/bin/echo "a b" $HOME; ls"#.into();
        assert_eq!(
            dialog.setting().unwrap().command,
            ["/bin/echo", "a b", "$HOME;", "ls"]
        );
        dialog.command = "  ".into();
        assert!(dialog.setting().is_err());
        dialog.command = "/bin/echo \"open".into();
        assert!(dialog.setting().is_err());
    }

    #[test]
    fn only_a_command_keeps_its_program_and_nothing_is_never_every_time() {
        let mut dialog = WhenDoneDialog::open(&status(WhenDone::default()));
        dialog.command = "/bin/true".into();
        dialog.always = true;
        assert_eq!(dialog.setting().unwrap(), WhenDone::default());
        dialog.action = WhenDoneAction::Shutdown;
        let shutdown = dialog.setting().unwrap();
        assert!(shutdown.command.is_empty() && shutdown.always);
    }

    #[test]
    fn the_sidebar_line_and_the_countdown() {
        let mut s = status(WhenDone {
            action: WhenDoneAction::Sleep,
            command: vec![],
            always: false,
        });
        assert_eq!(summary(&s), "When done: sleep (once)");
        assert_eq!(countdown(&s, 100), None);
        s.pending = Some(Pending {
            action: WhenDoneAction::Sleep,
            at: 160,
        });
        assert_eq!(countdown(&s, 100), Some(("Going to sleep", 60)));
        assert_eq!(countdown(&s, 200), Some(("Going to sleep", 0)));
        assert_eq!(summary(&status(WhenDone::default())), "When done: nothing");
    }
}
