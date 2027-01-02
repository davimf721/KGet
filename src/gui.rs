use eframe::egui;
use kget::app::{DownloadCommand, WorkerToGuiMessage};
use rfd::FileDialog;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Instant;

// ============================================================================
// Entry point
// ============================================================================

#[path = "gui_fonts.rs"]
mod fonts;
#[path = "gui_history.rs"]
mod history;
#[path = "gui_login.rs"]
mod login;
#[path = "gui_saved.rs"]
mod saved;

/// `set_config_dir_override` is process-wide: tests that use it (history,
/// rules) hold this lock so they never see each other's files.
#[cfg(test)]
static TEST_CONFIG_DIR: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// An empty configuration of its own for a test, until it is dropped. Any
/// test that shows the window needs one: it reads the settings and the history.
#[cfg(test)]
struct TestConfig {
    _dir: tempfile::TempDir,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[cfg(test)]
impl TestConfig {
    fn new() -> Self {
        let lock = TEST_CONFIG_DIR.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        kget::config::set_config_dir_override(Some(dir.path().to_path_buf()));
        Self {
            _dir: dir,
            _lock: lock,
        }
    }
}

#[cfg(test)]
impl Drop for TestConfig {
    fn drop(&mut self) {
        kget::config::set_config_dir_override(None);
    }
}
#[path = "gui_pattern.rs"]
mod pattern;
#[path = "gui_privacy.rs"]
mod privacy;
#[path = "gui_rules.rs"]
mod rules_tab;
#[path = "gui_settings.rs"]
mod settings_tab;
#[path = "gui_torrent.rs"]
mod torrents;
#[path = "gui_update.rs"]
mod updater;

#[path = "gui_when_done.rs"]
mod when_done;
#[path = "gui_zip.rs"]
mod zip;

/// Tray icon on Linux and Windows; elsewhere a stand-in that is never created.
#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "gui_tray.rs"]
mod tray;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod tray {
    pub struct Tray;

    impl Tray {
        pub fn can_hold_app(&self) -> bool {
            false
        }
    }
}

use kget::single_instance::{self, Claim};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tray::Tray;

/// What the tray, or a later launch of the app, asks the main thread to do.
#[derive(Debug, Clone, PartialEq, Eq)]
// Without a tray (macOS) only later launches send actions, all of them Show.
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
enum AppAction {
    /// Show the window; fill the URL field when a URL came with the request.
    Show(Option<String>),
    PauseAll,
    Quit,
}

/// Sends [`AppAction`]s from other threads and wakes the window, if one is
/// open, so it handles them at once.
#[derive(Clone)]
struct Actions {
    tx: mpsc::Sender<AppAction>,
    repaint: Arc<Mutex<Option<egui::Context>>>,
}

impl Actions {
    fn send(&self, action: AppAction) {
        let _ = self.tx.send(action);
        if let Ok(ctx) = self.repaint.lock()
            && let Some(ctx) = ctx.as_ref()
        {
            ctx.request_repaint();
        }
    }
}

/// Opens the main window and runs until the user quits.
///
/// Shared by `kget --gui` and the standalone `kget-gui` binary
/// (`src/bin/kget-gui.rs`), so window options and startup live in one place.
///
/// Only one app runs per user: when one is already running, its window is
/// shown (with `initial_url` filled in) and this call returns at once.
///
/// On Linux and Windows a tray icon keeps KGet running when the window is
/// closed: the window really closes (eframe returns) and opens again from
/// the tray with the same downloads, while transfers and notifications go on.
///
/// `initial_url` only fills the URL field; nothing starts until the user does.
pub fn run(config: kget::config::Config, initial_url: Option<String>) -> Result<(), eframe::Error> {
    use kget::app::spawn_download_worker;

    let (action_tx, action_rx) = mpsc::channel::<AppAction>();
    let repaint: Arc<Mutex<Option<egui::Context>>> = Arc::default();
    let actions = Actions {
        tx: action_tx,
        repaint: repaint.clone(),
    };

    // Before anything else: a running app takes over this launch.
    let request = single_instance::Request {
        url: initial_url.clone(),
    };
    let claim = single_instance::gui_paths().and_then(|paths| {
        single_instance::claim(
            &paths,
            kget::daemon::transport::TransportKind::from_env(),
            &request,
        )
    });
    let _instance_server = match claim {
        Ok(Claim::Forwarded) => {
            // Otherwise `kget --gui` in a terminal looks like it did nothing.
            eprintln!("KGet is already open; showed its window.");
            return Ok(());
        }
        Ok(Claim::Primary(primary)) => {
            let actions = actions.clone();
            primary
                .serve(move |request| actions.send(AppAction::Show(request.url)))
                .map_err(|e| eprintln!("KGet: later launches will open a second app: {e}"))
                .ok()
        }
        Err(e) => {
            eprintln!("KGet: could not check for a running KGet, starting anyway: {e}");
            None
        }
    };

    let (download_tx, download_rx_worker) = mpsc::channel::<DownloadCommand>();
    let (status_tx_worker, status_rx_hub) = mpsc::channel::<WorkerToGuiMessage>();
    let (status_tx_gui, status_rx_gui) = mpsc::channel::<WorkerToGuiMessage>();

    let clipboard_monitor = config.gui.clipboard_monitor;
    let start_dir = start_folder(&config);
    spawn_download_worker(config, download_rx_worker, status_tx_worker);

    let window_open = Arc::new(AtomicBool::new(true));
    let active = Arc::new(AtomicUsize::new(0));
    let running = active.clone();
    spawn_status_hub(
        status_rx_hub,
        status_tx_gui,
        window_open.clone(),
        active.clone(),
    );

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let tray: Option<Tray> = {
        let actions = actions.clone();
        Tray::spawn(active, move |action| {
            actions.send(match action {
                tray::TrayAction::Open => AppAction::Show(None),
                tray::TrayAction::PauseAll => AppAction::PauseAll,
                tray::TrayAction::Quit => AppAction::Quit,
            })
        })
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let tray: Option<Tray> = {
        let _ = active;
        None
    };

    let gui: Rc<RefCell<Option<KGetGui>>> = Rc::default();
    let action_rx = Rc::new(action_rx);
    let mut status_rx_gui = Some(status_rx_gui);
    let mut url_for_window = initial_url;
    let quit = Rc::new(Cell::new(false));
    let mut told_about_tray = false;
    // "Quit KGet" in the tray while the window is closed, with downloads to
    // stop: the window opens again to ask.
    let mut ask_on_open = false;

    loop {
        window_open.store(true, Ordering::Relaxed);
        let tray_holds = tray.as_ref().is_some_and(Tray::can_hold_app);
        let result = eframe::run_native("KGet Downloader", native_options(), {
            let gui = gui.clone();
            let action_rx = action_rx.clone();
            let quit = quit.clone();
            let repaint = repaint.clone();
            let download_tx = download_tx.clone();
            let status_rx = status_rx_gui.take();
            let url = url_for_window.take();
            let start_dir = start_dir.clone();
            let running = running.clone();
            let asking = std::mem::take(&mut ask_on_open);
            Box::new(move |cc| {
                egui_extras::install_image_loaders(&cc.egui_ctx);
                if let Ok(mut slot) = repaint.lock() {
                    *slot = Some(cc.egui_ctx.clone());
                }
                {
                    let mut slot = gui.borrow_mut();
                    match (slot.as_mut(), status_rx) {
                        (Some(existing), _) => existing.attach(cc),
                        (None, Some(status_rx)) => {
                            *slot = Some(KGetGui::new(
                                cc,
                                download_tx,
                                status_rx,
                                clipboard_monitor,
                                start_dir,
                            ));
                        }
                        (None, None) => {}
                    }
                    if let (Some(app), Some(url)) = (slot.as_mut(), url) {
                        app.take_link(url);
                    }
                }
                Ok(Box::new(Window {
                    gui,
                    actions: action_rx,
                    guard: QuitGuard {
                        quit,
                        running,
                        tray_holds,
                        asking,
                        closing: false,
                    },
                }))
            })
        });
        window_open.store(false, Ordering::Relaxed);
        if let Ok(mut slot) = repaint.lock() {
            *slot = None;
        }
        // The latest progress of the unfinished downloads, before the app
        // may quit.
        if let Some(app) = gui.borrow_mut().as_mut() {
            app.persist_saved(true);
        }
        result?;

        let stay_in_tray = !quit.get() && tray.as_ref().is_some_and(Tray::can_hold_app);
        if !stay_in_tray {
            break;
        }
        if !told_about_tray {
            told_about_tray = true;
            send_native_notification(
                "KGet is still running",
                "Downloads continue in the background. Use the tray icon to open KGet or quit.",
            );
        }
        // The window is closed: wait for the tray or a later launch.
        let reopen = loop {
            match action_rx.recv() {
                Ok(AppAction::Show(url)) => {
                    url_for_window = url;
                    break true;
                }
                Ok(AppAction::PauseAll) => {
                    let _ = download_tx.send(DownloadCommand::PauseAll);
                }
                Ok(AppAction::Quit) => {
                    let local = gui.borrow().as_ref().is_some_and(|g| g.daemon.is_none());
                    if local && running.load(Ordering::Relaxed) > 0 {
                        ask_on_open = true;
                        break true;
                    }
                    break false;
                }
                Err(_) => break false,
            }
        };
        if !reopen {
            break;
        }
    }
    Ok(())
}

fn native_options() -> eframe::NativeOptions {
    let mut native_options = eframe::NativeOptions::default();
    native_options.viewport.inner_size = Some(egui::Vec2::new(980.0, 680.0));
    native_options.viewport.min_inner_size = Some(egui::Vec2::new(820.0, 560.0));
    native_options.viewport.resizable = Some(true);
    // run_native must return when the window closes, so it can open again.
    native_options.run_and_return = true;
    native_options.viewport.app_id = Some("kget".into()); // matches kget.desktop (StartupWMClass)

    // Embed the logo in the binary so the window icon needs no files on disk.
    let logo_bytes = include_bytes!("../logo.png");
    if let Ok(img) = image::load_from_memory(logo_bytes) {
        let rgba_img = img.into_rgba8();
        let (width, height) = rgba_img.dimensions();
        let rgba = rgba_img.into_raw();
        let icon = egui::IconData {
            rgba,
            width,
            height,
        };
        native_options.viewport.icon = Some(std::sync::Arc::new(icon));
    }
    native_options
}

/// The open window: the app state outlives it, so it is shared, and
/// [`AppAction`]s are handled here while the window exists.
struct Window {
    gui: Rc<RefCell<Option<KGetGui>>>,
    actions: Rc<mpsc::Receiver<AppAction>>,
    guard: QuitGuard,
}

/// Asks "Quit KGet?" before quitting would stop local downloads: on a
/// window close that the tray does not catch, and on the tray's "Quit KGet".
/// With the daemon nothing is asked, since its downloads go on without the
/// app.
struct QuitGuard {
    /// Set when the app should end once the window is gone.
    quit: Rc<Cell<bool>>,
    /// Downloads started and not finished, as the status hub counts them.
    running: Arc<AtomicUsize>,
    /// Closing the window leaves KGet in the tray (checked when it opened).
    tray_holds: bool,
    /// The "Quit KGet?" dialog is open.
    asking: bool,
    /// The user said Quit: let the window close.
    closing: bool,
}

impl QuitGuard {
    /// Downloads that quitting would stop.
    fn would_stop(&self, uses_daemon: bool) -> usize {
        if uses_daemon {
            0
        } else {
            self.running.load(Ordering::Relaxed)
        }
    }

    fn quit_now(&mut self, ctx: &egui::Context) {
        self.asking = false;
        self.closing = true;
        self.quit.set(true);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The tray's "Quit KGet".
    fn quit_requested(&mut self, ctx: &egui::Context, uses_daemon: bool) {
        if self.would_stop(uses_daemon) > 0 {
            self.asking = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else {
            self.quit_now(ctx);
        }
    }

    /// Before the frame: closing the window quits unless the tray keeps
    /// KGet running, so a close that would stop downloads waits for an answer.
    fn check_close(&mut self, ctx: &egui::Context, uses_daemon: bool) {
        if ctx.input(|i| i.viewport().close_requested())
            && !self.closing
            && !self.tray_holds
            && self.would_stop(uses_daemon) > 0
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.asking = true;
        }
    }

    /// After the frame: the dialog, while it is open.
    fn show(&mut self, ctx: &egui::Context, uses_daemon: bool) {
        if !self.asking {
            return;
        }
        let stopping = self.would_stop(uses_daemon);
        if stopping == 0 {
            // They finished while the dialog was open (or before the window
            // opened to ask): nothing is lost now, so do what was asked.
            self.quit_now(ctx);
        } else {
            self.dialog(ctx, stopping);
        }
    }

    /// "Quit KGet?": Quit stops the downloads, Cancel (or Escape, or a click
    /// outside) keeps the app open.
    fn dialog(&mut self, ctx: &egui::Context, stopping: usize) {
        let mut quit = false;
        let mut cancel = false;
        let modal = egui::Modal::new(egui::Id::new("quit_kget")).show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.heading("Quit KGet?");
            ui.add_space(6.0);
            ui.label(match stopping {
                // Queued ones count: quitting loses them too.
                1 => "1 download has not finished. Quitting stops it.".to_string(),
                n => format!("{n} downloads have not finished. Quitting stops them."),
            });
            ui.label(
                "What was downloaded is kept: they are listed again the next time you open \
                 KGet, and Resume continues them.",
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                quit = ui.button("Quit").clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if quit {
            self.quit_now(ctx);
        } else if cancel || modal.should_close() {
            self.asking = false;
        }
    }
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let mut gui = self.gui.borrow_mut();
        let Some(gui) = gui.as_mut() else {
            return;
        };
        let uses_daemon = gui.daemon.is_some();
        while let Ok(action) = self.actions.try_recv() {
            match action {
                AppAction::Show(url) => {
                    // In the URL field of the Downloads tab, where it shows.
                    if let Some(url) = url {
                        gui.take_link(url);
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                AppAction::PauseAll => gui.pause_all(),
                AppAction::Quit => self.guard.quit_requested(ctx, uses_daemon),
            }
        }
        self.guard.check_close(ctx, uses_daemon);
        eframe::App::update(gui, ctx, frame);
        if std::mem::take(&mut gui.quit_to_update) {
            // Its window already said that the downloads stop.
            self.guard.quit_now(ctx);
        }
        self.guard.show(ctx, uses_daemon);
    }
}

/// The folder the app starts in: the one chosen last
/// ([`kget::Config::gui_download_dir`]) while it exists, else the OS
/// download folder.
fn start_folder(config: &kget::Config) -> String {
    let dir = config.gui_download_dir();
    let dir = if dir.is_dir() {
        dir
    } else {
        dirs::download_dir().unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
    };
    dir.to_string_lossy().into_owned()
}

/// What the form checks before Download. Which links work is the engine's
/// call (`run_job`), as in the CLI: `hf://`, `ollama://`, video pages and
/// whatever it learns later all go through, and one it cannot download fails
/// on its card with the reason.
fn check_input(url: &str, output_path: &str) -> Result<(), String> {
    if url.trim().is_empty() {
        return Err("Enter a URL to download".into());
    }
    if kget::privacy::link_secret_removed(url) {
        return Err("This link has *** in place of its secret. Copy it from the site again".into());
    }
    if output_path.is_empty() {
        return Err("Select a destination folder".into());
    }
    if !std::path::Path::new(output_path).exists() {
        return Err("Destination folder does not exist".into());
    }
    Ok(())
}

/// "Copy URL" of a card; says when the link has no secret to copy.
fn copy_url_button(ui: &mut egui::Ui, url: &str) -> bool {
    let mut button = ui.small_button("Copy URL");
    if kget::privacy::link_secret_removed(url) {
        button = button.on_hover_text(privacy::COPY_HINT);
    }
    button.clicked()
}

/// An error without its details, which come after an empty line.
fn without_details(error: &str) -> &str {
    error.split("\n\n").next().unwrap_or(error)
}

/// The error line of a card: cut to fit, the whole text on hover (servers
/// and paths make it long) and a button that copies it. An error with details
/// has a first part made to be read: it takes the lines it needs.
fn error_row(ui: &mut egui::Ui, error: &str, color: egui::Color32) {
    let brief = without_details(error);
    let text = |shown: &str| {
        egui::RichText::new(format!("Error: {shown}"))
            .size(11.0)
            .color(color)
    };
    let hover = |shown: egui::Response| {
        shown.on_hover_ui(|ui| {
            ui.set_max_width(480.0);
            ui.label(error);
        });
    };
    let has_details = brief.len() < error.len();
    if has_details {
        hover(ui.add(egui::Label::new(text(brief)).wrap()));
    }
    ui.horizontal(|ui| {
        if !has_details {
            hover(ui.label(text(&ellipsize(error, 90))));
        }
        if ui
            .small_button("Copy Error")
            .on_hover_text("Copy the whole error")
            .clicked()
        {
            ui.ctx().copy_text(error.to_string());
        }
    });
}

/// What a rule's command did: one short line (a warning color when it
/// failed; the download still succeeded), the message and its output on
/// hover.
fn rule_command_row(ui: &mut egui::Ui, result: &RuleCommandResult, c: &Colors) {
    let (line, color) = if result.ok {
        (
            format!("Rule '{}' ran {}", result.rule, result.program),
            c.text_muted,
        )
    } else {
        (
            format!("Rule '{}': {}", result.rule, ellipsize(&result.message, 90)),
            c.warning,
        )
    };
    let shown = ui.label(egui::RichText::new(line).size(11.0).color(color));
    shown.on_hover_ui(|ui| {
        ui.set_max_width(480.0);
        ui.label(&result.message);
        if !result.output.is_empty() {
            ui.label(egui::RichText::new(&result.output).monospace().size(11.0));
        }
    });
}

/// Sits between the download worker and the window. Sends the end-of-download
/// notifications and counts active downloads for the tray, whether or not a
/// window is open.
///
/// A download counts from its first message: the worker sends "Initializing"
/// as soon as it gets `Start`, before the job runs or waits in a queue.
///
/// While no window is open, nothing piles up: progress and torrent stats are
/// dropped (the next window gets fresh ones within a second) and only the
/// latest status line per download is kept, plus its `SHA256:` line. Kept
/// lines go out before that download's final message, or when a window opens.
fn spawn_status_hub(
    from_worker: mpsc::Receiver<WorkerToGuiMessage>,
    to_window: mpsc::Sender<WorkerToGuiMessage>,
    window_open: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
) {
    let hub = move || {
        let mut running = std::collections::HashSet::new();
        let mut held = HeldStatus::default();
        loop {
            let message = match from_worker.recv_timeout(Duration::from_millis(200)) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if window_open.load(Ordering::Relaxed) {
                        held.flush_all(&to_window);
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let Some(id) = message.job_id() else {
                // About the app (where downloads run, bandwidth, notices).
                let _ = to_window.send(message);
                continue;
            };
            let finished = match &message {
                WorkerToGuiMessage::Completed { path, .. } => {
                    let name = std::path::Path::new(path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone());
                    send_native_notification("Download complete", &name);
                    true
                }
                WorkerToGuiMessage::Error { message: text, .. } => {
                    send_native_notification("Download failed", without_details(text));
                    true
                }
                WorkerToGuiMessage::Cancelled { .. }
                | WorkerToGuiMessage::Paused { .. }
                | WorkerToGuiMessage::Removed { .. }
                | WorkerToGuiMessage::Forgotten { .. }
                // Its Error follows: the job stopped.
                | WorkerToGuiMessage::LoginRequired { .. } => true,
                // Waiting for its start time is not active.
                WorkerToGuiMessage::Queued { scheduled_at, .. } => {
                    scheduled_at.is_some_and(|at| at > unix_now())
                }
                WorkerToGuiMessage::Attached { info, .. } => {
                    info.state.is_finished() || info.is_waiting_for_schedule(unix_now())
                }
                _ => false,
            };
            if finished {
                running.remove(&id);
            } else {
                running.insert(id);
            }
            active.store(running.len(), Ordering::Relaxed);

            if window_open.load(Ordering::Relaxed) {
                held.flush_all(&to_window);
                let _ = to_window.send(message);
                continue;
            }
            match message {
                WorkerToGuiMessage::Progress { .. } | WorkerToGuiMessage::TorrentStats { .. } => {}
                WorkerToGuiMessage::StatusUpdate { id, text } => held.keep(id, text),
                other => {
                    held.flush(id, &to_window);
                    let _ = to_window.send(other);
                }
            }
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("kget-gui-status".into())
        .spawn(hub)
    {
        eprintln!("KGet: could not start the status thread: {e}");
    }
}

/// Status lines held back by the hub while no window is open.
#[derive(Default)]
struct HeldStatus {
    /// Latest line per download
    latest: HashMap<u64, String>,
    /// Latest `SHA256: <hash>` line per download (the window reads the hash
    /// from it, so a later line must not replace it)
    sha256: HashMap<u64, String>,
}

impl HeldStatus {
    fn keep(&mut self, id: u64, text: String) {
        if text.starts_with("SHA256: ") {
            self.sha256.insert(id, text);
        } else {
            self.latest.insert(id, text);
        }
    }

    fn flush(&mut self, id: u64, to: &mpsc::Sender<WorkerToGuiMessage>) {
        for text in [self.latest.remove(&id), self.sha256.remove(&id)]
            .into_iter()
            .flatten()
        {
            let _ = to.send(WorkerToGuiMessage::StatusUpdate { id, text });
        }
    }

    fn flush_all(&mut self, to: &mpsc::Sender<WorkerToGuiMessage>) {
        let ids: Vec<u64> = self
            .latest
            .keys()
            .chain(self.sha256.keys())
            .copied()
            .collect();
        for id in ids {
            self.flush(id, to);
        }
    }
}

#[cfg(all(
    feature = "notify-rust",
    any(target_os = "linux", target_os = "windows")
))]
fn send_native_notification(summary: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .appname("KGet")
        .show();
}

#[cfg(not(all(
    feature = "notify-rust",
    any(target_os = "linux", target_os = "windows")
)))]
fn send_native_notification(_summary: &str, _body: &str) {}

// ============================================================================
// Dropped files and pasted text
// ============================================================================

/// Largest file read when looking for a link in a dropped file.
const MAX_LINK_FILE: u64 = 64 * 1024;

/// Whether `s` is a link the app can download.
fn is_downloadable_url(s: &str) -> bool {
    let l = s.to_lowercase();
    l.starts_with("http://")
        || l.starts_with("https://")
        || l.starts_with("ftp://")
        || l.starts_with("sftp://")
        || l.starts_with("webdav://")
        || l.starts_with("webdavs://")
        || l.starts_with("magnet:?")
}

/// The first downloadable link in `text`: a bare line, a `URL=` line (Windows
/// `.url` and Linux `.desktop` shortcuts) or a `<string>` element (macOS
/// `.webloc`).
fn link_in_text(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let line = match line.get(..4) {
            Some(key) if key.eq_ignore_ascii_case("url=") => &line[4..],
            _ => line,
        };
        let line = line
            .strip_prefix("<string>")
            .and_then(|l| l.strip_suffix("</string>"))
            .unwrap_or(line)
            .trim();
        is_downloadable_url(line).then(|| line.to_string())
    })
}

/// What a file dropped on the window puts in the URL field: the path of a
/// `.torrent` or Metalink file (KGet opens those directly), or the link inside
/// a small text file such as a shortcut. `bytes` is what a platform hands over
/// instead of a path.
fn dropped_input(path: Option<&std::path::Path>, bytes: Option<&[u8]>) -> Option<String> {
    if let Some(path) = path {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if matches!(ext.as_str(), "torrent" | "meta4" | "metalink") {
            return Some(path.to_string_lossy().into_owned());
        }
        // Read one byte past the limit to tell a small file from a large one.
        let mut bytes = Vec::new();
        let read = std::fs::File::open(path).and_then(|f| {
            std::io::Read::read_to_end(&mut std::io::Read::take(f, MAX_LINK_FILE + 1), &mut bytes)
        });
        if read.is_err() || bytes.len() as u64 > MAX_LINK_FILE {
            return None;
        }
        return std::str::from_utf8(&bytes).ok().and_then(link_in_text);
    }
    bytes
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(link_in_text)
}

// ============================================================================
// Times and bandwidth
// ============================================================================

/// Ask once a day whether a newer KGet is out, on its own thread: it may
/// block up to 3 s. Does nothing when `gui.check_updates` is off.
fn spawn_update_check(ctx: egui::Context) -> mpsc::Receiver<kget::update::UpdateInfo> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("kget-update-check".into())
        .spawn(move || {
            let config = kget::config::Config::load().unwrap_or_default();
            if let Some(info) = kget::update::check_daily(&config) {
                let _ = tx.send(info);
                ctx.request_repaint();
            }
        });
    rx
}

