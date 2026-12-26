//! What the TUI does between two frames without blocking the screen: adding
//! the links of a pattern a few at a time, and reading the index of a ZIP on
//! another thread.

use super::source::JobSource;
use super::state::{App, Mode, ZipState, ZipView};
use kget::config::Config;
use kget::runner::DownloadJob;
use kget::{OverwritePolicy, ZipEntryInfo, ZipPreviewOptions};
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// Longest time spent adding links before the screen is drawn again: a
/// daemon takes some milliseconds for each.
const ADD_SLICE: Duration = Duration::from_millis(100);

/// Connect and response timeout of a ZIP preview.
const PREVIEW_TIMEOUT_SECS: u64 = 30;

type PreviewResult = Result<Vec<ZipEntryInfo>, String>;

struct Preview {
    result: Receiver<PreviewResult>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub struct Work {
    config: Config,
    adding: VecDeque<DownloadJob>,
    added: usize,
    preview: Option<Preview>,
}

impl Work {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            adding: VecDeque::new(),
            added: 0,
            preview: None,
        }
    }

    /// Queue every link the pattern `text` stands for.
    pub fn add_pattern(
        &mut self,
        app: &mut App,
        source: &dyn JobSource,
        text: &str,
    ) -> Result<(), String> {
        let template = DownloadJob::default();
        let dir = std::env::current_dir().map_err(|e| e.to_string())?;
        let mut jobs = kget::expand_url_jobs(text, &dir, &template, &self.config)
            .map_err(|e| e.to_string())?;
        if source.is_daemon() {
            // It chooses the folder and a free name for each.
            for job in &mut jobs {
                job.output = None;
                job.overwrite = OverwritePolicy::Rename;
            }
        } else {
            let mut taken = Taken::default();
            for j in app.jobs.iter().filter(|j| !j.state.is_finished()) {
                taken.add(&dir, &j.url, j.output.as_deref());
            }
            for j in &self.adding {
                taken.add(&dir, &j.url, j.output.as_deref());
            }
            // The other kinds save into a folder, which they can share.
            for job in jobs.iter_mut().filter(|j| {
                use kget::Protocol::{Ftp, Http, Sftp, WebDav};
                matches!(j.protocol(), Http | WebDav | Ftp | Sftp)
            }) {
                if let Some(out) = job.output.take() {
                    let free = taken.free(Path::new(&out));
                    job.output = Some(free.to_string_lossy().into_owned());
                    taken.paths.insert(free);
                }
            }
        }
        if self.adding.is_empty() {
            self.added = 0;
        }
        self.adding.extend(jobs);
        app.adding = self.adding.len();
        Ok(())
    }

    /// Start reading the index of the ZIP at `target`, a URL or a local file.
    pub fn start_preview(&mut self, target: String) {
        let (tx, result) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (config, stop) = (self.config.clone(), cancel.clone());
        // On a thread of its own from here on: the keychain can be slow too.
        std::thread::spawn(move || {
            let options = ZipPreviewOptions {
                timeout_secs: PREVIEW_TIMEOUT_SECS,
                cancel: Some(stop),
                ..ZipPreviewOptions::from_config(&config)
            };
            let entries = kget::preview_zip(&target, &options);
            let _ = tx.send(entries.map_err(|e| preview_error(&e.to_string(), &target)));
        });
        self.preview = Some(Preview { result, cancel });
    }

    pub fn stop_preview(&mut self) {
        self.preview = None;
    }

    /// Continue what is pending; call once per frame.
    pub fn step(&mut self, app: &mut App, source: &dyn JobSource) {
        self.add_some(app, source);
        let Some(preview) = &self.preview else {
            return;
        };
        let state = match preview.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Ok(entries)) => ZipState::Ready(entries),
            Ok(Err(e)) => ZipState::Failed(e),
            Err(TryRecvError::Disconnected) => ZipState::Failed("The preview ended early".into()),
        };
        self.preview = None;
        if let (Mode::Zip, Some(ZipView { state: shown, .. })) = (&app.mode, &mut app.zip) {
            *shown = state;
        }
    }

    fn add_some(&mut self, app: &mut App, source: &dyn JobSource) {
        if self.adding.is_empty() {
            return;
        }
        let started = Instant::now();
        while let Some(job) = self.adding.pop_front() {
            if let Err(e) = source.submit(job) {
                let left = self.adding.len() + 1;
                self.adding.clear();
                app.adding = 0;
                app.needs_sync = true;
                app.message = Some(format!("{left} link(s) not added: {e}"));
                return;
            }
            self.added += 1;
            if started.elapsed() >= ADD_SLICE {
                break;
            }
        }
        app.adding = self.adding.len();
        app.needs_sync = true;
        app.message = Some(match app.adding {
            0 => format!("Queued {} link(s)", self.added),
            left => format!("Adding links: {} of {}", self.added, self.added + left),
        });
    }
}

