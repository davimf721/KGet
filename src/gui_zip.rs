//! What is inside a remote ZIP, in the desktop app: the "Files in the ZIP"
//! window of a link, before anything is downloaded.
//!
//! The list is [`kget::preview_zip`], the one behind `kget --preview-zip`,
//! contributed by yehia2amer (#16): it reads the index at the end of the
//! archive, not the archive.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use eframe::egui;
use kget::queue::redact_url;
use kget::zip_preview::escape_name;
use kget::{Config, ZipEntryInfo, ZipPreviewOptions};

use super::{Colors, format_bytes};

/// Seconds without an answer before the server is given up on.
const TIMEOUT_SECS: u64 = 30;

/// Whether the form offers the window for `link`: an `http(s)` link whose
/// file is a `.zip`, as in the macOS app.
pub(super) fn is_zip_link(link: &str) -> bool {
    url::Url::parse(link.trim()).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.path().to_ascii_lowercase().ends_with(".zip")
    })
}

/// A file of the archive, ready to be shown.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    name: String,
    size: String,
}

#[derive(Debug)]
enum State {
    Loading(mpsc::Receiver<Result<Vec<ZipEntryInfo>, String>>),
    Failed(String),
    Ready { rows: Vec<Row>, total: String },
}

impl State {
    fn ready(entries: Vec<ZipEntryInfo>) -> Self {
        let files: Vec<_> = entries.iter().filter(|e| !e.is_directory).collect();
        // The sizes are whatever the archive says.
        let sum = |size: fn(&ZipEntryInfo) -> u64| {
            files.iter().fold(0u64, |t, e| t.saturating_add(size(e)))
        };
        let total = match files.len() {
            0 => "This ZIP has no files".to_string(),
            n => format!(
                "{n} {}, {} ({} to download)",
                if n == 1 { "file" } else { "files" },
                format_bytes(sum(|e| e.uncompressed_size)),
                format_bytes(sum(|e| e.compressed_size)),
            ),
        };
        let rows = files
            .iter()
            .map(|e| Row {
                name: escape_name(&e.name),
                size: format_bytes(e.uncompressed_size),
            })
            .collect();
        State::Ready { rows, total }
    }
}

/// The "Files in the ZIP" window of one link.
pub(super) struct ZipFiles {
    /// The link without its user name and password
    title: String,
    state: State,
    /// Stops the reading when the window closes
    cancel: Arc<AtomicBool>,
}

impl ZipFiles {
    /// Start reading the index of the ZIP at `link` in the background.
    pub fn open(link: &str, config: Config) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (target, stop) = (link.to_string(), cancel.clone());
        std::thread::spawn(move || {
            // Here and not before: the keychain can be slow too.
            let options = ZipPreviewOptions {
                timeout_secs: TIMEOUT_SECS,
                cancel: Some(stop),
                ..ZipPreviewOptions::from_config(&config)
            };
            let entries = kget::preview_zip(&target, &options);
            let _ = tx.send(entries.map_err(|e| without_link(&e.to_string(), &target)));
        });
        Self {
            title: redact_url(link),
            state: State::Loading(rx),
            cancel,
        }
    }

    fn poll(&mut self) {
        let State::Loading(rx) = &self.state else {
            return;
        };
        self.state = match rx.try_recv() {
            Ok(Ok(entries)) => State::ready(entries),
            Ok(Err(e)) => State::Failed(e),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                State::Failed("Reading the ZIP stopped".into())
            }
        };
    }

    /// Draw the window; `false` once it was closed.
    pub fn show(&mut self, ctx: &egui::Context, c: &Colors) -> bool {
        self.poll();
        let (mut open, mut close) = (true, false);
        // Room for the frame and the title in the smallest window.
        let room = ctx.content_rect().size() - egui::vec2(60.0, 100.0);
        egui::Window::new("Files in the ZIP")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(room.x.min(560.0));
                let title = egui::RichText::new(&self.title)
                    .size(11.0)
                    .color(c.text_muted);
                ui.add(egui::Label::new(title).truncate());
                ui.add_space(6.0);
                match &self.state {
                    State::Loading(_) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Reading the list of files...");
                        });
                        ctx.request_repaint_after(Duration::from_millis(100));
                        ui.add_space(6.0);
                        close = ui.button("Cancel").clicked();
                    }
                    State::Failed(e) => {
                        let e = egui::RichText::new(e.as_str()).color(c.error);
                        ui.add(egui::Label::new(e).wrap());
                        ui.add_space(6.0);
                        close = ui.button("Close").clicked();
                    }
                    State::Ready { rows, total } => {
                        list(ui, c, rows, (room.y - 90.0).clamp(60.0, 320.0));
                        ui.separator();
                        ui.add(egui::Label::new(total).wrap());
                        ui.add_space(6.0);
                        close = ui.button("Close").clicked();
                    }
                }
            });
        open && !close
    }
}