/// The page the notice opens: the release's own link when it is one of
/// KGet's pages, else the release page of its tag. The answer may come from
/// `update-check.json`, so it is checked again here.
fn release_link(info: &kget::update::UpdateInfo) -> String {
    use kget::update::{RELEASE_PAGE, is_release_link};
    if is_release_link(&info.url) {
        info.url.clone()
    } else {
        format!("{RELEASE_PAGE}v{}", info.latest)
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `at` (Unix seconds) as a local time: `03:00` today, else `Tue 16 Dec 03:00`.
fn local_clock(at: u64, now: u64) -> String {
    use chrono::{Local, TimeZone};
    let (Some(at), Some(now)) = (
        Local.timestamp_opt(at as i64, 0).single(),
        Local.timestamp_opt(now as i64, 0).single(),
    ) else {
        return String::new();
    };
    if at.date_naive() == now.date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%a %d %b %H:%M").to_string()
    }
}

/// One line for the bandwidth in force and, when there is one, when it
/// changes next.
fn bandwidth_summary(status: &kget::jobs::BandwidthStatus, now: u64) -> (String, Option<String>) {
    let rate = |limit: u64| format!("{}/s", format_bytes(limit));
    let main = if status.paused {
        "Metered network: downloads paused".to_string()
    } else if status.metered.on {
        format!("Metered network: {}", rate(status.metered.limit))
    } else {
        let limit = match status.limit {
            Some(limit) if limit > 0 => format!("Limit {}", rate(limit)),
            _ => "No speed limit".to_string(),
        };
        match &status.profile {
            Some(profile) => match &profile.name {
                Some(name) => format!("{limit} ({name})"),
                None => format!("{limit} ({}-{})", profile.start, profile.end),
            },
            None => limit,
        }
    };
    let next = (!status.metered.on)
        .then_some(status.next_change_at)
        .flatten()
        .map(|at| format!("Changes at {}", local_clock(at, now)));
    (main, next)
}

// ============================================================================
// Apple-Inspired Color System
// ============================================================================

#[derive(Clone, Copy)]
struct Colors {
    bg: egui::Color32,
    card: egui::Color32,
    sidebar_bg: egui::Color32,
    input_bg: egui::Color32,
    border: egui::Color32,
    text_primary: egui::Color32,
    text_secondary: egui::Color32,
    text_muted: egui::Color32,
    accent: egui::Color32,
    success: egui::Color32,
    error: egui::Color32,
    warning: egui::Color32,
    purple: egui::Color32,
    is_dark: bool,
}

impl Colors {
    fn light() -> Self {
        use egui::Color32 as C;
        Self {
            bg: C::from_rgb(242, 242, 247),
            card: C::WHITE,
            sidebar_bg: C::from_rgb(246, 246, 251),
            input_bg: C::from_rgb(228, 228, 233),
            border: C::from_rgb(209, 209, 214),
            text_primary: C::from_rgb(0, 0, 0),
            text_secondary: C::from_rgb(60, 60, 67),
            text_muted: C::from_rgb(105, 105, 110),
            accent: C::from_rgb(0, 100, 210),
            success: C::from_rgb(28, 122, 50),
            error: C::from_rgb(208, 0, 20),
            warning: C::from_rgb(178, 72, 0),
            purple: C::from_rgb(137, 68, 171),
            is_dark: false,
        }
    }

    fn dark() -> Self {
        use egui::Color32 as C;
        Self {
            bg: C::from_rgb(0, 0, 0),
            card: C::from_rgb(28, 28, 30),
            sidebar_bg: C::from_rgb(18, 18, 20),
            input_bg: C::from_rgb(44, 44, 46),
            border: C::from_rgb(56, 56, 58),
            text_primary: C::WHITE,
            text_secondary: C::from_rgb(210, 210, 218),
            text_muted: C::from_rgb(142, 142, 147),
            accent: C::from_rgb(10, 132, 255),
            success: C::from_rgb(48, 209, 88),
            error: C::from_rgb(255, 69, 58),
            warning: C::from_rgb(255, 159, 10),
            purple: C::from_rgb(191, 90, 242),
            is_dark: true,
        }
    }

    fn for_mode(dark: bool) -> Self {
        if dark { Self::dark() } else { Self::light() }
    }

    fn accent_subtle(self) -> egui::Color32 {
        let a = self.accent;
        egui::Color32::from_rgba_unmultiplied(
            a.r(),
            a.g(),
            a.b(),
            if self.is_dark { 30 } else { 20 },
        )
    }

    fn status_color(self, status: &DownloadStatus) -> egui::Color32 {
        match status {
            DownloadStatus::Pending => self.text_muted,
            DownloadStatus::Downloading => self.accent,
            DownloadStatus::Verifying => self.purple,
            DownloadStatus::Completed => self.success,
            DownloadStatus::Failed => self.error,
            DownloadStatus::Cancelled | DownloadStatus::Paused => self.warning,
        }
    }
}

// ============================================================================
// Download Types
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadStatus {
    Pending,
    Downloading,
    Verifying,
    Completed,
    Failed,
    Cancelled,
    /// Stopped by "Pause all"; Resume starts it again from its partial data.
    Paused,
}

impl DownloadStatus {
    fn label(&self) -> &str {
        match self {
            Self::Pending => "Queued",
            Self::Downloading => "Downloading",
            Self::Verifying => "Verifying",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Paused => "Paused",
        }
    }

    /// A transfer is running or about to run.
    fn is_active(&self) -> bool {
        matches!(self, Self::Downloading | Self::Verifying | Self::Pending)
    }

    /// Not finished yet: active, or paused and waiting to be resumed.
    fn is_unfinished(&self) -> bool {
        self.is_active() || *self == Self::Paused
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DownloadFilter {
    All,
    Active,
    Completed,
    Failed,
}

impl DownloadFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "All Downloads",
            Self::Active => "Active",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Downloads,
    History,
    Rules,
    Settings,
}

#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub id: u64,
    pub url: String,
    pub output_path: String,
    pub filename: String,
    pub status: DownloadStatus,
    pub progress: f32,
    pub speed: String,
    pub speed_raw: f32,          // bytes/s, 0 if unknown
    pub speed_history: Vec<f32>, // last 30 speed readings in bytes/s
    pub eta: String,
    pub total_size: String,
    pub is_advanced: bool,
    pub is_iso: bool,
    pub is_torrent: bool,
    pub verify_integrity: bool,
    pub error: Option<String>,
    pub sha256: Option<String>,
    pub expected_sha256: Option<String>,
    pub connections: u8,
    pub start_time: Option<Instant>,
    /// Torrent swarm summary ("12 peers · up 40 KiB/s · ratio 0.40")
    pub torrent_info: String,
    /// Latest swarm statistics of a torrent
    pub torrent_stats: Option<kget::events::TorrentStats>,
    /// The swarm panel is open
    pub show_swarm: bool,
    /// Does not start before this time (Unix seconds)
    pub scheduled_at: Option<u64>,
    /// Tags, torrent files and a login typed in the app, kept to start it
    /// again (the login is never written to disk)
    pub options: kget::app::StartOptions,
    /// Started in this process (not by the daemon): kept across restarts
    /// in the app's own list ([`saved`])
    pub local: bool,
    /// Size of the whole file, when known
    pub total_bytes: Option<u64>,
    /// The server refused the login: offer "Log In"
    pub needs_login: bool,
    /// Password to save in the keychain once the server accepts it
    pub save_login: Option<login::PendingSave>,
    /// What the matching rule's `run` command did after the download
    pub rule_command: Option<RuleCommandResult>,
    /// The file this run saved, its size, and whether it is the recording of
    /// a live stream that was stopped; shown if the job stops there
    run_saved: Option<(String, u64, bool)>,
    /// Path and name from before the card showed what a stopped run saved
    before_saved: Option<(String, String)>,
    /// The list had this link whole, and whether to clean it was in doubt
    /// when the app opened: it stays whole there.
    keeps_link: bool,
    /// The engine downloads it with yt-dlp
    is_video: bool,
    /// The card shows a closed recording: whether its file is there (see
    /// [`Self::check_recording`])
    recording: Option<bool>,
}

/// A rule's command after a download ([`WorkerToGuiMessage::RuleCommand`]).
#[derive(Debug, Clone)]
pub struct RuleCommandResult {
    pub rule: String,
    pub program: String,
    pub ok: bool,
    pub message: String,
    /// The end of what it printed
    pub output: String,
}

impl DownloadItem {
    fn new(
        id: u64,
        url: String,
        output_path: String,
        is_advanced: bool,
        verify_iso: bool,
        expected_sha256: Option<String>,
    ) -> Self {
        let is_torrent = kget::torrent::is_supported_torrent_source(&url);
        let filename = if is_torrent {
            url.split("dn=")
                .nth(1)
                .and_then(|s| s.split('&').next())
                .map(|s| {
                    // A "+" is a space here, and %2B a plus.
                    let s = s.replace('+', " ");
                    urlencoding::decode(&s).unwrap_or_default().to_string()
                })
                .unwrap_or_else(|| "Torrent Download".to_string())
        } else {
            // Without a path this is the host, never the login before it.
            let shown = kget::queue::redact_url(&url);
            let path = shown.split('?').next().unwrap_or_default();
            path.trim_end_matches('/')
                .rsplit('/')
                .next()
                .filter(|name| !name.is_empty())
                .unwrap_or("download")
                .to_string()
        };
        let is_iso = url.to_lowercase().ends_with(".iso");
        let is_video = kget::protocol::detect(&url) == kget::Protocol::Video;
        Self {
            id,
            url,
            output_path,
            filename,
            status: DownloadStatus::Pending,
            progress: 0.0,
            speed: String::new(),
            speed_raw: 0.0,
            speed_history: Vec::new(),
            eta: String::new(),
            total_size: String::new(),
            is_advanced,
            is_iso,
            is_torrent,
            verify_integrity: verify_iso || is_iso,
            error: None,
            sha256: None,
            expected_sha256,
            connections: if is_advanced { 4 } else { 1 },
            start_time: None,
            torrent_info: String::new(),
            torrent_stats: None,
            show_swarm: false,
            scheduled_at: None,
            options: kget::app::StartOptions::default(),
            local: false,
            total_bytes: None,
            needs_login: false,
            save_login: None,
            rule_command: None,
            run_saved: None,
            before_saved: None,
            keeps_link: false,
            is_video,
            recording: None,
        }
    }

    /// Stopped with a finished file (a recording of a live stream): the card
    /// shows it.
    fn show_saved(&mut self) {
        let Some((path, bytes, recording)) = self.run_saved.take() else {
            return;
        };
        let name = std::path::Path::new(&path)
            .file_name()
            .map_or_else(|| self.filename.clone(), |n| n.to_string_lossy().into());
        let output = std::mem::replace(&mut self.output_path, path);
        let name = std::mem::replace(&mut self.filename, name);
        self.before_saved.get_or_insert((output, name));
        self.recording = recording.then_some(false);
        self.check_recording();
        if bytes > 0 {
            self.total_size = format_bytes(bytes);
            self.total_bytes = Some(bytes);
        }
    }

    /// Looks for the file of the recording. Not in every frame: the folder
    /// may be on a slow network disk.
    fn check_recording(&mut self) {
        if let Some(there) = &mut self.recording {
            *there = std::path::Path::new(&self.output_path).is_file();
        }
    }

    /// Stopped, with a recording that can be opened. The file of any other
    /// download that stopped is not complete.
    fn opens_recording(&self) -> bool {
        matches!(
            self.status,
            DownloadStatus::Paused | DownloadStatus::Cancelled
        ) && self.recording == Some(true)
    }

    /// Runs again: the next recording is another file, whose name is only
    /// known when it stops.
    fn forget_saved(&mut self) {
        self.run_saved = None;
        self.recording = None;
        if let Some((output, name)) = self.before_saved.take() {
            (self.output_path, self.filename) = (output, name);
            self.total_size.clear();
            self.total_bytes = None;
            self.progress = 0.0;
        }
    }

    /// The password to save now that the server took the login: once data
    /// flows (`data_flows`) or the download completed. Given once.
    fn accepted_login(&mut self, data_flows: bool) -> Option<login::PendingSave> {
        if data_flows {
            self.save_login.take()
        } else {
            None
        }
    }

    /// The server refused the login: ask for another, save nothing.
    fn login_refused(&mut self) {
        self.needs_login = true;
        self.save_login = None;
    }

    /// How it is kept in the app's list across restarts; `None` when it is
    /// not kept (finished, or a job of the daemon).
    fn saved(&self) -> Option<saved::SavedDownload> {
        let state = match self.status {
            DownloadStatus::Completed => return None,
            DownloadStatus::Failed => saved::SavedState::Failed,
            DownloadStatus::Cancelled => saved::SavedState::Cancelled,
            _ => saved::SavedState::Interrupted,
        };
        if !self.local {
            return None;
        }
        let shows_recording = self.status == DownloadStatus::Paused && self.recording.is_some();
        let recording = shows_recording.then(|| saved::SavedRecording {
            path: self.output_path.clone(),
            bytes: self.total_bytes.unwrap_or(0),
        });
        // Resume starts another recording: not in the file of the last one.
        let (output_path, filename) = (self.before_saved.clone())
            .unwrap_or_else(|| (self.output_path.clone(), self.filename.clone()));
        Some(saved::SavedDownload {
            url: if self.keeps_link {
                saved::without_password(&self.url)
            } else {
                saved::without_secrets(&self.url)
            },
            output_path,
            filename,
            is_advanced: self.is_advanced,
            verify_integrity: self.verify_integrity,
            expected_sha256: self.expected_sha256.clone(),
            tags: self.options.tags.clone(),
            torrent: self.options.torrent.clone(),
            scheduled_at: self.scheduled_at,
            state,
            error: self.error.as_deref().map(kget::queue::redact_urls_in_text),
            total: self.total_bytes,
            percent: (self.progress.clamp(0.0, 1.0) * 100.0).floor() as u8,
            recording,
        })
    }

    /// A download kept from an earlier run. Resume (or Retry) starts it
    /// again, and it continues its partial file.
    ///
    /// The name comes from the link again and the error is cleaned: lists
    /// written by older versions may hold a password in them.
    fn restored(id: u64, kept: saved::SavedDownload) -> Self {
        let mut item = Self::new(
            id,
            kept.url,
            kept.output_path,
            kept.is_advanced,
            kept.verify_integrity,
            kept.expected_sha256,
        );
        item.options.tags = kept.tags;
        item.options.torrent = kept.torrent;
        item.scheduled_at = kept.scheduled_at;
        item.status = match kept.state {
            saved::SavedState::Interrupted => DownloadStatus::Paused,
            saved::SavedState::Failed => DownloadStatus::Failed,
            saved::SavedState::Cancelled => DownloadStatus::Cancelled,
        };
        item.error = kept.error.as_deref().map(kget::queue::redact_urls_in_text);
        item.total_bytes = kept.total;
        if let Some(total) = kept.total {
            item.total_size = format_bytes(total);
        }
        item.progress = f32::from(kept.percent.min(100)) / 100.0;
        item.local = true;
        if let Some(r) = kept.recording {
            item.run_saved = Some((r.path, r.bytes, true));
            item.show_saved();
        }
        // A paused recording can still be opened: only Resume asks for the link.
        if kget::privacy::link_secret_removed(&item.url)
            && item.status != DownloadStatus::Cancelled
            && item.recording.is_none()
        {
            item.status = DownloadStatus::Failed;
            item.error = Some(privacy::LINK_NEEDED.into());
        }
        item
    }

    /// A job of the daemon's queue the app did not start.
    fn attached(id: u64, info: &kget::jobs::JobInfo) -> Self {
        use kget::jobs::DownloadState as S;
        let output = match (&info.path, &info.job.output) {
            // yt-dlp saves into a folder; the app keeps a file path in it.
            (_, Some(dir)) if info.protocol == kget::Protocol::Video => std::path::Path::new(dir)
                .join("video")
                .to_string_lossy()
                .into_owned(),
            (Some(path), _) => path.clone(),
            (None, Some(out)) => out.clone(),
            (None, None) => String::new(),
        };
        let mut item = Self::new(
            id,
            info.job.url.clone(),
            output,
            info.job.advanced,
            info.job.verify_iso || info.job.sha256.is_some(),
            info.job.sha256.clone(),
        );
        item.status = match info.state {
            S::Queued => DownloadStatus::Pending,
            S::Running => DownloadStatus::Downloading,
            S::Verifying => DownloadStatus::Verifying,
            S::Completed => DownloadStatus::Completed,
            S::Failed => DownloadStatus::Failed,
            S::Cancelled => DownloadStatus::Cancelled,
            S::Paused => DownloadStatus::Paused,
        };
        let p = &info.progress;
        item.progress = match (info.state, p.percent) {
            (S::Completed, _) => 1.0,
            (_, Some(percent)) => (percent / 100.0) as f32,
            _ => 0.0,
        };
        if let Some(total) = p.total {
            item.total_size = format_bytes(total);
        }
        // The link alone may not say it: `--ytdlp` takes any site.
        item.is_video = info.protocol == kget::Protocol::Video;
        if let Some(path) = &info.path {
            let recording = item.is_video && info.kept_existing.is_none();
            item.run_saved = Some((path.clone(), p.total.unwrap_or(p.bytes), recording));
            item.show_saved();
        }
        item.error = info.error.clone();
        item.scheduled_at = info.scheduled_at;
        item.options = kget::app::StartOptions::of(&info.job);
        item.torrent_stats = p.torrent.clone();
        if item.status.is_active() {
            item.start_time = Some(Instant::now());
        }
        item
    }

    /// Why it stood still before a pause or a failure says nothing after it.
    fn forget_stall(&mut self) {
        if let Some(stats) = &mut self.torrent_stats {
            (stats.stall, stats.stalled_secs) = (None, None);
        }
    }

    /// Queued until a time still to come.
    fn waits_until(&self, now: u64) -> Option<u64> {
        self.scheduled_at
            .filter(|at| *at > now && self.status == DownloadStatus::Pending)
    }
}

/// The app's list of unfinished local downloads, kept across restarts
/// ([`saved`]).
struct SavedList {
    path: Option<PathBuf>,
    /// Read once the app knows downloads run here; nothing is written before
    loaded: bool,
    /// The file could not be read: it is left alone for this session
    broken: bool,
    /// What the file holds now, to write only changes
    written: Option<Vec<saved::SavedDownload>>,
    /// When it was last written
    written_at: Option<Instant>,
    /// How long that took
    took: Duration,
    /// A recording stopped: written without the wait of a slow list, or a
    /// crash before it would lose where the file is
    urgent: bool,
    /// A list slow to write, being written on its own thread
    writing: Option<std::thread::JoinHandle<(std::io::Result<()>, Duration)>>,
}

/// A change of progress alone is written at most this often (each write
/// is flushed to disk); other changes are written at once.
const SAVED_PROGRESS_EVERY: Duration = Duration::from_secs(5);

/// Writing a list of thousands takes long enough to stop the window: when
/// it took more than this, the next writes go to another thread, and no
/// change is written at once.
const SAVED_SLOW: Duration = Duration::from_millis(30);

/// The two lists differ only in their percentages.
fn same_but_progress(a: &[saved::SavedDownload], b: &[saved::SavedDownload]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            saved::SavedDownload {
                percent: y.percent,
                ..x.clone()
            } == *y
        })
}

impl SavedList {
    fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            loaded: false,
            broken: false,
            written: None,
            written_at: None,
            took: Duration::ZERO,
            urgent: false,
            writing: None,
        }
    }

    /// Whether nothing would be written now, whatever changed.
    fn waits(&self) -> bool {
        self.took > SAVED_SLOW
            && (self.writing.as_ref().is_some_and(|w| !w.is_finished())
                || !self.urgent
                    && self
                        .written_at
                        .is_some_and(|at| at.elapsed() < SAVED_PROGRESS_EVERY))
    }

    /// The end of a write on another thread, waiting for it if needed;
    /// returns its error.
    fn finish_writing(&mut self) -> Option<String> {
        let path = self.path.as_ref()?;
        let (result, took) = match self.writing.take()?.join() {
            Ok(done) => done,
            Err(_) => return Some(format!("{}: writing stopped", path.display())),
        };
        self.took = took;
        self.written_at = Some(Instant::now());
        result.err().map(|e| format!("{}: {e}", path.display()))
    }

    /// The kept downloads, the first time only (later calls get none).
    fn take_kept(&mut self) -> Result<Vec<saved::SavedDownload>, String> {
        if std::mem::replace(&mut self.loaded, true) {
            return Ok(Vec::new());
        }
        let Some(path) = &self.path else {
            return Ok(Vec::new());
        };
        match saved::load(path) {
            Ok(kept) => {
                self.written = Some(kept.clone());
                Ok(kept)
            }
            Err(e) => {
                self.broken = true;
                Err(format!("{}: {e}", path.display()))
            }
        }
    }

    /// Write `now` if it differs from the file: at once when a download
    /// was added, removed or changed state, else (progress only) at most
    /// every [`SAVED_PROGRESS_EVERY`], as every change of a list slow to
    /// write; with `always`, whenever it differs.
    /// Returns the error, if writing failed.
    fn update(&mut self, now: Vec<saved::SavedDownload>, always: bool) -> Option<String> {
        if !always && self.waits() {
            return None;
        }
        let failed = self.finish_writing();
        let urgent = std::mem::take(&mut self.urgent);
        let path = self.path.as_ref()?;
        if !self.loaded || self.broken || self.written.as_ref() == Some(&now) {
            return failed;
        }
        let recent = self
            .written_at
            .is_some_and(|at| at.elapsed() < SAVED_PROGRESS_EVERY);
        if !always
            && !urgent
            && recent
            && (self.took > SAVED_SLOW
                || self
                    .written
                    .as_deref()
                    .is_some_and(|old| same_but_progress(old, &now)))
        {
            return failed;
        }
        // Not tried again every frame: only when the list changes again.
        self.written = Some(now.clone());
        self.written_at = Some(Instant::now());
        let file = path.clone();
        let write = move || {
            let started = Instant::now();
            (saved::save(&file, &now), started.elapsed())
        };
        // When the window closes, it is written before the app goes on.
        if !always && self.took > SAVED_SLOW {
            self.writing = Some(std::thread::spawn(write));
            return failed;
        }
        let (result, took) = write();
        self.took = took;
        result
            .err()
            .map(|e| format!("{}: {e}", path.display()))
            .or(failed)
    }
}

/// Height the sections of the sidebar take when they are not brought closer.
const SIDEBAR_SECTIONS: f32 = 420.0;

// ============================================================================
// Main GUI Application
// ============================================================================

pub struct KGetGui {
    // Input state
    url: String,
    output_path: String,
    is_advanced: bool,
    verify_iso: bool,
    expected_sha256: String,
    /// "Start at" field: empty = now, else `HH:MM` or a date and time
    start_at: String,
    /// "Tags" field: comma-separated, recorded in the history
    tags: String,
    /// What the link in the URL field stands for
    pattern: pattern::Pattern,
    /// Files chosen for the torrent in the URL field
    chosen_files: Option<torrents::Chosen>,
    /// The "Choose files" window, while open
    file_picker: Option<torrents::FilePicker>,
    /// The "Files in the ZIP" window, while open
    zip_files: Option<zip::ZipFiles>,
    filter: DownloadFilter,
    /// Height of each card when last drawn: those out of sight only take
    /// their space (a pattern can add thousands)
    card_heights: HashMap<u64, f32>,
    /// Where downloads run: `Some(label)` with the daemon, `None` here
    daemon: Option<String>,
    /// The only folder the daemon saves into, when it refuses others
    daemon_dir: Option<PathBuf>,
    /// Folder last checked against `daemon_dir` and whether it is outside;
    /// checked again only when either changes (it touches the disk)
    folder_check: Option<(String, bool)>,
    /// Bandwidth in force, from the queue
    bandwidth: Option<kget::jobs::BandwidthStatus>,

    // Downloads
    downloads: Vec<DownloadItem>,
    next_download_id: u64,

    // UI state
    status_text: String,
    validation_error: Option<String>,
    /// About links saved without their secret
    link_notices: privacy::Notices,
    animation_phase: f32,
    dark_mode: bool,
    drag_over: bool,

    // Clipboard monitor
    /// Suggest links copied while the app runs (`gui.clipboard_monitor`)
    clipboard_monitor: bool,
    last_clipboard_text: String,
    last_clipboard_check: Instant,
    was_focused: bool,
    clipboard_banner: Option<String>,

    // Sidebar tabs
    sidebar_tab: SidebarTab,

    // History tab
    history: history::HistoryView,

    // Rules tab
    rules: rules_tab::RulesView,
    settings: settings_tab::SettingsView,

    /// The "Log In" window, while open
    login_dialog: Option<login::LoginDialog>,
    /// What the daemon does when its queue finishes; `None` without a
    /// daemon, or with one too old to have it
    when_done: Option<kget::when_done::WhenDoneStatus>,
    /// The "When the queue finishes" window, while open
    when_done_dialog: Option<when_done::WhenDoneDialog>,
    /// The countdown already asked the system to draw attention to the window
    when_done_alerted: bool,
    /// Answer of the daily update check, from its thread
    update_rx: Option<mpsc::Receiver<kget::update::UpdateInfo>>,
    /// A newer KGet, until the notice is dismissed
    update: Option<kget::update::UpdateInfo>,
    updater: updater::Updater,
    /// The new version is put in place once the app is gone
    quit_to_update: bool,
    fonts: fonts::SystemFonts,
    /// The app's list of unfinished local downloads ([`saved`])
    saved: SavedList,

    // Resources
    logo_texture: Option<egui::TextureHandle>,

    // Communication channels
    download_tx: mpsc::Sender<DownloadCommand>,
    status_rx: mpsc::Receiver<WorkerToGuiMessage>,
}