/// The files unfinished downloads of this process write to.
#[derive(Default)]
struct Taken {
    paths: HashSet<PathBuf>,
    /// Names of plain links: a rule may choose their folder, so the name
    /// counts as taken in all of them.
    names: HashSet<OsString>,
}

impl Taken {
    fn add(&mut self, dir: &Path, url: &str, output: Option<&str>) {
        match output.filter(|o| !o.is_empty()) {
            Some(output) => {
                self.paths.insert(dir.join(output));
            }
            None => {
                let name = kget::utils::get_filename_from_url_or_default(url, "download");
                self.names.insert(name.into());
            }
        }
    }

    fn has(&self, path: &Path) -> bool {
        self.paths.contains(path) || path.file_name().is_some_and(|n| self.names.contains(n))
    }

    /// `path`, or `name (1).ext`, `name (2).ext`... if it is taken.
    fn free(&self, path: &Path) -> PathBuf {
        if !self.has(path) {
            return path.to_path_buf();
        }
        let part =
            |s: Option<&std::ffi::OsStr>| s.unwrap_or_default().to_string_lossy().into_owned();
        let (stem, ext) = (part(path.file_stem()), part(path.extension()));
        let ext = if ext.is_empty() {
            ext
        } else {
            format!(".{ext}")
        };
        (1..)
            .map(|i| path.with_file_name(format!("{stem} ({i}){ext}")))
            .find(|p| !self.has(p) && !p.exists())
            .unwrap_or_else(|| path.to_path_buf())
    }
}

