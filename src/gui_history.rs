//! History tab of the desktop app: the downloads recorded in `history.db`,
//! with the filters of `kget --history`, and actions to open, re-download or
//! remove each one.
//!
//! The filters go through [`kget::cli::HistoryFilter`], the type the command
//! line builds, so both accept the same values (`7d`, `video`, `iso,zip`, …).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use kget::cli::HistoryFilter;
use kget::queue::{DownloadHistory, EntryStatus, HistoryEntry, HistoryQuery};

use super::{Colors, format_bytes, privacy};

/// Most entries listed at once; the header says when more match.
const PAGE: usize = 500;
/// Pause after the last keystroke before the history is read again.
const SETTLE: Duration = Duration::from_millis(250);
/// Height of one card, gap included. Every card has the same height so the
/// list lays out only the visible ones ([`egui::ScrollArea::show_rows`]).
const CARD_HEIGHT: f32 = 104.0;
/// More of it in a card this narrow: its buttons go in a row of their own.
const NARROW: f32 = 760.0;
const BUTTON_ROW: f32 = 26.0;

fn card_height(item_width: f32) -> f32 {
    CARD_HEIGHT + if item_width < NARROW { BUTTON_ROW } else { 0.0 }
}

/// Space between two cards.
const CARD_GAP: f32 = 6.0;

const STATUSES: [(&str, &str); 5] = [
    ("", "Any status"),
    ("completed", "Completed"),
    ("failed", "Failed"),
    ("cancelled", "Cancelled"),
    ("handed_off", "Handed off"),
];

const SORTS: [(&str, &str); 6] = [
    ("newest", "Newest first"),
    ("oldest", "Oldest first"),
    ("largest", "Largest first"),
    ("smallest", "Smallest first"),
    ("name", "Name"),
    ("fastest", "Fastest first"),
];

/// What the rest of the app does for a click in the history list.
pub(super) enum HistoryAction {
    Redownload(String),
    /// The file of this name needs its link again.
    NeedsLink(String),
    Open(PathBuf),
    ShowInFolder(PathBuf),
    CopyUrl(String),
}

/// An entry and its saved file, checked once per read of the history (not
/// every frame: a stat on a sleeping disk or dead share would freeze the
/// window).
struct Row {
    entry: HistoryEntry,
    saved: Option<PathBuf>,
}

/// The filter fields as typed; blank means "any".
#[derive(Clone, Debug, PartialEq)]
struct Filters {
    search: String,
    status: String,
    sort: String,
    file_type: String,
    domain: String,
    protocol: String,
    tags: String,
    since: String,
    until: String,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            search: String::new(),
            status: String::new(),
            sort: "newest".into(),
            file_type: String::new(),
            domain: String::new(),
            protocol: String::new(),
            tags: String::new(),
            since: String::new(),
            until: String::new(),
        }
    }
}

impl Filters {
    /// The same flags `kget --history` would get.
    fn to_cli(&self) -> HistoryFilter {
        let opt = |s: &str| {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        };
        HistoryFilter {
            status: opt(&self.status).into_iter().collect(),
            domain: opt(&self.domain),
            file_type: opt(&self.file_type),
            protocol: opt(&self.protocol),
            since: opt(&self.since),
            until: opt(&self.until),
            search: opt(&self.search),
            tags: opt(&self.tags).into_iter().collect(),
            sort: self.sort.clone(),
            limit: PAGE,
            offset: 0,
        }
    }

    /// Whether a filter beyond the search, status and order is set.
    fn has_more(&self) -> bool {
        [
            &self.file_type,
            &self.domain,
            &self.protocol,
            &self.tags,
            &self.since,
            &self.until,
        ]
        .iter()
        .any(|f| !f.trim().is_empty())
    }
}

/// Matching entries (at most [`PAGE`]), how many match, and how many there
/// are in all.
fn load(filter: &HistoryFilter) -> Result<(Vec<HistoryEntry>, usize, usize), String> {
    let query = filter.query().map_err(|e| e.to_string())?;
    let entries = DownloadHistory::query(&query).map_err(|e| e.to_string())?;
    let matching = DownloadHistory::count(&query).map_err(|e| e.to_string())?;
    let all = DownloadHistory::count(&HistoryQuery::new()).map_err(|e| e.to_string())?;
    Ok((entries, matching, all))
}

