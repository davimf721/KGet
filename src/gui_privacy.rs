//! What the desktop app says about links saved without their secret
//! ([`kget::privacy`]): that old ones were cleaned, once, and why a download
//! cannot be repeated.

use std::sync::mpsc;

use eframe::egui;
use kget::queue::DownloadHistory;

use super::Colors;

/// Shown over a button that copies such a link.
pub(super) const COPY_HINT: &str = "Has *** in place of its secret, which KGet does not keep, for \
                                    your safety: the copy does not download.";

/// Error of an unfinished download that was saved without the secret of its link.
pub(super) const LINK_NEEDED: &str = "For your safety, KGet does not keep the secret of this link. \
                                      Copy the link from the site again and paste it.";

/// Why the file of a link without its secret cannot be downloaded again.
pub(super) fn why_not_again(name: &str) -> String {
    format!(
        "{name} cannot be downloaded again from here: for your safety, its link was saved \
         without its secret. Copy the link from the site again and paste it."
    )
}

fn cleaned_text(count: u64) -> String {
    let links = match count {
        1 => "the secret of 1 old link was".to_string(),
        n => format!("the secrets of {n} old links were"),
    };
    format!(
        "For your safety, {links} removed from the history (such as a token or a key). To \
         download one of those files again, copy its link from the site. You can turn this off \
         for new links in Settings, Privacy."
    )
}

/// What a click in a notice asks the app for.
#[derive(Debug, PartialEq)]
pub(super) enum Asked {
    Settings,
    Paste,
}

/// The two notices, over the list of downloads.
#[derive(Default)]
pub(super) struct Notices {
    counting: Option<mpsc::Receiver<u64>>,
    /// Links cleaned that the user was not told about.
    cleaned: u64,
    /// The file that needs its link again.
    needs_link: Option<String>,
}

impl Notices {
    /// Reads how many links were cleaned, on a thread: the first program to
    /// open the history cleans it, and that may take a while.
    pub fn count_cleaned(&mut self, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel();
        let read = std::thread::Builder::new()
            .name("kget-links-cleaned".into())
            .spawn(move || {
                let _ = tx.send(DownloadHistory::link_secrets_cleaned().unwrap_or(0));
                ctx.request_repaint();
            });
        self.counting = read.is_ok().then_some(rx);
    }

    #[cfg(test)]
    pub fn asks_for_link(&self) -> bool {
        self.needs_link.is_some()
    }

    /// `name` cannot be downloaded again without its link.
    pub fn ask_for_link(&mut self, name: &str) {
        self.needs_link = Some(name.to_string());
    }

    /// A link was given: nothing left to ask.
    pub fn link_given(&mut self) {
        self.needs_link = None;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors) -> Option<Asked> {
        if let Some(rx) = &self.counting {
            match rx.try_recv() {
                Ok(count) => {
                    self.cleaned = count;
                    self.counting = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.counting = None,
            }
        }
        let mut asked = None;
        if let Some(name) = self.needs_link.clone() {
            match notice(ui, c, &why_not_again(&name), "Paste Link", "Dismiss") {
                Some(true) => asked = Some(Asked::Paste),
                Some(false) => self.needs_link = None,
                None => {}
            }
        }
        if self.cleaned > 0
            && let Some(settings) = notice(ui, c, &cleaned_text(self.cleaned), "Settings", "OK")
        {
            // Those shown, not all: more may have been cleaned meanwhile.
            let _ = DownloadHistory::link_secrets_cleaned_seen(self.cleaned);
            self.cleaned = 0;
            if settings {
                asked = Some(Asked::Settings);
            }
        }
        asked
    }
}

/// A box with `text` and two buttons; true for `first`, false for `close`.
fn notice(ui: &mut egui::Ui, c: &Colors, text: &str, first: &str, close: &str) -> Option<bool> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(c.card)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .stroke(egui::Stroke::new(0.5_f32, c.warning))
        .show(ui, |ui| {
            // Less the border.
            ui.set_width(ui.available_width() - 1.0);
            let text = egui::RichText::new(text).size(12.0).color(c.text_primary);
            ui.add(egui::Label::new(text).wrap());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.small_button(first).clicked() {
                    clicked = Some(true);
                }
                if ui.small_button(close).clicked() {
                    clicked = Some(false);
                }
            });
        });
    ui.add_space(8.0);
    clicked
}