impl Drop for ZipFiles {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn list(ui: &mut egui::Ui, c: &Colors, rows: &[Row], height: f32) {
    let line = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::vertical()
        .id_salt("zip_files")
        .max_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, line, rows.len(), |ui, range| {
            for row in &rows[range] {
                let space = egui::vec2(ui.available_width(), line);
                let from_right = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(space, from_right, |ui| {
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new(&row.size).color(c.text_muted));
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        // The whole name shows when pointed at.
                        ui.add(egui::Label::new(&row.name).truncate());
                    });
                });
            }
        });
}

/// `message` without the link, which the window already shows and which may
/// have a password.
fn without_link(message: &str, link: &str) -> String {
    let mut message = message.replace(link, "the link");
    if let Ok(url) = url::Url::parse(link) {
        message = message.replace(url.as_str(), "the link");
    }
    kget::queue::redact_urls_in_text(&message)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::io::{Read, Write};

    pub fn entry(name: &str, size: u64) -> ZipEntryInfo {
        ZipEntryInfo {
            name: name.into(),
            uncompressed_size: size,
            compressed_size: size / 2,
            is_directory: name.ends_with('/'),
            crc32: 0,
            compression_method: 8,
        }
    }

    /// The window with its list already read.
    pub fn window_with(entries: Vec<ZipEntryInfo>) -> ZipFiles {
        ZipFiles {
            title: "https://example.com/a.zip".into(),
            state: State::ready(entries),
            cancel: Arc::default(),
        }
    }

    /// A ZIP with one empty file, `docs/a.txt`.
    fn small_zip() -> Vec<u8> {
        let name = b"docs/a.txt";
        let mut entry = vec![0u8; 46];
        entry[..4].copy_from_slice(b"PK\x01\x02");
        entry[28] = name.len() as u8;
        entry.extend_from_slice(name);
        let mut end = [0u8; 22];
        end[..4].copy_from_slice(b"PK\x05\x06");
        (end[8], end[10], end[12]) = (1, 1, entry.len() as u8);
        [entry, end.to_vec()].concat()
    }

    /// `http://me:secret@…/a.zip` on a server that answers every request with
    /// `reply`; an empty one never comes.
    fn serve(reply: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let link = format!("http://me:secret@{}/a.zip", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut open = Vec::new();
            for mut stream in listener.incoming().flatten() {
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(&reply);
                if reply.is_empty() {
                    open.push(stream);
                }
            }
        });
        link
    }

    fn read(link: &str) -> ZipFiles {
        let mut window = ZipFiles::open(link, Config::default());
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while matches!(window.state, State::Loading(_)) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
            window.poll();
        }
        window
    }

    #[test]
    fn only_web_links_to_a_zip_have_the_button() {
        for link in [
            "https://e.com/a.zip",
            " http://e.com/A.ZIP?token=1 ",
            "https://me:pw@e.com/x/a.zip#part",
        ] {
            assert!(is_zip_link(link), "{link}");
        }
        for link in [
            "",
            "a.zip",
            "ftp://e.com/a.zip",
            "https://e.com/a.iso?f=a.zip",
        ] {
            assert!(!is_zip_link(link), "{link}");
        }
    }

    #[test]
    fn the_files_and_their_total_are_listed_without_the_folders() {
        let state = State::ready(vec![
            entry("docs/", 0),
            entry("docs/a.txt", 2048),
            entry("b\u{202e}gpj.exe", 1024),
        ]);
        let State::Ready { rows, total } = state else {
            panic!("{state:?}")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].size, format_bytes(2048));
        // A name that would be drawn backwards.
        assert_eq!(rows[1].name, "b\\u{202e}gpj.exe");
        let (size, packed) = (format_bytes(3072), format_bytes(1536));
        assert_eq!(total, format!("2 files, {size} ({packed} to download)"));

        // Sizes that do not fit in the sum.
        State::ready(vec![entry("a", u64::MAX), entry("b", u64::MAX)]);
        let State::Ready { total, .. } = State::ready(vec![entry("docs/", 0)]) else {
            panic!()
        };
        assert_eq!(total, "This ZIP has no files");
    }

    #[test]
    fn a_remote_zip_is_read_and_a_refusal_hides_the_password() {
        let zip = small_zip();
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", zip.len());
        let window = read(&serve([head.into_bytes(), zip].concat()));
        assert!(!window.title.contains("secret"), "{}", window.title);
        match &window.state {
            State::Ready { rows, .. } => assert_eq!(rows[0].name, "docs/a.txt"),
            other => panic!("{other:?}"),
        }

        let refused = b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
        match &read(&serve(refused)).state {
            State::Failed(e) => assert!(e.contains("404") && !e.contains("secret"), "{e}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn closing_the_window_stops_the_reading() {
        let window = ZipFiles::open(&serve(Vec::new()), Config::default());
        let State::Loading(_) = &window.state else {
            panic!("{:?}", window.state)
        };
        let cancel = window.cancel.clone();
        drop(window);
        assert!(cancel.load(Ordering::Relaxed));
    }
}