/// Removes one entry from the history; the downloaded file stays.
fn remove_entry(id: &str) -> Result<(), String> {
    DownloadHistory::update(|entries| entries.retain(|e| e.id != id)).map_err(|e| e.to_string())
}

/// The saved file of `entry`, if it is still there.
fn saved_path(entry: &HistoryEntry) -> Option<PathBuf> {
    if entry.filename.is_empty() {
        return None;
    }
    let path = Path::new(&entry.output_dir).join(&entry.filename);
    path.exists().then_some(path)
}

/// `s` cut to `max` characters, with an ellipsis when cut.
fn shorten(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", &s[..end]),
        None => s.to_string(),
    }
}

/// State of the history tab, kept while the window is closed to the tray.
pub(super) struct HistoryView {
    filters: Filters,
    /// Filters the list was last read with; `None` reads it again.
    applied: Option<Filters>,
    edited_at: Option<Instant>,
    rows: Vec<Row>,
    matching: usize,
    all: usize,
    error: Option<String>,
    notice: Option<String>,
    more_filters: bool,
}

impl HistoryView {
    pub(super) fn new() -> Self {
        Self {
            filters: Filters::default(),
            applied: None,
            edited_at: None,
            rows: Vec::new(),
            matching: 0,
            all: 0,
            error: None,
            notice: None,
            more_filters: false,
        }
    }

    /// Read the history again on the next frame (a download ended, or the
    /// user opened the tab).
    pub(super) fn invalidate(&mut self) {
        self.applied = None;
    }

    /// Number of entries in the whole history.
    pub(super) fn all(&self) -> usize {
        self.all
    }

    /// Reads the history if the filters changed and typing has paused.
    /// Returns true while a read is waiting for typing to pause.
    pub(super) fn refresh(&mut self) -> bool {
        if self.applied.as_ref() == Some(&self.filters) {
            return false;
        }
        if self.edited_at.is_some_and(|t| t.elapsed() < SETTLE) {
            return true;
        }
        self.edited_at = None;
        match load(&self.filters.to_cli()) {
            Ok((entries, matching, all)) => {
                self.rows = entries
                    .into_iter()
                    .map(HistoryEntry::redacted)
                    .map(|entry| Row {
                        saved: saved_path(&entry),
                        entry,
                    })
                    .collect();
                self.matching = matching;
                self.all = all;
                self.error = None;
            }
            Err(e) => {
                // The old list did not come from these filters.
                self.rows.clear();
                self.matching = 0;
                self.error = Some(e);
            }
        }
        self.applied = Some(self.filters.clone());
        false
    }

    fn remove(&mut self, entry: &HistoryEntry) {
        match remove_entry(&entry.id) {
            Ok(()) => {
                self.notice = Some(format!(
                    "Removed {} from the history",
                    shorten(&entry.filename, 40)
                ));
                self.invalidate();
            }
            Err(e) => self.notice = Some(format!("Could not remove it: {e}")),
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, c: &Colors) -> Option<HistoryAction> {
        self.header(ui, c);
        ui.add_space(8.0);
        self.filter_bar(ui, c);
        ui.add_space(10.0);

        if let Some(error) = &self.error {
            ui.label(egui::RichText::new(error).size(12.0).color(c.error));
            ui.add_space(6.0);
        }

        if self.rows.is_empty() {
            let (title, detail) = if self.error.is_some() {
                ("No results", "Fix the filter above to see downloads")
            } else if self.all == 0 {
                ("No history yet", "Finished downloads will appear here")
            } else {
                ("No matches", "No download matches these filters")
            };
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.label(egui::RichText::new(title).size(16.0).color(c.text_muted));
                ui.add_space(6.0);
                ui.label(egui::RichText::new(detail).size(12.0).color(c.text_muted));
            });
            return None;
        }

