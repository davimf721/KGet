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

use super::{Colors, format_bytes};

/// Most entries listed at once; the header says when more match.
const PAGE: usize = 500;
/// Pause after the last keystroke before the history is read again.
const SETTLE: Duration = Duration::from_millis(250);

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
    Open(PathBuf),
    ShowInFolder(PathBuf),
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
    entries: Vec<HistoryEntry>,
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
            entries: Vec::new(),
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
                self.entries = entries;
                self.matching = matching;
                self.all = all;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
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

        if self.entries.is_empty() {
            let (title, detail) = if self.all == 0 {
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
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in &self.entries {
                    match entry_card(ui, c, entry, item_width) {
                        Some(Click::Remove) => removed = Some(entry.clone()),
                        Some(Click::Action(a)) => action = Some(a),
                        None => {}
                    }
                    ui.add_space(6.0);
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
            if self.matching > self.entries.len() {
                ui.label(
                    egui::RichText::new(format!("(first {} shown)", self.entries.len()))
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
        ui.horizontal(|ui| {
            typed |= ui
                .add(
                    egui::TextEdit::singleline(&mut self.filters.search)
                        .hint_text("Search URL or file name")
                        .desired_width(220.0),
                )
                .changed();
            picked |= combo(ui, "history-status", &mut self.filters.status, &STATUSES);
            picked |= combo(ui, "history-sort", &mut self.filters.sort, &SORTS);
            let label = if self.more_filters {
                "Fewer filters"
            } else if self.filters.has_more() {
                "More filters (on)"
            } else {
                "More filters"
            };
            if ui.small_button(label).clicked() {
                self.more_filters = !self.more_filters;
            }
            if self.filters != Filters::default() && ui.small_button("Clear").clicked() {
                self.filters = Filters::default();
                picked = true;
            }
        });

        if self.more_filters {
            ui.add_space(6.0);
            egui::Grid::new("history-filters")
                .num_columns(4)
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
                                .add(
                                    egui::TextEdit::singleline(value)
                                        .hint_text(hint)
                                        .desired_width(160.0),
                                )
                                .changed();
                        };
                    field(
                        ui,
                        "Type",
                        &mut self.filters.file_type,
                        "video, archive or iso,zip",
                    );
                    field(ui, "Domain", &mut self.filters.domain, "example.com");
                    ui.end_row();
                    field(
                        ui,
                        "Protocol",
                        &mut self.filters.protocol,
                        "http, ftp, torrent",
                    );
                    field(ui, "Tags", &mut self.filters.tags, "work,linux");
                    ui.end_row();
                    field(
                        ui,
                        "Since",
                        &mut self.filters.since,
                        "7d, today, 2026-12-01",
                    );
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

fn entry_card(
    ui: &mut egui::Ui,
    c: &Colors,
    entry: &HistoryEntry,
    item_width: f32,
) -> Option<Click> {
    let status_color = match entry.status {
        EntryStatus::Completed => c.success,
        EntryStatus::Failed => c.error,
        EntryStatus::Cancelled => c.warning,
        EntryStatus::HandedOff => c.text_secondary,
    };
    let saved = saved_path(entry);
    let mut click = None;

    egui::Frame::new()
        .fill(c.card)
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(12))
        .stroke(egui::Stroke::new(0.5_f32, c.border))
        .show(ui, |ui| {
            ui.set_width(item_width - 28.0);

            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 8.0), egui::Sense::hover());
                ui.painter_at(dot)
                    .circle_filled(dot.center(), 4.0, status_color);

                let max_chars = ((item_width - 420.0) / 7.5).max(20.0) as usize;
                let name = if entry.filename.is_empty() {
                    &entry.url
                } else {
                    &entry.filename
                };
                ui.label(
                    egui::RichText::new(shorten(name, max_chars))
                        .size(13.0)
                        .strong()
                        .color(c.text_primary),
                )
                .on_hover_text(name);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button("Remove")
                        .on_hover_text("Remove from the history (the file stays)")
                        .clicked()
                    {
                        click = Some(Click::Remove);
                    }
                    if ui
                        .small_button(egui::RichText::new("Download again").color(c.accent))
                        .on_hover_text(&entry.url)
                        .clicked()
                    {
                        click = Some(Click::Action(HistoryAction::Redownload(entry.url.clone())));
                    }
                    if let Some(path) = &saved {
                        if ui.small_button("Show in folder").clicked() {
                            click = Some(Click::Action(HistoryAction::ShowInFolder(path.clone())));
                        }
                        if ui.small_button("Open").clicked() {
                            click = Some(Click::Action(HistoryAction::Open(path.clone())));
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(entry.status.to_string())
                            .size(11.0)
                            .color(status_color),
                    );
                });
            });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let url = ui.label(
                    egui::RichText::new(shorten(&entry.url, 70))
                        .size(10.0)
                        .color(c.text_muted),
                );
                url.on_hover_text(&entry.url);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(entry.created_at_display())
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
                        details.push(entry.tags.join(", "));
                    }
                    if !details.is_empty() {
                        ui.label(
                            egui::RichText::new(details.join("  ·  "))
                                .size(10.0)
                                .color(c.text_secondary),
                        );
                        ui.add_space(8.0);
                    }
                });
            });

            if let Some(err) = &entry.error {
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(format!("Error: {}", shorten(err, 100)))
                        .size(10.0)
                        .color(c.error),
                )
                .on_hover_text(err);
            }
        });
    click
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!((view.entries.len(), view.matching, view.all), (3, 3, 3));

        // Same filters as `kget --history --status failed`.
        view.filters.status = "failed".into();
        view.refresh();
        assert_eq!(view.matching, 1);
        assert_eq!(view.entries[0].url, "https://b.example/broken.iso");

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

        // Only a file that is still on disk can be opened.
        let kept = view
            .entries
            .iter()
            .find(|e| e.filename == "kept.iso")
            .unwrap();
        assert_eq!(saved_path(kept), Some(downloads.join("kept.iso")));
        let broken = view
            .entries
            .iter()
            .find(|e| e.filename == "broken.iso")
            .unwrap();
        assert_eq!(saved_path(broken), None);

        // Removing an entry leaves the file and the other entries.
        let kept = kept.clone();
        view.remove(&kept);
        view.refresh();
        assert_eq!((view.matching, view.all), (1, 2));
        assert!(downloads.join("kept.iso").exists());

        kget::config::set_config_dir_override(None);
    }
}
