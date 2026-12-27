//! Settings tab of the desktop app: proxy, speed limit, connections, torrent
//! port, the automatic `Referer` and the downloads folder.
//!
//! Everything lives in `config.json`, the file the command line, the daemon
//! and the other frontends read. Saving writes the settings of the tab in one
//! [`kget::Config::set_values`] call, which keeps settings this app does not
//! know; like the Rules tab, it refuses when the file changed outside the app
//! since the tab read it. The proxy password never goes to the file: it is
//! saved in the system keychain, where every download looks for it
//! ([`kget::credentials::fill_proxy_password`]).

use eframe::egui;
use kget::Config;
use kget::config::{ProxyConfig, ProxyType};
use kget::credentials::{self, Keychain};
use serde_json::Value;

use super::Colors;

/// Connections per download, as [`kget::Optimizer`] allows them.
const CONNECTIONS: std::ops::RangeInclusive<usize> = 1..=32;

/// The settings this tab writes, as `config.json` has them. Two of these
/// differing means the file changed outside the tab.
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    proxy_enabled: bool,
    proxy_url: Option<String>,
    proxy_user: Option<String>,
    proxy_type: ProxyType,
    speed_limit: Option<u64>,
    max_connections: usize,
    torrent_port: Option<u16>,
    folder: Option<String>,
    check_updates: bool,
    auto_referer: bool,
    hide_link_secrets: bool,
}

impl Saved {
    /// The proxy as saved (its password is in the keychain).
    fn proxy(&self) -> ProxyConfig {
        ProxyConfig {
            enabled: self.proxy_enabled,
            url: self.proxy_url.clone(),
            username: self.proxy_user.clone(),
            password: None,
            proxy_type: self.proxy_type,
        }
    }

    fn of(config: &Config) -> Self {
        Saved {
            proxy_enabled: config.proxy.enabled,
            proxy_url: config.proxy.url.clone(),
            proxy_user: config.proxy.username.clone(),
            proxy_type: config.proxy.proxy_type,
            speed_limit: config.optimization.speed_limit,
            max_connections: config.optimization.max_connections,
            torrent_port: config.torrent.port,
            folder: config.gui.download_dir.clone(),
            check_updates: config.gui.check_updates,
            auto_referer: config.optimization.auto_referer,
            hide_link_secrets: config.privacy.hide_link_secrets,
        }
    }
}

/// The form as typed.
#[derive(Debug, Clone, PartialEq)]
struct SettingsForm {
    proxy_on: bool,
    proxy_type: ProxyType,
    proxy_host: String,
    proxy_port: String,
    proxy_user: String,
    /// A new password; empty keeps the one in the keychain.
    proxy_password: String,
    /// `2MB`, `500K` (per second); empty = no limit.
    speed_limit: String,
    connections: String,
    /// Empty = the first free one from 6881 to 6889, then any (forwarded
    /// with UPnP). A port set here is the only one used.
    torrent_port: String,
    /// Empty = the default (the daemon's folder, else the OS one).
    folder: String,
    /// Look for a newer KGet once a day (`gui.check_updates`)
    check_updates: bool,
    /// Send the site's own address as `Referer`
    /// (`optimization.auto_referer`)
    auto_referer: bool,
    /// Show and save links without their secrets
    /// (`privacy.hide_link_secrets`)
    hide_link_secrets: bool,
}

/// A proxy URL split for the form; one that does not parse goes whole into
/// the host, so nothing typed elsewhere is lost.
fn split_proxy_url(raw: &str) -> (String, String) {
    let raw = raw.trim();
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    match url::Url::parse(&with_scheme) {
        Ok(url) if url.host_str().is_some() => (
            url.host_str().unwrap_or_default().to_string(),
            url.port().map(|p| p.to_string()).unwrap_or_default(),
        ),
        _ => (raw.to_string(), String::new()),
    }
}

fn scheme(kind: ProxyType) -> &'static str {
    match kind {
        ProxyType::Http => "http",
        ProxyType::Https => "https",
        // DNS resolved by the proxy, as `normalize_proxy_url` does for a
        // bare `host:port`: with `socks5://` names would leak to local DNS.
        ProxyType::Socks5 => "socks5h",
    }
}

fn kind_label(kind: ProxyType) -> &'static str {
    match kind {
        ProxyType::Http => "HTTP",
        ProxyType::Https => "HTTPS",
        ProxyType::Socks5 => "SOCKS5",
    }
}

/// `2 MB/s` style text for a limit, read back by [`kget::rules::parse_size`].
fn limit_text(bytes: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "G"), (1 << 20, "M"), (1 << 10, "K")];
    for (size, unit) in UNITS {
        if bytes >= size && bytes.is_multiple_of(size) {
            return format!("{}{unit}", bytes / size);
        }
    }
    bytes.to_string()
}

/// One setting to write: its path in `config.json` and its value.
type Change = (&'static [&'static str], Value);

impl SettingsForm {
    fn of(config: &Config) -> Self {
        let (proxy_host, proxy_port) = config
            .proxy
            .url
            .as_deref()
            .map(split_proxy_url)
            .unwrap_or_default();
        SettingsForm {
            proxy_on: config.proxy.enabled,
            // A scheme in the URL is what the engine goes by.
            proxy_type: match config.proxy.url.as_deref() {
                Some(url) if url.contains("://") => ProxyType::from_url(url),
                _ => config.proxy.proxy_type,
            },
            proxy_host,
            proxy_port,
            proxy_user: config.proxy.username.clone().unwrap_or_default(),
            proxy_password: String::new(),
            speed_limit: config
                .optimization
                .speed_limit
                .map(limit_text)
                .unwrap_or_default(),
            connections: config.optimization.max_connections.to_string(),
            torrent_port: config
                .torrent
                .port
                .map(|p| p.to_string())
                .unwrap_or_default(),
            folder: config.gui.download_dir.clone().unwrap_or_default(),
            check_updates: config.gui.check_updates,
            auto_referer: config.optimization.auto_referer,
            hide_link_secrets: config.privacy.hide_link_secrets,
        }
    }