        let mut action = None;
        let mut removed = None;
        let item_width = ui.available_width();
        // Only the visible cards are laid out, so a long list costs nothing
        // per frame while a download repaints the window.
        let spacing = ui.spacing().item_spacing.y;
        let height = card_height(item_width) - spacing;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, height, self.rows.len(), |ui, range| {
                for row in &self.rows[range] {
                    let (rect, _) = ui
                        .allocate_exact_size(egui::vec2(item_width, height), egui::Sense::hover());
                    let card = rect.with_max_y(rect.max.y - CARD_GAP);
                    let click = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(card), |ui| {
                            entry_card(ui, c, row, item_width)
                        })
                        .inner;
                    match click {
                        Some(Click::Remove) => removed = Some(row.entry.clone()),
                        Some(Click::Action(a)) => action = Some(a),
                        None => {}
                    }
                }
            });
        if let Some(entry) = removed {
            self.remove(&entry);
        }
        action
    }

    fn header(&mut self, ui: &mut egui::Ui, c: &Colors) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Download History")
                    .size(16.0)
                    .strong()
                    .color(c.text_primary),
            );
            ui.add_space(8.0);
            let count = if self.matching == self.all {
                format!("{} downloads", self.all)
            } else {
                format!("{} of {} downloads", self.matching, self.all)
            };
            ui.label(egui::RichText::new(count).size(11.0).color(c.text_muted));
            if self.matching > self.rows.len() {
                ui.label(
                    egui::RichText::new(format!("(first {} shown)", self.rows.len()))
                        .size(11.0)
                        .color(c.text_muted),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Reload").clicked() {
                    self.notice = None;
                    self.invalidate();
                }
                if let Some(notice) = &self.notice {
                    ui.label(
                        egui::RichText::new(notice)
                            .size(11.0)
                            .color(c.text_secondary),
                    );
                }
            });
        });
    }

    fn filter_bar(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let mut typed = false;
        let mut picked = false;
        // As high as the boxes, so that everything is centered in the row.
        let row =
            ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
        let interact = std::mem::replace(&mut ui.spacing_mut().interact_size.y, row);
        // The boxes do not go to the next row by themselves.
        let narrow = ui.available_width() < 600.0;
        if narrow {
            typed |= search(ui, &mut self.filters.search, f32::INFINITY);
        }
        ui.horizontal_wrapped(|ui| {
            if !narrow {
                typed |= search(ui, &mut self.filters.search, 220.0);
            }
            picked |= combo(ui, "history-status", &mut self.filters.status, &STATUSES);
            picked |= combo(ui, "history-sort", &mut self.filters.sort, &SORTS);
            let label = if self.more_filters {
                "Fewer Filters"
            } else if self.filters.has_more() {
                "More Filters (On)"
            } else {
                "More Filters"
            };
            if ui.small_button(label).clicked() {
                self.more_filters = !self.more_filters;
            }
            if self.filters != Filters::default() && ui.small_button("Clear").clicked() {
                self.filters = Filters::default();
                picked = true;
            }
        });
        ui.spacing_mut().interact_size.y = interact;

        if self.more_filters {
            ui.add_space(6.0);
            // Two fields in a row, where they fit.
            let one_by_one = ui.available_width() < 520.0;
            egui::Grid::new("history-filters")
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    let mut field =
                        |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
                            ui.label(
                                egui::RichText::new(label)
                                    .size(12.0)
                                    .color(c.text_secondary),
                            );
                            typed |= ui
                                // A grid gives a field the width that the column
                                // already had, so ask for it.
                                .add_sized(
                                    [170.0, ui.spacing().interact_size.y],
                                    egui::TextEdit::singleline(value).hint_text(hint),
                                )
                                .changed();
                        };
                    field(
                        ui,
                        "Type",
                        &mut self.filters.file_type,
                        "video, archive or iso,zip",
                    );
                    if one_by_one {
                        ui.end_row();
                    }
                    field(ui, "Domain", &mut self.filters.domain, "example.com");
                    ui.end_row();
                    field(
                        ui,
                        "Protocol",
                        &mut self.filters.protocol,
                        "http, ftp, torrent",
                    );
                    if one_by_one {
                        ui.end_row();
                    }
                    field(ui, "Tags", &mut self.filters.tags, "work,linux");
                    ui.end_row();
                    field(
                        ui,
                        "Since",
                        &mut self.filters.since,
                        "7d, today, 2026-12-01",
                    );
                    if one_by_one {
                        ui.end_row();
                    }
                    field(ui, "Until", &mut self.filters.until, "2026-12-31");
                    ui.end_row();
                });
        }

        if typed {
            self.edited_at = Some(Instant::now());
        } else if picked {
            self.edited_at = None;
        }
    }
}