/// The window's title has the link already: do not repeat it.
fn preview_error(message: &str, target: &str) -> String {
    let parsed = url::Url::parse(target).map(String::from);
    let message = message.replace(target, "the link");
    match parsed {
        Ok(url) => message.replace(&url, "the link"),
        Err(_) => message,
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::Action;
    use super::super::tests::FakeSource;
    use super::*;
    use std::io::{Read, Write};

    fn step_until(work: &mut Work, app: &mut App, src: &FakeSource, done: fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(app) {
            assert!(Instant::now() < deadline, "{:?}", app.message);
            work.step(app, src);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_pattern_queues_every_link_with_its_own_file() {
        for daemon in [false, true] {
            let src = FakeSource {
                daemon,
                ..Default::default()
            };
            let mut app = App::new("t");
            let mut work = Work::new(Config::default());
            let pattern = "https://{a,b}.example/kget-test-f[1-2].zip";
            // Twice: the second time the names are taken by the first.
            for total in [4, 8] {
                work.add_pattern(&mut app, &src, pattern).unwrap();
                assert_eq!(app.adding, 4);
                step_until(&mut work, &mut app, &src, |a| a.adding == 0);
                assert_eq!(src.submitted.borrow().len(), total);
                assert!(app.needs_sync);
                assert_eq!(app.message.as_deref(), Some("Queued 4 link(s)"));
                app.sync(&src.snapshot());
            }
            let jobs = src.submitted.borrow();
            assert_eq!(jobs[0].url, "https://a.example/kget-test-f1.zip");
            assert_eq!(jobs[3].url, "https://b.example/kget-test-f2.zip");
            if daemon {
                // The daemon chooses a free name.
                assert!(jobs.iter().all(|j| j.output.is_none()));
                assert!(jobs.iter().all(|j| j.overwrite == OverwritePolicy::Rename));
            } else {
                let files: HashSet<_> = jobs.iter().map(|j| j.output.clone().unwrap()).collect();
                assert_eq!(files.len(), 8, "{files:?}");
            }
        }
    }

    #[test]
    fn a_pattern_avoids_the_files_of_plain_links() {
        let cwd = std::env::current_dir().unwrap();
        for (output, taken) in [
            (None, true),
            (Some("kget-test-s1.bin"), true),
            (Some("x"), false),
        ] {
            let src = FakeSource::default();
            let mut plain = DownloadJob::new("https://e.example/x/kget-test-s1.bin");
            plain.output = output.map(str::to_string);
            src.submit(plain).unwrap();
            let mut app = App::new("t");
            app.sync(&src.snapshot());
            let mut work = Work::new(Config::default());
            work.add_pattern(&mut app, &src, "https://e.example/y/kget-test-s[1-2].bin")
                .unwrap();
            step_until(&mut work, &mut app, &src, |a| a.adding == 0);
            let jobs = src.submitted.borrow();
            let file = |i: usize| PathBuf::from(jobs[i].output.as_ref().unwrap());
            let first = if taken {
                "kget-test-s1 (1).bin"
            } else {
                "kget-test-s1.bin"
            };
            assert_eq!(file(1), cwd.join(first), "{output:?}");
            assert_eq!(file(2), cwd.join("kget-test-s2.bin"));
        }
    }

    #[test]
    fn links_that_save_into_a_folder_share_it() {
        let src = FakeSource::default();
        let mut app = App::new("t");
        let mut work = Work::new(Config::default());
        let pattern = "https://www.youtube.com/watch?v={aaaaaaaaaaa,bbbbbbbbbbb}";
        work.add_pattern(&mut app, &src, pattern).unwrap();
        step_until(&mut work, &mut app, &src, |a| a.adding == 0);
        let cwd = std::env::current_dir().unwrap();
        let jobs = src.submitted.borrow();
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.protocol() == kget::Protocol::Video));
        assert!(
            jobs.iter()
                .all(|j| Path::new(j.output.as_ref().unwrap()) == cwd)
        );
    }

    #[test]
    fn a_refused_link_stops_the_rest() {
        let src = FakeSource {
            refuse_after: Some(2),
            ..Default::default()
        };
        let mut app = App::new("t");
        let mut work = Work::new(Config::default());
        work.add_pattern(&mut app, &src, "https://e.example/f[1-5].zip")
            .unwrap();
        step_until(&mut work, &mut app, &src, |a| a.adding == 0);
        assert_eq!(src.submitted.borrow().len(), 2);
        assert_eq!(app.message.as_deref(), Some("3 link(s) not added: refused"));
    }

    /// An archive with one empty file, `docs/a.txt`.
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

    fn open(app: &mut App, work: &mut Work, target: &str) {
        app.mode = Mode::AddUrl(target.into());
        let tab = ratatui::crossterm::event::KeyCode::Tab;
        let actions = app.on_key(tab.into());
        assert_eq!(actions, vec![Action::PreviewZip(target.into())]);
        work.start_preview(target.into());
    }

    #[test]
    fn a_zip_is_listed_in_the_background() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.zip");
        std::fs::write(&file, small_zip()).unwrap();
        let src = FakeSource::default();
        let mut app = App::new("t");
        let mut work = Work::new(Config::default());
        let loaded = |a: &App| !matches!(a.zip.as_ref().map(|z| &z.state), Some(ZipState::Loading));

        open(&mut app, &mut work, file.to_str().unwrap());
        step_until(&mut work, &mut app, &src, loaded);
        match &app.zip.as_ref().unwrap().state {
            ZipState::Ready(entries) => assert_eq!(entries[0].name, "docs/a.txt"),
            other => panic!("{other:?}"),
        }

        // The error of a server does not repeat the link of the title.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/b.zip?x=1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let _ = s.read(&mut [0; 4096]);
                let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            }
        });
        open(&mut app, &mut work, &url);
        step_until(&mut work, &mut app, &src, loaded);
        match &app.zip.as_ref().unwrap().state {
            ZipState::Failed(e) => assert!(e.contains("404") && !e.contains("x=1"), "{e}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn closing_the_list_cancels_the_preview() {
        // Accepts the connection and never answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
        let mut app = App::new("t");
        let mut work = Work::new(Config::default());
        open(&mut app, &mut work, &url);
        let cancel = work.preview.as_ref().unwrap().cancel.clone();
        let esc = ratatui::crossterm::event::KeyCode::Esc;
        assert_eq!(app.on_key(esc.into()), vec![Action::ClosePreview]);
        work.stop_preview();
        assert!(cancel.load(Ordering::Relaxed));
        // Back to the link, to add it.
        assert_eq!(app.mode, Mode::AddUrl(url));
    }
}