    /// The proxy as the form describes it (with the new password, if any).
    fn proxy(&self) -> Result<ProxyConfig, String> {
        let host = self.proxy_host.trim();
        let url = if host.is_empty() {
            if self.proxy_on {
                return Err("Proxy: enter the host".into());
            }
            None
        } else {
            let port: u16 = match self.proxy_port.trim() {
                "" => return Err("Proxy: enter the port".into()),
                p => p
                    .parse()
                    .ok()
                    .filter(|p| *p > 0)
                    .ok_or("Proxy: the port is a number from 1 to 65535")?,
            };
            let host = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]") // IPv6
            } else {
                host.to_string()
            };
            let url = format!("{}://{host}:{port}", scheme(self.proxy_type));
            let parsed = url::Url::parse(&url).map_err(|e| format!("Proxy: {e}"))?;
            // `socks5://` is not a special scheme to the URL parser: no `/` path.
            if !matches!(parsed.path(), "" | "/") || parsed.query().is_some() {
                return Err("Proxy: the host is a name or an address, not a link".into());
            }
            Some(url)
        };
        let user = self.proxy_user.trim();
        Ok(ProxyConfig {
            enabled: self.proxy_on,
            url,
            username: (!user.is_empty()).then(|| user.to_string()),
            password: (!self.proxy_password.is_empty()).then(|| self.proxy_password.clone()),
            proxy_type: self.proxy_type,
        })
    }

    /// The proxy address as typed: type, host, port and user name.
    fn address(&self) -> (ProxyType, &str, &str, &str) {
        (
            self.proxy_type,
            self.proxy_host.trim(),
            self.proxy_port.trim(),
            self.proxy_user.trim(),
        )
    }

    /// What saving this form over `loaded` (made from `saved`) writes, or
    /// what is wrong with it. Only the fields that changed are checked and
    /// written: a proxy URL the form cannot show in full (credentials in
    /// it, `socks5://` on purpose) stays as it is unless the address is
    /// edited.
    fn plan(&self, loaded: &SettingsForm, saved: &Saved) -> Result<Plan, String> {
        let mut changes: Vec<Change> = Vec::new();
        let opt = |v: Option<String>| v.map(Value::from).unwrap_or(Value::Null);

        let address_changed = self.address() != loaded.address();
        if address_changed {
            let proxy = self.proxy()?;
            changes.push((&["proxy", "url"], opt(proxy.url)));
            changes.push((&["proxy", "username"], opt(proxy.username)));
            changes.push((
                &["proxy", "proxy_type"],
                serde_json::to_value(proxy.proxy_type).map_err(|e| e.to_string())?,
            ));
        } else if self.proxy_on && !loaded.proxy_on && saved.proxy_url.is_none() {
            return Err("Proxy: enter the host".into());
        }
        if self.proxy_on != loaded.proxy_on {
            changes.push((&["proxy", "enabled"], self.proxy_on.into()));
        }
        // The password goes under the address it will be used with.
        let password_for = if self.proxy_password.is_empty() {
            None
        } else {
            let mut proxy = if address_changed {
                self.proxy()?
            } else {
                saved.proxy()
            };
            proxy.password = Some(self.proxy_password.clone());
            if credentials::proxy_target(&proxy).is_none() {
                return Err("Proxy: a password needs the host and the user name".into());
            }
            Some(proxy)
        };

        if self.speed_limit.trim() != loaded.speed_limit.trim() {
            let limit = match self.speed_limit.trim() {
                "" | "0" => None,
                text => {
                    let text = text.strip_suffix("/s").unwrap_or(text);
                    match kget::rules::parse_size(text) {
                        Ok(0) => None,
                        Ok(n) => Some(n),
                        Err(_) => {
                            return Err(
                                "Speed limit: a size per second, like 500K or 2MB; empty for none"
                                    .into(),
                            );
                        }
                    }
                }
            };
            changes.push((
                &["optimization", "speed_limit"],
                limit.map(Value::from).unwrap_or(Value::Null),
            ));
        }
        if self.connections.trim() != loaded.connections.trim() {
            let connections: usize = self
                .connections
                .trim()
                .parse()
                .ok()
                .filter(|n| CONNECTIONS.contains(n))
                .ok_or("Connections: a number from 1 to 32")?;
            changes.push((&["optimization", "max_connections"], connections.into()));
        }
        if self.torrent_port.trim() != loaded.torrent_port.trim() {
            let port: Option<u16> = match self.torrent_port.trim() {
                "" => None,
                p => Some(
                    p.parse()
                        .ok()
                        .filter(|p| *p > 0)
                        .ok_or("Torrent port: a number from 1 to 65535; empty for the default")?,
                ),
            };
            changes.push((
                &["torrent", "port"],
                port.map(Value::from).unwrap_or(Value::Null),
            ));
        }
        let folder = self.folder.trim();
        if folder != loaded.folder.trim() {
            if !folder.is_empty()
                && !std::path::Path::new(&kget::utils::expand_tilde(folder)).is_dir()
            {
                return Err("Downloads folder: that folder does not exist".into());
            }
            changes.push((
                &["gui", "download_dir"],
                opt((!folder.is_empty()).then(|| folder.to_string())),
            ));
        }
        if self.check_updates != loaded.check_updates {
            changes.push((&["gui", "check_updates"], self.check_updates.into()));
        }
        if self.auto_referer != loaded.auto_referer {
            changes.push((&["optimization", "auto_referer"], self.auto_referer.into()));
        }
        if self.hide_link_secrets != loaded.hide_link_secrets {
            changes.push((
                &["privacy", "hide_link_secrets"],
                self.hide_link_secrets.into(),
            ));
        }
        Ok(Plan {
            changes,
            password_for,
            address_changed,
        })
    }
}

