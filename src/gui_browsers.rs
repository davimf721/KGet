//! Browser extension section of the Settings tab: connects it without the
//! command line (the counterpart of `kget native-host install|uninstall`).
//! It is not part of the settings form: each button acts at once.

use eframe::egui;
use kget::native_host::extension;
use kget::native_host::install::{self, Browser, InstallOptions, Layout, Registration};
use kget::system_open;
use std::io;
use std::path::Path;

use super::{Colors, KGetGui};

struct Row {
    browser: Browser,
    installed: bool,
    registration: Registration,
}

enum Action {
    Connect(Browser),
    Disconnect(Browser),
    OpenFolder,
    CopyFolder,
    CopyPage(Browser),
}

/// The section; `rows` is read again after [`BrowsersView::invalidate`].
#[derive(Default)]
pub struct BrowsersView {
    rows: Option<Vec<Row>>,
    /// Order of the rows while Settings is open: connecting a browser can
    /// make it count as installed, and a second click must not land on
    /// another one.
    order: Vec<Browser>,
    /// Outcome of the last Connect or Disconnect
    connected: Option<Result<String, String>>,
    /// Outcome of the last button of step 2
    copied: Option<Result<String, String>>,
    /// Tallest the section was, kept so that the page never gets shorter and
    /// scrolls the rows away from the pointer
    height: f32,
}

impl BrowsersView {
    /// Read the browsers again the next time the section is shown.
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    /// Reads the state of every browser once.
    fn load(&mut self) {
        if self.rows.is_some() {
            return;
        }
        let rows = Layout::resolve()
            .and_then(|layout| Ok(rows(&layout, &install::stable_exe()?, &mut self.order)));
        self.rows = Some(rows.unwrap_or_else(|e| {
            self.connected = Some(Err(e.to_string()));
            Vec::new()
        }));
    }

    fn run(&mut self, action: &Action) {
        let result = Layout::resolve().and_then(|layout| perform(action, &layout));
        let result = Some(result.map_err(|e| e.to_string()));
        match action {
            Action::Connect(_) | Action::Disconnect(_) => self.connected = result,
            _ => self.copied = result,
        }
        self.rows = None;
    }

    /// `daemon`: this window shows the queue of the daemon.
    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors, daemon: bool) {
        self.load();
        let drawn = ui.scope(|ui| self.contents(ui, c, daemon));
        let height = drawn.response.rect.height();
        ui.add_space((self.height - height).max(0.0));
        self.height = self.height.max(height);
        if let Some(action) = drawn.inner {
            self.run(&action);
        }
    }

    fn contents(&self, ui: &mut egui::Ui, c: &Colors, daemon: bool) -> Option<Action> {
        let mut action = None;
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        text(ui, "Browser extension", 13.0, c.text_primary, true);
        ui.add_space(4.0);
        text(
            ui,
            "Adds \"Download with KGet\" to the browser's right-click menu, and can take over its \
             downloads. The buttons here act at once, without Save.",
            11.0,
            c.text_muted,
            false,
        );
        ui.add_space(8.0);
        text(ui, "1. Connect your browser", 12.0, c.text_primary, true);
        text(
            ui,
            "All the browsers start the same KGet: connecting one to this KGet also moves the \
             ones connected to another.",
            11.0,
            c.text_muted,
            false,
        );
        ui.scope(|ui| {
            // Buttons near their browser, and clear of the scroll bar.
            ui.set_max_width(520.0);
            for row in self.rows.iter().flatten() {
                action = render_row(ui, c, row).or(action.take());
            }
        });
        // Below the rows, which stay where they are.
        outcome(ui, c, &self.connected);
        ui.add_space(8.0);
        action = self.render_load_steps(ui, c).or(action);
        outcome(ui, c, &self.copied);
        ui.add_space(8.0);
        let note = if daemon {
            "Downloads sent from a browser run in KGet's background queue. They appear in the \
             extension's popup and in this window."
        } else {
            "Downloads sent from a browser run in KGet's background queue. They appear in the \
             extension's popup, and in this window the next time you open KGet."
        };
        text(ui, note, 11.0, c.text_muted, false);
        action
    }

    fn render_load_steps(&self, ui: &mut egui::Ui, c: &Colors) -> Option<Action> {
        let mut action = None;
        text(ui, "2. Add the extension", 12.0, c.text_primary, true);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Copy folder path").clicked() {
                action = Some(Action::CopyFolder);
            }
            if ui.button("Open folder").clicked() {
                action = Some(Action::OpenFolder);
            }
        });
        let connected: Vec<Browser> = self
            .rows
            .iter()
            .flatten()
            .filter(|r| r.registration != Registration::Missing)
            .map(|r| r.browser)
            .collect();
        if connected.is_empty() {
            text(
                ui,
                "Connect a browser to see its steps.",
                12.0,
                c.text_muted,
                false,
            );
        }
        for browser in connected {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                text(ui, browser.label(), 12.0, c.text_primary, true);
                if ui
                    .small_button(format!("Copy {}", browser.extensions_page()))
                    .clicked()
                {
                    action = Some(Action::CopyPage(browser));
                }
            });
            let steps = if browser.is_firefox() {
                "Open that address, click \"Load Temporary Add-on\" and pick manifest.json in the folder. Firefox removes it when it closes."
            } else {
                "Open that address, turn on Developer mode, click \"Load unpacked\" and choose the folder."
            };
            text(ui, steps, 12.0, c.text_secondary, false);
        }
        action
    }
}