impl KGetGui {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        download_tx: mpsc::Sender<DownloadCommand>,
        status_rx: mpsc::Receiver<WorkerToGuiMessage>,
        clipboard_monitor: bool,
        output_path: String,
    ) -> Self {
        let mut app = Self::with_context(&cc.egui_ctx, download_tx, status_rx, output_path);
        app.clipboard_monitor = clipboard_monitor;
        if clipboard_monitor {
            // Only links copied from now on are suggested.
            app.last_clipboard_text = Self::clipboard_text().unwrap_or_default();
        }
        app.updater.app_opened();
        if let Some(news) = app.updater.take_news() {
            app.status_text = news;
        }
        app.update_rx = Some(spawn_update_check(cc.egui_ctx.clone()));
        app.link_notices.count_cleaned(cc.egui_ctx.clone());
        app.saved = SavedList::new(saved::default_path());
        app
    }

    /// The app without its links to the outside: no clipboard, no update
    /// check and no saved list. The layout tests draw this one.
    fn with_context(
        ctx: &egui::Context,
        download_tx: mpsc::Sender<DownloadCommand>,
        status_rx: mpsc::Receiver<WorkerToGuiMessage>,
        output_path: String,
    ) -> Self {
        let dark_mode = ctx.style().visuals.dark_mode;
        let logo_texture = Self::configure_context(ctx);

        Self {
            url: String::new(),
            output_path,
            is_advanced: true,
            verify_iso: true,
            expected_sha256: String::new(),
            start_at: String::new(),
            tags: String::new(),
            pattern: pattern::Pattern::new(),
            chosen_files: None,
            file_picker: None,
            zip_files: None,
            filter: DownloadFilter::All,
            card_heights: HashMap::new(),
            daemon: None,
            daemon_dir: None,
            folder_check: None,
            bandwidth: None,
            downloads: Vec::new(),
            next_download_id: 1,
            status_text: "Ready".into(),
            validation_error: None,
            link_notices: Default::default(),
            animation_phase: 0.0,
            dark_mode,
            drag_over: false,
            clipboard_monitor: false,
            last_clipboard_text: String::new(),
            last_clipboard_check: Instant::now(),
            was_focused: false,
            clipboard_banner: None,
            sidebar_tab: SidebarTab::Downloads,
            history: history::HistoryView::new(),
            rules: rules_tab::RulesView::new(),
            settings: settings_tab::SettingsView::new(),
            login_dialog: None,
            when_done: None,
            when_done_dialog: None,
            when_done_alerted: false,
            update_rx: None,
            update: None,
            updater: updater::Updater::new(),
            quit_to_update: false,
            fonts: Default::default(),
            saved: SavedList::new(None),
            logo_texture,
            download_tx,
            status_rx,
        }
    }

    /// Binds the app to a new window after the previous one was closed to
    /// the tray: its downloads and settings stay, textures are per window.
    pub fn attach(&mut self, cc: &eframe::CreationContext<'_>) {
        self.logo_texture = Self::configure_context(&cc.egui_ctx);
    }

    /// Pauses every active download (tray menu "Pause All").
    pub fn pause_all(&mut self) {
        self.download_tx.send(DownloadCommand::PauseAll).ok();
    }

    /// Text styles and spacing of a new window; returns its logo texture.
    fn configure_context(ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let mut style = (*ctx.style()).clone();
        style.text_styles = [
            (egui::TextStyle::Heading, egui::FontId::proportional(20.0)),
            (egui::TextStyle::Body, egui::FontId::proportional(14.0)),
            (egui::TextStyle::Button, egui::FontId::proportional(13.0)),
            (egui::TextStyle::Monospace, egui::FontId::monospace(12.0)),
            (egui::TextStyle::Small, egui::FontId::proportional(11.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        // Seen without the pointer over it: it says that there is more.
        style.spacing.scroll.dormant_handle_opacity = 0.6;
        style.spacing.scroll.floating_width = 4.0;
        ctx.set_style(style);

        let logo_bytes = include_bytes!("../logo.png");
        let img = image::load_from_memory(logo_bytes).ok()?;
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let pixels = rgba.into_raw();
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
        Some(ctx.load_texture("logo", color_image, egui::TextureOptions::LINEAR))
    }

    // ========================================================================
    // Message Processing
    // ========================================================================

    fn process_status_updates(&mut self) {
        while let Ok(msg) = self.status_rx.try_recv() {
            let msg = match msg {
                WorkerToGuiMessage::Backend {
                    daemon,
                    label,
                    download_dir,
                } => {
                    self.daemon = daemon.then_some(label);
                    self.daemon_dir = download_dir;
                    self.folder_check = None;
                    if !daemon {
                        // The action belongs to the daemon.
                        self.when_done = None;
                        self.when_done_dialog = None;
                        self.restore_saved();
                    }
                    continue;
                }
                WorkerToGuiMessage::Bandwidth { status } => {
                    self.bandwidth = Some(status);
                    continue;
                }
                WorkerToGuiMessage::WhenDone { status } => {
                    if status.pending.is_none() {
                        self.when_done_alerted = false;
                    }
                    self.when_done = Some(status);
                    continue;
                }
                WorkerToGuiMessage::Notice { text } => {
                    self.status_text = text;
                    continue;
                }
                WorkerToGuiMessage::Attached { id, info } => {
                    match self.downloads.iter_mut().find(|d| d.id == id) {
                        // A daemon that answers again: its current state.
                        Some(card) => *card = DownloadItem::attached(id, &info),
                        // Newest first, like downloads started here.
                        None => self.downloads.insert(0, DownloadItem::attached(id, &info)),
                    }
                    continue;
                }
                WorkerToGuiMessage::Removed { id } => {
                    self.downloads.retain(|d| d.id != id);
                    self.card_heights.remove(&id);
                    continue;
                }
                WorkerToGuiMessage::Forgotten { id } => {
                    self.restart_download(id);
                    continue;
                }
                other => other,
            };
            let id = msg.id();
            let Some(download) = self.downloads.iter_mut().find(|d| d.id == id) else {
                continue;
            };
            match msg {
                WorkerToGuiMessage::Progress {
                    fraction,
                    bytes,
                    total,
                    speed_bps,
                    eta_secs,
                    ..
                } => {
                    if fraction > download.progress {
                        download.progress = fraction;
                    }
                    if download.status != DownloadStatus::Verifying {
                        download.status = DownloadStatus::Downloading;
                    }
                    if let Some(t) = total {
                        download.total_size = format_bytes(t);
                        download.total_bytes = Some(t);
                    }
                    if let Some(pending) = download.accepted_login(bytes > 0 || fraction > 0.0)
                        && let Some(e) = store_login(&pending)
                    {
                        self.status_text = e;
                    }
                    if speed_bps > 0 {
                        download.speed = format!("{}/s", format_bytes(speed_bps));
                        download.speed_raw = speed_bps as f32;
                        download.speed_history.push(speed_bps as f32);
                        if download.speed_history.len() > 30 {
                            download.speed_history.remove(0);
                        }
                    }
                    if let Some(eta) = eta_secs {
                        download.eta = Self::format_time(eta as f32);
                    } else if let Some(start) = download.start_time {
                        let elapsed = start.elapsed().as_secs_f32();
                        if elapsed > 0.5 && fraction > 0.0 && fraction < 1.0 {
                            download.eta =
                                Self::format_time((1.0 - fraction) / (fraction / elapsed));
                        }
                    }
                    self.status_text = format!("Downloading: {:.1}%", fraction * 100.0);
                }
                WorkerToGuiMessage::StatusUpdate { text, .. } => {
                    if text.contains("Verifying")
                        || text.contains("SHA256")
                        || text.contains("Calculating")
                    {
                        download.status = DownloadStatus::Verifying;
                    }
                    if let Some(hash) = text.strip_prefix("SHA256: ") {
                        download.sha256 = Some(hash.trim().to_string());
                    }
                    if let Some(speed_str) = Self::extract_speed(&text) {
                        download.speed = speed_str.clone();
                        if let Some(bps) = Self::speed_str_to_bps(&speed_str) {
                            download.speed_raw = bps;
                            download.speed_history.push(bps);
                            if download.speed_history.len() > 30 {
                                download.speed_history.remove(0);
                            }
                        }
                    }
                    if let Some(size_str) = Self::extract_size(&text) {
                        download.total_size = size_str;
                    }
                    self.status_text = text;
                }
                WorkerToGuiMessage::RuleCommand {
                    rule,
                    program,
                    ok,
                    message,
                    output,
                    ..
                } => {
                    download.rule_command = Some(RuleCommandResult {
                        rule,
                        program,
                        ok,
                        message,
                        output,
                    });
                }
                WorkerToGuiMessage::TorrentStats { stats, .. } => {
                    let mut info = format!(
                        "{} peers · up {}/s · ratio {:.2}",
                        stats.peers,
                        format_bytes(stats.upload_bps),
                        stats.ratio
                    );
                    if stats.seeding {
                        info.push_str(" · seeding");
                    }
                    download.torrent_info = info;
                    if torrents::stall_notice(&stats).is_some() {
                        // Of the last data that came, minutes ago perhaps.
                        download.speed.clear();
                    }
                    download.torrent_stats = Some(stats);
                }
                WorkerToGuiMessage::Saved {
                    path,
                    bytes,
                    kept_existing,
                    ..
                } => {
                    let recording = download.is_video && kept_existing.is_none();
                    download.run_saved = Some((path, bytes, recording));
                }
                WorkerToGuiMessage::Completed { path, .. } => {
                    download.status = DownloadStatus::Completed;
                    download.progress = 1.0;
                    download.needs_login = false;
                    if let Some(pending) = download.accepted_login(true)
                        && let Some(e) = store_login(&pending)
                    {
                        self.status_text = e;
                    }
                    if !path.is_empty() {
                        download.output_path = path;
                    }
                    self.status_text = "Download completed!".into();
                    self.history.invalidate();
                }
                WorkerToGuiMessage::Error { message, .. } => {
                    download.status = DownloadStatus::Failed;
                    download.error = Some(message.clone());
                    self.status_text = if download.needs_login {
                        format!("Log in to download {}", download.filename)
                    } else {
                        format!("Error: {}", without_details(&message))
                    };
                    self.history.invalidate();
                }
                WorkerToGuiMessage::LoginRequired { .. } => {
                    download.login_refused();
                    if self.login_dialog.is_none() {
                        self.login_dialog = Some(login::LoginDialog::open(
                            id,
                            &download.url,
                            kget::credentials::Keychain::system().ok(),
                        ));
                    }
                }
                WorkerToGuiMessage::Cancelled { .. } => {
                    download.status = DownloadStatus::Cancelled;
                    download.show_saved();
                    self.status_text = "Download cancelled".into();
                    self.history.invalidate();
                }
                WorkerToGuiMessage::Paused { .. } => {
                    download.status = DownloadStatus::Paused;
                    download.show_saved();
                    self.saved.urgent |= download.recording.is_some();
                    download.forget_stall();
                    download.speed.clear();
                    download.eta.clear();
                    self.status_text = "Download paused".into();
                }
                WorkerToGuiMessage::Queued { scheduled_at, .. } => {
                    download.status = DownloadStatus::Pending;
                    download.forget_saved();
                    download.scheduled_at = scheduled_at;
                }
                WorkerToGuiMessage::Started { .. } => {
                    download.status = DownloadStatus::Downloading;
                    download.forget_saved();
                    download.forget_stall();
                    download.scheduled_at = None;
                    download.start_time = Some(Instant::now());
                }
                // Handled above, or added to the contract after this app.
                _ => {}
            }
        }
    }

    fn extract_speed(s: &str) -> Option<String> {
        let patterns = ["MB/s", "KB/s", "B/s", "MiB/s", "KiB/s"];
        for pattern in patterns {
            if let Some(idx) = s.find(pattern) {
                let start = s[..idx]
                    .trim_end_matches(|c: char| c.is_numeric() || c == '.' || c == ' ')
                    .len();
                let speed = s[start..idx + pattern.len()].trim().to_string();
                if !speed.is_empty() {
                    return Some(speed);
                }
            }
        }
        None
    }

    /// Convert a human-readable speed string (e.g. "1.5 MB/s") to bytes/s.
    fn speed_str_to_bps(s: &str) -> Option<f32> {
        let s = s.trim();
        let (num_str, unit) = {
            let idx = s.find(|c: char| c.is_alphabetic())?;
            (&s[..idx], s[idx..].trim())
        };
        let num: f32 = num_str.trim().parse().ok()?;
        let multiplier = match unit {
            "MB/s" | "MiB/s" => 1_048_576.0_f32,
            "KB/s" | "KiB/s" => 1_024.0,
            "B/s" => 1.0,
            _ => return None,
        };
        Some(num * multiplier)
    }

    fn extract_size(s: &str) -> Option<String> {
        if let Some(idx) = s.find("Length:") {
            let rest = &s[idx + 7..];
            let size: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '.' || *c == ' ')
                .collect();
            if !size.trim().is_empty() {
                return Some(size.trim().to_string());
            }
        }
        None
    }

    fn format_time(seconds: f32) -> String {
        let secs = seconds as u64;
        if secs < 60 {
            format!("{secs}s")
        } else if secs < 3600 {
            format!("{}m {}s", secs / 60, secs % 60)
        } else {
            format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
        }
    }

    // ========================================================================
    // Clipboard Monitor
    // ========================================================================

    fn clipboard_text() -> Option<String> {
        let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
        Some(text.trim().to_string())
    }

    /// Opt-in: only reads the clipboard while `clipboard_monitor` is on.
    fn check_clipboard(&mut self) {
        if !self.clipboard_monitor {
            return;
        }
        // Rate-limit to once per 1.5 seconds.
        if self.last_clipboard_check.elapsed().as_millis() < 1500 {
            return;
        }
        self.last_clipboard_check = Instant::now();

        if let Some(text) = Self::clipboard_text() {
            if text == self.last_clipboard_text {
                return;
            }
            self.last_clipboard_text = text.clone();

            // Check if it looks like a downloadable URL.
            if is_downloadable_url(&text) {
                // Don't show banner if URL is already in the list.
                // The daemon shows its links without their secrets.
                let shown = kget::queue::redact_url(&text);
                let already_queued =
                    (self.downloads.iter()).any(|d| d.url == text || d.url == shown);
                if !already_queued {
                    self.clipboard_banner = Some(text);
                }
            }
        }
    }

    /// Turns the clipboard monitor on or off and saves the choice.
    fn set_clipboard_monitor(&mut self, on: bool) {
        self.clipboard_monitor = on;
        self.clipboard_banner = None;
        // What is on the clipboard now is not a new copy.
        self.last_clipboard_text = if on {
            Self::clipboard_text().unwrap_or_default()
        } else {
            String::new()
        };
        // Only this key changes: the rest of config.json is kept as written.
        let saved = kget::config::Config::set_value(&["gui", "clipboard_monitor"], on.into());
        if let Err(e) = saved {
            self.status_text = format!("Could not save the setting: {e}");
        }
    }

    /// Puts a dropped or pasted link in the URL field, without starting it.
    fn take_link(&mut self, link: String) {
        self.url = link;
        self.validation_error = None;
        self.sidebar_tab = SidebarTab::Downloads;
        self.status_text = "Link added: check the folder and press Download".into();
    }

    /// The text of the clipboard goes in the URL field.
    fn paste_link(&mut self) {
        if let Some(text) = Self::clipboard_text() {
            self.url = text;
            self.clipboard_banner = None;
        }
    }

    // ========================================================================
    // Input Validation
    // ========================================================================

    fn validate_input(&self) -> Result<(), String> {
        check_input(&self.url, &self.output_path)
    }

    // ========================================================================
    // Actions
    // ========================================================================

    fn select_output_directory(&mut self) {
        if let Some(path) = FileDialog::new()
            .set_directory(std::path::Path::new(&self.output_path))
            .pick_folder()
        {
            self.output_path = path.to_string_lossy().to_string();
            // The next start opens in the same folder.
            let saved = kget::config::Config::set_value(
                &["gui", "download_dir"],
                self.output_path.clone().into(),
            );
            match saved {
                Ok(()) => self.settings.invalidate(),
                Err(e) => self.status_text = format!("Folder not remembered: {e}"),
            }
        }
    }

    fn open_download_folder(&self, path: &str) {
        let folder_path = std::path::Path::new(path)
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(&self.output_path));
        use kget::system_open::{Action, open};
        let _ = open(Action::Open, folder_path.as_os_str());
    }

    fn open_download_file(&self, path: &str) {
        use kget::system_open::{Action, open};
        let _ = open(Action::Open, path.as_ref());
    }

    /// "KGet 1.9.1 is available" in the status bar, with its release page,
    /// Update, and a button that hides it until the next start.
    fn render_update_notice(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let Some(info) = &self.update else {
            return;
        };
        let link = release_link(info);
        // Right to left: the dismiss button first.
        let dismiss = ui
            .small_button(egui::RichText::new("×").color(c.text_muted))
            .on_hover_text("Hide until KGet starts again (Settings turns the check off)")
            .clicked();
        self.updater.button(ui, &info.latest);
        let open = ui
            .link(
                egui::RichText::new(format!("KGet {} is available", info.latest))
                    .size(11.0)
                    .color(c.accent),
            )
            .on_hover_text(format!("You have {}. Opens {link}", info.current))
            .clicked();
        if open {
            use kget::system_open::{Action, open};
            if let Err(e) = open(Action::Open, link.as_ref()) {
                self.status_text = format!("Could not open the release page: {e}");
            }
        }
        if dismiss {
            self.update = None;
        }
    }

    fn copy_to_clipboard(text: &str) {
        if let Ok(mut cb) = arboard::Clipboard::new() {
            let _ = cb.set_text(text.to_string());
        }
    }

    /// Tags and torrent files for the download in the URL field.
    fn start_options(&self) -> Result<kget::app::StartOptions, String> {
        let mut options = kget::app::StartOptions::default();
        options.tags = parse_tags(&self.tags)?;
        if let Some(chosen) = &self.chosen_files
            && chosen.source == self.url.trim()
        {
            options.torrent.select.indices = chosen.indices.clone();
        }
        Ok(options)
    }

    /// `config.json` changed: downloads started from now on use it.
    fn config_changed(&mut self) {
        match kget::Config::load() {
            Ok(config) => {
                self.download_tx
                    .send(DownloadCommand::ConfigChanged {
                        config: Box::new(config),
                    })
                    .ok();
            }
            Err(e) => self.status_text = format!("Cannot read config.json: {e}"),
        }
    }

    /// Open the "Choose files" window for the torrent in the URL field.
    fn choose_torrent_files(&mut self) {
        let source = self.url.trim().to_string();
        let config = kget::Config::load().unwrap_or_default().torrent;
        self.file_picker = Some(torrents::FilePicker::open(
            &source,
            config,
            self.chosen_files.as_ref(),
        ));
    }

    /// The one ZIP on the web that the URL field stands for, if it does.
    fn zip_link(&self) -> Option<String> {
        let link = match self.pattern.found() {
            pattern::Found::Plain => self.url.trim(),
            pattern::Found::One(link) => link,
            pattern::Found::Many(_) | pattern::Found::Invalid(_) => return None,
        };
        zip::is_zip_link(link).then(|| link.to_string())
    }

    /// Start the files a pattern stands for, the first one first.
    fn start_many(
        &mut self,
        links: Vec<String>,
        scheduled_at: Option<u64>,
        options: kget::app::StartOptions,
    ) -> Result<(), String> {
        self.validate_input()?;
        if !self.expected_sha256.trim().is_empty() {
            return Err("A checksum is for one file: clear SHA256 to download several".into());
        }
        if let Some(dir) = self.daemon_dir.clone()
            && self.folder_outside_daemon_dir(dir.clone())
        {
            return Err(kget::source::folder_refused(&dir, ""));
        }
        let outputs = pattern::outputs(&links, &self.output_path);
        let count = links.len();
        let mut cards = Vec::with_capacity(count);
        for (url, output_path) in links.into_iter().zip(outputs) {
            let id = self.next_download_id;
            self.next_download_id += 1;
            let mut card = DownloadItem::new(
                id,
                url.clone(),
                output_path.clone(),
                self.is_advanced,
                self.verify_iso,
                None,
            );
            card.options = options.clone();
            card.local = self.daemon.is_none();
            card.scheduled_at = scheduled_at;
            cards.push(card);
            self.download_tx
                .send(DownloadCommand::Start {
                    id,
                    url,
                    output_path,
                    is_advanced: self.is_advanced,
                    verify_iso: self.verify_iso,
                    expected_sha256: None,
                    scheduled_at,
                    options: options.clone(),
                })
                .ok();
        }
        self.downloads.splice(0..0, cards);
        self.status_text = match scheduled_at {
            Some(at) => format!(
                "{count} downloads scheduled for {}",
                local_clock(at, unix_now())
            ),
            None => format!("{count} downloads added"),
        };
        self.clear_form();
        Ok(())
    }

    /// The form after its download started.
    fn clear_form(&mut self) {
        self.url.clear();
        self.expected_sha256.clear();
        self.start_at.clear();
        self.tags.clear();
        self.chosen_files = None;
        // Switch to Downloads tab when a download starts.
        self.sidebar_tab = SidebarTab::Downloads;
    }

    fn start_download(&mut self) {
        // The form takes a link with spaces around it; the card, the history
        // and the rules get it without them.
        let url = self.url.trim();
        if url.len() != self.url.len() {
            self.url = url.to_string();
        }
        self.pattern.sync(&self.url);
        // The field keeps what was typed until the download starts: without its
        // escapes, a link could be a pattern on the next click.
        let mut link = self.url.clone();
        let several = match self.pattern.found() {
            pattern::Found::Plain => None,
            pattern::Found::One(one) => {
                link = one.clone();
                None
            }
            pattern::Found::Many(links) => Some(links.clone()),
            // The form shows what is wrong.
            pattern::Found::Invalid(_) => return,
        };
        let scheduled_at = match self.start_at.trim() {
            "" => None,
            spec => match kget::runner::parse_start_time(spec) {
                Ok(at) => Some(at),
                Err(e) => {
                    self.validation_error = Some(format!("Start time: {e}"));
                    return;
                }
            },
        };
        let options = match self.start_options() {
            Ok(options) => options,
            Err(e) => {
                self.validation_error = Some(e);
                return;
            }
        };
        if let Some(links) = several {
            self.validation_error = self.start_many(links, scheduled_at, options).err();
            return;
        }
        match self.validate_input() {
            Ok(()) => {
                self.validation_error = None;
                // Torrents, Metalink, videos and AI models save into the folder itself.
                let is_magnet = matches!(
                    kget::protocol::detect(&link),
                    kget::Protocol::Torrent
                        | kget::Protocol::Metalink
                        | kget::Protocol::HuggingFace
                        | kget::Protocol::Ollama
                );
                let expected_sha256 = self.expected_sha256.trim().to_string();
                let expected_sha256 = if expected_sha256.is_empty() {
                    None
                } else {
                    Some(expected_sha256)
                };
                let final_output_path = if is_magnet {
                    self.output_path.clone()
                } else {
                    kget::utils::resolve_output_path(
                        Some(self.output_path.clone()),
                        &link,
                        "downloaded_file",
                    )
                };
                let download = DownloadItem::new(
                    self.next_download_id,
                    link.clone(),
                    final_output_path.clone(),
                    self.is_advanced,
                    self.verify_iso || expected_sha256.is_some(),
                    expected_sha256.clone(),
                );
                let id = download.id;
                self.downloads.insert(0, download);
                self.downloads[0].options = options.clone();
                self.downloads[0].local = self.daemon.is_none();
                if let Some(at) = scheduled_at {
                    self.downloads[0].scheduled_at = Some(at);
                    self.status_text = format!("Scheduled for {}", local_clock(at, unix_now()));
                } else {
                    self.downloads[0].status = DownloadStatus::Downloading;
                    self.downloads[0].start_time = Some(Instant::now());
                    self.status_text = "Starting download…".into();
                }
                self.next_download_id += 1;
                self.download_tx
                    .send(DownloadCommand::Start {
                        id,
                        url: link,
                        output_path: final_output_path,
                        is_advanced: self.is_advanced,
                        verify_iso: self.verify_iso || expected_sha256.is_some(),
                        expected_sha256,
                        scheduled_at,
                        options,
                    })
                    .ok();
                self.link_notices.link_given();
                self.clear_form();
            }
            Err(e) => {
                self.validation_error = Some(e);
            }
        }
    }

    fn cancel_download(&mut self, id: u64) {
        if let Some(download) = self.downloads.iter_mut().find(|d| d.id == id) {
            if download.status.is_active() {
                self.download_tx.send(DownloadCommand::Cancel { id }).ok();
            }
            download.status = DownloadStatus::Cancelled;
        }
    }

    /// Takes the download off the list and out of the queue (the daemon's
    /// too). A queued or running one is cancelled first.
    fn remove_download(&mut self, id: u64) {
        self.downloads.retain(|d| d.id != id);
        self.card_heights.remove(&id);
        self.download_tx.send(DownloadCommand::Remove { id }).ok();
    }

    fn clear_completed(&mut self) {
        let done: Vec<u64> = self
            .downloads
            .iter()
            .filter(|d| !d.status.is_unfinished())
            .map(|d| d.id)
            .collect();
        for id in done {
            self.remove_download(id);
        }
    }

    /// Whether the chosen folder is outside the daemon's one (cached).
    fn folder_outside_daemon_dir(&mut self, dir: PathBuf) -> bool {
        match &self.folder_check {
            Some((folder, outside)) if *folder == self.output_path => *outside,
            _ => {
                let outside =
                    kget::source::is_outside(std::path::Path::new(&self.output_path), &dir);
                self.folder_check = Some((self.output_path.clone(), outside));
                outside
            }
        }
    }

    /// Turns metered mode on or off in the queue (the daemon saves it).
    fn set_metered(&mut self, on: bool) {
        self.download_tx
            .send(DownloadCommand::SetMetered { on })
            .ok();
    }

    /// What the daemon does when its queue finishes (the daemon saves it).
    fn set_when_done(&mut self, setting: kget::when_done::WhenDone) {
        self.download_tx
            .send(DownloadCommand::SetWhenDone { setting })
            .ok();
    }

    /// Stops a shutdown or sleep counting down.
    fn cancel_when_done(&mut self) {
        self.download_tx.send(DownloadCommand::CancelWhenDone).ok();
    }

    /// Resume (Paused) or Retry (Failed, Cancelled): the queue continues
    /// the same job, with its start time and partial data. If the queue no
    /// longer has it, the worker says so and [`Self::restart_download`]
    /// starts a new one.
    fn resume_download(&mut self, id: u64) {
        if let Some(download) = self.downloads.iter_mut().find(|d| d.id == id) {
            // The daemon has the whole link of its own.
            if download.local && kget::privacy::link_secret_removed(&download.url) {
                self.link_notices.ask_for_link(&download.filename);
                return;
            }
            download.status = DownloadStatus::Pending;
            download.forget_saved();
            download.error = None;
            download.speed.clear();
            download.eta.clear();
            self.download_tx.send(DownloadCommand::Resume { id }).ok();
        }
    }

    /// Start a download again as a new job (the queue forgot the old one).
    /// It continues a partial file left in place.
    fn restart_download(&mut self, id: u64) {
        let Some(mut download) = self.downloads.iter().find(|d| d.id == id).cloned() else {
            return;
        };
        download.forget_saved();
        // A job of the daemon has the link it showed: the whole one is gone.
        if kget::privacy::link_secret_removed(&download.url) {
            self.link_notices.ask_for_link(&download.filename);
            return;
        }
        // A job from the daemon may have had no output of its own.
        let output_path = if download.output_path.is_empty() {
            kget::utils::resolve_output_path(
                Some(self.output_path.clone()),
                &download.url,
                "downloaded_file",
            )
        } else {
            download.output_path.clone()
        };
        let now = unix_now();
        let scheduled_at = download.scheduled_at.filter(|at| *at > now);
        let mut new_download = DownloadItem::new(
            self.next_download_id,
            download.url.clone(),
            output_path.clone(),
            download.is_advanced,
            download.verify_integrity,
            download.expected_sha256.clone(),
        );
        new_download.scheduled_at = scheduled_at;
        new_download.options = download.options.clone();
        new_download.save_login = download.save_login.clone();
        new_download.local = self.daemon.is_none();
        new_download.keeps_link = download.keeps_link;
        if scheduled_at.is_none() {
            new_download.status = DownloadStatus::Downloading;
            new_download.start_time = Some(Instant::now());
        }
        let new_id = new_download.id;
        self.downloads.retain(|d| d.id != id);
        self.downloads.insert(0, new_download);
        self.next_download_id += 1;
        self.download_tx
            .send(DownloadCommand::Start {
                id: new_id,
                url: download.url,
                output_path,
                is_advanced: download.is_advanced,
                verify_iso: download.verify_integrity,
                expected_sha256: download.expected_sha256,
                scheduled_at,
                options: download.options,
            })
            .ok();
    }

    /// List the unfinished downloads kept from the last session (once,
    /// when the app learns downloads run here).
    fn restore_saved(&mut self) {
        match self.saved.take_kept() {
            Ok(kept) if !kept.is_empty() => {
                let n = kept.len();
                let in_doubt =
                    kget::privacy::hide_link_secrets() && !kget::privacy::may_clean_links();
                for k in kept {
                    let mut item = DownloadItem::restored(self.next_download_id, k);
                    item.keeps_link = in_doubt;
                    self.next_download_id += 1;
                    self.downloads.push(item);
                }
                self.status_text = if n == 1 {
                    "1 unfinished download from the last session; Resume continues it.".into()
                } else {
                    format!(
                        "{n} unfinished downloads from the last session; Resume continues them."
                    )
                };
            }
            Ok(_) => {}
            Err(e) => {
                self.status_text = format!("Could not read the unfinished downloads ({e})");
            }
        }
    }

    /// Keep the list of unfinished local downloads up to date on disk;
    /// `always` also writes a change of progress alone (when the window
    /// closes).
    fn persist_saved(&mut self, always: bool) {
        if !always && self.saved.waits() {
            return;
        }
        let now = self
            .downloads
            .iter()
            .filter_map(DownloadItem::saved)
            .collect();
        if let Some(e) = self.saved.update(now, always) {
            self.status_text = format!("Could not keep the unfinished downloads ({e})");
        }
    }

    /// Open the "Log In" window for a download.
    fn open_login(&mut self, id: u64) {
        if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
            self.login_dialog = Some(login::LoginDialog::open(
                id,
                &d.url,
                kget::credentials::Keychain::system().ok(),
            ));
        }
    }

    /// Start the download again with the login typed in the window. The
    /// refused job leaves the queue; a new one continues its partial file.
    fn log_in(
        &mut self,
        id: u64,
        login: kget::app::Login,
        save: Option<(kget::credentials::Target, String)>,
    ) {
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else {
            return;
        };
        d.options.login = Some(login);
        d.save_login = save.map(|(target, secret)| login::PendingSave::new(target, secret));
        d.needs_login = false;
        self.download_tx.send(DownloadCommand::Remove { id }).ok();
        self.restart_download(id);
    }

    fn filtered_downloads(&self) -> Vec<DownloadItem> {
        self.downloads
            .iter()
            .filter(|d| match self.filter {
                DownloadFilter::All => true,
                DownloadFilter::Active => d.status.is_unfinished(),
                DownloadFilter::Completed => d.status == DownloadStatus::Completed,
                DownloadFilter::Failed => {
                    matches!(d.status, DownloadStatus::Failed | DownloadStatus::Cancelled)
                }
            })
            .cloned()
            .collect()
    }

    fn count_for_filter(&self, filter: DownloadFilter) -> usize {
        self.downloads
            .iter()
            .filter(|d| match filter {
                DownloadFilter::All => true,
                DownloadFilter::Active => d.status.is_unfinished(),
                DownloadFilter::Completed => d.status == DownloadStatus::Completed,
                DownloadFilter::Failed => {
                    matches!(d.status, DownloadStatus::Failed | DownloadStatus::Cancelled)
                }
            })
            .count()
    }

    fn truncate_path(path: &str, max_len: usize) -> String {
        if path.len() <= max_len {
            return path.to_string();
        }
        let parts: Vec<&str> = path.split(std::path::MAIN_SEPARATOR).collect();
        if parts.len() > 2 {
            format!(
                "…{}{}",
                std::path::MAIN_SEPARATOR,
                parts.last().unwrap_or(&"")
            )
        } else {
            let from = path.len().saturating_sub(max_len - 1);
            let start = (from..path.len()).find(|i| path.is_char_boundary(*i));
            format!("…{}", &path[start.unwrap_or(path.len())..])
        }
    }

    // ========================================================================
    // Theme & Visuals
    // ========================================================================

    fn apply_visuals(&self, ctx: &egui::Context, c: &Colors) {
        let mut visuals = if c.is_dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        visuals.panel_fill = c.bg;
        visuals.window_fill = c.card;
        visuals.extreme_bg_color = c.input_bg;
        visuals.widgets.noninteractive.bg_fill = c.input_bg;
        visuals.widgets.inactive.bg_fill = c.input_bg;
        visuals.widgets.hovered.bg_fill = if c.is_dark {
            egui::Color32::from_rgb(60, 60, 64)
        } else {
            egui::Color32::from_rgb(212, 212, 218)
        };
        visuals.widgets.active.bg_fill = c.accent;
        visuals.selection.bg_fill =
            egui::Color32::from_rgba_unmultiplied(c.accent.r(), c.accent.g(), c.accent.b(), 50);
        visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(0.5_f32, c.border);
        visuals.widgets.inactive.bg_stroke = egui::Stroke::new(0.5_f32, c.border);
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, c.text_secondary);
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, c.text_secondary);
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, c.text_primary);
        visuals.window_stroke = egui::Stroke::new(0.5_f32, c.border);
        ctx.set_visuals(visuals);
    }

    // ========================================================================
    // Sidebar
    // ========================================================================

    fn render_sidebar_item(
        ui: &mut egui::Ui,
        height: f32,
        label: &str,
        count: usize,
        is_selected: bool,
        c: &Colors,
    ) -> bool {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::click(),
        );

        if ui.is_rect_visible(rect) {
            let bg = if is_selected {
                c.accent_subtle()
            } else if response.hovered() {
                if c.is_dark {
                    egui::Color32::from_white_alpha(10)
                } else {
                    egui::Color32::from_black_alpha(8)
                }
            } else {
                egui::Color32::TRANSPARENT
            };

            let painter = ui.painter_at(rect);
            painter.rect_filled(rect.shrink(2.0), 7.0, bg);

            if is_selected {
                let accent_bar = egui::Rect::from_min_size(
                    rect.min + egui::vec2(4.0, 5.0),
                    egui::vec2(2.5, rect.height() - 10.0),
                );
                painter.rect_filled(accent_bar, 1.5, c.accent);
            }

            let text_color = if is_selected {
                c.accent
            } else {
                c.text_secondary
            };
            painter.text(
                egui::pos2(rect.min.x + 18.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.0),
                text_color,
            );

            if count > 0 {
                let badge_str = if count > 99 {
                    "99+".to_string()
                } else {
                    count.to_string()
                };
                let badge_w = (badge_str.len() as f32 * 7.5 + 10.0).max(20.0);
                let badge_rect = egui::Rect::from_center_size(
                    egui::pos2(rect.max.x - badge_w / 2.0 - 10.0, rect.center().y),
                    egui::vec2(badge_w, 15.0),
                );
                let badge_bg = if is_selected { c.accent } else { c.border };
                let badge_fg = if is_selected {
                    egui::Color32::WHITE
                } else {
                    c.text_muted
                };
                painter.rect_filled(badge_rect, badge_rect.height() / 2.0, badge_bg);
                painter.text(
                    badge_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    &badge_str,
                    egui::FontId::proportional(9.0),
                    badge_fg,
                );
            }
        }

        response.clicked()
    }

    /// The bottom part takes what it needs; the rest goes to the sections,
    /// closer together in a short window, and scrolling if that is not enough.
    fn render_sidebar(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let full = ui.available_rect_before_wrap();
        let mut bottom = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(full)
                .layout(egui::Layout::bottom_up(egui::Align::LEFT)),
        );
        self.render_sidebar_bottom(&mut bottom, c);
        let end = bottom.min_rect().min.y.max(full.min.y);
        let sections = full.with_max_y(end);
        ui.scope_builder(egui::UiBuilder::new().max_rect(sections), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("sidebar_sections")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.render_sidebar_sections(ui, c, sections.height() < SIDEBAR_SECTIONS)
                });
        });
    }

    fn render_sidebar_sections(&mut self, ui: &mut egui::Ui, c: &Colors, short: bool) {
        let (row, gap) = if short { (25.0, 0.5) } else { (30.0, 1.0) };
        ui.add_space(16.0 * gap);

        // App branding
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            if let Some(texture) = &self.logo_texture {
                ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(22.0, 22.0)));
                ui.add_space(6.0);
            }
            ui.label(
                egui::RichText::new("KGet")
                    .size(15.0)
                    .strong()
                    .color(c.text_primary),
            );
        });

        ui.add_space(20.0 * gap);

        // ---- LIBRARY section ----
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(
                egui::RichText::new("LIBRARY")
                    .size(10.0)
                    .color(c.text_muted)
                    .strong(),
            );
        });
        ui.add_space(4.0);

        let filters = [
            DownloadFilter::All,
            DownloadFilter::Active,
            DownloadFilter::Completed,
            DownloadFilter::Failed,
        ];
        for filter in filters {
            let count = self.count_for_filter(filter);
            let is_selected = self.sidebar_tab == SidebarTab::Downloads && self.filter == filter;
            if Self::render_sidebar_item(ui, row, filter.label(), count, is_selected, c) {
                self.filter = filter;
                self.sidebar_tab = SidebarTab::Downloads;
            }
        }

        let history_count = self.history.all();
        let history_selected = self.sidebar_tab == SidebarTab::History;
        if Self::render_sidebar_item(ui, row, "History", history_count, history_selected, c) {
            self.sidebar_tab = SidebarTab::History;
            // Pick up downloads other KGet processes recorded meanwhile.
            self.history.invalidate();
        }

        ui.add_space(12.0 * gap);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(
                egui::RichText::new("ORGANIZE")
                    .size(10.0)
                    .color(c.text_muted)
                    .strong(),
            );
        });
        ui.add_space(4.0);
        let rules_count = self.rules.count();
        let rules_selected = self.sidebar_tab == SidebarTab::Rules;
        if Self::render_sidebar_item(ui, row, "Rules & Tags", rules_count, rules_selected, c) {
            self.sidebar_tab = SidebarTab::Rules;
            // `kget --rules` may have changed them meanwhile.
            self.rules.invalidate();
        }
        let settings_selected = self.sidebar_tab == SidebarTab::Settings;
        if Self::render_sidebar_item(ui, row, "Settings", 0, settings_selected, c) {
            if !settings_selected {
                // `kget --save-config` may have changed them meanwhile.
                self.settings.invalidate();
            }
            self.sidebar_tab = SidebarTab::Settings;
        }
    }

    /// Theme, clipboard, queue and version, from the bottom up.
    fn render_sidebar_bottom(&mut self, ui: &mut egui::Ui, c: &Colors) {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let version = env!("CARGO_PKG_VERSION");
            ui.label(
                egui::RichText::new(format!("v{version}"))
                    .size(10.0)
                    .color(c.text_muted),
            );
        });
        ui.add_space(4.0);
        self.render_queue_status(ui, c);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let mut on = self.clipboard_monitor;
            let toggle = ui
                .checkbox(
                    &mut on,
                    egui::RichText::new("Suggest copied links")
                        .size(11.0)
                        .color(c.text_muted),
                )
                .on_hover_text(
                    "Watch the clipboard while KGet is open and offer to download links you copy",
                );
            if toggle.changed() {
                self.set_clipboard_monitor(on);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let theme = if self.dark_mode {
                "Light Theme"
            } else {
                "Dark Theme"
            };
            if ui
                .small_button(egui::RichText::new(theme).color(c.text_muted))
                .clicked()
            {
                self.dark_mode = !self.dark_mode;
            }
        });
        ui.add_space(6.0);
    }

    /// Where downloads run, the bandwidth in force and the metered switch.
    /// Drawn bottom-up, so the last line added is the top one.
    fn render_queue_status(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let muted = |text: String| egui::RichText::new(text).size(11.0).color(c.text_muted);
        if let Some(status) = self.bandwidth.clone() {
            let mut on = status.metered.on;
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                let toggle = ui
                    .checkbox(&mut on, muted("Metered network".into()))
                    .on_hover_text(
                        "Slow down or pause downloads on a metered connection, as set \
                         in the config (bandwidth.metered)",
                    );
                if toggle.changed() {
                    self.set_metered(on);
                }
            });
            let (line, next) = bandwidth_summary(&status, unix_now());
            if let Some(next) = next {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.label(muted(next));
                });
            }
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(muted(line));
            });
        }
        if let Some(status) = self.when_done.clone() {
            let line = when_done::summary(&status);
            let failure = when_done::last_failure(&status);
            let line_width = text_width(ui, &line, 11.0);
            let button_width = text_width(ui, "Change", 11.0)
                + 2.0 * ui.spacing().button_padding.x
                + ui.spacing().item_spacing.x;
            let room = ui.available_width() - 14.0 - 8.0;
            let mut change = |ui: &mut egui::Ui| {
                if ui
                    .small_button(egui::RichText::new("Change").size(11.0))
                    .on_hover_text("Shut down, sleep or run a command when the queue finishes")
                    .clicked()
                {
                    self.when_done_dialog = Some(when_done::WhenDoneDialog::open(&status));
                }
            };
            // It takes back a shutdown: under the text when not beside it.
            let beside = line_width + button_width <= room;
            if !beside {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    change(ui);
                });
            }
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.set_max_width(room);
                    let label = ui.add(egui::Label::new(muted(line)).wrap());
                    if let Some(failure) = failure {
                        label.on_hover_text(failure);
                    }
                });
                if beside {
                    change(ui);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            match &self.daemon {
                Some(label) => {
                    ui.label(muted("Downloads run in the daemon".into()))
                        .on_hover_text(format!(
                            "They continue when this window and the app are closed: the KGet \
                             daemon has them ({label})"
                        ));
                }
                None => {
                    ui.label(muted("Downloads run in this app".into()))
                        .on_hover_text(
                            "Start `kget daemon` to keep downloads going after the app closes",
                        );
                }
            }
        });
    }

    // ========================================================================
    // Clipboard Banner
    // ========================================================================

    fn render_clipboard_banner(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let banner_url = match self.clipboard_banner.clone() {
            Some(u) => u,
            None => return,
        };

        let truncated = ellipsize(&kget::queue::redact_url(&banner_url), 60);

        egui::Frame::new()
            .fill(c.card)
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .stroke(egui::Stroke::new(0.5_f32, c.accent))
            .shadow(egui::epaint::Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: egui::Color32::from_rgba_unmultiplied(
                    c.accent.r(),
                    c.accent.g(),
                    c.accent.b(),
                    30,
                ),
            })
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Link copied to the clipboard")
                            .size(12.0)
                            .strong()
                            .color(c.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button(egui::RichText::new("×").color(c.text_muted))
                            .on_hover_text("Dismiss")
                            .clicked()
                        {
                            self.clipboard_banner = None;
                        }
                        ui.add_space(4.0);
                        let dl_btn = egui::Button::new(
                            egui::RichText::new("Download")
                                .color(egui::Color32::WHITE)
                                .size(12.0),
                        )
                        .fill(c.accent)
                        .min_size(egui::vec2(80.0, 22.0));
                        if ui.add(dl_btn).clicked() {
                            self.clipboard_banner = None;
                            self.take_link(banner_url.clone());
                            self.pattern.sync(&banner_url);
                            // The files of a pattern are seen before they start.
                            if matches!(
                                self.pattern.found(),
                                pattern::Found::Plain | pattern::Found::One(_)
                            ) {
                                self.start_download();
                            }
                        }
                    });
                });
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(&truncated)
                        .size(11.0)
                        .color(c.text_muted),
                );
            });

        ui.add_space(8.0);
    }

    // ========================================================================
    // URL Input Bar
    // ========================================================================

    fn render_url_bar(&mut self, ui: &mut egui::Ui, c: &Colors) {
        let available_width = ui.available_width();
        self.pattern.sync(&self.url);

        egui::Frame::new()
            .fill(c.card)
            .corner_radius(12.0)
            .inner_margin(egui::Margin::same(14))
            .stroke(egui::Stroke::new(0.5_f32, c.border))
            .shadow(egui::epaint::Shadow {
                offset: [0, 1],
                blur: 4,
                spread: 0,
                color: egui::Color32::from_black_alpha(if c.is_dark { 40 } else { 8 }),
            })
            .show(ui, |ui| {
                ui.set_width(available_width - 28.0);

                // URL input row
                ui.horizontal(|ui| {
                    // What the two buttons and the field's own margins take.
                    let gap = ui.spacing().item_spacing.x;
                    let paste = text_width(ui, "Paste", 13.0) + 2.0 * ui.spacing().button_padding.x;
                    let download =
                        text_width(ui, "Download", 13.0) + 2.0 * ui.spacing().button_padding.x;
                    let buttons = paste + download.max(90.0) + 2.0 * gap + 8.0;
                    let url_width = (ui.available_width() - buttons).max(80.0);
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.url)
                            .hint_text("Paste or drop a URL…")
                            .desired_width(url_width)
                            .font(egui::TextStyle::Body),
                    );
                    if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.start_download();
                    }

                    if ui
                        .button("Paste")
                        .on_hover_text("Paste from clipboard")
                        .clicked()
                    {
                        self.paste_link();
                    }

                    let dl_btn = egui::Button::new(
                        egui::RichText::new("Download")
                            .color(egui::Color32::WHITE)
                            .size(13.0),
                    )
                    .fill(c.accent)
                    .min_size(egui::vec2(90.0, 26.0));

                    let usable = !self.url.is_empty()
                        && !matches!(self.pattern.found(), pattern::Found::Invalid(_));
                    if ui.add_enabled(usable, dl_btn).clicked() {
                        self.start_download();
                    }
                });

                self.pattern.show(ui, c);

                ui.add_space(10.0);

                // Options row: groups that do not fit go to the next line.
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        egui::RichText::new("Save to")
                            .size(12.0)
                            .color(c.text_muted),
                    );
                    let display = Self::truncate_path(&self.output_path, 36);
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(&display)
                                    .size(12.0)
                                    .color(c.text_secondary),
                            )
                            .frame(false),
                        )
                        .on_hover_text(&self.output_path)
                        .clicked()
                    {
                        self.select_output_directory();
                    }

                    let check = ui.spacing().icon_width + ui.spacing().item_spacing.x;
                    let turbo = check + text_width(ui, "Turbo", 12.0);
                    let verify = check + text_width(ui, "Verify", 12.0);
                    next_group(ui, turbo + verify + 6.0 + 2.0 * ui.spacing().item_spacing.x);

                    let turbo_color = if self.is_advanced {
                        c.warning
                    } else {
                        c.text_muted
                    };
                    ui.checkbox(&mut self.is_advanced, "");
                    ui.label(egui::RichText::new("Turbo").size(12.0).color(turbo_color))
                        .on_hover_text("Multi-connection parallel download");

                    ui.add_space(6.0);

                    let verify_color = if self.verify_iso {
                        c.purple
                    } else {
                        c.text_muted
                    };
                    ui.checkbox(&mut self.verify_iso, "");
                    ui.label(egui::RichText::new("Verify").size(12.0).color(verify_color))
                        .on_hover_text("Calculate SHA256 checksum");

                    let field = 110.0 + 8.0 + ui.spacing().item_spacing.x;
                    let width = text_width(ui, "Start", 12.0) + field;
                    next_group(ui, width);
                    ui.label(egui::RichText::new("Start").size(12.0).color(c.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.start_at)
                            .hint_text("now")
                            .desired_width(110.0),
                    )
                    .on_hover_text(
                        "Leave empty to start now. 03:00 starts at the next 03:00; \
                         2026-12-20 03:00 on that day.",
                    );

                    let width = text_width(ui, "Tags", 12.0) + field;
                    next_group(ui, width);
                    ui.label(egui::RichText::new("Tags").size(12.0).color(c.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tags)
                            .hint_text("work, linux")
                            .desired_width(110.0),
                    )
                    .on_hover_text(
                        "Recorded in the history with the download, like --tag; \
                         a matching smart rule adds its own.",
                    );
                });

                // Torrent files row
                if kget::torrent::is_supported_torrent_source(self.url.trim()) {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button("Choose Files…")
                            .on_hover_text("Pick the files to download, like --select")
                            .clicked()
                        {
                            self.choose_torrent_files();
                        }
                        let summary = match &self.chosen_files {
                            Some(ch) if ch.source == self.url.trim() => ch.summary(),
                            _ => "All files".to_string(),
                        };
                        ui.label(egui::RichText::new(summary).size(12.0).color(c.text_muted));
                    });
                }

                // ZIP row
                if let Some(link) = self.zip_link() {
                    ui.add_space(8.0);
                    if ui
                        .button("Show Files…")
                        .on_hover_text("See what is inside the ZIP without downloading it")
                        .clicked()
                    {
                        let config = kget::Config::load().unwrap_or_default();
                        self.zip_files = Some(zip::ZipFiles::open(&link, config));
                    }
                }

                // SHA256 row: of one file, so not offered for several
                let one = !matches!(self.pattern.found(), pattern::Found::Many(_));
                if (self.verify_iso && one) || !self.expected_sha256.is_empty() {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("SHA256").size(11.0).color(c.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.expected_sha256)
                                .hint_text("Expected checksum (optional)")
                                .desired_width(ui.available_width())
                                .font(egui::TextStyle::Monospace),
                        );
                    });
                }
            });

        if let Some(dir) = self.daemon_dir.clone()
            && self.folder_outside_daemon_dir(dir.clone())
        {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(kget::source::folder_refused(&dir, ""))
                    .size(12.0)
                    .color(c.warning),
            );
        }

        if let Some(ref error) = self.validation_error {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("⚠ {error}"))
                    .size(12.0)
                    .color(c.error),
            );
        }
    }

    // ========================================================================
    // Download Cards
    // ========================================================================

    fn render_progress_bar(
        ui: &mut egui::Ui,
        progress: f32,
        color: egui::Color32,
        animation_phase: f32,
    ) {
        let height = 3.0;
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let painter = ui.painter_at(rect);

        // Track
        let track_color =
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30);
        painter.rect_filled(rect, height / 2.0, track_color);

        // Fill
        let fill_w = (rect.width() * progress.clamp(0.0, 1.0)).max(0.0);
        if fill_w > 0.0 {
            let fill_rect = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, height));
            painter.rect_filled(fill_rect, height / 2.0, color);

            // Shimmer
            if progress > 0.05 && progress < 0.95 {
                let shim_x = rect.min.x + animation_phase * fill_w;
                let shim_w = (fill_w * 0.25).min(36.0);
                if shim_x + shim_w < rect.min.x + fill_w {
                    let shim_rect = egui::Rect::from_min_size(
                        egui::pos2(shim_x, rect.min.y),
                        egui::vec2(shim_w, height),
                    );
                    painter.rect_filled(
                        shim_rect,
                        height / 2.0,
                        egui::Color32::from_white_alpha(70),
                    );
                }
            }
        }
    }

    /// Render a 44×16pt mini sparkline from a slice of bytes/s readings.
    fn render_sparkline(ui: &mut egui::Ui, history: &[f32], color: egui::Color32) {
        if history.len() < 2 {
            return;
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(44.0, 16.0), egui::Sense::hover());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let painter = ui.painter_at(rect);
        let max_val = history.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        if max_val <= 0.0 {
            return;
        }

        // Background
        painter.rect_filled(
            rect,
            3.0,
            egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 15),
        );

        // Line path
        let n = history.len();
        let step = rect.width() / (n as f32 - 1.0);
        let points: Vec<egui::Pos2> = history
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let x = rect.min.x + i as f32 * step;
                let y = rect.max.y - (v / max_val) * rect.height();
                egui::pos2(x, y.max(rect.min.y + 1.0))
            })
            .collect();

        for w in points.windows(2) {
            painter.line_segment([w[0], w[1]], egui::Stroke::new(1.5_f32, color));
        }

        // Gradient fill under the line (translucent)
        let fill_color = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 25);
        let mut fill_pts = points.clone();
        fill_pts.push(egui::pos2(rect.max.x, rect.max.y));
        fill_pts.push(egui::pos2(rect.min.x, rect.max.y));
        painter.add(egui::Shape::convex_polygon(
            fill_pts,
            fill_color,
            egui::Stroke::NONE,
        ));
    }

    fn render_type_badge(ui: &mut egui::Ui, label: &str, color: egui::Color32) {
        egui::Frame::new()
            .fill(egui::Color32::from_rgba_unmultiplied(
                color.r(),
                color.g(),
                color.b(),
                28,
            ))
            .corner_radius(4.0)
            .inner_margin(egui::Margin::symmetric(5, 2))
            .show(ui, |ui| {
                ui.label(egui::RichText::new(label).size(9.0).color(color).strong());
            });
    }

    /// Status dot, file name (cut to the space there is) and type badges.
    fn render_card_name(
        ui: &mut egui::Ui,
        download: &DownloadItem,
        status_color: egui::Color32,
        c: &Colors,
    ) {
        let dot_size = 8.0;
        let (dot_rect, _) =
            ui.allocate_exact_size(egui::vec2(dot_size + 6.0, dot_size), egui::Sense::hover());
        ui.painter_at(dot_rect)
            .circle_filled(dot_rect.center(), dot_size / 2.0, status_color);

        let mut badges = Vec::new();
        if download.is_torrent {
            badges.push(("TORRENT", c.success));
        } else if download.is_iso {
            badges.push(("ISO", c.purple));
        }
        if download.is_advanced && !download.is_torrent {
            badges.push(("TURBO", c.warning));
        }
        let around = 2.0 + 10.0 + 2.0 * ui.spacing().item_spacing.x;
        let taken: f32 = badges
            .iter()
            .map(|(label, _)| text_width(ui, label, 9.0) + around)
            .sum();
        let mut name_width = ui.available_width() - taken;
        if name_width < 60.0 {
            // The name matters more.
            name_width += taken;
            badges.clear();
        }
        ui.scope(|ui| {
            ui.set_max_width(name_width.max(0.0));
            let name = egui::RichText::new(&download.filename)
                .size(14.0)
                .strong()
                .color(c.text_primary);
            // The pointer over a cut name shows all of it. With no room at
            // all, the link in the next line has it.
            if name_width > 20.0 {
                ui.add(egui::Label::new(name).truncate());
            }
        });
        for (label, color) in badges {
            ui.add_space(2.0);
            Self::render_type_badge(ui, label, color);
        }
    }

    /// The card, or only its space while it is scrolled out of sight.
    fn card_in_list(
        &mut self,
        ui: &mut egui::Ui,
        download: &DownloadItem,
        c: &Colors,
    ) -> Option<(u64, &'static str)> {
        let known = self.card_heights.get(&download.id).copied();
        // One not drawn yet is taken to be as tall as another.
        let height = known.or_else(|| self.card_heights.values().next().copied());
        let top = ui.cursor().min.y;
        let seen = ui.clip_rect().y_range();
        ui.push_id(download.id, |ui| match height {
            Some(h) if top > seen.max || top + h < seen.min => {
                ui.allocate_space(egui::vec2(ui.available_width(), h));
                None
            }
            _ => {
                let action = self.render_download_card(ui, download, c);
                self.card_heights
                    .insert(download.id, ui.min_rect().height());
                action
            }
        })
        .inner
    }

    fn render_download_card(
        &mut self,
        ui: &mut egui::Ui,
        download: &DownloadItem,
        c: &Colors,
    ) -> Option<(u64, &'static str)> {
        let mut action: Option<(u64, &'static str)> = None;
        let item_width = ui.available_width();
        let status_color = c.status_color(&download.status);
        // Then the buttons for the link and the file go beside the link, to
        // leave room for the name.
        let narrow = item_width < 700.0;
        let has_file = download.status == DownloadStatus::Completed || download.opens_recording();
        // From the right.
        let file_buttons = |ui: &mut egui::Ui| {
            let mut clicked = None;
            if has_file && ui.small_button("Show in Folder").clicked() {
                clicked = Some((download.id, "open"));
            }
            if has_file && ui.small_button("Open").clicked() {
                clicked = Some((download.id, "open_file"));
            }
            if copy_url_button(ui, &download.url) {
                clicked = Some((download.id, "copy_url"));
            }
            clicked
        };

        egui::Frame::new()
            .fill(c.card)
            .corner_radius(10.0)
            .inner_margin(egui::Margin::same(14))
            .stroke(egui::Stroke::new(0.5_f32, c.border))
            .shadow(egui::epaint::Shadow {
                offset: [0, 1],
                blur: 6,
                spread: 0,
                color: egui::Color32::from_black_alpha(if c.is_dark { 35 } else { 10 }),
            })
            .show(ui, |ui| {
                // Without the margins and the border: a card wider than the
                // list would make the next one wider still.
                ui.set_width(item_width - 29.0);

                // Header row: status dot + filename + badges + actions
                ui.horizontal(|ui| {
                    // Right side: status label + action buttons. They come first,
                    // and the name takes what is left.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let now = unix_now();
                        let label = match download.waits_until(now) {
                            Some(at) => format!("Starts {}", local_clock(at, now)),
                            None => download.status.label().to_string(),
                        };
                        ui.label(egui::RichText::new(label).size(11.0).color(status_color));
                        ui.add_space(8.0);

                        match download.status {
                            DownloadStatus::Downloading | DownloadStatus::Verifying => {
                                if ui.small_button("Cancel").clicked() {
                                    action = Some((download.id, "cancel"));
                                }
                            }
                            DownloadStatus::Failed | DownloadStatus::Cancelled => {
                                if ui.small_button("Remove").clicked() {
                                    action = Some((download.id, "remove"));
                                }
                                if download.needs_login {
                                    if ui.small_button("Log In").clicked() {
                                        action = Some((download.id, "login"));
                                    }
                                } else if ui.small_button("Retry").clicked() {
                                    action = Some((download.id, "retry"));
                                }
                            }
                            DownloadStatus::Paused => {
                                if ui.small_button("Remove").clicked() {
                                    action = Some((download.id, "remove"));
                                }
                                // Starts the job again; it continues the partial file.
                                if ui.small_button("Resume").clicked() {
                                    action = Some((download.id, "retry"));
                                }
                            }
                            DownloadStatus::Completed | DownloadStatus::Pending => {
                                if ui.small_button("Remove").clicked() {
                                    action = Some((download.id, "remove"));
                                }
                            }
                        }

                        if !narrow {
                            action = file_buttons(ui).or(action);
                        }
                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            Self::render_card_name(ui, download, status_color, c);
                        });
                    });
                });

                // URL row
                ui.add_space(2.0);
                let url_display = ellipsize(&kget::queue::redact_url(&download.url), 80);
                let url = egui::RichText::new(&url_display)
                    .size(11.0)
                    .color(c.text_muted);
                if narrow {
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            action = file_buttons(ui).or(action);
                            let left = egui::Layout::left_to_right(egui::Align::Center);
                            ui.with_layout(left, |ui| {
                                ui.add(egui::Label::new(url).truncate());
                            });
                        });
                    });
                } else {
                    ui.label(url);
                }

                let stalled = download
                    .torrent_stats
                    .as_ref()
                    .filter(|_| download.status == DownloadStatus::Downloading)
                    .and_then(torrents::stall_notice);

                // Active: progress bar + stats + sparkline
                if matches!(
                    download.status,
                    DownloadStatus::Downloading | DownloadStatus::Verifying
                ) {
                    ui.add_space(10.0);
                    Self::render_progress_bar(
                        ui,
                        download.progress,
                        status_color,
                        self.animation_phase,
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        let stats = download.torrent_stats.as_ref();
                        if !stats.is_some_and(torrents::waits_for_files) {
                            ui.label(
                                egui::RichText::new(format!("{:.1}%", download.progress * 100.0))
                                    .size(11.0)
                                    .strong()
                                    .color(status_color),
                            );
                        }

                        // Sparkline (only when speed history available)
                        if download.speed_history.len() >= 2 {
                            ui.add_space(8.0);
                            Self::render_sparkline(ui, &download.speed_history, c.accent);
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if download.status == DownloadStatus::Verifying {
                                ui.label(
                                    egui::RichText::new("Calculating SHA256…")
                                        .size(11.0)
                                        .color(c.purple),
                                );
                            } else {
                                if download.is_advanced && !download.is_torrent {
                                    ui.label(
                                        egui::RichText::new(match download.connections {
                                            1 => "1 connection".to_string(),
                                            n => format!("{n} connections"),
                                        })
                                        .size(11.0)
                                        .color(c.warning),
                                    );
                                    ui.add_space(10.0);
                                }
                                if download.is_torrent && !download.torrent_info.is_empty() {
                                    ui.label(
                                        egui::RichText::new(&download.torrent_info)
                                            .size(11.0)
                                            .color(c.success),
                                    );
                                    let label = if download.show_swarm {
                                        "Hide Swarm"
                                    } else {
                                        "Swarm"
                                    };
                                    if ui.small_button(label).clicked() {
                                        action = Some((download.id, "swarm"));
                                    }
                                    ui.add_space(10.0);
                                }
                                if !download.eta.is_empty() && stalled.is_none() {
                                    ui.label(
                                        egui::RichText::new(format!("ETA {}", download.eta))
                                            .size(11.0)
                                            .color(c.text_muted),
                                    );
                                    ui.add_space(10.0);
                                }
                                if !download.speed.is_empty() {
                                    ui.label(
                                        egui::RichText::new(&download.speed)
                                            .size(11.0)
                                            .color(c.accent),
                                    );
                                }
                            }
                        });
                    });
                }

                // A torrent that receives nothing says why
                if let Some(notice) = stalled {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(notice).size(11.0).color(c.warning));
                }

                // Completed: size + SHA256; stopped with a file: its size
                let stopped_with_file =
                    download.before_saved.is_some() && !download.status.is_active();
                if download.status == DownloadStatus::Completed || stopped_with_file {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if !download.total_size.is_empty() {
                            ui.label(
                                egui::RichText::new(&download.total_size)
                                    .size(11.0)
                                    .color(c.text_muted),
                            );
                        }
                        if let Some(ref sha) = download.sha256 {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Copy SHA256").clicked() {
                                        action = Some((download.id, "copy_sha"));
                                    }
                                    let short = sha.get(..16).unwrap_or(sha);
                                    ui.label(
                                        egui::RichText::new(format!("SHA256: {short}…"))
                                            .size(10.0)
                                            .color(c.success),
                                    );
                                },
                            );
                        }
                    });
                }

                // Swarm statistics
                if download.show_swarm
                    && let Some(stats) = &download.torrent_stats
                {
                    ui.add_space(6.0);
                    egui::Grid::new(("swarm", download.id))
                        .num_columns(2)
                        .spacing([12.0, 2.0])
                        .show(ui, |ui| {
                            for (key, value) in torrents::swarm_rows(stats) {
                                ui.label(egui::RichText::new(key).size(11.0).color(c.text_muted));
                                ui.label(egui::RichText::new(value).size(11.0));
                                ui.end_row();
                            }
                        });
                }

                // The rule's command, after the file was saved
                if let Some(result) = &download.rule_command {
                    ui.add_space(4.0);
                    rule_command_row(ui, result, c);
                }

                // Error
                if let Some(ref error) = download.error {
                    ui.add_space(4.0);
                    error_row(ui, error, c.error);
                }
            });

        action
    }

    // ========================================================================
    // History Tab
    // ========================================================================

    fn render_history_tab(&mut self, ui: &mut egui::Ui, c: &Colors) {
        match self.history.show(ui, c) {
            Some(history::HistoryAction::Redownload(url)) => {
                self.url = url;
                self.sidebar_tab = SidebarTab::Downloads;
                self.start_download();
            }
            Some(history::HistoryAction::NeedsLink(name)) => {
                self.url.clear();
                self.sidebar_tab = SidebarTab::Downloads;
                self.link_notices.ask_for_link(&name);
            }
            Some(history::HistoryAction::Open(path)) => {
                self.open_download_file(&path.to_string_lossy());
            }
            Some(history::HistoryAction::ShowInFolder(path)) => {
                self.open_download_folder(&path.to_string_lossy());
            }
            Some(history::HistoryAction::CopyUrl(url)) => Self::copy_to_clipboard(&url),
            None => {}
        }
    }

    // ========================================================================
    // Empty State
    // ========================================================================

    fn render_empty_state(&self, ui: &mut egui::Ui, c: &Colors) {
        ui.vertical_centered(|ui| {
            ui.add_space(70.0);

            if let Some(texture) = &self.logo_texture {
                ui.add(
                    egui::Image::new(texture)
                        .fit_to_exact_size(egui::vec2(64.0, 64.0))
                        .tint(egui::Color32::from_white_alpha(if c.is_dark {
                            55
                        } else {
                            100
                        })),
                );
            }

            ui.add_space(20.0);
            ui.label(
                egui::RichText::new("No Downloads")
                    .size(20.0)
                    .strong()
                    .color(c.text_secondary),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new("Paste a URL above or drag & drop one here")
                    .size(13.0)
                    .color(c.text_muted),
            );
            ui.add_space(28.0);

            // Protocol chips
            let protocols = [
                ("HTTP", "Web"),
                ("FTP", "Files"),
                ("WebDAV", "NAS"),
                ("Torrent", "Magnets"),
                ("yt-dlp", "Video"),
            ];
            // As many in a row as fit, each row in the middle.
            let (chip_w, gap) = (76.0, 8.0);
            let full = ui.available_width();
            let columns = (((full + gap) / (chip_w + gap)) as usize).max(1);
            for row in protocols.chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    let row_w = row.len() as f32 * (chip_w + gap) - gap;
                    // The space itself is followed by a gap.
                    ui.add_space(((full - row_w) / 2.0).max(0.0));
                    for (proto, label) in row {
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgba_unmultiplied(
                                c.text_muted.r(),
                                c.text_muted.g(),
                                c.text_muted.b(),
                                18,
                            ))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                // Its own width: the centered column inside
                                // takes all there is.
                                ui.set_width(chip_w - 20.0);
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new(*proto)
                                            .size(11.0)
                                            .color(c.text_muted)
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(*label).size(9.0).color(c.text_muted),
                                    );
                                });
                            });
                    }
                });
                ui.add_space(6.0);
            }
        });
    }

    // ========================================================================
    // Drag-and-Drop overlay
    // ========================================================================

    fn render_drag_overlay(ui: &mut egui::Ui, c: &Colors) {
        let rect = ui.max_rect();
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            12.0,
            egui::Color32::from_rgba_unmultiplied(c.accent.r(), c.accent.g(), c.accent.b(), 35),
        );
        painter.rect_stroke(
            rect.shrink(4.0),
            12.0,
            egui::Stroke::new(2.0_f32, c.accent),
            egui::StrokeKind::Middle,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Drop a .torrent, .meta4 or link file",
            egui::FontId::proportional(18.0),
            c.accent,
        );
    }

    // ========================================================================
    // Status Bar
    // ========================================================================

    fn render_status_bar(&self, ui: &mut egui::Ui, c: &Colors) {
        let count = |wanted: fn(&DownloadStatus) -> bool| {
            self.downloads.iter().filter(|d| wanted(&d.status)).count()
        };
        let queued = count(|s| *s == DownloadStatus::Pending);
        let active = count(DownloadStatus::is_active) - queued;
        let completed = count(|s| *s == DownloadStatus::Completed);

        for (n, what, color) in [
            (active, "downloading", c.accent),
            (queued, "queued", c.text_muted),
        ] {
            if n > 0 {
                ui.label(
                    egui::RichText::new(format!("{n} {what}"))
                        .size(11.0)
                        .color(color),
                );
                ui.label(egui::RichText::new("·").size(11.0).color(c.text_muted));
            }
        }
        ui.label(
            egui::RichText::new(format!("{completed} completed"))
                .size(11.0)
                .color(if completed > 0 {
                    c.success
                } else {
                    c.text_muted
                }),
        );
    }
}