/// What a save writes.
struct Plan {
    changes: Vec<Change>,
    /// The proxy to save a new password for, with it.
    password_for: Option<ProxyConfig>,
    /// The proxy type, host, port or user name changed.
    address_changed: bool,
}

/// What a save changed, for the rest of the app.
pub(super) struct Applied {
    /// The folder new downloads go to now.
    pub folder: String,
    /// Secrets in links are hidden from now on: the history is cleaned.
    pub cleans_links: bool,
}

/// State of the Settings tab.
pub(super) struct SettingsView {
    /// `config.json` as last read, with the form made from it; `Err` when it
    /// cannot be read.
    loaded: Option<Result<(Saved, SettingsForm), String>>,
    /// The form being edited.
    form: Option<SettingsForm>,
    /// Whether the keychain has a password for the proxy as saved; read
    /// when the tab loads, not on every frame.
    has_password: bool,
    /// The system keychain, opened when first needed (a test sets a mock).
    keychain: Option<Result<Keychain, String>>,
    /// Result of the last save
    notice: Option<(bool, String)>,
    /// Asking before the save that cleans the links in the history
    asks_to_clean: bool,
}

impl SettingsView {
    pub fn new() -> Self {
        Self {
            loaded: None,
            form: None,
            has_password: false,
            keychain: None,
            notice: None,
            asks_to_clean: false,
        }
    }

    /// Read `config.json` again next time (another process may change it),
    /// dropping edits not saved.
    pub fn invalidate(&mut self) {
        self.loaded = None;
        self.form = None;
        self.asks_to_clean = false;
    }

    fn keychain(&mut self) -> Result<&Keychain, String> {
        let k = self
            .keychain
            .get_or_insert_with(|| Keychain::system().map_err(|e| e.to_string()));
        k.as_ref().map_err(|e| e.clone())
    }

    fn load(&mut self) {
        if self.loaded.is_some() {
            return;
        }
        let loaded = Config::load().map_err(|e| e.to_string());
        self.has_password = match &loaded {
            Ok(config) => match credentials::proxy_target(&config.proxy) {
                Some(target) => self
                    .keychain()
                    .ok()
                    .and_then(|k| k.get(&target).ok())
                    .flatten()
                    .is_some(),
                None => false,
            },
            Err(_) => false,
        };
        self.loaded = Some(loaded.map(|c| (Saved::of(&c), SettingsForm::of(&c))));
        self.form = None;
    }

    /// Save the form. Returns what changed, or `None` (the notice says why).
    fn save(&mut self) -> Option<Applied> {
        self.load();
        let (shown, form) = match (&self.loaded, &self.form) {
            (Some(Ok((saved, loaded_form))), form) => {
                (saved.clone(), form.clone().unwrap_or(loaded_form.clone()))
            }
            (Some(Err(e)), _) => {
                self.notice = Some((false, format!("Not saved: {e}")));
                return None;
            }
            (None, _) => return None,
        };
        let loaded_form = match &self.loaded {
            Some(Ok((_, f))) => f.clone(),
            _ => return None,
        };
        let plan = match form.plan(&loaded_form, &shown) {
            Ok(plan) => plan,
            Err(e) => {
                self.notice = Some((false, e));
                return None;
            }
        };
        match Config::load() {
            Ok(now) if Saved::of(&now) != shown => {
                self.invalidate();
                self.notice = Some((
                    false,
                    "The settings changed outside KGet; reloaded them. Make your change again."
                        .into(),
                ));
                return None;
            }
            Ok(_) => {}
            Err(e) => {
                self.notice = Some((false, format!("Not saved: {e}")));
                return None;
            }
        }
        // The password first: if the keychain refuses it, nothing changes.
        let mut done = "Settings saved.".to_string();
        if let Some(proxy) = &plan.password_for {
            let stored = self.keychain().and_then(|k| {
                credentials::store_proxy_password_in(proxy, k).map_err(|e| e.to_string())
            });
            if let Err(e) = stored {
                self.notice = Some((
                    false,
                    format!("Not saved: the keychain refused the password ({e})"),
                ));
                return None;
            }
            done = "Settings saved; the proxy password is in the system keychain.".into();
        } else if plan.address_changed && self.has_password {
            // Downloads look for the password under the new address.
            done = "Settings saved. Type the proxy password again: the saved one is for the \
                    previous proxy address or user."
                .into();
        }
        let refs: Vec<(&[&str], Value)> =
            plan.changes.iter().map(|(k, v)| (*k, v.clone())).collect();
        if let Err(e) = Config::set_values(&refs) {
            let password = if plan.password_for.is_some() {
                " The new proxy password is already in the keychain."
            } else {
                ""
            };
            self.notice = Some((false, format!("Not saved: {e}.{password}")));
            return None;
        }
        self.invalidate();
        self.load();
        self.notice = Some((true, done));
        let folder = match &self.loaded {
            Some(Ok(_)) => Config::load().map(|c| c.gui_download_dir()).ok(),
            _ => None,
        }?;
        Some(Applied {
            folder: folder.to_string_lossy().into_owned(),
            cleans_links: form.hide_link_secrets && !loaded_form.hide_link_secrets,
        })
    }