/// Every browser, in `order`; an empty one is filled, installed ones first.
fn rows(layout: &Layout, exe: &Path, order: &mut Vec<Browser>) -> Vec<Row> {
    if order.is_empty() {
        order.extend(Browser::ALL);
        order.sort_by_key(|b| !b.is_installed(layout));
    }
    order
        .iter()
        .map(|&browser| Row {
            browser,
            installed: browser.is_installed(layout),
            registration: install::registration(browser, layout, exe),
        })
        .collect()
}

/// Does `action`; returns what to tell the user.
fn perform(action: &Action, layout: &Layout) -> io::Result<String> {
    match action {
        Action::Connect(browser) => {
            let exe = install::stable_exe()?;
            let state = |b: Browser| install::registration(b, layout, &exe);
            let elsewhere: Vec<Browser> = Browser::ALL
                .into_iter()
                .filter(|b| b != browser)
                .filter(|b| matches!(state(*b), Registration::Other(_) | Registration::Gone(_)))
                .collect();
            let opts = InstallOptions {
                browsers: vec![*browser],
                extension_ids: Vec::new(),
                exe: exe.clone(),
                only_present: false,
            };
            install::install(&opts, layout)?;
            let moved: Vec<&str> = elsewhere
                .into_iter()
                .filter(|b| state(*b) == Registration::Current)
                .map(Browser::label)
                .collect();
            let mut message = format!("{} can now talk to KGet.", browser.label());
            if !moved.is_empty() {
                message += &format!(" Also moved to this KGet: {}.", moved.join(", "));
            }
            Ok(message + " If you have not added the extension yet, do step 2.")
        }
        Action::Disconnect(browser) => {
            install::uninstall(&[*browser], layout)?;
            Ok(format!("{} is disconnected from KGet.", browser.label()))
        }
        Action::OpenFolder => {
            let dir = extension::default_dir()?;
            extension::export(&dir)?;
            system_open::open(system_open::Action::Open, dir.as_os_str())?;
            Ok("Opened the extension folder.".into())
        }
        Action::CopyFolder => {
            let dir = extension::default_dir()?;
            extension::export(&dir)?;
            KGetGui::copy_to_clipboard(&dir.to_string_lossy());
            Ok(format!("Copied {}", dir.display()))
        }
        Action::CopyPage(browser) => {
            let page = browser.extensions_page();
            KGetGui::copy_to_clipboard(page);
            Ok(format!(
                "Copied {page}. Paste it in the {} address bar.",
                browser.label()
            ))
        }
    }
}