// ============================================================================
// Small formatting helper
// ============================================================================

/// `text` cut to at most `max` bytes, with "…" when cut. The cut falls on a
/// character boundary: error texts, links and file names may hold any
/// character, and slicing inside one panics.
fn ellipsize(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let end = text
        .char_indices()
        .map(|(i, _)| i)
        .take_while(|i| *i <= max)
        .last()
        .unwrap_or(0);
    format!("{}…", &text[..end])
}

/// The width of one line of `text`.
fn text_width(ui: &egui::Ui, text: &str, size: f32) -> f32 {
    let font = egui::FontId::proportional(size);
    let color = egui::Color32::PLACEHOLDER;
    ui.painter()
        .layout_no_wrap(text.to_string(), font, color)
        .size()
        .x
}

/// In a wrapped row: a separator before a group of widgets `width` wide, or a
/// new line when the group does not fit in this one.
fn next_group(ui: &mut egui::Ui, width: f32) {
    let between = 2.0 * 6.0 + 6.0 + 2.0 * ui.spacing().item_spacing.x;
    if ui.available_size_before_wrap().x < between + width {
        ui.end_row();
    } else {
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
    }
}

/// The "Tags" field: comma-separated, as `--tag` takes them; blank entries
/// are skipped, so an empty field means no tags.
fn parse_tags(text: &str) -> Result<Vec<String>, String> {
    kget::rules::normalise_tags(text.split(',').filter(|t| !t.trim().is_empty()))
        .map_err(|e| format!("Tags: {e}"))
}