    /// Draw the tab. Returns what a save changed.
    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors, daemon: bool) -> Option<Applied> {
        self.load();
        let base = match &self.loaded {
            Some(Ok((_, form))) => form.clone(),
            Some(Err(e)) => {
                ui.label(
                    egui::RichText::new(format!("Cannot read config.json: {e}")).color(c.error),
                );
                ui.label("Fix the file (or run `kget --config`) and open this tab again.");
                return None;
            }
            None => return None,
        };
        let mut form = self.form.clone().unwrap_or_else(|| base.clone());
        let mut applied = None;

        ui.label(
            egui::RichText::new("Settings")
                .size(18.0)
                .strong()
                .color(c.text_primary),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new("Saved in config.json, which the command line reads too.")
                .size(11.0)
                .color(c.text_muted),
        );
        if daemon {
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Downloads go through the KGet daemon: Save also makes it reread \
                     config.json, and the downloads it starts next use these settings.",
                )
                .size(11.0)
                .color(c.warning),
            );
        }
        ui.add_space(10.0);

        let section = |ui: &mut egui::Ui, title: &str| {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(title)
                    .size(13.0)
                    .strong()
                    .color(c.text_primary),
            );
            ui.add_space(4.0);
        };

        section(ui, "Proxy");
        ui.checkbox(&mut form.proxy_on, "Download through a proxy");
        egui::Grid::new("settings_proxy")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Type");
                egui::ComboBox::from_id_salt("proxy_type")
                    .selected_text(kind_label(form.proxy_type))
                    .show_ui(ui, |ui| {
                        for kind in [ProxyType::Http, ProxyType::Https, ProxyType::Socks5] {
                            ui.selectable_value(&mut form.proxy_type, kind, kind_label(kind));
                        }
                    });
                ui.end_row();
                ui.label("Host");
                ui.add(
                    egui::TextEdit::singleline(&mut form.proxy_host)
                        .hint_text("proxy.example.com")
                        .desired_width(260.0),
                );
                ui.end_row();
                ui.label("Port");
                ui.add(
                    egui::TextEdit::singleline(&mut form.proxy_port)
                        .hint_text("3128")
                        .desired_width(80.0),
                );
                ui.end_row();
                ui.label("User name");
                ui.add(
                    egui::TextEdit::singleline(&mut form.proxy_user)
                        .hint_text("optional")
                        .desired_width(200.0),
                );
                ui.end_row();
                ui.label("Password");
                let moved = form.address() != base.address();
                ui.add(
                    egui::TextEdit::singleline(&mut form.proxy_password)
                        .password(true)
                        .hint_text(if self.has_password && moved {
                            "type it again for this proxy"
                        } else if self.has_password {
                            "saved in the keychain; type to replace"
                        } else {
                            "optional; saved in the keychain"
                        })
                        .desired_width(260.0),
                );
                ui.end_row();
            });

        section(ui, "Speed");
        egui::Grid::new("settings_speed")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Speed limit");
                ui.add(
                    egui::TextEdit::singleline(&mut form.speed_limit)
                        .hint_text("no limit (e.g. 2MB)")
                        .desired_width(140.0),
                )
                .on_hover_text("Per second, for each download: 500K, 2MB, 1.5G");
                ui.end_row();
                ui.label("Connections");
                ui.add(
                    egui::TextEdit::singleline(&mut form.connections)
                        .hint_text("4")
                        .desired_width(60.0),
                )
                .on_hover_text("Parallel connections of a turbo download, from 1 to 32");
                ui.end_row();
            });

        section(ui, "Torrent");
        egui::Grid::new("settings_torrent")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                ui.label("Listening port");
                ui.add(
                    egui::TextEdit::singleline(&mut form.torrent_port)
                        .hint_text("automatic")
                        .desired_width(120.0),
                )
                .on_hover_text(
                    "Empty: the first free port from 6881 to 6889, then any free one. A port set \
                     here is the only one used, so torrents run one at a time.",
                );
                ui.end_row();
            });

        section(ui, "Downloads folder");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut form.folder)
                    .hint_text("default: the Downloads folder")
                    .desired_width(320.0),
            );
            if ui.button("Browse…").clicked() {
                let start = if form.folder.trim().is_empty() {
                    Config::load()
                        .map(|c| c.gui_download_dir())
                        .unwrap_or_default()
                } else {
                    std::path::PathBuf::from(kget::utils::expand_tilde(form.folder.trim()))
                };
                if let Some(path) = rfd::FileDialog::new().set_directory(start).pick_folder() {
                    form.folder = path.to_string_lossy().into_owned();
                }
            }
        });

        section(ui, "Privacy");
        ui.checkbox(&mut form.auto_referer, "Send Referer automatically");
        ui.label(
            egui::RichText::new(
                "Tells a site that the download comes from its own address. Some sites refuse \
                 downloads without it.",
            )
            .size(11.0)
            .color(c.text_muted),
        );
        ui.add_space(4.0);
        ui.checkbox(&mut form.hide_link_secrets, "Hide secrets in links");
        ui.label(
            egui::RichText::new(
                "Shows and saves *** in place of a token, key or password in a link, so that \
                 nobody who reads the history can use it. The cost: such a file cannot be \
                 downloaded again from the history; you copy its link from the site again. \
                 Turning it off keeps new links whole, and does not bring back the old ones.",
            )
            .size(11.0)
            .color(c.text_muted),
        );

        section(ui, "Updates");
        ui.checkbox(
            &mut form.check_updates,
            "Look for a new version of KGet once a day",
        )
        .on_hover_text(
            "Asks GitHub for the latest release when the app opens, at most once a day, and \
             shows a notice with its link",
        );

        ui.add_space(14.0);
        let edited = form != base;
        ui.horizontal(|ui| {
            if ui.add_enabled(edited, egui::Button::new("Save")).clicked() {
                self.form = Some(form.clone());
                // There is no way back from the cleaning.
                if form.hide_link_secrets && !base.hide_link_secrets {
                    self.asks_to_clean = true;
                } else {
                    applied = self.save();
                }
            } else if ui
                .add_enabled(edited, egui::Button::new("Revert"))
                .clicked()
            {
                self.form = None;
                self.notice = None;
            } else {
                self.form = edited.then(|| form.clone());
            }
        });
        if let Some((ok, text)) = &self.notice {
            ui.add_space(6.0);
            ui.label(egui::RichText::new(text).size(12.0).color(if *ok {
                c.success
            } else {
                c.error
            }));
        }
        if self.asks_to_clean {
            match ask_to_clean(ui.ctx(), c) {
                Some(true) => {
                    self.asks_to_clean = false;
                    applied = self.save();
                }
                Some(false) => self.asks_to_clean = false,
                None => {}
            }
        }
        applied
    }
}