fn render_row(ui: &mut egui::Ui, c: &Colors, row: &Row) -> Option<Action> {
    let mut action = None;
    let (status, color) = match &row.registration {
        Registration::Current => ("Connected".to_string(), c.success),
        Registration::Other(exe) => (format!("Connected to {}", exe.display()), c.warning),
        Registration::Gone(exe) => (format!("No longer there: {}", exe.display()), c.error),
        Registration::Missing if row.installed => ("Not connected".to_string(), c.text_muted),
        Registration::Missing => ("Not found on this computer".to_string(), c.text_muted),
    };
    ui.horizontal(|ui| {
        // The height of the buttons, so that the name is level with them.
        ui.set_min_height(28.0);
        let (dot, _) = ui.allocate_exact_size(egui::vec2(14.0, 8.0), egui::Sense::hover());
        ui.painter_at(dot).circle_filled(dot.center(), 4.0, color);
        text(ui, row.browser.label(), 13.0, c.text_primary, false);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if row.registration != Registration::Missing && ui.button("Disconnect").clicked() {
                action = Some(Action::Disconnect(row.browser));
            }
            let connect = match &row.registration {
                Registration::Missing => Some("Connect"),
                Registration::Other(_) | Registration::Gone(_) => Some("Use this KGet"),
                Registration::Current => None,
            };
            if let Some(label) = connect
                && ui.button(label).clicked()
            {
                action = Some(Action::Connect(row.browser));
            }
            ui.add(
                egui::Label::new(egui::RichText::new(&status).size(11.0).color(c.text_muted))
                    .truncate(),
            )
            .on_hover_text(&status);
        });
    });
    action
}

fn outcome(ui: &mut egui::Ui, c: &Colors, result: &Option<Result<String, String>>) {
    let (message, color) = match result {
        Some(Ok(m)) => (m, c.success),
        Some(Err(e)) => (e, c.error),
        None => return,
    };
    ui.add_space(4.0);
    text(ui, message, 12.0, color, false);
}

fn text(ui: &mut egui::Ui, text: &str, size: f32, color: egui::Color32, strong: bool) {
    let text = egui::RichText::new(text).size(size).color(color);
    ui.label(if strong { text.strong() } else { text });
}

#[cfg(test)]
mod tests {
    use super::super::TestConfig;
    use super::*;

    #[test]
    fn connect_and_disconnect_one_browser() {
        let _config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        // With `override_dir` the registry is never touched.
        let layout = Layout {
            os: install::Os::current(),
            home: root.clone(),
            config_home: root.clone(),
            support_dir: root.clone(),
            override_dir: Some(root),
        };
        let exe = install::stable_exe().unwrap();
        let state = |b| install::registration(b, &layout, &exe);

        perform(&Action::Connect(Browser::Edge), &layout).unwrap();
        assert_eq!(state(Browser::Edge), Registration::Current);
        assert_eq!(state(Browser::Chrome), Registration::Missing);

        perform(&Action::Disconnect(Browser::Edge), &layout).unwrap();
        assert_eq!(state(Browser::Edge), Registration::Missing);

        // Every browser shares the launcher, and the message says who moved.
        let other = dir.path().join("other-kget");
        std::fs::write(&other, "").unwrap();
        let opts = InstallOptions {
            browsers: vec![Browser::Chrome],
            extension_ids: Vec::new(),
            exe: other.clone(),
            only_present: false,
        };
        install::install(&opts, &layout).unwrap();
        assert_eq!(state(Browser::Chrome), Registration::Other(other));
        let message = perform(&Action::Connect(Browser::Edge), &layout).unwrap();
        assert_eq!(state(Browser::Chrome), Registration::Current);
        assert!(message.contains("moved to this KGet: Chrome."), "{message}");
        let message = perform(&Action::Connect(Browser::Edge), &layout).unwrap();
        assert!(!message.contains("moved"), "{message}");
    }

    #[test]
    fn the_browsers_keep_their_order_after_a_click() {
        let _config = TestConfig::new();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        // On Linux a browser counts as installed once its folder is there.
        let layout = Layout {
            os: install::Os::Linux,
            home: root.clone(),
            config_home: root.clone(),
            support_dir: root.join("support"),
            override_dir: None,
        };
        let exe = install::stable_exe().unwrap();
        std::fs::create_dir(root.join("microsoft-edge")).unwrap();
        let mut order = Vec::new();
        let mut names = || -> Vec<Browser> {
            let rows = rows(&layout, &exe, &mut order);
            rows.iter().map(|r| r.browser).collect()
        };
        let before = names();
        assert_eq!(before[0], Browser::Edge, "installed ones first");
        perform(&Action::Connect(Browser::Firefox), &layout).unwrap();
        assert!(Browser::Firefox.is_installed(&layout));
        assert_eq!(names(), before);
    }
}