/// Save a password the server accepted; the message to show if that failed.
fn store_login(pending: &login::PendingSave) -> Option<String> {
    let result = kget::credentials::Keychain::system()
        .map_err(|e| e.to_string())
        .and_then(|k| pending.store(&k));
    result
        .err()
        .map(|e| format!("The password for {} was not saved: {e}", pending.target))
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1_024 {
        format!("{:.0} KB", bytes as f64 / 1_024.0)
    } else {
        format!("{bytes} B")
    }
}

// ============================================================================
// eframe::App
// ============================================================================

impl eframe::App for KGetGui {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_status_updates();
        if let Some(rx) = &self.update_rx {
            match rx.try_recv() {
                Ok(info) => {
                    self.update_rx = None;
                    if self.updater.offers(&info.latest) {
                        self.update = Some(info);
                        self.updater.found(ctx);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.update_rx = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        self.persist_saved(false);
        self.animation_phase = (self.animation_phase + 0.018) % 1.0;

        // Reads history.db only when a filter changed or a download ended.
        if self.history.refresh() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let c = Colors::for_mode(self.dark_mode);
        self.apply_visuals(ctx, &c);

        // Clipboard monitor (rate-limited inside)
        self.check_clipboard();

        // Back from the file manager, perhaps: a recording may be gone.
        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            self.downloads
                .iter_mut()
                .for_each(DownloadItem::check_recording);
        }
        self.was_focused = focused;

        // Drag-and-drop: detect hover state
        let hovered = ctx.input(|i| !i.raw.hovered_files.is_empty());
        self.drag_over = hovered;

        // Drag-and-drop: the first usable file fills the URL field. Winit only
        // delivers files (Windows, X11); links dragged from a browser and any
        // drop on Wayland never reach the app.
        let dropped = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .find_map(|f| dropped_input(f.path.as_deref(), f.bytes.as_deref()))
        });
        if let Some(link) = dropped {
            self.take_link(link);
        }

        // Ctrl+V (Cmd+V) with no text field focused takes a copied link.
        if !ctx.wants_keyboard_input() {
            let pasted = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Paste(text) => link_in_text(text),
                    _ => None,
                })
            });
            if let Some(link) = pasted {
                self.take_link(link);
            }
        }

        // "Choose files" window of a torrent
        if let Some(picker) = &mut self.file_picker {
            match picker.show(ctx, &c) {
                Some(torrents::PickerOutcome::Chosen(chosen)) => {
                    self.chosen_files = Some(chosen);
                    self.file_picker = None;
                }
                Some(torrents::PickerOutcome::Closed) => self.file_picker = None,
                None => {}
            }
        }

        // "Update KGet" window
        let stopping = match self.daemon {
            Some(_) => 0,
            None => self
                .downloads
                .iter()
                .filter(|d| d.status.is_active())
                .count(),
        };
        if self.updater.show(ctx, &c, stopping) == updater::Ask::Quit {
            self.quit_to_update = true;
        }
        if let Some(news) = self.updater.take_news() {
            self.status_text = news;
        }

        // "Files in the ZIP" window
        if self.zip_files.as_mut().is_some_and(|z| !z.show(ctx, &c)) {
            self.zip_files = None;
        }

        // "When the queue finishes" window
        if let Some(dialog) = &mut self.when_done_dialog
            && let Some(outcome) = dialog.show(ctx, &c)
        {
            self.when_done_dialog = None;
            if let when_done::WhenDoneOutcome::Save(setting) = outcome {
                self.set_when_done(setting);
            }
        }

        // A shutdown or sleep counting down: on top of every tab
        if let Some((what, secs)) = self
            .when_done
            .as_ref()
            .and_then(|status| when_done::countdown(status, unix_now()))
        {
            if !std::mem::replace(&mut self.when_done_alerted, true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Critical,
                ));
            }
            if when_done::show_countdown(ctx, &c, what, secs) {
                self.cancel_when_done();
            }
            ctx.request_repaint_after(Duration::from_millis(500));
        }

        // "Log In" window of a download whose server refused the login
        if let Some(dialog) = &mut self.login_dialog
            && let Some(outcome) = dialog.show(ctx, &c)
        {
            self.login_dialog = None;
            if let login::LoginOutcome::Submit { id, login, save } = outcome {
                self.log_in(id, login, save);
            }
        }

        // Bottom status bar
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(30.0)
            .frame(
                egui::Frame::new()
                    .fill(c.card)
                    .inner_margin(egui::Margin::symmetric(16, 7))
                    .stroke(egui::Stroke::new(0.5_f32, c.border)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    self.render_status_bar(ui, &c);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self
                            .downloads
                            .iter()
                            .any(|d| d.status == DownloadStatus::Completed)
                            && ui.small_button("Clear Completed").clicked()
                        {
                            self.clear_completed();
                        }
                        self.render_update_notice(ui, &c);
                        // In the space the others leave; whole when pointed at.
                        let status = egui::RichText::new(&self.status_text)
                            .size(11.0)
                            .color(c.text_muted);
                        ui.add(egui::Label::new(status).truncate());
                    });
                });
            });

        // Left sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(180.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(c.sidebar_bg)
                    .stroke(egui::Stroke::new(0.5_f32, c.border)),
            )
            .show(ctx, |ui| {
                self.render_sidebar(ui, &c);
            });

        // Main content
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(c.bg)
                    .inner_margin(egui::Margin::same(16)),
            )
            .show(ctx, |ui| {
                // Show URL bar + clipboard banner only on downloads tab
                if self.sidebar_tab == SidebarTab::Downloads {
                    self.render_url_bar(ui, &c);
                    ui.add_space(8.0);

                    match self.link_notices.show(ui, &c) {
                        Some(privacy::Asked::Paste) => self.paste_link(),
                        Some(privacy::Asked::Settings) => {
                            self.settings.invalidate();
                            self.sidebar_tab = SidebarTab::Settings;
                        }
                        None => {}
                    }

                    // Clipboard banner
                    let banner = self.clipboard_banner.clone();
                    if banner.is_some() {
                        self.render_clipboard_banner(ui, &c);
                    }

                    ui.add_space(4.0);

                    let filtered = self.filtered_downloads();

                    if self.downloads.is_empty() {
                        self.render_empty_state(ui, &c);
                    } else if filtered.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(60.0);
                            ui.label(
                                egui::RichText::new("No downloads in this category")
                                    .size(14.0)
                                    .color(c.text_muted),
                            );
                        });
                    } else {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut actions: Vec<(u64, &str)> = Vec::new();

                                for download in &filtered {
                                    if let Some(act) = self.card_in_list(ui, download, &c) {
                                        actions.push(act);
                                    }
                                    ui.add_space(8.0);
                                }

                                for (id, action) in actions {
                                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id)
                                    {
                                        d.check_recording();
                                    }
                                    match action {
                                        "cancel" => self.cancel_download(id),
                                        "swarm" => {
                                            if let Some(d) =
                                                self.downloads.iter_mut().find(|d| d.id == id)
                                            {
                                                d.show_swarm = !d.show_swarm;
                                            }
                                        }
                                        "remove" => self.remove_download(id),
                                        "open" => {
                                            if let Some(d) =
                                                self.downloads.iter().find(|d| d.id == id)
                                            {
                                                self.open_download_folder(&d.output_path.clone());
                                            }
                                        }
                                        "open_file" => {
                                            if let Some(d) =
                                                self.downloads.iter().find(|d| d.id == id)
                                                && d.recording != Some(false)
                                            {
                                                self.open_download_file(&d.output_path.clone());
                                            }
                                        }
                                        "copy_url" => {
                                            if let Some(d) =
                                                self.downloads.iter().find(|d| d.id == id)
                                            {
                                                Self::copy_to_clipboard(&d.url.clone());
                                            }
                                        }
                                        "copy_sha" => {
                                            if let Some(d) =
                                                self.downloads.iter().find(|d| d.id == id)
                                                && let Some(sha) = d.sha256.clone()
                                            {
                                                Self::copy_to_clipboard(&sha);
                                            }
                                        }
                                        "retry" => self.resume_download(id),
                                        "login" => self.open_login(id),
                                        _ => {}
                                    }
                                }
                            });
                    }

                    // Drag-and-drop overlay (drawn on top)
                    if self.drag_over {
                        Self::render_drag_overlay(ui, &c);
                    }
                } else if self.sidebar_tab == SidebarTab::Rules {
                    let daemon = self.daemon.is_some();
                    if self.rules.show(ui, &c, daemon) {
                        self.config_changed();
                    }
                } else if self.sidebar_tab == SidebarTab::Settings {
                    let daemon = self.daemon.is_some();
                    let applied = egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.settings.show(ui, &c, daemon))
                        .inner;
                    if let Some(applied) = applied {
                        self.output_path = applied.folder;
                        self.folder_check = None;
                        self.config_changed();
                        if applied.cleans_links {
                            self.history.invalidate();
                            self.link_notices.count_cleaned(ctx.clone());
                        }
                    }
                } else {
                    // History tab
                    self.render_history_tab(ui, &c);
                }
            });

        if self.downloads.iter().any(|d| d.status.is_active()) || self.drag_over {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // Slower repaint for clipboard polling even when idle
        ctx.request_repaint_after(std::time::Duration::from_millis(1500));
        self.fonts.update(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(id: u64) -> WorkerToGuiMessage {
        WorkerToGuiMessage::Progress {
            id,
            fraction: 0.5,
            bytes: 1,
            total: None,
            speed_bps: 0,
            eta_secs: None,
        }
    }

    fn status(id: u64, text: &str) -> WorkerToGuiMessage {
        WorkerToGuiMessage::StatusUpdate {
            id,
            text: text.into(),
        }
    }

    struct Hub {
        to_hub: mpsc::Sender<WorkerToGuiMessage>,
        window: mpsc::Receiver<WorkerToGuiMessage>,
        open: Arc<AtomicBool>,
        active: Arc<AtomicUsize>,
    }

    #[test]
    fn the_speed_is_found_after_any_character() {
        for before in ["", "a: ", "—", "é", "速度："] {
            let speed = KGetGui::extract_speed(&format!("{before}1.5 MB/s"));
            assert_eq!(speed.as_deref(), Some("1.5 MB/s"), "{before}");
        }
    }

    #[test]
    fn the_update_notice_opens_only_kget_release_pages() {
        let info = |url: &str| kget::update::UpdateInfo {
            current: "1.9.0".into(),
            latest: "1.9.1".into(),
            newer: true,
            url: url.into(),
        };
        let page = "https://github.com/davimf721/KGet/releases/tag/v1.9.1";
        assert_eq!(release_link(&info(page)), page);
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "https://evil.example/davimf721/KGet/",
            "https://github.com/davimf721/KGet/ x",
            "https://github.com/davimf721/KGet/../../outro/repo",
            "https://github.com/davimf721/KGet/%2e%2e/%2e%2e/outro/repo",
            "",
        ] {
            assert_eq!(release_link(&info(bad)), page, "{bad}");
        }
    }

    /// The window reads the settings and the history. It asks for the
    /// configuration of the test because one that forgot it would pass with
    /// the directory of another test that runs at the same time.
    fn window(
        _config: &TestConfig,
        ctx: &egui::Context,
        to_worker: mpsc::Sender<DownloadCommand>,
        from_worker: mpsc::Receiver<WorkerToGuiMessage>,
        folder: String,
    ) -> KGetGui {
        KGetGui::with_context(ctx, to_worker, from_worker, folder)
    }

    fn hub() -> Hub {
        let (to_hub, from_worker) = mpsc::channel();
        let (to_window, window) = mpsc::channel();
        let open = Arc::new(AtomicBool::new(true));
        let active = Arc::new(AtomicUsize::new(0));
        spawn_status_hub(from_worker, to_window, open.clone(), active.clone());
        Hub {
            to_hub,
            window,
            open,
            active,
        }
    }

    impl Hub {
        fn next(&self) -> WorkerToGuiMessage {
            self.window
                .recv_timeout(Duration::from_secs(5))
                .expect("the hub forwarded nothing")
        }

        fn nothing_more(&self) {
            assert!(
                self.window
                    .recv_timeout(Duration::from_millis(300))
                    .is_err()
            );
        }

        fn count(&self) -> usize {
            self.active.load(Ordering::Relaxed)
        }
    }

    fn text(message: &WorkerToGuiMessage) -> &str {
        match message {
            WorkerToGuiMessage::StatusUpdate { text, .. } => text,
            other => panic!("expected a status line, got {other}"),
        }
    }

    #[test]
    fn links_are_found_in_plain_text_and_shortcut_files() {
        let link = |t: &str| link_in_text(t);
        assert_eq!(
            link("  https://a.example/x.iso  "),
            Some("https://a.example/x.iso".into())
        );
        // Windows .url
        assert_eq!(
            link("[InternetShortcut]\r\nURL=https://a.example/b.zip\r\n"),
            Some("https://a.example/b.zip".into())
        );
        // Linux .desktop link
        assert_eq!(
            link("[Desktop Entry]\nType=Link\nURL=ftp://h/f.bin\n"),
            Some("ftp://h/f.bin".into())
        );
        assert_eq!(
            link("Url=https://a.example/c"),
            Some("https://a.example/c".into())
        );
        // macOS .webloc
        assert_eq!(
            link("<dict>\n\t<key>URL</key>\n\t<string>magnet:?xt=urn:btih:abc</string>\n</dict>"),
            Some("magnet:?xt=urn:btih:abc".into())
        );
        assert_eq!(link("file:///home/me/a.iso"), None);
        assert_eq!(link("just some words"), None);
    }

    #[test]
    fn dropped_files_fill_the_field_with_a_path_or_the_link_inside() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, body: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            path
        };
        // Torrent and Metalink files are opened by path, whatever they hold.
        for name in ["a.torrent", "B.META4", "c.metalink"] {
            let path = file(name, b"d8:announce\x00\xff");
            assert_eq!(
                dropped_input(Some(&path), None),
                Some(path.to_string_lossy().into_owned()),
                "{name}"
            );
        }
        let shortcut = file(
            "site.url",
            b"[InternetShortcut]\nURL=https://a.example/f.iso\n",
        );
        assert_eq!(
            dropped_input(Some(&shortcut), None),
            Some("https://a.example/f.iso".into())
        );
        // Binary, large or link-free files are ignored.
        assert_eq!(
            dropped_input(Some(&file("x.bin", &[0xff, 0xfe, 0x00])), None),
            None
        );
        let big = format!("https://a.example/f.iso\n{}", "x".repeat(70_000));
        assert_eq!(
            dropped_input(Some(&file("big.txt", big.as_bytes())), None),
            None
        );
        assert_eq!(
            dropped_input(Some(&file("notes.txt", b"hello")), None),
            None
        );
        assert_eq!(dropped_input(Some(dir.path()), None), None);
        // Some platforms hand over bytes instead of a path.
        assert_eq!(
            dropped_input(None, Some(b"https://a.example/web.iso")),
            Some("https://a.example/web.iso".into())
        );
    }

    #[test]
    fn a_started_download_counts_before_it_makes_progress() {
        let hub = hub();
        // What the worker sends for every Start, even when the job is queued.
        hub.to_hub
            .send(status(1, "Initializing: https://example.com/a.iso"))
            .unwrap();
        hub.next();
        assert_eq!(hub.count(), 1);
        hub.to_hub.send(progress(2)).unwrap();
        hub.next();
        assert_eq!(hub.count(), 2);
        hub.to_hub
            .send(WorkerToGuiMessage::Paused { id: 1 })
            .unwrap();
        hub.to_hub
            .send(WorkerToGuiMessage::Cancelled { id: 2 })
            .unwrap();
        hub.next();
        hub.next();
        assert_eq!(hub.count(), 0);
    }

    /// A real snapshot of a job waiting for its start time.
    fn scheduled_info(at: u64) -> kget::jobs::JobInfo {
        let manager = kget::JobManager::with_concurrency(kget::Config::default(), 1);
        manager.set_record_history(false);
        let job = kget::DownloadJob::new("http://127.0.0.1:9/later.iso");
        let id = manager.submit_scheduled(job, Some(at));
        let info = manager.get(id).unwrap();
        let _ = manager.cancel(id);
        info
    }

    #[test]
    fn a_scheduled_download_is_not_counted_as_active() {
        let hub = hub();
        let later = unix_now() + 3600;
        hub.to_hub
            .send(status(1, "Initializing: https://example.com/a.iso"))
            .unwrap();
        hub.to_hub
            .send(WorkerToGuiMessage::Queued {
                id: 1,
                scheduled_at: Some(later),
            })
            .unwrap();
        hub.next();
        hub.next();
        assert_eq!(hub.count(), 0);
        hub.to_hub
            .send(WorkerToGuiMessage::Started { id: 1 })
            .unwrap();
        hub.next();
        assert_eq!(hub.count(), 1);

        // A daemon job found when the app opens counts only while it runs.
        hub.to_hub
            .send(WorkerToGuiMessage::Attached {
                id: 2,
                info: Box::new(scheduled_info(later)),
            })
            .unwrap();
        hub.next();
        assert_eq!(hub.count(), 1);

        // Messages about the app pass through and count nothing.
        hub.to_hub
            .send(WorkerToGuiMessage::Notice { text: "x".into() })
            .unwrap();
        assert!(matches!(hub.next(), WorkerToGuiMessage::Notice { .. }));
        assert_eq!(hub.count(), 1);
    }

    #[test]
    fn a_daemon_job_becomes_a_card_with_its_state_and_start_time() {
        let later = unix_now() + 3600;
        let mut info = scheduled_info(later);
        let card = DownloadItem::attached(kget::app::ATTACHED_ID_BASE + 1, &info);
        assert_eq!(card.status, DownloadStatus::Pending);
        assert_eq!(card.waits_until(unix_now()), Some(later));
        assert_eq!(card.url, "http://127.0.0.1:9/later.iso");

        info.state = kget::jobs::DownloadState::Completed;
        info.path = Some("/data/later.iso".into());
        let done = DownloadItem::attached(7, &info);
        assert_eq!(done.status, DownloadStatus::Completed);
        assert_eq!(done.progress, 1.0);
        assert_eq!(done.filename, "later.iso");
        assert_eq!(done.waits_until(unix_now()), None);

        // A video job saves into a folder; starting it again from the card
        // must use that folder, not the one above it.
        info.path = None;
        info.protocol = kget::Protocol::Video;
        info.job.output = Some("/data/videos".into());
        let video = DownloadItem::attached(8, &info);
        let job = kget::app::gui_job(
            "https://www.youtube.com/watch?v=x",
            &video.output_path,
            false,
            false,
            None,
        );
        assert_eq!(job.output.as_deref(), Some("/data/videos"));
    }

    /// Neutral stand-in for a password in these tests.
    const GUI_FIXTURE: &str = "kge-100-gui-fixture";

    #[test]
    fn unfinished_local_downloads_are_kept_without_passwords_and_come_back() {
        let url = format!("ftp://alice:{GUI_FIXTURE}@files.example.com/a.iso");
        let mut item = DownloadItem::new(5, url, "/data/a.iso".into(), true, false, None);
        item.local = true;
        item.status = DownloadStatus::Downloading;
        item.progress = 0.427;
        item.total_bytes = Some(4096);
        item.options.tags = vec!["iso".into()];
        item.options.login = Some(kget::app::Login {
            user: "alice".into(),
            password: GUI_FIXTURE.into(),
        });

        let kept = item.saved().expect("an unfinished local download is kept");
        assert_eq!(kept.url, "ftp://alice@files.example.com/a.iso");
        assert_eq!(kept.state, saved::SavedState::Interrupted);
        assert_eq!(kept.percent, 42);
        let text = serde_json::to_string(&kept).unwrap();
        assert!(!text.contains(GUI_FIXTURE), "no password on disk: {text}");

        // It comes back paused, so Resume starts it again (and it continues
        // its .part); no login comes back.
        let back = DownloadItem::restored(9, kept);
        assert_eq!(back.id, 9);
        assert_eq!(back.status, DownloadStatus::Paused);
        assert_eq!(back.url, "ftp://alice@files.example.com/a.iso");
        assert_eq!(back.output_path, "/data/a.iso");
        assert!(back.is_advanced && back.local);
        assert_eq!(back.options.tags, vec!["iso".to_string()]);
        assert!(back.options.login.is_none());
        assert_eq!(back.total_size, format_bytes(4096));
        assert!((back.progress - 0.42).abs() < 1e-6);

        // Failed ones stay failed with their error, to Retry.
        item.status = DownloadStatus::Failed;
        item.error = Some("timed out".into());
        let failed = DownloadItem::restored(10, item.saved().unwrap());
        assert_eq!(failed.status, DownloadStatus::Failed);
        assert_eq!(failed.error.as_deref(), Some("timed out"));

        // Finished downloads and the daemon's jobs are not kept.
        item.status = DownloadStatus::Completed;
        assert!(item.saved().is_none());
        item.status = DownloadStatus::Paused;
        item.local = false;
        assert!(item.saved().is_none());
    }

    #[test]
    fn a_link_is_kept_without_its_secret_and_comes_back_asking_for_it() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(saved::FILE_NAME);
        let on_disk = || std::fs::read_to_string(&path).unwrap();
        let row = |url: &str, status| {
            let mut item = DownloadItem::new(1, url.into(), "/d/a.zip".into(), true, false, None);
            item.local = true;
            item.status = status;
            item
        };
        let token = format!("https://example.com/a.zip?token={GUI_FIXTURE}&v=2");

        // A list of 1.11.0 has the whole link. It works this once, and the
        // file is written again without the secret.
        let mut old = row(&token, DownloadStatus::Paused).saved().unwrap();
        old.url = token.clone();
        saved::save(&path, &[old]).unwrap();
        assert!(on_disk().contains(GUI_FIXTURE));
        let mut app = AppScreen::new(&config, [1280.0, 800.0], 1.0).gui;
        app.saved = SavedList::new(Some(path.clone()));
        app.restore_saved();
        assert_eq!(app.downloads[0].url, token);
        assert_eq!(app.downloads[0].status, DownloadStatus::Paused);
        app.persist_saved(false);
        assert!(!on_disk().contains(GUI_FIXTURE), "{}", on_disk());

        // The next time it asks for the link, and never starts without it.
        let mut app = AppScreen::new(&config, [1280.0, 800.0], 1.0).gui;
        app.saved = SavedList::new(Some(path.clone()));
        app.restore_saved();
        let id = app.downloads[0].id;
        assert_eq!(app.downloads[0].status, DownloadStatus::Failed);
        assert_eq!(
            app.downloads[0].error.as_deref(),
            Some(privacy::LINK_NEEDED)
        );
        app.resume_download(id);
        assert!(app.link_notices.asks_for_link());
        assert_eq!(app.downloads[0].status, DownloadStatus::Failed);

        // Common links go on, and a secret after the # is not part of one.
        for (url, kept) in [
            (
                "https://www.youtube.com/watch?v=abc",
                "https://www.youtube.com/watch?v=abc",
            ),
            (
                "https://example.com/a.zip?id=5&file=a.zip",
                "https://example.com/a.zip?id=5&file=a.zip",
            ),
            (
                "https://example.com/a.zip?v=2#token=abc",
                "https://example.com/a.zip?v=2#token=***",
            ),
            (
                "magnet:?xt=urn:btih:abc&dn=a",
                "magnet:?xt=urn:btih:abc&dn=a",
            ),
        ] {
            let saved = row(url, DownloadStatus::Downloading).saved().unwrap();
            assert_eq!(saved.url, kept);
            assert_eq!(
                DownloadItem::restored(2, saved).status,
                DownloadStatus::Paused,
                "{url}"
            );
        }

        // An error can hold the link too. A cancelled one stays cancelled.
        let mut failed = row(&token, DownloadStatus::Failed);
        failed.error = Some(format!("HTTP error 403 for {token}"));
        let text = serde_json::to_string(&failed.saved().unwrap()).unwrap();
        assert!(!text.contains(GUI_FIXTURE), "{text}");
        let cancelled = row(&token, DownloadStatus::Cancelled).saved().unwrap();
        let back = DownloadItem::restored(3, cancelled);
        assert_eq!((back.status, back.error), (DownloadStatus::Cancelled, None));

        // Turned off in the settings: the whole link, as in the history.
        kget::privacy::set_hide_link_secrets(false);
        let whole = row(&token, DownloadStatus::Paused).saved().unwrap();
        kget::privacy::set_hide_link_secrets(true);
        assert_eq!(whole.url, token);
    }

    /// Cleaning has no way back: not when the user may want the secrets kept.
    #[test]
    fn an_old_list_is_not_cleaned_while_the_setting_is_in_doubt() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(saved::FILE_NAME);
        let on_disk = || std::fs::read_to_string(&path).unwrap();
        let settings = kget::Config::path().unwrap();
        let opened = || {
            let mut app = AppScreen::new(&config, [1280.0, 800.0], 1.0).gui;
            app.saved = SavedList::new(Some(path.clone()));
            app
        };
        let token = format!("https://example.com/a.zip?token={GUI_FIXTURE}");
        let row = |url: &str| {
            let mut item = DownloadItem::new(9, url.into(), "/d/a.zip".into(), true, false, None);
            item.local = true;
            item.status = DownloadStatus::Paused;
            item
        };
        for wrong in ["{", r#"{"privacy": {"hide_link_secret": false}}"#] {
            let mut old = row(&token).saved().unwrap();
            old.url = token.clone();
            saved::save(&path, &[old]).unwrap();
            // Twice: what was kept whole is still whole the next time.
            for _ in 0..2 {
                let mut app = opened();
                std::fs::write(&settings, wrong).unwrap();
                app.restore_saved();
                assert_eq!(app.downloads[0].url, token, "{wrong}");
                assert_eq!(app.downloads[0].status, DownloadStatus::Paused);
                // A new one is saved without its secret all the same.
                app.downloads
                    .push(row("https://example.com/b.zip?token=new-one"));
                app.persist_saved(true);
                assert!(on_disk().contains(GUI_FIXTURE), "{wrong}: {}", on_disk());
                assert!(on_disk().contains("b.zip?token=***"), "{}", on_disk());
                assert!(!on_disk().contains("new-one"), "{}", on_disk());
                app.downloads.pop();
                // Resume: the queue does not know it, so a new card takes its
                // place. The same happens after a login.
                for logs_in in [false, true] {
                    let id = app.downloads[0].id;
                    if logs_in {
                        let login = kget::app::Login {
                            user: "me".into(),
                            password: "pw".into(),
                        };
                        app.log_in(id, login, None);
                    } else {
                        app.restart_download(id);
                    }
                    assert_ne!(app.downloads[0].id, id, "another card");
                    app.downloads[0].status = DownloadStatus::Paused;
                    app.persist_saved(true);
                    assert!(on_disk().contains(GUI_FIXTURE), "{wrong}: {}", on_disk());
                }
            }

            // Corrected: cleaned, as any old list.
            let mut app = opened();
            std::fs::write(&settings, "{}").unwrap();
            app.restore_saved();
            app.persist_saved(true);
            assert!(!on_disk().contains(GUI_FIXTURE), "{wrong}: {}", on_disk());
        }
    }

    #[test]
    fn the_name_of_a_download_never_holds_its_password() {
        let item = |url: &str| {
            let mut item = DownloadItem::new(1, url.into(), "/d".into(), false, false, None);
            item.local = true;
            item
        };
        for (path, name) in [
            ("", "files.example.com"),
            ("/", "files.example.com"),
            ("?a=/b", "files.example.com"),
            ("/a.iso?t=x/y", "a.iso"),
            ("/dir/", "dir"),
        ] {
            let url = format!("http://alice:{GUI_FIXTURE}@files.example.com{path}");
            let mut item = item(&url);
            assert_eq!(item.filename, name, "{path}");
            item.status = DownloadStatus::Failed;

            // As an older version wrote it: cleaned when it is read, and so
            // in the file the next time the list is written.
            let mut old = item.saved().unwrap();
            old.filename = format!("alice:{GUI_FIXTURE}@files.example.com");
            old.error = Some(format!("HTTP error 401 for {url}"));
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join(saved::FILE_NAME);
            saved::save(&file, &[old]).unwrap();
            let mut list = SavedList::new(Some(file.clone()));
            let kept = list.take_kept().unwrap().remove(0);
            let back = DownloadItem::restored(2, kept);
            assert_eq!(back.filename, name, "{path}");
            assert_eq!(list.update(vec![back.saved().unwrap()], false), None);
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains(GUI_FIXTURE), "{text}");
            assert!(text.contains("HTTP error 401"), "{text}");
        }
        // Other links keep their names.
        for (url, name) in [
            ("https://example.com/a.iso", "a.iso"),
            ("ollama://llama3:8b", "llama3:8b"),
            ("/data/list.meta4", "list.meta4"),
        ] {
            assert_eq!(item(url).filename, name);
        }
    }

    #[test]
    fn a_new_password_is_saved_only_after_the_server_takes_it() {
        let target = kget::credentials::Target::parse("ftp://alice@files.example.com").unwrap();
        let pending = || Some(login::PendingSave::new(target.clone(), GUI_FIXTURE.into()));
        let mut item = DownloadItem::new(
            1,
            "ftp://files.example.com/a".into(),
            "/d/a".into(),
            false,
            false,
            None,
        );

        // No data yet: kept for later.
        item.save_login = pending();
        assert!(item.accepted_login(false).is_none());
        assert!(item.save_login.is_some());
        // Refused: never saved.
        item.login_refused();
        assert!(item.needs_login);
        assert!(item.accepted_login(true).is_none());

        // Data flows: given once.
        item.save_login = pending();
        let saved = item.accepted_login(true).expect("saved once data flows");
        assert_eq!(saved.target, target);
        assert!(item.accepted_login(true).is_none());
        let keychain = kget::credentials::Keychain::mock();
        saved.store(&keychain).unwrap();
        assert_eq!(keychain.get(&target).unwrap().as_deref(), Some(GUI_FIXTURE));
        assert!(!format!("{saved:?}").contains(GUI_FIXTURE));
    }

    #[test]
    fn the_kept_list_is_read_once_and_written_only_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(saved::FILE_NAME);
        let mut item = DownloadItem::new(
            1,
            "https://example.com/a.iso".into(),
            "/d/a.iso".into(),
            false,
            false,
            None,
        );
        item.local = true;
        let kept = vec![item.saved().unwrap()];

        let mut list = SavedList::new(Some(path.clone()));
        // Nothing is written before the list was read.
        assert_eq!(list.update(kept.clone(), false), None);
        assert!(!path.exists());
        assert!(list.take_kept().unwrap().is_empty());
        assert_eq!(list.update(kept.clone(), false), None);
        assert_eq!(saved::load(&path).unwrap(), kept);
        // Unchanged: not written again.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(list.update(kept.clone(), false), None);
        assert!(!path.exists());

        // A new session reads it back, once.
        saved::save(&path, &kept).unwrap();
        let mut next = SavedList::new(Some(path.clone()));
        assert_eq!(next.take_kept().unwrap(), kept);
        assert!(next.take_kept().unwrap().is_empty());
        assert_eq!(next.update(Vec::new(), false), None);
        assert!(!path.exists(), "an empty list removes the file");

        // Progress alone is written at most every few seconds, unless asked.
        let mut list = SavedList::new(Some(path.clone()));
        assert!(list.take_kept().unwrap().is_empty());
        assert_eq!(list.update(kept.clone(), false), None);
        let mut further = kept.clone();
        further[0].percent = 50;
        assert_eq!(list.update(further.clone(), false), None);
        assert_eq!(saved::load(&path).unwrap(), kept);
        assert_eq!(list.update(further.clone(), true), None);
        assert_eq!(saved::load(&path).unwrap(), further);
        // A change of state is written at once.
        further[0].state = saved::SavedState::Failed;
        // Unless the list is slow to write.
        list.took = SAVED_SLOW * 2;
        assert!(list.waits());
        assert_eq!(list.update(further.clone(), false), None);
        assert_ne!(saved::load(&path).unwrap(), further);
        // Later, on another thread; closing the window waits for it.
        list.written_at = None;
        assert!(!list.waits());
        assert_eq!(list.update(further.clone(), false), None);
        assert!(list.writing.is_some());
        assert_eq!(list.update(further.clone(), true), None);
        assert!(list.writing.is_none());
        assert_eq!(saved::load(&path).unwrap(), further);
        saved::save(&path, &[]).unwrap();

        // A file it cannot read is reported and never overwritten.
        std::fs::write(&path, "{broken").unwrap();
        let mut broken = SavedList::new(Some(path.clone()));
        assert!(broken.take_kept().is_err());
        assert_eq!(broken.update(kept, false), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
    }

    #[test]
    fn long_texts_are_cut_between_characters() {
        // Byte 90 falls inside a character: slicing there used to panic.
        let error = format!("{}{}", "e".repeat(89), "é ü 下载 失败 ".repeat(10));
        assert!(!error.is_char_boundary(90));
        let cut = ellipsize(&error, 90);
        assert!(cut.ends_with('…'));
        assert_eq!(cut.trim_end_matches('…'), &error[..89]);
        // Up to the limit nothing changes, and a cut on a boundary keeps it.
        assert_eq!(ellipsize("short", 90), "short");
        let ascii = "a".repeat(100);
        assert_eq!(ellipsize(&ascii, 90), format!("{}…", "a".repeat(90)));
        // Links and paths with only wide characters.
        let path = "/下载/".repeat(30);
        for max in [60, 80, 90] {
            let cut = ellipsize(&path, max);
            assert!(cut.len() <= max + '…'.len_utf8(), "{max}: {cut}");
        }
    }

    #[test]
    fn long_folder_names_are_cut_between_characters() {
        // One folder: its end is shown. "a" moves the cut by one byte.
        for start in ["", "a", "aa"] {
            for folder in ["ação".repeat(12), "下载".repeat(12)] {
                let folder = format!("{start}{folder}");
                let shown = KGetGui::truncate_path(&folder, 36);
                let end = shown.strip_prefix('…').unwrap();
                assert!(folder.ends_with(end) && !end.is_empty(), "{shown}");
                assert!(end.len() < 36, "{shown}");
            }
        }
        assert_eq!(KGetGui::truncate_path("下载", 36), "下载");
    }

    #[test]
    fn the_tags_field_is_read_like_the_tag_flag() {
        assert_eq!(parse_tags("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_tags("  ").unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_tags("Work, linux,,work").unwrap(),
            vec!["work", "linux"]
        );
        let long = "x".repeat(65);
        assert!(parse_tags(&long).unwrap_err().starts_with("Tags: "));
    }

    #[test]
    fn the_bandwidth_line_names_the_limit_profile_and_metered_mode() {
        use kget::bandwidth::{BandwidthProfile, MeteredMode, MeteredState};
        let mut status = kget::jobs::BandwidthStatus {
            metered: MeteredState::default(),
            limit: None,
            paused: false,
            profile: None,
            next_change_at: None,
        };
        let now = unix_now();
        assert_eq!(
            bandwidth_summary(&status, now),
            ("No speed limit".into(), None)
        );

        status.limit = Some(2 * 1024 * 1024);
        status.profile = Some(BandwidthProfile {
            name: Some("work".into()),
            start: "08:00".into(),
            end: "18:00".into(),
            limit: Some(2 * 1024 * 1024),
        });
        status.next_change_at = Some(now + 60);
        let (line, next) = bandwidth_summary(&status, now);
        assert!(
            line.starts_with("Limit ") && line.ends_with("(work)"),
            "{line}"
        );
        assert!(next.unwrap().starts_with("Changes at "));

        status.metered = MeteredState {
            on: true,
            mode: MeteredMode::Limit,
            limit: 256 * 1024,
        };
        let (line, next) = bandwidth_summary(&status, now);
        assert!(line.starts_with("Metered network: "), "{line}");
        assert_eq!(next, None);

        status.metered.mode = MeteredMode::Pause;
        status.paused = true;
        assert_eq!(
            bandwidth_summary(&status, now).0,
            "Metered network: downloads paused"
        );
    }

    #[test]
    fn while_closed_progress_and_stats_are_dropped_and_status_is_coalesced() {
        let hub = hub();
        hub.open.store(false, Ordering::Relaxed);
        hub.to_hub.send(progress(1)).unwrap();
        for n in 0..1000 {
            hub.to_hub.send(status(1, &format!("line {n}"))).unwrap();
        }
        hub.to_hub.send(status(1, "SHA256: abc")).unwrap();
        hub.to_hub.send(status(1, "Verifying checksum...")).unwrap();
        hub.nothing_more();
        assert_eq!(hub.count(), 1);

        // The end of the download goes out at once, after what was kept.
        hub.to_hub
            .send(WorkerToGuiMessage::Paused { id: 1 })
            .unwrap();
        assert_eq!(text(&hub.next()), "Verifying checksum...");
        assert_eq!(text(&hub.next()), "SHA256: abc");
        assert!(matches!(hub.next(), WorkerToGuiMessage::Paused { id: 1 }));
        hub.nothing_more();
        assert_eq!(hub.count(), 0);
    }

    #[test]
    fn kept_status_goes_out_when_a_window_opens() {
        let hub = hub();
        hub.open.store(false, Ordering::Relaxed);
        hub.to_hub.send(status(3, "first")).unwrap();
        hub.to_hub.send(status(3, "second")).unwrap();
        hub.nothing_more();
        hub.open.store(true, Ordering::Relaxed);
        assert_eq!(text(&hub.next()), "second");
        hub.nothing_more();
    }

    /// Draws frames with no window: input goes in as events, and what egui
    /// would show comes back through its accessibility tree.
    struct Screen {
        ctx: egui::Context,
        events: Vec<egui::Event>,
        /// The next frame carries a close request from the window manager.
        close: bool,
        /// The release of a click, sent the frame after its press.
        pending_release: Option<egui::Event>,
        /// Seconds on the clock egui reads; each frame moves it 0.1 s, so
        /// the tooltip delay passes without sleeping.
        time: f64,
    }

    impl Screen {
        fn new() -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            Screen {
                ctx,
                events: Vec::new(),
                close: false,
                pending_release: None,
                time: 0.0,
            }
        }

        fn frame(&mut self, mut ui: impl FnMut(&egui::Context)) -> egui::FullOutput {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 700.0),
                )),
                events: std::mem::take(&mut self.events),
                time: Some(self.time),
                ..Default::default()
            };
            if std::mem::take(&mut self.close) {
                raw.viewports.insert(
                    egui::ViewportId::ROOT,
                    egui::ViewportInfo {
                        events: vec![egui::ViewportEvent::Close],
                        ..Default::default()
                    },
                );
            }
            self.time += 0.1;
            let output = self.ctx.run(raw, |ctx| ui(ctx));
            self.events.extend(self.pending_release.take());
            output
        }

        /// Where the widget with this text is, if it was drawn.
        fn find(output: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
            let tree = output.platform_output.accesskit_update.as_ref()?;
            tree.nodes.iter().find_map(|(_, node)| {
                // Buttons carry their text as the label, labels as the value.
                if node.label() != Some(text) && node.value() != Some(text) {
                    return None;
                }
                let b = node.bounds()?;
                Some(egui::pos2(
                    ((b.x0 + b.x1) / 2.0) as f32,
                    ((b.y0 + b.y1) / 2.0) as f32,
                ))
            })
        }

        fn shows(output: &egui::FullOutput, text: &str) -> bool {
            Self::find(output, text).is_some()
        }

        /// A left click on the widget with this text: press, then release
        /// on the next frame, where `clicked()` turns true.
        fn click(&mut self, output: &egui::FullOutput, text: &str) {
            let pos = Self::find(output, text).unwrap_or_else(|| panic!("no {text:?} drawn"));
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.events.push(egui::Event::PointerMoved(pos));
            self.events.push(button(true));
            self.pending_release = Some(button(false));
        }
    }

    fn commands(output: &egui::FullOutput) -> Vec<egui::ViewportCommand> {
        output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.commands.clone())
            .unwrap_or_default()
    }

    fn guard(running: usize, tray_holds: bool) -> QuitGuard {
        QuitGuard {
            quit: Rc::new(Cell::new(false)),
            running: Arc::new(AtomicUsize::new(running)),
            tray_holds,
            asking: false,
            closing: false,
        }
    }

    /// One frame of the window, as `Window::update` runs the guard.
    fn window_frame(
        screen: &mut Screen,
        guard: &mut QuitGuard,
        uses_daemon: bool,
    ) -> egui::FullOutput {
        screen.frame(|ctx| {
            guard.check_close(ctx, uses_daemon);
            egui::CentralPanel::default().show(ctx, |ui| ui.label("downloads"));
            guard.show(ctx, uses_daemon);
        })
    }

    #[test]
    fn closing_with_local_downloads_running_asks_first() {
        let mut screen = Screen::new();
        let mut guard = guard(2, false);

        // The window manager's close is held back and the question shown.
        screen.close = true;
        let out = window_frame(&mut screen, &mut guard, false);
        assert!(commands(&out).contains(&egui::ViewportCommand::CancelClose));
        assert!(guard.asking);
        let out = window_frame(&mut screen, &mut guard, false);
        assert!(Screen::shows(&out, "Quit KGet?"));
        assert!(Screen::shows(
            &out,
            "2 downloads have not finished. Quitting stops them."
        ));

        // Cancel keeps the app and its downloads.
        screen.click(&out, "Cancel");
        window_frame(&mut screen, &mut guard, false);
        window_frame(&mut screen, &mut guard, false);
        assert!(!guard.asking);
        let out = window_frame(&mut screen, &mut guard, false);
        assert!(!guard.quit.get());
        assert!(!Screen::shows(&out, "Quit KGet?"));
        assert!(!commands(&out).contains(&egui::ViewportCommand::Close));

        // Escape does the same.
        screen.close = true;
        window_frame(&mut screen, &mut guard, false);
        screen.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        window_frame(&mut screen, &mut guard, false);
        assert!(!guard.asking);
        assert!(!guard.quit.get());

        // Quit closes the window and ends the app; the close that follows
        // is let through.
        screen.close = true;
        window_frame(&mut screen, &mut guard, false);
        let out = window_frame(&mut screen, &mut guard, false);
        screen.click(&out, "Quit");
        window_frame(&mut screen, &mut guard, false);
        let out = window_frame(&mut screen, &mut guard, false);
        assert!(guard.quit.get());
        assert!(!guard.asking);
        assert!(commands(&out).contains(&egui::ViewportCommand::Close));
        screen.close = true;
        let out = window_frame(&mut screen, &mut guard, false);
        assert!(!commands(&out).contains(&egui::ViewportCommand::CancelClose));
    }

    /// From the click on "Restart to Update" to the app that ends, by the
    /// names that a screen reader (and the CI's update test) reads.
    #[test]
    fn restart_to_update_orders_the_installation_and_quits() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let mut screen = Screen::new();
        let (to_worker, _commands) = mpsc::channel();
        let (_to_app, from_worker) = mpsc::channel();
        let folder = dir.path().to_string_lossy().into_owned();
        let mut gui = window(&config, &screen.ctx, to_worker, from_worker, folder);
        gui.update = Some(new_version());
        let (updater, say, orders) = updater::tests::played();
        gui.updater = updater;
        let mut one = DownloadItem::new(
            1,
            "https://e.com/a.iso".into(),
            "/tmp/a.iso".into(),
            false,
            false,
            None,
        );
        one.status = DownloadStatus::Downloading;
        gui.downloads.push(one);
        let (_to_window, actions) = mpsc::channel();
        let mut window = Window {
            gui: Rc::new(RefCell::new(Some(gui))),
            actions: Rc::new(actions),
            // A tray that would keep the app, and a download running.
            guard: guard(1, true),
        };
        let mut frame = eframe::Frame::_new_kittest();
        let mut draw = |screen: &mut Screen| {
            screen.frame(|ctx| eframe::App::update(&mut window, ctx, &mut frame))
        };

        draw(&mut screen);
        let out = draw(&mut screen);
        // The button of the notice, off while the update runs.
        assert!(Screen::shows(&out, "Update") && !Screen::shows(&out, "Restart to Update"));
        say.send(updater::tests::READY).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let out = loop {
            draw(&mut screen);
            let out = draw(&mut screen);
            if Screen::shows(&out, "Restart to Update") {
                break out;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(orders.text().as_deref(), Some(""));
        screen.click(&out, "Restart to Update");
        let closes = |out: &egui::FullOutput| commands(out).contains(&egui::ViewportCommand::Close);
        let closed = (0..3).any(|_| closes(&draw(&mut screen)));
        assert!(closed, "the window did not close");
        assert_eq!(orders.text().as_deref(), Some("install\n"));
        assert!(window.guard.quit.get() && !window.guard.asking);
    }

    fn new_version() -> kget::update::UpdateInfo {
        kget::update::UpdateInfo {
            current: "1.9.3".into(),
            latest: "1.10.0".into(),
            newer: true,
            url: String::new(),
        }
    }

    #[test]
    fn closing_asks_nothing_when_no_local_download_would_stop() {
        let closes_at_once = |running: usize, tray_holds: bool, uses_daemon: bool| {
            let mut screen = Screen::new();
            let mut guard = guard(running, tray_holds);
            screen.close = true;
            let out = window_frame(&mut screen, &mut guard, uses_daemon);
            let out2 = window_frame(&mut screen, &mut guard, uses_daemon);
            !commands(&out).contains(&egui::ViewportCommand::CancelClose)
                && !guard.asking
                && !Screen::shows(&out2, "Quit KGet?")
        };
        assert!(closes_at_once(0, false, false), "nothing running");
        assert!(closes_at_once(3, false, true), "the daemon keeps them");
        assert!(closes_at_once(3, true, false), "the tray keeps the app");
    }

    #[test]
    fn quit_from_the_tray_asks_only_when_downloads_would_stop() {
        let mut screen = Screen::new();
        // The tray keeps the app on a close, but Quit ends it: ask.
        let mut asking = guard(1, true);
        let out = screen.frame(|ctx| asking.quit_requested(ctx, false));
        assert!(asking.asking && !asking.quit.get());
        assert!(!commands(&out).contains(&egui::ViewportCommand::Close));
        let out = window_frame(&mut screen, &mut asking, false);
        assert!(Screen::shows(
            &out,
            "1 download has not finished. Quitting stops it."
        ));

        // The download ends while the dialog is open: nothing is lost, so
        // the app quits as asked.
        asking.running.store(0, Ordering::Relaxed);
        let out = window_frame(&mut screen, &mut asking, false);
        assert!(!asking.asking);
        assert!(asking.quit.get());
        assert!(commands(&out).contains(&egui::ViewportCommand::Close));
        assert!(!Screen::shows(&out, "Quit KGet?"));

        // Quit from the tray with the window closed: the window opens to ask
        // (`ask_on_open` in `run`). If the downloads ended meanwhile, it
        // quits on its first frame instead of staying open.
        let mut reopened = guard(0, true);
        reopened.asking = true;
        let mut screen = Screen::new();
        let out = window_frame(&mut screen, &mut reopened, false);
        assert!(reopened.quit.get() && !reopened.asking);
        assert!(commands(&out).contains(&egui::ViewportCommand::Close));
        assert!(!Screen::shows(&out, "Quit KGet?"));
        // Still running: it asks.
        let mut reopened = guard(1, true);
        reopened.asking = true;
        let out = window_frame(&mut Screen::new(), &mut reopened, false);
        assert!(reopened.asking && !reopened.quit.get());
        assert!(Screen::shows(&out, "Quit KGet?"));

        // With the daemon, or nothing running, Quit is immediate.
        for (running, uses_daemon) in [(4, true), (0, false)] {
            let mut screen = Screen::new();
            let mut g = guard(running, true);
            let out = screen.frame(|ctx| g.quit_requested(ctx, uses_daemon));
            assert!(g.quit.get() && !g.asking);
            assert!(commands(&out).contains(&egui::ViewportCommand::Close));
        }
    }

    #[test]
    fn the_whole_error_can_be_read_and_copied() {
        let error = format!(
            "HTTP 403 Forbidden from https://cdn.example/{}/model.safetensors: token lacks access",
            "deep/path".repeat(12)
        );
        let mut screen = Screen::new();
        let draw = |ctx: &egui::Context| {
            egui::CentralPanel::default().show(ctx, |ui| error_row(ui, &error, egui::Color32::RED));
        };
        let out = screen.frame(draw);
        // The card shows a cut line, not the whole text.
        let line = format!("Error: {}", ellipsize(&error, 90));
        assert!(line.ends_with('…'));
        assert!(Screen::shows(&out, &line));

        // The whole text shows on hover.
        let pos = Screen::find(&out, &line).unwrap();
        screen.events.push(egui::Event::PointerMoved(pos));
        let shown = (0..30).any(|_| Screen::shows(&screen.frame(draw), &error));
        assert!(shown, "the hover never showed the whole error");

        // The button copies all of it.
        let out = screen.frame(draw);
        screen.click(&out, "Copy Error");
        screen.frame(draw);
        let out = screen.frame(draw);
        let copied: Vec<_> = out
            .platform_output
            .commands
            .iter()
            .filter_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(copied, vec![error.clone()]);
    }

    #[test]
    fn the_form_takes_every_link_the_engine_takes() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().to_str().unwrap();
        for url in [
            "hf://meta-llama/Llama-3.2-1B",
            "hf://datasets/squad",
            "ollama://llama3.2:1b",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://vimeo.com/76979871",
            "https://example.com/a.iso",
            "ftp://h/f.bin",
            "magnet:?xt=urn:btih:abc",
            "/home/me/a.torrent",
            "  hf://org/model  ",
        ] {
            assert_eq!(check_input(url, out), Ok(()), "{url}");
        }
        assert_eq!(
            check_input("   ", out),
            Err("Enter a URL to download".into())
        );
        assert_eq!(
            check_input("hf://org/model", ""),
            Err("Select a destination folder".into())
        );
        let gone = dir.path().join("gone");
        assert_eq!(
            check_input("hf://org/model", gone.to_str().unwrap()),
            Err("Destination folder does not exist".into())
        );
    }

    /// The whole window drawn at a size and a monitor scale, without a
    /// window: what each frame draws, in points.
    struct AppScreen {
        ctx: egui::Context,
        gui: KGetGui,
        /// Window size in points: pixels divided by the monitor scale.
        size: egui::Vec2,
        scale: f32,
        time: f64,
        _to_app: mpsc::Sender<WorkerToGuiMessage>,
    }

    impl AppScreen {
        fn new(config: &TestConfig, pixels: [f32; 2], scale: f32) -> Self {
            let ctx = egui::Context::default();
            let (to_worker, _) = mpsc::channel();
            let (to_app, from_worker) = mpsc::channel();
            let folder = "/home/someone/Downloads/a folder with a long name".to_string();
            AppScreen {
                gui: window(config, &ctx, to_worker, from_worker, folder),
                ctx,
                size: egui::vec2(pixels[0], pixels[1]) / scale,
                scale,
                time: 0.0,
                _to_app: to_app,
            }
        }

        fn frame(&mut self) -> egui::FullOutput {
            let mut raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                time: Some(self.time),
                ..Default::default()
            };
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .native_pixels_per_point = Some(self.scale);
            self.time += 0.1;
            let mut frame = eframe::Frame::_new_kittest();
            self.ctx.run(raw, |ctx| {
                eframe::App::update(&mut self.gui, ctx, &mut frame)
            })
        }

        /// The third frame, once every panel knows its size.
        fn settled(&mut self) -> egui::FullOutput {
            self.frame();
            self.frame();
            self.frame()
        }

        /// The area right of the sidebar, inside its margins.
        fn content(&self) -> egui::Rangef {
            egui::Rangef::new(180.0 + 16.0, self.size.x - 16.0)
        }

        /// Every text drawn, with the horizontal space it takes.
        fn widgets(&self, output: &egui::FullOutput) -> Vec<(String, egui::Rangef)> {
            let mut found = Vec::new();
            for shape in &output.shapes {
                if let egui::Shape::Text(t) = &shape.shape {
                    let x = t.visual_bounding_rect().x_range();
                    found.push((t.galley.text().to_string(), x));
                }
            }
            found
        }

        /// What passes the right edge of the content area.
        fn too_wide(&self, output: &egui::FullOutput) -> Vec<String> {
            let content = self.content();
            let mut found: Vec<String> = self
                .widgets(output)
                .into_iter()
                .filter(|(_, x)| x.min >= content.min - 1.0 && x.max > content.max + 1.0)
                .map(|(text, x)| format!("{text:?} ends at {}", x.max))
                .collect();
            for shape in &output.shapes {
                // Not shadows, drawn past the edge of their card on purpose,
                // nor scroll bars, which go in the margin.
                if let egui::Shape::Rect(r) = &shape.shape
                    && r.blur_width == 0.0
                    && r.rect.width() > 12.0
                    && r.rect.min.x >= content.min - 1.0
                    && r.rect.max.x > content.max + 1.0
                    && r.rect.max.y < self.size.y - 30.0
                {
                    found.push(format!("a box ends at {}", r.rect.max.x));
                }
            }
            found
        }

        /// Texts drawn one over the other.
        fn overlaps(&self, output: &egui::FullOutput) -> Vec<String> {
            let texts: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        let seen = t.visual_bounding_rect().intersect(s.clip_rect);
                        Some((t.galley.text(), seen.shrink(1.0)))
                    }
                    _ => None,
                })
                .filter(|(text, r)| {
                    !text.is_empty() && r.is_positive() && above_status_bar(r, self.size)
                })
                .collect();
            let mut found = Vec::new();
            for (i, (a, ra)) in texts.iter().enumerate() {
                for (b, rb) in &texts[i + 1..] {
                    if ra.intersects(*rb) {
                        found.push(format!("{a:?} over {b:?}"));
                    }
                }
            }
            found
        }
    }

    /// Above the status bar, which covers what scrolls under it.
    fn above_status_bar(r: &egui::Rect, size: egui::Vec2) -> bool {
        r.max.y < size.y - 30.0
    }

    const WIDTHS: [f32; 7] = [800.0, 823.0, 980.0, 1280.0, 1530.0, 1920.0, 2560.0];
    const SCALES: [f32; 3] = [1.0, 1.25, 1.5];

    fn at_every_size(mut check: impl FnMut(&mut AppScreen, String)) {
        let config = TestConfig::new();
        for scale in SCALES {
            for width in WIDTHS {
                let mut screen = AppScreen::new(&config, [width, 1000.0], scale);
                check(&mut screen, format!("{width} px at {scale}"));
            }
        }
    }

    /// Issue #100: the URL panel was wider than the window at any size, and
    /// took the empty state with it.
    #[test]
    fn the_downloads_tab_fits_the_window_at_any_width_and_scale() {
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            screen.gui.verify_iso = true;
            let out = screen.settled();
            let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
            wrong.extend(found.iter().map(|w| format!("{at}: {w}")));
            let widgets = screen.widgets(&out);
            for name in [
                "Paste", "Download", "Turbo", "Verify", "Start", "Tags", "SHA256",
            ] {
                if !widgets.iter().any(|(text, _)| text == name) {
                    wrong.push(format!("{at}: {name} is not there"));
                }
            }
            let middle = screen.content().center();
            let mut centered = |name: &str, x: egui::Rangef| {
                if (x.center() - middle).abs() > 2.0 {
                    wrong.push(format!("{at}: {name} is at {}, not {middle}", x.center()));
                }
            };
            let find = |name: &str| widgets.iter().find(|(text, _)| text == name).unwrap().1;
            centered("No Downloads", find("No Downloads"));
            if screen.size.x > 620.0 {
                let (first, last) = (find("HTTP"), find("yt-dlp"));
                centered(
                    "the row of kinds",
                    egui::Rangef::new(first.center(), last.center()),
                );
            }
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The notice with its button, and the window with a long message.
    #[test]
    fn the_update_and_its_whole_message_fit_the_window() {
        let mut wrong = Vec::new();
        let last = "and then try once more.";
        let message = format!(
            "Scoop does not update KGet while a kget runs, such as the one of the browser \
             extension. {}Close the browser {last}",
            "C:/a/long/path/without/spaces/".repeat(6)
        );
        at_every_size(|screen, at| {
            screen.size.y = 560.0;
            screen.gui.update = Some(new_version());
            screen.gui.status_text = "Error: a long reason ".repeat(20);
            for status in [
                DownloadStatus::Downloading,
                DownloadStatus::Pending,
                DownloadStatus::Completed,
            ] {
                let url = "https://e.com/a.iso".to_string();
                let mut d = DownloadItem::new(1, url, "/tmp/a.iso".into(), false, false, None);
                d.status = status;
                screen.gui.downloads.push(d);
            }
            let by_hand = kget::app_update::Support::Command {
                command: Some("yay -Syu kget-bin".into()),
                message: String::new(),
            };
            for (support, name) in [
                (kget::app_update::Support::Button, "Update"),
                (by_hand, "How to Update"),
            ] {
                updater::tests::support(&mut screen.gui.updater, support);
                let out = screen.settled();
                wrong.extend(screen.too_wide(&out).iter().map(|w| format!("{at}: {w}")));
                for text in [name, "KGet 1.10.0 is available"] {
                    if !screen.widgets(&out).iter().any(|(t, _)| t == text) {
                        wrong.push(format!("{at}: no {text}"));
                    }
                }
                // The smallest window is 820 points wide.
                let mut bar: Vec<_> = (out.shapes.iter())
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some((t.galley.text(), t.visual_bounding_rect())),
                        _ => None,
                    })
                    .filter(|(_, r)| screen.size.x >= 820.0 && r.min.y > screen.size.y - 28.0)
                    .collect();
                bar.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
                for pair in bar.windows(2) {
                    if pair[0].1.max.x > pair[1].1.min.x {
                        wrong.push(format!("{at}: {:?} over {:?}", pair[0].0, pair[1].0));
                    }
                }
            }
            updater::tests::end(&mut screen.gui.updater, false, "update_in_use", &message);
            let out = screen.settled();
            let all = egui::Rect::from_min_size(egui::Pos2::ZERO, screen.size);
            for text in ["Update KGet", "KGet is in use", message.as_str(), "Close"] {
                let whole = out.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        t.galley.text().starts_with(text)
                            && !t.galley.elided
                            && s.clip_rect.contains_rect(t.visual_bounding_rect())
                            && all.contains_rect(t.visual_bounding_rect())
                    }
                    _ => false,
                });
                if !whole {
                    wrong.push(format!("{at}: not whole: {text}"));
                }
            }
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn download_cards_and_the_copied_link_fit_the_window_too() {
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            let link = format!("https://example.com/{}/file.iso", "long-folder/".repeat(12));
            screen.gui.clipboard_banner = Some(link.clone());
            screen.gui.validation_error = Some("Destination folder does not exist".into());
            for (id, status) in [
                DownloadStatus::Downloading,
                DownloadStatus::Completed,
                DownloadStatus::Failed,
                DownloadStatus::Paused,
            ]
            .into_iter()
            .enumerate()
            {
                let folder = "/home/someone/Downloads".to_string();
                let mut d = DownloadItem::new(id as u64, link.clone(), folder, true, true, None);
                d.filename = [
                    "a-long-name-of-a-linux-distribution-",
                    "relatório de manutenção à distância ",
                    "отчёт о техническом обслуживании ",
                    "年度技术维护报告最终版本下载",
                ][id]
                    .repeat(4)
                    + ".iso";
                d.status = status;
                d.speed = "120.5 MB/s".into();
                d.speed_history = vec![1.0, 2.0, 3.0];
                d.eta = "1h 20m".into();
                d.total_size = "4.7 GB".into();
                d.sha256 = Some("0123456789abcdef".repeat(4));
                d.connections = 16;
                screen.gui.downloads.push(d);
            }
            let out = screen.settled();
            let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
            wrong.extend(found.iter().map(|w| format!("{at}: {w}")));
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Down to the smallest window (820 x 560 points), with every line the
    /// bottom of the sidebar can have.
    #[test]
    fn nothing_in_the_sidebar_covers_anything_else() {
        let config = TestConfig::new();
        let mut wrong = Vec::new();
        for scale in SCALES {
            for (height, full) in [(560.0, false), (560.0, true), (600.0, true), (680.0, true)] {
                let at = format!("{height} points at {scale}, all lines: {full}");
                let mut screen = AppScreen::new(&config, [820.0 * scale, height * scale], scale);
                let mut status = kget::jobs::BandwidthStatus {
                    metered: Default::default(),
                    limit: None,
                    paused: false,
                    profile: None,
                    next_change_at: None,
                };
                if full {
                    status.next_change_at = Some(unix_now() + 3600);
                    screen.gui.daemon = Some("local".into());
                    let mut when_done = kget::when_done::WhenDoneStatus::default();
                    when_done.setting.action = kget::when_done::WhenDoneAction::Shutdown;
                    screen.gui.when_done = Some(when_done);
                }
                screen.gui.bandwidth = Some(status);
                let out = screen.settled();
                wrong.extend(screen.overlaps(&out).iter().map(|w| format!("{at}: {w}")));
                let seen = |name: &str| {
                    out.shapes.iter().any(|s| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == name => {
                            let r = t.visual_bounding_rect();
                            s.clip_rect.contains_rect(r) && !t.galley.elided && r.max.x <= 176.0
                        }
                        _ => false,
                    })
                };
                let mut names = vec!["All Downloads", "Suggest copied links", "Metered network"];
                if full {
                    // It takes back a shutdown.
                    names.extend(["Downloads run in the daemon", "Change"]);
                }
                if !full || height > 600.0 {
                    names.extend(["Rules & Tags", "Settings"]);
                }
                for name in names {
                    if !seen(name) {
                        wrong.push(format!("{at}: {name} is not in sight"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Long names, an error and every filter typed in.
    #[test]
    fn the_history_and_its_filters_fit_the_window() {
        use kget::queue::{DownloadHistory, EntryStatus, HistoryEntry};
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            for (name, status, error) in [
                ("photos.zip", EntryStatus::Completed, None),
                (
                    &*("a-long-name-".repeat(9) + ".iso"),
                    EntryStatus::Failed,
                    Some("no space left ".repeat(12)),
                ),
            ] {
                let url = format!("https://example.com/{}/{name}", "folder/".repeat(12));
                let entry = HistoryEntry::new(&url, "/home/someone/Downloads", None);
                DownloadHistory::append(entry, status, error).unwrap();
            }
            screen.gui.sidebar_tab = SidebarTab::History;
            history::tests::type_filters(&mut screen.gui.history);
            let out = screen.settled();
            let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
            wrong.extend(found.iter().map(|w| format!("{at}: {w}")));
            for text in [
                "zip,iso",
                "http",
                "2020-01-01",
                "completed",
                "Download Again",
            ] {
                let whole = out.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        t.galley.text() == text
                            && s.clip_rect.contains_rect(t.visual_bounding_rect())
                    }
                    _ => false,
                });
                if !whole {
                    wrong.push(format!("{at}: {text} is not whole"));
                }
            }
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The two notices, the marks in the history, the setting and its question.
    #[test]
    fn a_link_the_queue_forgot_is_asked_for_again() {
        at_every_size(|screen, at| {
            let mut row = DownloadItem::new(
                7,
                "https://example.com/a.zip?token=***".into(),
                String::new(),
                false,
                false,
                None,
            );
            row.status = DownloadStatus::Failed;
            screen.gui.downloads = vec![row];
            screen.gui.restart_download(7);
            assert_eq!(screen.gui.downloads[0].id, 7, "{at}: nothing started");
            let out = screen.settled();
            let asked = out.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().contains("a.zip cannot be downloaded"),
                _ => false,
            });
            assert!(asked, "{at}");
        });
    }

    #[test]
    fn links_without_their_secret_are_explained_at_every_size() {
        use kget::queue::{DownloadHistory, EntryStatus, HistoryEntry};
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            // One history for every size.
            DownloadHistory::update(|entries| entries.clear()).unwrap();
            kget::Config::set_value(&["privacy", "hide_link_secrets"], false.into()).unwrap();
            let url = format!("https://example.com/{}/a.zip?token=abcdef", "x/".repeat(60));
            let entry = HistoryEntry::new(&url, "/home/someone/Downloads", None);
            DownloadHistory::append(entry, EntryStatus::Completed, None).unwrap();
            let fits = |screen: &mut AppScreen, name: &str, wrong: &mut Vec<String>| {
                let out = screen.settled();
                let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
                wrong.extend(found.iter().map(|w| format!("{at}, {name}: {w}")));
                out
            };
            let has = |out: &egui::FullOutput, part: &str| {
                out.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        let text = t.galley.text();
                        text.contains(part) && s.clip_rect.contains_rect(t.visual_bounding_rect())
                    }
                    _ => false,
                })
            };

            // Off: a whole link, and nothing to say.
            screen.gui.sidebar_tab = SidebarTab::History;
            screen.gui.history.invalidate();
            let out = fits(screen, "off", &mut wrong);
            assert!(!has(&out, "saved without"), "{at}");
            assert_eq!(DownloadHistory::link_secrets_cleaned().unwrap(), 0);

            kget::Config::set_value(&["privacy", "hide_link_secrets"], true.into()).unwrap();
            screen.gui.history.invalidate();
            let out = fits(screen, "history", &mut wrong);
            assert!(has(&out, "link saved without its secret"), "{at}");

            screen.gui.sidebar_tab = SidebarTab::Downloads;
            screen.gui.link_notices.count_cleaned(screen.ctx.clone());
            screen.gui.link_notices.ask_for_link("a.zip");
            let end = Instant::now() + std::time::Duration::from_secs(10);
            let out = loop {
                let out = fits(screen, "notices", &mut wrong);
                if has(&out, "1 old link was") || Instant::now() > end {
                    break out;
                }
            };
            for text in [
                "1 old link was",
                "Settings, Privacy",
                "a.zip cannot",
                "Paste Link",
            ] {
                if !has(&out, text) {
                    wrong.push(format!("{at}: {text} is not whole"));
                }
            }
            DownloadHistory::link_secrets_cleaned_seen(1).unwrap();
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Its buttons used to be in the middle of a window as high as the app.
    #[test]
    fn the_login_window_is_as_high_as_its_fields() {
        at_every_size(|screen, at| {
            let keychain = Some(kget::credentials::Keychain::mock());
            let url = "ftp://files.example.com/a.iso";
            screen.gui.login_dialog = Some(login::LoginDialog::open(1, url, keychain));
            let out = screen.settled();
            let y = |name: &str| {
                let found = out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == name => Some(t.pos.y),
                    _ => None,
                });
                found.unwrap_or_else(|| panic!("{at}: no {name}"))
            };
            assert!(y("Cancel") - y("User name") < 160.0, "{at}");
        });
    }

    /// 4.5 to 1 is what WCAG asks of small text.
    #[test]
    fn small_text_can_be_read_in_both_themes() {
        let light = |c: egui::Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        for c in [Colors::light(), Colors::dark()] {
            for (name, text) in [
                ("primary", c.text_primary),
                ("secondary", c.text_secondary),
                ("muted", c.text_muted),
                ("accent", c.accent),
                ("success", c.success),
                ("error", c.error),
                ("warning", c.warning),
                ("purple", c.purple),
            ] {
                for behind in [c.bg, c.card, c.sidebar_bg] {
                    let (a, b) = (light(text), light(behind));
                    let contrast = a.max(b) / a.min(b);
                    assert!(contrast >= 4.5, "{name}, dark {}: {contrast}", c.is_dark);
                }
            }
        }
    }

    #[test]
    fn a_magnet_name_has_its_spaces() {
        let name = |dn: &str| {
            let url = format!("magnet:?xt=urn:btih:abc&dn={dn}&tr=x");
            DownloadItem::new(1, url, "/d".into(), false, false, None).filename
        };
        assert_eq!(name("Big+Buck+Bunny%2B4K"), "Big Buck Bunny+4K");
    }

    /// The rows of a pattern, in the form at every size.
    #[test]
    fn the_files_of_a_pattern_are_listed_and_fit_the_window() {
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            let folders = "long-folder/".repeat(12);
            for (link, expected) in [
                (
                    format!("https://me:secret@example.com/{folders}f[001-120].zip"),
                    "This link stands for 120 files",
                ),
                (
                    "https://example.com/f[a-Z].zip".to_string(),
                    "This pattern cannot be used: range 'a-Z' mixes upper and lower case",
                ),
            ] {
                screen.gui.url = link.clone();
                let out = screen.settled();
                // The URL field scrolls a long link: its text is cut there.
                let field = format!("{link:?}");
                let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
                let found = found.iter().filter(|w| !w.starts_with(&field));
                wrong.extend(found.map(|w| format!("{at}: {w}")));
                let mut texts: Vec<_> = screen.widgets(&out).into_iter().map(|(t, _)| t).collect();
                texts.retain(|t| *t != link);
                if texts.iter().any(|t| t.contains("secret")) {
                    wrong.push(format!("{at}: the password is shown"));
                }
                for name in [expected, "Download the link exactly as written"] {
                    if !texts.iter().any(|t| t == name) {
                        wrong.push(format!("{at}: {name} is not there"));
                    }
                }
                let listed = texts
                    .iter()
                    .filter(|t| t.starts_with("https://example.com/long"));
                let rows = if expected.contains("120") {
                    5..=7
                } else {
                    0..=0
                };
                if expected.contains("120") && !texts.iter().any(|t| t == "and 115 more") {
                    wrong.push(format!("{at}: the rest is not counted: {texts:?}"));
                }
                if !rows.contains(&listed.count()) {
                    wrong.push(format!("{at}: the list is wrong: {texts:?}"));
                }
            }
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The button of a ZIP, and its window with names longer than it.
    #[test]
    fn the_files_of_a_zip_fit_the_window_at_every_size() {
        let mut wrong = Vec::new();
        at_every_size(|screen, at| {
            screen.gui.url = "https://example.com/a.zip".into();
            let out = screen.settled();
            wrong.extend(screen.too_wide(&out).iter().map(|w| format!("{at}: {w}")));
            if !(screen.widgets(&out).iter()).any(|(t, _)| t == "Show Files…") {
                wrong.push(format!("{at}: no button"));
            }
            screen.size.y = 560.0;
            let mut files = vec![zip::tests::entry(&"long-folder/".repeat(20), 1)];
            files[0].is_directory = false;
            files.extend((0..5000).map(|i| zip::tests::entry(&format!("f{i}.txt"), 1024)));
            screen.gui.zip_files = Some(zip::tests::window_with(files));
            let out = screen.settled();
            let seen: Vec<_> = (out.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => {
                        Some((t.galley.text().to_string(), t.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
            let find = |start: &str| seen.iter().find(|(t, _)| t.starts_with(start));
            let screen_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, screen.size);
            for text in [
                "Files in the ZIP",
                "long-folder/",
                "f0.txt",
                "5001 files",
                "Close",
            ] {
                match find(text) {
                    Some((_, r)) if screen_rect.contains_rect(*r) => {}
                    other => wrong.push(format!("{at}: {text}: {other:?}")),
                }
            }
            let name = find("long-folder/").unwrap().1;
            let on_name = seen
                .iter()
                .filter(|(t, r)| *t == format_bytes(1) && r.y_range().contains(name.center().y));
            if on_name.clone().count() != 1 || on_name.clone().any(|(_, r)| r.min.x < name.max.x) {
                wrong.push(format!("{at}: the size is not beside the name"));
            }
            if seen.iter().filter(|(t, _)| t.ends_with(".txt")).count() > 40 {
                wrong.push(format!("{at}: draws files out of sight"));
            }
        });
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_pattern_of_several_zips_has_no_list_of_files() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let mut link = |url: &str| {
            screen.gui.url = url.into();
            screen.settled();
            screen.gui.zip_link()
        };
        assert_eq!(link("https://e.com/f[1-3].zip"), None);
        assert_eq!(link("https://e.com/a.iso"), None);
        let escaped = link(r"https://e.com/f\[1\].zip");
        assert_eq!(escaped.as_deref(), Some("https://e.com/f[1].zip"));
        assert!(link(" https://e.com/a.zip ").is_some());
    }

    fn shows(out: &egui::FullOutput, text: &str) -> bool {
        out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.text().contains(text),
            _ => false,
        })
    }

    #[test]
    fn a_stopped_live_stream_shows_its_recording_until_it_records_again() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let link = "https://www.youtube.com/watch?v=live";
        let mut row = DownloadItem::new(1, link.into(), "/dl/watch".into(), false, false, None);
        row.status = DownloadStatus::Downloading;
        row.local = true;
        screen.gui.downloads = vec![row];
        let say = |screen: &AppScreen, message| screen._to_app.send(message).unwrap();
        for (n, stop) in [
            WorkerToGuiMessage::Paused { id: 1 },
            WorkerToGuiMessage::Cancelled { id: 1 },
        ]
        .into_iter()
        .enumerate()
        {
            let name = format!("live {n}.mp4");
            let saved = WorkerToGuiMessage::Saved {
                id: 1,
                path: format!("/dl/{name}"),
                bytes: 115_725,
                kept_existing: None,
            };
            say(&screen, saved);
            say(&screen, stop);
            let out = screen.settled();
            assert!(shows(&out, &name) && shows(&out, &format_bytes(115_725)));
            let card = &screen.gui.downloads[0];
            assert_eq!(card.output_path, format!("/dl/{name}"));
            // Kept for the next start of the app: where it records again.
            assert_eq!(card.saved().unwrap().output_path, "/dl/watch");

            if n == 0 {
                screen.gui.resume_download(1);
            } else {
                say(&screen, WorkerToGuiMessage::Started { id: 1 });
            }
            let out = screen.settled();
            assert!(!shows(&out, &name) && !shows(&out, &format_bytes(115_725)));
            let card = &screen.gui.downloads[0];
            assert_eq!(
                (card.output_path.as_str(), card.filename.as_str()),
                ("/dl/watch", "watch")
            );
            assert_eq!(card.total_bytes, None);
        }
        // Stopped before a file was closed: nothing of the runs before.
        say(&screen, WorkerToGuiMessage::Paused { id: 1 });
        assert!(!shows(&screen.settled(), ".mp4"));
    }

    #[test]
    fn a_recording_of_the_daemon_is_forgotten_when_it_records_again() {
        let mut info = scheduled_info(unix_now() + 3600);
        info.job.url = "https://www.youtube.com/watch?v=live".into();
        info.job.output = Some("/dl".into());
        info.protocol = kget::Protocol::Video;
        info.state = kget::jobs::DownloadState::Paused;
        info.path = Some("/dl/live 1.mp4".into());
        info.progress.bytes = 115_725;
        let mut card = DownloadItem::attached(1, &info);
        assert_eq!(card.filename, "live 1.mp4");
        assert_eq!(card.output_path, "/dl/live 1.mp4");
        assert_eq!(card.total_size, format_bytes(115_725));
        card.forget_saved();
        assert_eq!(card.filename, "watch");
        assert_eq!(
            std::path::Path::new(&card.output_path).parent(),
            Some("/dl".as_ref())
        );
        assert_eq!(card.total_size, "");
    }

    /// The card has "Open" and "Show in Folder", both or none.
    fn opens(screen: &mut AppScreen) -> bool {
        let out = screen.settled();
        let widgets = screen.widgets(&out);
        let has = |label| widgets.iter().any(|(text, _)| text == label);
        assert_eq!(has("Open"), has("Show in Folder"));
        has("Open")
    }

    #[test]
    fn a_stopped_recording_can_be_opened_while_its_file_is_there() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let link = "https://www.youtube.com/watch?v=live";
        let mut row = DownloadItem::new(1, link.into(), "/dl/watch".into(), false, false, None);
        row.status = DownloadStatus::Downloading;
        screen.gui.downloads = vec![row];
        let dir = tempfile::tempdir().unwrap();
        for stop in [
            WorkerToGuiMessage::Paused { id: 1 },
            WorkerToGuiMessage::Cancelled { id: 1 },
        ] {
            let file = dir.path().join("live.mp4");
            std::fs::write(&file, "live").unwrap();
            let saved = WorkerToGuiMessage::Saved {
                id: 1,
                path: file.to_string_lossy().into(),
                bytes: 4,
                kept_existing: None,
            };
            screen._to_app.send(saved).unwrap();
            assert!(!opens(&mut screen), "still recording");
            screen._to_app.send(stop.clone()).unwrap();
            assert!(opens(&mut screen), "{stop}");

            // Deleted in the file manager: the window comes back to the front.
            std::fs::remove_file(&file).unwrap();
            screen.gui.was_focused = false;
            assert!(!opens(&mut screen), "{stop}: no file");
            std::fs::write(&file, "live").unwrap();
            screen.gui.was_focused = false;
            assert!(opens(&mut screen), "{stop}: put back");

            let again = WorkerToGuiMessage::Started { id: 1 };
            screen._to_app.send(again).unwrap();
            assert!(!opens(&mut screen), "records again");
            // Stopped before it closed a file.
            screen._to_app.send(stop).unwrap();
            assert!(!opens(&mut screen));
        }
    }

    /// With all the buttons a card can have; 720 points are 1080 pixels at
    /// 150%.
    #[test]
    fn a_narrow_card_shows_the_whole_name_of_a_recording() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let name = "live 2027-01-01 05_30_09.mp4";
        let file = dir.path().join(name);
        std::fs::write(&file, "live").unwrap();
        let mut wrong = Vec::new();
        for scale in [1.0, 1.5] {
            for width in (720..=1280).step_by(40) {
                let size = [width as f32 * scale, 640.0 * scale];
                let mut screen = AppScreen::new(&config, size, scale);
                let link = "https://www.youtube.com/watch?v=live";
                let mut row =
                    DownloadItem::new(1, link.into(), "/dl/watch".into(), false, false, None);
                row.status = DownloadStatus::Downloading;
                screen.gui.downloads = vec![row];
                for message in [
                    WorkerToGuiMessage::Saved {
                        id: 1,
                        path: file.to_string_lossy().into(),
                        bytes: 4,
                        kept_existing: None,
                    },
                    WorkerToGuiMessage::Paused { id: 1 },
                ] {
                    screen._to_app.send(message).unwrap();
                }
                let out = screen.settled();
                let at = format!("{width} points at {scale}");
                for text in [
                    name,
                    "Copy URL",
                    "Open",
                    "Show in Folder",
                    "Resume",
                    "Remove",
                ] {
                    let whole = out.shapes.iter().any(|s| match &s.shape {
                        egui::Shape::Text(t) => {
                            t.galley.text() == text
                                && !t.galley.elided
                                && s.clip_rect.contains_rect(t.visual_bounding_rect())
                        }
                        _ => false,
                    });
                    if !whole {
                        wrong.push(format!("{at}: not whole: {text}"));
                    }
                }
                let found = [screen.too_wide(&out), screen.overlaps(&out)].concat();
                wrong.extend(found.iter().map(|w| format!("{at}: {w}")));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_paused_recording_can_be_opened_after_the_app_opens_again() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("live.mp4");
        let link = "https://www.youtube.com/watch?v=live";
        let stopped = |stop| {
            std::fs::write(&file, "live").unwrap();
            let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
            let mut row = DownloadItem::new(1, link.into(), "/dl/watch".into(), false, false, None);
            row.status = DownloadStatus::Downloading;
            row.local = true;
            screen.gui.downloads = vec![row];
            let saved = WorkerToGuiMessage::Saved {
                id: 1,
                path: file.to_string_lossy().into(),
                bytes: 115_725,
                kept_existing: None,
            };
            screen._to_app.send(saved).unwrap();
            screen._to_app.send(stop).unwrap();
            screen.settled();
            let list = dir.path().join(saved::FILE_NAME);
            saved::save(&list, &[screen.gui.downloads[0].saved().unwrap()]).unwrap();
            saved::load(&list).unwrap().remove(0)
        };
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);

        let kept = stopped(WorkerToGuiMessage::Paused { id: 1 });
        screen.gui.downloads = vec![DownloadItem::restored(1, kept.clone())];
        assert!(opens(&mut screen));
        let out = screen.settled();
        assert!(shows(&out, "live.mp4") && shows(&out, &format_bytes(115_725)));
        let card = &screen.gui.downloads[0];
        assert_eq!(card.output_path, file.to_string_lossy());
        // Closed and opened once more, it is the same.
        assert_eq!(card.saved().unwrap(), kept);

        // Gone while the app was closed: nothing to open, and it resumes.
        std::fs::remove_file(&file).unwrap();
        screen.gui.downloads = vec![DownloadItem::restored(1, kept)];
        assert!(!opens(&mut screen));
        screen.gui.resume_download(1);
        let card = &screen.gui.downloads[0];
        assert_eq!(
            (card.output_path.as_str(), card.filename.as_str()),
            ("/dl/watch", "watch")
        );
        assert_eq!(card.saved().unwrap().recording, None);

        // Its link was saved without a secret: it opens, and Resume asks.
        let mut kept = stopped(WorkerToGuiMessage::Paused { id: 1 });
        kept.url = "https://example.com/live?token=***".into();
        screen.gui.downloads = vec![DownloadItem::restored(1, kept.clone())];
        for _ in 0..2 {
            let card = &screen.gui.downloads[0];
            assert_eq!(
                (card.status.clone(), card.error.clone()),
                (DownloadStatus::Paused, None)
            );
            assert_eq!(card.saved().unwrap().recording, kept.recording);
            assert!(opens(&mut screen));
            screen.gui.resume_download(1);
            assert!(screen.gui.link_notices.asks_for_link());
        }

        // A cancelled one comes back as before, without it.
        let kept = stopped(WorkerToGuiMessage::Cancelled { id: 1 });
        assert_eq!(kept.recording, None);
        screen.gui.downloads = vec![DownloadItem::restored(1, kept)];
        assert!(!opens(&mut screen));
    }

    /// A crash right after it must not lose where the recording is.
    #[test]
    fn a_stopped_recording_is_kept_at_once_on_a_slow_disk() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let list = dir.path().join(saved::FILE_NAME);
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let link = "https://www.youtube.com/watch?v=live";
        let mut row = DownloadItem::new(1, link.into(), "/dl/watch".into(), false, false, None);
        row.status = DownloadStatus::Downloading;
        row.local = true;
        screen.gui.downloads = vec![row];
        screen.gui.saved = SavedList::new(Some(list.clone()));
        screen.gui.saved.take_kept().unwrap();
        screen.settled();
        assert_eq!(saved::load(&list).unwrap()[0].recording, None);

        let pause = |screen: &mut AppScreen| {
            // Just written, and slowly: other changes wait.
            screen.gui.saved.took = SAVED_SLOW * 2;
            screen.gui.saved.written_at = Some(Instant::now());
            let paused = WorkerToGuiMessage::Paused { id: 1 };
            screen._to_app.send(paused).unwrap();
            screen.frame();
            screen.gui.saved.finish_writing();
            saved::load(&list).unwrap().remove(0).recording
        };
        // Without a recording it waits.
        assert_eq!(pause(&mut screen), None);
        assert!(!screen.gui.saved.urgent);
        let saved = WorkerToGuiMessage::Saved {
            id: 1,
            path: "/dl/live.mp4".into(),
            bytes: 4,
            kept_existing: None,
        };
        screen._to_app.send(saved).unwrap();
        let kept = pause(&mut screen).expect("kept at once");
        assert_eq!((kept.path.as_str(), kept.bytes), ("/dl/live.mp4", 4));
        assert!(!screen.gui.saved.urgent);
    }

    /// Cancelled while the command of a rule ran, a download has said what
    /// it saved, like a stopped recording.
    #[test]
    fn other_stopped_downloads_have_no_buttons_to_open_them() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.bin");
        std::fs::write(&file, "data").unwrap();
        let path: String = file.to_string_lossy().into();
        let video = "https://www.youtube.com/watch?v=whole";
        for (link, kept_existing) in [
            ("https://e.com/a.bin", Some(false)),
            ("https://e.com/a.bin", None),
            (video, Some(false)),
            (video, Some(true)),
        ] {
            let mut row = DownloadItem::new(1, link.into(), path.clone(), false, false, None);
            row.status = DownloadStatus::Downloading;
            screen.gui.downloads = vec![row];
            let saved = WorkerToGuiMessage::Saved {
                id: 1,
                path: path.clone(),
                bytes: 4,
                kept_existing,
            };
            screen._to_app.send(saved).unwrap();
            let stop = WorkerToGuiMessage::Cancelled { id: 1 };
            screen._to_app.send(stop).unwrap();
            assert!(!opens(&mut screen), "{link} {kept_existing:?}");
        }

        // The same from the list of the daemon.
        let mut info = scheduled_info(unix_now() + 3600);
        info.path = Some(path);
        for (protocol, kept_existing, state, buttons) in [
            (kget::Protocol::Video, None, "paused", true),
            (kget::Protocol::Video, Some(false), "cancelled", false),
            (kget::Protocol::Http, None, "cancelled", false),
        ] {
            info.protocol = protocol;
            info.kept_existing = kept_existing;
            info.state = serde_json::from_value(state.into()).unwrap();
            screen.gui.downloads = vec![DownloadItem::attached(1, &info)];
            assert_eq!(opens(&mut screen), buttons, "{protocol} {kept_existing:?}");
        }
    }

    /// `kget queue add --ytdlp`: the link does not look like one of a video,
    /// and the card comes before there is a file.
    #[test]
    fn a_recording_of_any_site_from_the_daemon_can_be_opened() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("live.mp4");
        std::fs::write(&file, "live").unwrap();
        let mut info = scheduled_info(unix_now() + 3600);
        info.job.url = "https://tv.example.com/channel".into();
        info.state = kget::jobs::DownloadState::Running;
        for (protocol, buttons) in [(kget::Protocol::Video, true), (kget::Protocol::Http, false)] {
            info.protocol = protocol;
            screen.gui.downloads = vec![DownloadItem::attached(1, &info)];
            assert!(!opens(&mut screen));
            let saved = WorkerToGuiMessage::Saved {
                id: 1,
                path: file.to_string_lossy().into(),
                bytes: 4,
                kept_existing: None,
            };
            screen._to_app.send(saved).unwrap();
            let stop = WorkerToGuiMessage::Paused { id: 1 };
            screen._to_app.send(stop).unwrap();
            assert_eq!(opens(&mut screen), buttons, "{protocol}");
        }
    }

    /// A torrent that goes on after a pause or a failure does not show why it
    /// stood still before.
    #[test]
    fn an_old_reason_does_not_come_back_with_the_download() {
        let config = TestConfig::new();
        let mut screen = AppScreen::new(&config, [1280.0, 800.0], 1.0);
        let link = "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=a";
        let mut row = DownloadItem::new(1, link.into(), String::new(), false, false, None);
        row.status = DownloadStatus::Downloading;
        screen.gui.downloads = vec![row];
        let still = kget::events::TorrentStats {
            stall: Some(kget::events::TorrentStall::NoPeers),
            stalled_secs: Some(3725),
            ..Default::default()
        };
        let told = |out: &egui::FullOutput| {
            out.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().starts_with("No peers found yet"),
                _ => false,
            })
        };
        let failed = WorkerToGuiMessage::Error {
            id: 1,
            message: "no".into(),
        };
        for stop in [WorkerToGuiMessage::Paused { id: 1 }, failed] {
            let say = |message| screen._to_app.send(message).unwrap();
            say(WorkerToGuiMessage::TorrentStats {
                id: 1,
                stats: still.clone(),
            });
            assert!(told(&screen.settled()));
            screen._to_app.send(stop).unwrap();
            assert!(!told(&screen.settled()));
            screen
                ._to_app
                .send(WorkerToGuiMessage::Started { id: 1 })
                .unwrap();
            assert!(!told(&screen.settled()));
            assert_eq!(screen.gui.downloads[0].status, DownloadStatus::Downloading);
        }
    }

    /// The short text is whole on the card; the details are for the pointer.
    #[test]
    fn an_error_with_details_shows_its_first_part_whole() {
        let short = "Another download is already saving this file. Nothing was changed. \
                     Try again only if it stops before the end.";
        at_every_size(|screen, at| {
            let mut row = DownloadItem::new(
                1,
                "https://example.com/a.zip".into(),
                "/d/a.zip".into(),
                false,
                false,
                None,
            );
            row.status = DownloadStatus::Downloading;
            screen.gui.downloads = vec![row];
            let message = format!("{short}\n\nAnother KGet (process 42) has /d/a.zip");
            screen
                ._to_app
                .send(WorkerToGuiMessage::Error { id: 1, message })
                .unwrap();
            let out = screen.settled();
            let texts: Vec<&str> = (out.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if !t.galley.elided => Some(t.galley.text()),
                    _ => None,
                })
                .collect();
            let line = format!("Error: {short}");
            assert!(texts.contains(&line.as_str()), "{at}: {texts:?}");
            for what in [line.as_str(), "Copy Error"] {
                let inside = out.shapes.iter().any(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == what => {
                        let rect = t.visual_bounding_rect();
                        rect.right() <= screen.size.x && s.clip_rect.contains_rect(rect)
                    }
                    _ => false,
                });
                assert!(inside, "{at}: {what} does not fit");
            }
            assert!(!texts.iter().any(|t| t.contains("process 42")), "{at}");
            let whole = screen.gui.downloads[0].error.as_deref().unwrap();
            assert!(whole.contains("process 42"));
        });
    }

    /// A screen whose worker is the test, saving into `folder`.
    fn screen_with_worker(
        config: &TestConfig,
        folder: &std::path::Path,
    ) -> (AppScreen, mpsc::Receiver<DownloadCommand>) {
        let mut screen = AppScreen::new(config, [1280.0, 800.0], 1.0);
        let (to_worker, commands) = mpsc::channel();
        screen.gui.download_tx = to_worker;
        screen.gui.output_path = folder.to_string_lossy().into_owned();
        (screen, commands)
    }

    fn started(commands: &mpsc::Receiver<DownloadCommand>) -> Vec<(String, String)> {
        commands
            .try_iter()
            .map(|command| match command {
                DownloadCommand::Start {
                    url, output_path, ..
                } => (url, output_path),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn download_starts_every_file_of_a_pattern() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let (mut screen, commands) = screen_with_worker(&config, dir.path());
        let gui = &mut screen.gui;
        let inside = |name: &str| dir.path().join(name).to_string_lossy().into_owned();

        // One checksum cannot be that of several files.
        gui.url = " https://{a,b}.example/f.zip ".into();
        gui.expected_sha256 = "0".repeat(64);
        gui.start_download();
        assert!(gui.validation_error.as_ref().unwrap().contains("SHA256"));
        assert!(started(&commands).is_empty() && gui.downloads.is_empty());

        gui.expected_sha256.clear();
        gui.tags = "work".into();
        gui.start_download();
        assert_eq!(gui.validation_error, None);
        assert_eq!(
            started(&commands),
            [
                ("https://a.example/f.zip".to_string(), inside("f.zip")),
                ("https://b.example/f.zip".to_string(), inside("f (1).zip")),
            ]
        );
        let cards: Vec<_> = gui.downloads.iter().map(|d| (d.id, &*d.url)).collect();
        assert_eq!(
            cards,
            [
                (1, "https://a.example/f.zip"),
                (2, "https://b.example/f.zip")
            ]
        );
        assert!(gui.downloads.iter().all(|d| d.options.tags == ["work"]));
        assert!(gui.url.is_empty() && gui.tags.is_empty());

        // An escaped link is one file, also after another field was refused.
        gui.url = r"https://a.example/f\[1-2\].zip".into();
        gui.start_at = "nonsense".into();
        gui.start_download();
        assert!(gui.validation_error.is_some() && started(&commands).is_empty());
        assert_eq!(gui.url, r"https://a.example/f\[1-2\].zip");
        gui.start_at.clear();
        gui.start_download();
        let one = started(&commands);
        assert_eq!(one.len(), 1, "{one:?}");
        assert_eq!(one[0].0, "https://a.example/f[1-2].zip");
        assert!(gui.url.is_empty());

        // A pattern the engine refuses starts nothing.
        gui.url = "https://a.example/[1-9:0].zip".into();
        gui.start_download();
        assert!(started(&commands).is_empty());

        // The daemon saves only in its own folder.
        gui.daemon_dir = Some(tempfile::tempdir().unwrap().path().to_path_buf());
        gui.url = "https://a.example/[1-2].zip".into();
        gui.start_download();
        assert!(started(&commands).is_empty() && gui.validation_error.is_some());
    }

    /// 10,000 files is the most a pattern gives: only the cards in sight are
    /// drawn, and the list is as long as with all of them.
    #[test]
    fn only_the_cards_in_sight_are_drawn() {
        let config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let (mut screen, commands) = screen_with_worker(&config, dir.path());
        screen.gui.url = "https://a.example/f[00001-10000].zip".into();
        screen.gui.start_download();
        assert_eq!(started(&commands).len(), 10_000);
        let out = screen.settled();
        let texts = screen.widgets(&out);
        assert!(texts.iter().any(|(t, _)| t == "10000 queued"), "{texts:?}");
        assert!(!texts.iter().any(|(t, _)| t.ends_with(" downloading")));
        let names: Vec<_> = (screen.widgets(&out).into_iter())
            .map(|(text, _)| text)
            .filter(|t| t.starts_with('f') && t.ends_with(".zip"))
            .collect();
        assert_eq!(names[0], "f00001.zip");
        assert!((3..30).contains(&names.len()), "{names:?}");
        assert!(screen.gui.card_heights.len() < 30);
        // Each as wide as the one before it.
        let buttons = screen.widgets(&out).into_iter();
        let ends: Vec<_> = (buttons.filter(|(text, _)| text == "Remove"))
            .map(|(_, x)| x.max)
            .collect();
        assert!(
            ends.len() > 2 && ends.iter().all(|x| *x == ends[0]),
            "{ends:?}"
        );
    }
}
