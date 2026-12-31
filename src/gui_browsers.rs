//! Browser extension section of the Settings tab: connects it without the
//! command line (the counterpart of `kget native-host install|uninstall`).
//! It is not part of the settings form: each button acts at once.

use eframe::egui;
use kget::native_host::extension;
use kget::native_host::install::{self, Browser, InstallOptions, Layout, Registration};
use kget::system_open;
use std::io;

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
    /// Outcome of the last action
    message: Option<Result<String, String>>,
}

impl BrowsersView {
    /// Read the browsers again the next time the section is shown.
    pub fn invalidate(&mut self) {
        self.rows = None;
        self.message = None;
    }

    /// Reads the state of every browser once: on Windows it runs `reg.exe`.
    fn load(&mut self) {
        if self.rows.is_some() {
            return;
        }
        self.rows = Some(match rows() {
            Ok(rows) => rows,
            Err(e) => {
                self.message = Some(Err(e.to_string()));
                Vec::new()
            }
        });
    }

    fn run(&mut self, action: &Action) {
        let result = Layout::resolve().and_then(|layout| perform(action, &layout));
        self.message = Some(result.map_err(|e| e.to_string()));
        self.rows = None;
    }

    /// `daemon`: this window shows the queue of the daemon.
    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors, daemon: bool) {
        self.load();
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
        if let Some(message) = &self.message {
            let (message, color) = match message {
                Ok(m) => (m, c.success),
                Err(e) => (e, c.error),
            };
            ui.add_space(4.0);
            text(ui, message, 12.0, color, false);
        }
        ui.add_space(8.0);
        text(ui, "1. Connect your browser", 12.0, c.text_primary, true);
        ui.scope(|ui| {
            // Buttons near their browser, and clear of the scroll bar.
            ui.set_max_width(520.0);
            for row in self.rows.iter().flatten() {
                action = render_row(ui, c, row).or(action.take());
            }
        });
        ui.add_space(8.0);
        action = self.render_load_steps(ui, c).or(action);
        ui.add_space(8.0);
        let note = if daemon {
            "Downloads sent from a browser run in KGet's background queue. They appear in the \
             extension's popup and in this window."
        } else {
            "Downloads sent from a browser run in KGet's background queue. They appear in the \
             extension's popup, and in this window the next time you open KGet."
        };
        text(ui, note, 11.0, c.text_muted, false);
        if let Some(action) = action {
            self.run(&action);
        }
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

/// Every browser, the installed ones first.
fn rows() -> io::Result<Vec<Row>> {
    let layout = Layout::resolve()?;
    let exe = install::stable_exe()?;
    let mut rows: Vec<Row> = Browser::ALL
        .into_iter()
        .map(|browser| Row {
            browser,
            installed: browser.is_installed(&layout),
            registration: install::registration(browser, &layout, &exe),
        })
        .collect();
    rows.sort_by_key(|r| !r.installed);
    Ok(rows)
}

/// Does `action`; returns what to tell the user.
fn perform(action: &Action, layout: &Layout) -> io::Result<String> {
    match action {
        Action::Connect(browser) => {
            let opts = InstallOptions {
                browsers: vec![*browser],
                extension_ids: Vec::new(),
                exe: install::stable_exe()?,
                only_present: false,
            };
            install::install(&opts, layout)?;
            Ok(format!(
                "{} can now talk to KGet. If you have not added the extension yet, do step 2.",
                browser.label()
            ))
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
                Registration::Other(_) => Some("Use this KGet"),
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
    }
}
