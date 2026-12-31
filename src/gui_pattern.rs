//! Links with a pattern in the desktop app, such as `file[01-10].zip`: how
//! many files the link in the URL field stands for, and their list, before
//! anything is downloaded.
//!
//! What is a pattern, and what is wrong with one, is up to the engine
//! ([`kget::runner::expand_url_patterns`], the one behind `kget --glob`). The
//! patterns were contributed by yehia2amer (#14).

use std::path::Path;

use eframe::egui;
use kget::runner::DownloadJob;

use super::Colors;

/// Lines of the list seen at once; the others scroll.
const VISIBLE_ROWS: f32 = 5.0;

/// What a link stands for.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Found {
    /// An ordinary link: downloaded as it is
    Plain,
    /// One file written as a pattern (`f[1-1].zip`, `f\[1\].zip`): this link
    One(String),
    Many(Vec<String>),
    /// The engine's reason
    Invalid(String),
}

impl Found {
    fn of(link: &str) -> Self {
        match kget::runner::expand_url_patterns(link) {
            Ok(mut links) if links.len() == 1 => match links.remove(0) {
                same if same == link => Found::Plain,
                other => Found::One(other),
            },
            Ok(links) if links.is_empty() => Found::Plain,
            Ok(links) => Found::Many(links),
            Err(e) => Found::Invalid(e),
        }
    }
}

/// The link in the URL field and what it stands for.
pub(super) struct Pattern {
    link: String,
    found: Found,
    /// "Download the link exactly as written", until the link changes
    as_written: bool,
}

impl Pattern {
    pub fn new() -> Self {
        Self {
            link: String::new(),
            found: Found::Plain,
            as_written: false,
        }
    }

    /// Follow the URL field; expands only when the link changed.
    pub fn sync(&mut self, link: &str) {
        let link = link.trim();
        if link != self.link {
            self.link = link.to_string();
            self.found = Found::of(link);
            self.as_written = false;
        }
    }

    /// What Download does with the link.
    pub fn found(&self) -> &Found {
        if self.as_written {
            &Found::Plain
        } else {
            &self.found
        }
    }

    /// The rows under the URL field; nothing for an ordinary link.
    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors) {
        if matches!(self.found, Found::Plain | Found::One(_)) {
            return;
        }
        ui.add_space(8.0);
        match self.found() {
            Found::Many(links) => {
                ui.label(
                    egui::RichText::new(format!("This link stands for {} files", links.len()))
                        .size(12.0)
                        .color(c.text_primary),
                );
                ui.add_space(4.0);
                list(ui, c, links);
                ui.add_space(4.0);
            }
            Found::Invalid(e) => {
                ui.label(
                    egui::RichText::new(format!("This pattern cannot be used: {e}"))
                        .size(12.0)
                        .color(c.error),
                );
                ui.add_space(4.0);
            }
            Found::Plain | Found::One(_) => {}
        }
        ui.checkbox(
            &mut self.as_written,
            egui::RichText::new("Download the link exactly as written")
                .size(12.0)
                .color(c.text_secondary),
        )
        .on_hover_text("For a file whose name really has these brackets or braces");
    }
}

fn list(ui: &mut egui::Ui, c: &Colors, links: &[String]) {
    let row = ui.text_style_height(&egui::TextStyle::Body);
    let gap = ui.spacing().item_spacing.y;
    let area = egui::ScrollArea::vertical()
        .id_salt("pattern_links")
        .max_height(VISIBLE_ROWS * (row + gap))
        .auto_shrink([false, true])
        .show_rows(ui, row, links.len(), |ui, range| {
            let digits = links.len().to_string().len();
            for i in range {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("{:>digits$}", i + 1))
                            .monospace()
                            .size(11.0)
                            .color(c.text_muted),
                    );
                    // Never the user and password of the link.
                    let shown = kget::queue::redact_url(&links[i]);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(shown)
                                .size(12.0)
                                .color(c.text_secondary),
                        )
                        .truncate(),
                    );
                });
            }
        });
    if links.len() as f32 > VISIBLE_ROWS {
        let seen = area.state.offset.y + area.inner_rect.height();
        let below = links
            .len()
            .saturating_sub((seen / (row + gap)).round() as usize);
        // The line stays at the end of the list, so nothing moves.
        let text = match below {
            0 => String::new(),
            n => format!("and {n} more"),
        };
        ui.label(egui::RichText::new(text).size(11.0).color(c.text_muted));
    }
}

/// Where the app saves each of `links` inside `folder`: every file under its
/// own name, also when two links end in the same one.
pub(super) fn outputs(links: &[String], folder: &str) -> Vec<String> {
    // An explicit folder, like that of a single download in the app.
    let template = DownloadJob {
        output: Some(folder.to_string()),
        ..Default::default()
    };
    kget::runner::batch_jobs(links, Path::new(folder), &template)
        .into_iter()
        .map(|job| match job.protocol() {
            // The app keeps a file path for videos; the worker takes its folder.
            kget::Protocol::Video => {
                kget::utils::resolve_output_path(job.output, &job.url, "video")
            }
            _ => job.output.unwrap_or_else(|| folder.to_string()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_decides_what_a_link_stands_for() {
        let many = |link| match Found::of(link) {
            Found::Many(links) => links,
            other => panic!("{link}: {other:?}"),
        };
        assert_eq!(
            many("https://h/f[09-10].zip"),
            ["https://h/f09.zip", "https://h/f10.zip"]
        );
        assert_eq!(many("ftp://h/{a,b}[1-3]").len(), 6);
        for plain in [
            "",
            "https://h/a.zip",
            "https://[::1]:8080/a.zip",
            "https://h/?x[]=1",
            "magnet:?xt=urn:btih:abc&dn=f[1-3]",
            "hf://org/model",
        ] {
            assert_eq!(Found::of(plain), Found::Plain, "{plain}");
        }
        assert_eq!(
            Found::of(r"https://h/f\[1-2\].zip"),
            Found::One("https://h/f[1-2].zip".into())
        );
        for bad in [
            "https://h/[a-Z]",
            "https://h/[1-9:0]",
            "https://h/[1-99999]",
        ] {
            let engine = kget::runner::expand_url_patterns(bad).unwrap_err();
            assert_eq!(Found::of(bad), Found::Invalid(engine), "{bad}");
        }
    }

    #[test]
    fn as_written_lasts_until_the_link_changes() {
        let mut p = Pattern::new();
        p.sync(" https://h/f[1-2].zip ");
        assert!(matches!(p.found(), Found::Many(l) if l.len() == 2));
        p.as_written = true;
        p.sync("https://h/f[1-2].zip");
        assert_eq!(p.found(), &Found::Plain);
        p.sync("https://h/f[1-3].zip");
        assert!(matches!(p.found(), Found::Many(l) if l.len() == 3));
    }

    #[test]
    fn every_link_gets_its_own_file() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap();
        let links = [
            "https://a.example/f.zip",
            "https://b.example/f.zip",
            "https://a.example/1.torrent",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        ]
        .map(String::from);
        let out = outputs(&links, folder);
        let inside = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        assert_eq!(
            out[..3],
            [inside("f.zip"), inside("f (1).zip"), folder.into()]
        );
        assert_eq!(Path::new(&out[3]).parent(), Some(dir.path()));
    }
}