fn search(ui: &mut egui::Ui, text: &mut String, width: f32) -> bool {
    let field = egui::TextEdit::singleline(text)
        .hint_text("Search URL or file name")
        .desired_width(width);
    ui.add(field).changed()
}

/// A choice box over `(value, label)` pairs; true when the value changed.
fn combo(ui: &mut egui::Ui, id: &str, value: &mut String, choices: &[(&str, &str)]) -> bool {
    let current = choices
        .iter()
        .find(|(v, _)| *v == value.as_str())
        .map_or(value.as_str(), |(_, label)| label)
        .to_string();
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (v, label) in choices {
                if ui.selectable_label(value.as_str() == *v, *label).clicked() && value != v {
                    *value = v.to_string();
                    changed = true;
                }
            }
        });
    changed
}

enum Click {
    Action(HistoryAction),
    Remove,
}

fn entry_card(ui: &mut egui::Ui, c: &Colors, row: &Row, item_width: f32) -> Option<Click> {
    let entry = &row.entry;
    let status_color = match entry.status {
        EntryStatus::Completed => c.success,
        EntryStatus::Failed => c.error,
        EntryStatus::Cancelled => c.warning,
        EntryStatus::HandedOff => c.text_secondary,
    };
    let saved = &row.saved;
    let mut click = None;

    egui::Frame::new()
        .fill(c.card)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(12))
        .stroke(egui::Stroke::new(0.5_f32, c.border))
        .shadow(egui::epaint::Shadow {
            offset: [0, 1],
            blur: 4,
            spread: 0,
            color: egui::Color32::from_black_alpha(if c.is_dark { 30 } else { 8 }),
        })
        .show(ui, |ui| {
            ui.set_width(item_width - 28.0);

            let narrow = item_width < NARROW;
            // From the right.
            let mut buttons = |ui: &mut egui::Ui| {
                if ui
                    .small_button("Remove")
                    .on_hover_text("Remove from the history (the file stays)")
                    .clicked()
                {
                    click = Some(Click::Remove);
                }
                let no_secret = entry.link_secret_removed;
                let name = if entry.filename.is_empty() {
                    "This file"
                } else {
                    &entry.filename
                };
                let hint = if no_secret {
                    privacy::why_not_again(name)
                } else {
                    entry.url.clone()
                };
                if ui
                    .small_button(egui::RichText::new("Download Again").color(c.accent))
                    .on_hover_text(hint)
                    .clicked()
                {
                    click = Some(Click::Action(if no_secret {
                        HistoryAction::NeedsLink(name.to_string())
                    } else {
                        HistoryAction::Redownload(entry.url.clone())
                    }));
                }
                let mut copy = ui.small_button("Copy URL");
                if no_secret {
                    copy = copy.on_hover_text(privacy::COPY_HINT);
                }
                if copy.clicked() {
                    click = Some(Click::Action(HistoryAction::CopyUrl(entry.url.clone())));
                }
                if let Some(path) = saved {
                    if ui.small_button("Show in Folder").clicked() {
                        click = Some(Click::Action(HistoryAction::ShowInFolder(path.clone())));
                    }
                    if ui.small_button("Open").clicked() {
                        click = Some(Click::Action(HistoryAction::Open(path.clone())));
                    }
                }
            };
            let from_right = egui::Layout::right_to_left(egui::Align::Center);
            // What is left of the right part, cut there.
            let rest = |ui: &mut egui::Ui, text: egui::RichText, whole: &str| {
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(whole);
                });
            };

            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 8.0), egui::Sense::hover());
                ui.painter_at(dot)
                    .circle_filled(dot.center(), 4.0, status_color);
                ui.with_layout(from_right, |ui| {
                    if !narrow {
                        buttons(ui);
                        ui.add_space(8.0);
                    }
                    ui.label(
                        egui::RichText::new(entry.status.to_string())
                            .size(11.0)
                            .color(status_color),
                    );
                    let name = if entry.filename.is_empty() {
                        &entry.url
                    } else {
                        &entry.filename
                    };
                    let text = egui::RichText::new(name).size(13.0).strong();
                    rest(ui, text.color(c.text_primary), name);
                });
            });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.with_layout(from_right, |ui| {
                    ui.label(
                        egui::RichText::new(local_time(entry.created_at))
                            .size(10.0)
                            .color(c.text_muted),
                    );
                    let mut details = Vec::new();
                    if let Some(bytes) = entry.bytes_total {
                        details.push(format_bytes(bytes));
                    }
                    if let Some(protocol) = &entry.protocol {
                        details.push(protocol.clone());
                    }
                    if !entry.tags.is_empty() {
                        details.push(shorten(&entry.tags.join(", "), 30));
                    }
                    if entry.link_secret_removed {
                        ui.label(
                            egui::RichText::new("link saved without its secret")
                                .size(10.0)
                                .color(c.warning),
                        )
                        .on_hover_text(privacy::COPY_HINT);
                    }
                    if !details.is_empty() {
                        ui.label(
                            egui::RichText::new(details.join("  ·  "))
                                .size(10.0)
                                .color(c.text_secondary),
                        );
                    }
                    let url = egui::RichText::new(&entry.url).size(10.0);
                    rest(ui, url.color(c.text_muted), &entry.url);
                });
            });

            if let Some(err) = &entry.error {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(format!("Error: {}", shorten(err, 100)))
                            .size(10.0)
                            .color(c.error),
                    )
                    .truncate(),
                )
                .on_hover_text(err);
            }

            if narrow {
                ui.add_space(2.0);
                ui.horizontal(|ui| ui.with_layout(from_right, |ui| buttons(ui)));
            }
        });
    click
}