/// Before hiding secrets is turned on; true to go on. Cancel, Escape or a
/// click outside leave everything as it is; nothing behind it can be clicked.
fn ask_to_clean(ctx: &egui::Context, c: &Colors) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("hide_link_secrets")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.heading("Hide Secrets in Links?");
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(
                "This also removes the secrets from the links already in the history, now. \
                 It cannot be undone: to download one of those files again, you need its \
                 link from the site.",
            )
            .color(c.text_primary),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Hide and Clean").clicked() {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    answer.or(modal.should_close().then_some(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// What the tests type in the proxy password field; the fake proxy only
    /// checks that it arrives.
    const PROXY_FIXTURE: &str = "xyz";

    fn config_dir() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
        let lock = super::super::TEST_CONFIG_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        kget::config::set_config_dir_override(Some(dir.path().join("config")));
        std::fs::create_dir_all(Config::path().unwrap().parent().unwrap()).unwrap();
        (lock, dir)
    }

    fn view() -> SettingsView {
        let mut view = SettingsView::new();
        view.keychain = Some(Ok(Keychain::mock()));
        view
    }

    /// The form as loaded, changed by `edit`, and saved.
    fn save_with(view: &mut SettingsView, edit: impl FnOnce(&mut SettingsForm)) -> Option<Applied> {
        view.load();
        let mut form = match &view.loaded {
            Some(Ok((_, form))) => form.clone(),
            other => panic!("not loaded: {:?}", other.as_ref().map(|r| r.is_ok())),
        };
        edit(&mut form);
        view.form = Some(form);
        view.save()
    }

    /// A proxy that answers 200 with `body` and records each request's head.
    fn proxy_server(
        body: &'static [u8],
    ) -> (
        std::net::SocketAddr,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&head).into_owned());
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        (addr, seen)
    }

    #[test]
    fn a_proxy_set_in_the_app_is_used_by_downloads() {
        let (_lock, dir) = config_dir();
        // A setting this app does not know stays in the file.
        std::fs::write(Config::path().unwrap(), r#"{"future_setting": 7}"#).unwrap();
        let (addr, seen) = proxy_server(b"through the proxy");

        let mut view = view();
        let applied = save_with(&mut view, |f| {
            f.proxy_on = true;
            f.proxy_type = ProxyType::Http;
            f.proxy_host = addr.ip().to_string();
            f.proxy_port = addr.port().to_string();
            f.proxy_user = "me".into();
            f.proxy_password = PROXY_FIXTURE.into();
        });
        assert!(applied.is_some(), "{:?}", view.notice);
        let (ok, notice) = view.notice.clone().unwrap();
        assert!(ok && notice.contains("keychain"), "{notice}");

        // The file has the proxy, never the password.
        let text = std::fs::read_to_string(Config::path().unwrap()).unwrap();
        assert!(!text.contains(PROXY_FIXTURE), "{text}");
        let raw: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(raw["future_setting"], 7);
        let config = Config::load().unwrap();
        assert!(config.proxy.enabled);
        assert_eq!(
            config.proxy.url.as_deref(),
            Some(format!("http://{addr}").as_str())
        );
        assert_eq!(config.proxy.username.as_deref(), Some("me"));
        // The keychain has it, and the tab says so when it opens again.
        assert!(view.has_password);
        let mut proxy = config.proxy.clone();
        let keychain = view.keychain().unwrap().clone();
        assert!(credentials::fill_proxy_password_from(&mut proxy, &keychain));
        assert_eq!(proxy.password.as_deref(), Some(PROXY_FIXTURE));

        // A download with these settings goes through the proxy, signed in.
        let out = dir.path().join("file.txt");
        let options = kget::DownloadOptions {
            quiet_mode: true,
            output_path: Some(out.to_string_lossy().into_owned()),
            retries: 1,
            ..Default::default()
        };
        kget::download(
            "http://example.invalid/file.txt",
            proxy,
            kget::Optimizer::new(),
            options,
            None,
        )
        .unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"through the proxy");
        let seen = seen.lock().unwrap().clone();
        let head = seen
            .iter()
            .find(|h| h.starts_with("GET http://example.invalid/file.txt"))
            .unwrap_or_else(|| panic!("the download did not use the proxy: {seen:?}"));
        // base64("me:xyz")
        assert!(
            head.to_ascii_lowercase()
                .contains("proxy-authorization: basic bwu6ehl6"),
            "{head}"
        );
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn the_update_check_is_switched_off_and_on() {
        let (_lock, _dir) = config_dir();
        let mut view = view();
        assert!(Config::load().unwrap().gui.check_updates, "on by default");
        save_with(&mut view, |f| f.check_updates = false).unwrap();
        let config = Config::load().unwrap();
        assert!(!config.gui.check_updates);
        assert!(!SettingsForm::of(&config).check_updates);
        // Nothing else was written.
        assert_eq!(
            config.optimization.max_connections,
            Config::default().optimization.max_connections
        );
        save_with(&mut view, |f| f.check_updates = true).unwrap();
        assert!(Config::load().unwrap().gui.check_updates);
    }

    /// The switch reaches the next download as in the app: saved, then sent
    /// to the queue as `ConfigChanged`.
    #[test]
    fn switching_the_referer_off_reaches_the_next_download() {
        use kget::app::{DownloadCommand, WorkerToGuiMessage};
        let (_lock, dir) = config_dir();
        let (addr, seen) = proxy_server(b"data");
        let config = Config::load().unwrap();
        assert!(SettingsForm::of(&config).auto_referer, "on by default");
        let (tx, rx) = std::sync::mpsc::channel();
        let (status_tx, status) = std::sync::mpsc::channel();
        kget::app::spawn_download_worker_with_manager(
            kget::jobs::JobManager::new(config),
            rx,
            status_tx,
        );
        let download = |id: u64| {
            tx.send(DownloadCommand::Start {
                id,
                url: format!("http://{addr}/{id}.bin"),
                output_path: dir.path().to_string_lossy().into_owned(),
                is_advanced: false,
                verify_iso: false,
                expected_sha256: None,
                scheduled_at: None,
                options: Default::default(),
            })
            .unwrap();
            loop {
                match status.recv_timeout(std::time::Duration::from_secs(20)) {
                    Ok(WorkerToGuiMessage::Completed { id: done, .. }) if done == id => break,
                    Ok(WorkerToGuiMessage::Error { message, .. }) => panic!("{message}"),
                    Ok(_) => {}
                    Err(e) => panic!("download {id} did not finish: {e}"),
                }
            }
            let heads = seen.lock().unwrap().clone();
            let get = format!("GET /{id}.bin ");
            let head = heads.iter().find(|h| h.starts_with(&get)).unwrap();
            head.to_ascii_lowercase()
                .contains(&format!("\r\nreferer: http://{addr}/\r\n"))
        };

        assert!(download(1), "sent by default");
        let mut view = view();
        for (id, on) in [(2, false), (3, true)] {
            save_with(&mut view, |f| f.auto_referer = on).unwrap();
            let config = Config::load().unwrap();
            assert_eq!(config.optimization.auto_referer, on);
            assert_eq!(SettingsForm::of(&config).auto_referer, on);
            tx.send(DownloadCommand::ConfigChanged {
                config: Box::new(config),
            })
            .unwrap();
            assert_eq!(download(id), on, "download {id}");
        }

        // Changed in a terminal while the tab is open: not overwritten.
        Config::set_value(&["optimization", "auto_referer"], false.into()).unwrap();
        assert!(save_with(&mut view, |f| f.connections = "8".into()).is_none());
        assert!(!Config::load().unwrap().optimization.auto_referer);
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn hiding_link_secrets_is_asked_before_it_cleans() {
        use kget::queue::{DownloadHistory, EntryStatus, HistoryEntry};
        let (_lock, _dir) = config_dir();
        let mut view = view();
        let off = save_with(&mut view, |f| {
            assert!(f.hide_link_secrets, "on by default");
            f.hide_link_secrets = false;
        });
        assert!(!off.unwrap().cleans_links);
        let entry = HistoryEntry::new("https://example.com/a.zip?token=abc", ".", None);
        DownloadHistory::append(entry, EntryStatus::Completed, None).unwrap();
        let url = || DownloadHistory::load().entries()[0].url.clone();
        assert!(url().ends_with("token=abc"));

        // Every click finds its button by the text drawn.
        let ctx = egui::Context::default();
        let click = |view: &mut SettingsView, text: &str| {
            let mut events = Vec::new();
            let mut applied = None;
            for step in 0..6 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900.0, 1200.0),
                    )),
                    events: std::mem::take(&mut events),
                    ..Default::default()
                };
                let out = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        applied = view.show(ui, &Colors::light(), false).or(applied.take());
                    });
                });
                let at = out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                });
                if step == 2 || step == 3 {
                    let pos = at.unwrap_or_else(|| panic!("no {text:?} drawn"));
                    events.push(egui::Event::PointerMoved(pos));
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: step == 2,
                        modifiers: Default::default(),
                    });
                }
            }
            applied
        };
        click(&mut view, "Hide secrets in links");
        assert!(click(&mut view, "Save").is_none());
        assert!(view.asks_to_clean);
        assert!(click(&mut view, "Cancel").is_none());
        assert!(!Config::load().unwrap().privacy.hide_link_secrets);
        assert!(url().ends_with("token=abc"), "nothing is cleaned");

        // What is behind the question does not take the click.
        click(&mut view, "Save");
        assert!(view.asks_to_clean);
        assert!(click(&mut view, "Revert").is_none());
        assert!(view.form.is_some(), "the change is still there");
        assert!(!view.asks_to_clean, "a click outside is Cancel");
        assert!(url().ends_with("token=abc"));

        click(&mut view, "Save");
        let applied = click(&mut view, "Hide and Clean").expect("saved");
        assert!(applied.cleans_links);
        assert!(Config::load().unwrap().privacy.hide_link_secrets);
        assert!(url().ends_with("token=***"));
    }

    #[test]
    fn the_chosen_folder_and_limits_survive_a_restart() {
        let (_lock, dir) = config_dir();
        let folder = dir.path().join("my downloads");
        std::fs::create_dir(&folder).unwrap();
        let mut view = view();
        let applied = save_with(&mut view, |f| {
            f.folder = folder.to_string_lossy().into_owned();
            f.speed_limit = "2MB".into();
            f.connections = "8".into();
            f.torrent_port = "51413".into();
        })
        .unwrap();
        assert_eq!(std::path::PathBuf::from(&applied.folder), folder);

        // What the next start reads.
        let config = Config::load().unwrap();
        assert_eq!(config.gui_download_dir(), folder);
        assert_eq!(
            super::super::start_folder(&config),
            folder.to_string_lossy()
        );
        assert_eq!(config.optimization.speed_limit, Some(2 * 1024 * 1024));
        assert_eq!(config.optimization.max_connections, 8);
        assert_eq!(config.torrent.port, Some(51413));
        assert!(!config.proxy.enabled);
        // The form shows them as typed.
        let form = SettingsForm::of(&config);
        assert_eq!(form.speed_limit, "2M");
        assert_eq!(form.connections, "8");

        // Clearing them goes back to the defaults.
        save_with(&mut view, |f| {
            f.folder.clear();
            f.speed_limit.clear();
            f.torrent_port.clear();
        })
        .unwrap();
        let config = Config::load().unwrap();
        assert_eq!(config.gui.download_dir, None);
        assert_eq!(config.optimization.speed_limit, None);
        assert_eq!(config.torrent.port, None);

        // A folder that is gone falls back to the default at start.
        let mut gone = config.clone();
        gone.gui.download_dir = Some(dir.path().join("gone").to_string_lossy().into_owned());
        assert_ne!(
            super::super::start_folder(&gone),
            dir.path().join("gone").to_string_lossy()
        );
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn a_change_made_outside_the_app_is_not_overwritten() {
        let (_lock, _dir) = config_dir();
        let mut view = view();
        view.load();
        // `kget --save-config` in a terminal while the tab is open.
        Config::set_value(&["optimization", "max_connections"], 16.into()).unwrap();
        let mut form = SettingsForm::of(&Config::default());
        form.speed_limit = "1M".into();
        view.form = Some(form);
        assert!(view.save().is_none());
        let (ok, notice) = view.notice.clone().unwrap();
        assert!(!ok && notice.contains("changed outside KGet"), "{notice}");
        let config = Config::load().unwrap();
        assert_eq!(config.optimization.max_connections, 16);
        assert_eq!(config.optimization.speed_limit, None, "nothing was written");
        // Reloaded: the next save keeps the outside change.
        assert!(save_with(&mut view, |f| f.speed_limit = "1M".into()).is_some());
        let config = Config::load().unwrap();
        assert_eq!(config.optimization.max_connections, 16);
        assert_eq!(config.optimization.speed_limit, Some(1024 * 1024));

        // An invalid file is never overwritten.
        std::fs::write(Config::path().unwrap(), "{ not json").unwrap();
        view.invalidate();
        assert!(save_with_raw(&mut view).is_none());
        assert_eq!(
            std::fs::read_to_string(Config::path().unwrap()).unwrap(),
            "{ not json"
        );
        kget::config::set_config_dir_override(None);
    }

    fn save_with_raw(view: &mut SettingsView) -> Option<Applied> {
        view.form = Some(SettingsForm::of(&Config::default()));
        view.save()
    }

    #[test]
    fn the_form_refuses_what_the_engine_would_not_take() {
        let base = SettingsForm::of(&Config::default());
        let err = |edit: &dyn Fn(&mut SettingsForm)| {
            let mut f = base.clone();
            edit(&mut f);
            f.plan(&base, &Saved::of(&Config::default()))
                .err()
                .unwrap_or_default()
        };
        assert!(err(&|f| f.proxy_on = true).contains("host"));
        assert!(
            err(&|f| {
                f.proxy_on = true;
                f.proxy_host = "p".into();
            })
            .contains("port")
        );
        assert!(
            err(&|f| {
                f.proxy_host = "p".into();
                f.proxy_port = "70000".into();
            })
            .contains("1 to 65535")
        );
        assert!(
            err(&|f| {
                f.proxy_host = "p/x?y".into();
                f.proxy_port = "8".into();
            })
            .starts_with("Proxy")
        );
        assert!(err(&|f| f.proxy_password = "pw".into()).contains("password"));
        assert!(err(&|f| f.speed_limit = "fast".into()).starts_with("Speed limit"));
        assert!(err(&|f| f.connections = "0".into()).starts_with("Connections"));
        assert!(err(&|f| f.connections = "33".into()).starts_with("Connections"));
        assert!(err(&|f| f.torrent_port = "0".into()).starts_with("Torrent port"));
        assert!(err(&|f| f.folder = "/no/such/folder/kget".into()).starts_with("Downloads folder"));

        // SOCKS5 and IPv6 hosts make proxy URLs the engine reads back.
        let mut f = base.clone();
        f.proxy_on = true;
        f.proxy_type = ProxyType::Socks5;
        f.proxy_host = "::1".into();
        f.proxy_port = "1080".into();
        f.speed_limit = "500K/s".into();
        let proxy = f.proxy().unwrap();
        // socks5h: the proxy resolves names, so none leak to local DNS.
        assert_eq!(proxy.url.as_deref(), Some("socks5h://[::1]:1080"));
        assert!(f.plan(&base, &Saved::of(&Config::default())).is_ok());
        assert_eq!(
            split_proxy_url(proxy.url.as_deref().unwrap()),
            ("[::1]".into(), "1080".into())
        );
        // A URL the form cannot split stays whole in the host field.
        assert_eq!(
            split_proxy_url("::bad::"),
            ("::bad::".into(), String::new())
        );
    }

    #[test]
    fn the_tab_draws_without_a_window() {
        let (_lock, _dir) = config_dir();
        let mut view = view();
        let ctx = egui::Context::default();
        let c = Colors::for_mode(true);
        for daemon in [false, true] {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert!(view.show(ui, &c, daemon).is_none());
                });
            });
        }
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn saving_one_setting_leaves_a_proxy_the_form_cannot_show_alone() {
        let (_lock, _dir) = config_dir();
        // Credentials inside the URL, and a scheme that disagrees with
        // proxy_type (the scheme is what the engine uses).
        for (url, kind, shown) in [
            ("http://u:p@h:3128", "Http", ProxyType::Http),
            ("socks5h://s.example:1080", "Http", ProxyType::Socks5),
            ("socks5://s.example:1080", "Socks5", ProxyType::Socks5),
        ] {
            let file = serde_json::json!({
                "proxy": {"enabled": true, "url": url, "proxy_type": kind}
            });
            std::fs::write(Config::path().unwrap(), file.to_string()).unwrap();
            let mut view = view();
            view.load();
            let form = match &view.loaded {
                Some(Ok((_, form))) => form.clone(),
                _ => panic!("not loaded"),
            };
            assert_eq!(form.proxy_type, shown, "{url}");

            assert!(save_with(&mut view, |f| f.speed_limit = "1M".into()).is_some());
            let raw: Value =
                serde_json::from_str(&std::fs::read_to_string(Config::path().unwrap()).unwrap())
                    .unwrap();
            assert_eq!(raw["proxy"]["url"], url, "{url}");
            assert_eq!(raw["proxy"]["proxy_type"], kind, "{url}");
            assert_eq!(raw["proxy"]["enabled"], true, "{url}");

            // Turning it off writes only that, so turning it on brings it back.
            assert!(save_with(&mut view, |f| f.proxy_on = false).is_some());
            let config = Config::load().unwrap();
            assert!(!config.proxy.enabled);
            assert_eq!(config.proxy.url.as_deref(), Some(url));
        }
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn a_socks5_proxy_edited_in_the_app_resolves_names_through_the_proxy() {
        let (_lock, _dir) = config_dir();
        // `kget --proxy h:1080 --proxy-type socks5 --save-config`
        let file = r#"{"proxy": {"enabled": true, "url": "h:1080", "proxy_type": "Socks5"}}"#;
        std::fs::write(Config::path().unwrap(), file).unwrap();
        let mut view = view();
        assert!(save_with(&mut view, |f| f.proxy_port = "1081".into()).is_some());
        let config = Config::load().unwrap();
        let url = config.proxy.url.clone().unwrap();
        assert_eq!(url, "socks5h://h:1081");
        // What the HTTP client gets, as for the bare `h:1080` before.
        assert_eq!(
            kget::http::normalize_proxy_url(&url, config.proxy.proxy_type),
            kget::http::normalize_proxy_url("h:1081", ProxyType::Socks5)
        );
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn the_password_follows_the_proxy_address() {
        let (_lock, _dir) = config_dir();
        let file = r#"{"proxy": {"enabled": true, "url": "socks5://p.example:1080",
                       "username": "me", "proxy_type": "Socks5"}}"#;
        std::fs::write(Config::path().unwrap(), file).unwrap();
        let mut view = view();

        // A password typed with the address unchanged goes under the address
        // as saved (`socks5://`, not the `socks5h://` the form would write).
        assert!(save_with(&mut view, |f| f.proxy_password = "pw1".into()).is_some());
        let keychain = view.keychain().unwrap().clone();
        let mut proxy = Config::load().unwrap().proxy;
        assert_eq!(proxy.url.as_deref(), Some("socks5://p.example:1080"));
        assert!(credentials::fill_proxy_password_from(&mut proxy, &keychain));
        assert_eq!(proxy.password.as_deref(), Some("pw1"));
        assert!(view.has_password);

        // A new host without a password: the old one would not be found,
        // and the tab says so.
        assert!(save_with(&mut view, |f| f.proxy_host = "q.example".into()).is_some());
        let (ok, notice) = view.notice.clone().unwrap();
        assert!(
            ok && notice.contains("Type the proxy password again"),
            "{notice}"
        );
        let mut proxy = Config::load().unwrap().proxy;
        assert_eq!(proxy.url.as_deref(), Some("socks5h://q.example:1080"));
        assert!(!credentials::fill_proxy_password_from(
            &mut proxy, &keychain
        ));
        assert!(!view.has_password);

        // Typed again, downloads find it.
        assert!(save_with(&mut view, |f| f.proxy_password = "pw2".into()).is_some());
        let mut proxy = Config::load().unwrap().proxy;
        assert!(credentials::fill_proxy_password_from(&mut proxy, &keychain));
        assert_eq!(proxy.password.as_deref(), Some("pw2"));
        kget::config::set_config_dir_override(None);
    }
}