/// Unix seconds as the clock of this computer has it: `2026-12-26 23:40`.
fn local_time(at: u64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(at as i64, 0)
        .single()
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// More Filters open, with values that leave every entry in.
    pub fn type_filters(view: &mut HistoryView) {
        view.more_filters = true;
        view.filters.file_type = "zip,iso".into();
        view.filters.protocol = "http".into();
        view.filters.since = "2020-01-01".into();
        view.invalidate();
    }

    use super::super::TEST_CONFIG_DIR as CONFIG_DIR;

    #[test]
    fn blank_fields_are_not_filters_and_set_ones_match_the_cli() {
        let plain = Filters::default().to_cli();
        assert_eq!(
            plain,
            HistoryFilter {
                sort: "newest".into(),
                limit: PAGE,
                ..HistoryFilter::default()
            }
        );

        let set = Filters {
            search: " ubuntu ".into(),
            status: "failed".into(),
            sort: "largest".into(),
            file_type: "iso,zip".into(),
            domain: "example.com".into(),
            protocol: "http".into(),
            tags: "work,linux".into(),
            since: "7d".into(),
            until: "2026-12-31".into(),
        };
        let cli = set.to_cli();
        assert_eq!(cli.search.as_deref(), Some("ubuntu"));
        assert_eq!(cli.status, vec!["failed".to_string()]);
        assert_eq!(cli.tags, vec!["work,linux".to_string()]);
        assert!(cli.query().is_ok());
        assert!(set.has_more());
        assert!(!Filters::default().has_more());

        let bad = Filters {
            since: "last tuesday".into(),
            ..Filters::default()
        };
        assert!(bad.to_cli().query().is_err());
    }

    #[test]
    fn a_card_fits_its_fixed_row() {
        // The tallest card: an error line and every button.
        let mut entry = HistoryEntry::new("https://a.example/f.iso", ".", None);
        entry.error = Some("connection reset ".repeat(20));
        entry.bytes_total = Some(1 << 30);
        entry.protocol = Some("http".into());
        entry.tags = vec!["work".into()];
        entry.link_secret_removed = true;
        let row = Row {
            entry,
            saved: Some(PathBuf::from("f.iso")),
        };
        // Measured with the window's own text sizes and spacing.
        let ctx = egui::Context::default();
        let _ = super::super::KGetGui::configure_context(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for c in [Colors::light(), Colors::dark()] {
                    // A wide window and the narrowest one.
                    for width in [1200.0, 420.0] {
                        let r = ui.scope(|ui| {
                            ui.set_max_width(width);
                            entry_card(ui, &c, &row, width)
                        });
                        let height = r.response.rect.height();
                        assert!(height > 40.0, "measured {height}");
                        let room = card_height(width) - CARD_GAP - ui.spacing().item_spacing.y;
                        assert!(height <= room, "card is {height} px, row leaves {room} px");
                    }
                }
            });
        });
    }

    #[test]
    fn shorten_cuts_on_characters_not_bytes() {
        assert_eq!(shorten("abc", 5), "abc");
        assert_eq!(shorten("abcdef", 3), "abc…");
        // A byte slice at 3 would split the second character and panic.
        assert_eq!(shorten("ãçéíõ", 2), "ãç…");
    }

    /// Uses a private config dir, so it is the only test here that touches
    /// the history database.
    #[test]
    fn the_tab_lists_filters_and_removes_entries_from_history_db() {
        let _lock = CONFIG_DIR.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        kget::config::set_config_dir_override(Some(dir.path().to_path_buf()));
        let downloads = dir.path().join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        std::fs::write(downloads.join("kept.iso"), b"data").unwrap();

        let out = downloads.to_string_lossy();
        let add = |url: &str, status: EntryStatus| {
            DownloadHistory::append(HistoryEntry::new(url, &out, None), status, None).unwrap();
        };
        add("https://a.example/kept.iso", EntryStatus::Completed);
        add("https://a.example/gone.zip", EntryStatus::Completed);
        add("https://b.example/broken.iso", EntryStatus::Failed);

        let mut view = HistoryView::new();
        assert!(!view.refresh());
        assert_eq!((view.rows.len(), view.matching, view.all), (3, 3, 3));

        // Same filters as `kget --history --status failed`.
        view.filters.status = "failed".into();
        view.refresh();
        assert_eq!(view.matching, 1);
        assert_eq!(view.rows[0].entry.url, "https://b.example/broken.iso");

        // Typing waits for a pause before reading again.
        view.filters = Filters {
            search: "iso".into(),
            ..Filters::default()
        };
        view.edited_at = Some(Instant::now());
        assert!(view.refresh());
        view.edited_at = Some(Instant::now() - SETTLE);
        assert!(!view.refresh());
        assert_eq!((view.matching, view.all), (2, 3));

        // Only a file that is still on disk can be opened; that is checked
        // when the history is read, not per frame.
        let row = |view: &HistoryView, name: &str| {
            view.rows
                .iter()
                .position(|r| r.entry.filename == name)
                .unwrap()
        };
        let kept = &view.rows[row(&view, "kept.iso")];
        assert_eq!(kept.saved, Some(downloads.join("kept.iso")));
        assert_eq!(view.rows[row(&view, "broken.iso")].saved, None);

        // A filter the CLI rejects shows its error and no stale results.
        view.filters.since = "last tuesday".into();
        view.refresh();
        assert!(view.error.is_some());
        assert_eq!((view.rows.len(), view.matching, view.all), (0, 0, 3));
        view.filters.since.clear();
        view.refresh();
        assert!(view.error.is_none());

        // Removing an entry leaves the file and the other entries.
        let kept = view.rows[row(&view, "kept.iso")].entry.clone();
        view.remove(&kept);
        view.refresh();
        assert_eq!((view.matching, view.all), (1, 2));
        assert!(downloads.join("kept.iso").exists());

        kget::config::set_config_dir_override(None);
    }
}
