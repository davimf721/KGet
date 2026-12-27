//! "Log in" window: user name and password for a download whose server
//! refused the login ([`WorkerToGuiMessage::LoginRequired`]).
//!
//! The password can be saved in the system keychain
//! ([`kget::credentials`]), under the same target the CLI uses
//! (`ftp://user@host`), so `kget --credentials add` and the app share
//! saved passwords. Users with a saved password on that server are offered
//! first; leaving the password empty uses the saved one. A new password is
//! saved only once the server accepts it (see [`LoginOutcome::Submit`]).
//!
//! [`WorkerToGuiMessage::LoginRequired`]: kget::app::WorkerToGuiMessage::LoginRequired

use eframe::egui;
use kget::app::Login;
use kget::credentials::{Keychain, Target};

use super::Colors;

/// What the user did in the window.
pub enum LoginOutcome {
    /// Start the download again with `login`; once the server accepts it,
    /// save `save` (target and password) in the keychain.
    Submit {
        id: u64,
        login: Login,
        save: Option<(Target, String)>,
    },
    /// Closed without logging in.
    Cancel,
}

/// A password to save in the keychain once the server accepts it.
#[derive(Clone)]
pub struct PendingSave {
    pub target: Target,
    secret: String,
}

impl std::fmt::Debug for PendingSave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PendingSave({})", self.target)
    }
}

impl PendingSave {
    pub fn new(target: Target, secret: String) -> Self {
        Self { target, secret }
    }

    /// Save it in `keychain`.
    pub fn store(&self, keychain: &Keychain) -> Result<(), String> {
        keychain
            .store(&self.target, &self.secret)
            .map_err(|e| e.to_string())
    }
}

pub struct LoginDialog {
    /// The download that needs the login
    pub id: u64,
    url: String,
    /// `scheme://host[:port]`, shown to the user
    server: String,
    user: String,
    password: String,
    save: bool,
    keychain: Option<Keychain>,
    /// Users with a password saved for this server
    saved_users: Vec<String>,
    error: Option<String>,
    focus_pending: bool,
}

impl LoginDialog {
    /// The window for download `id` of `url`. `keychain` is `None` when no
    /// keychain can be used (saving is then off).
    pub fn open(id: u64, url: &str, keychain: Option<Keychain>) -> Self {
        let parsed = url::Url::parse(url).ok();
        let server = parsed
            .as_ref()
            .map(|u| {
                let host = u.host_str().unwrap_or_default();
                match u.port() {
                    Some(port) => format!("{}://{host}:{port}", u.scheme()),
                    None => format!("{}://{host}", u.scheme()),
                }
            })
            .unwrap_or_else(|| url.to_string());
        let mut dialog = Self {
            id,
            url: url.to_string(),
            server,
            user: String::new(),
            password: String::new(),
            save: false,
            keychain,
            saved_users: Vec::new(),
            error: None,
            focus_pending: true,
        };
        dialog.saved_users = dialog.find_saved_users();
        let in_url = parsed
            .map(|u| {
                urlencoding::decode(u.username())
                    .unwrap_or_default()
                    .into_owned()
            })
            .unwrap_or_default();
        dialog.user = if in_url.is_empty() {
            dialog.saved_users.first().cloned().unwrap_or_default()
        } else {
            in_url
        };
        dialog
    }

    /// Keychain target of `user` on this server (`ftp://user@host`).
    fn target_for(&self, user: &str) -> Option<Target> {
        let mut url = url::Url::parse(&self.url).ok()?;
        // As `Login::apply` puts it in the job's URL.
        url.set_username(&urlencoding::encode(user)).ok()?;
        Target::from_url(url.as_str())
    }

    fn find_saved_users(&self) -> Vec<String> {
        let (Some(keychain), Some(probe)) = (&self.keychain, self.target_for("probe")) else {
            return Vec::new();
        };
        // "scheme://user@host[:port]": same scheme and host, any user.
        let Some((scheme, host)) = probe
            .as_str()
            .split_once("://")
            .and_then(|(scheme, rest)| Some((scheme, rest.rsplit_once('@')?.1)))
        else {
            return Vec::new();
        };
        let prefix = format!("{scheme}://");
        keychain
            .list()
            .unwrap_or_default()
            .iter()
            .filter_map(|t| {
                let (user, at) = t.as_str().strip_prefix(&prefix)?.rsplit_once('@')?;
                (at == host).then(|| urlencoding::decode(user).unwrap_or_default().into_owned())
            })
            .collect()
    }

    /// A password for the current user is in the keychain.
    fn has_saved(&self) -> bool {
        self.saved_users.iter().any(|u| *u == self.user.trim())
    }

    /// Check the fields and build the outcome (or set an error).
    fn submit(&mut self) -> Option<LoginOutcome> {
        let user = self.user.trim().to_string();
        if user.is_empty() {
            self.error = Some("Type a user name.".into());
            return None;
        }
        let typed = !self.password.is_empty();
        let password = if typed {
            self.password.clone()
        } else {
            let saved = self
                .target_for(&user)
                .zip(self.keychain.as_ref())
                .and_then(|(t, k)| k.get(&t).ok().flatten());
            match saved {
                Some(saved) => saved,
                None => {
                    self.error = Some("Type the password.".into());
                    return None;
                }
            }
        };
        let save = (self.save && typed && self.keychain.is_some())
            .then(|| self.target_for(&user))
            .flatten()
            .map(|target| (target, password.clone()));
        Some(LoginOutcome::Submit {
            id: self.id,
            login: Login { user, password },
            save,
        })
    }

    /// Draw the window; `Some` once the user logs in or closes it.
    pub fn show(&mut self, ctx: &egui::Context, c: &Colors) -> Option<LoginOutcome> {
        let mut open = true;
        let mut outcome = None;
        egui::Window::new("Log In")
            .collapsible(false)
            .resizable(false)
            .default_width(380.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!(
                    "{} asks for a user name and password.",
                    self.server
                ));
                ui.add_space(8.0);
                let mut enter = false;
                egui::Grid::new("login_fields")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("User name");
                        let user =
                            ui.add(egui::TextEdit::singleline(&mut self.user).desired_width(240.0));
                        if std::mem::take(&mut self.focus_pending) {
                            user.request_focus();
                        }
                        ui.end_row();
                        ui.label("Password");
                        let password = ui.add(
                            egui::TextEdit::singleline(&mut self.password)
                                .password(true)
                                .desired_width(240.0),
                        );
                        enter =
                            password.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.end_row();
                    });
                if self.has_saved() && self.password.is_empty() {
                    ui.label(
                        egui::RichText::new(
                            "Leave the password empty to use the one saved in the keychain.",
                        )
                        .size(11.0)
                        .color(c.text_muted),
                    );
                }
                ui.add_space(4.0);
                ui.add_enabled_ui(self.keychain.is_some(), |ui| {
                    ui.checkbox(&mut self.save, "Save the password in the system keychain")
                        .on_disabled_hover_text("No system keychain is available.");
                });
                if let Some(error) = &self.error {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(error.as_str()).color(c.error));
                }
                ui.add_space(10.0);
                // In a row: alone, this layout takes all the height there is.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Log In").clicked() || enter {
                            outcome = self.submit();
                        }
                        if ui.button("Cancel").clicked() {
                            outcome = Some(LoginOutcome::Cancel);
                        }
                    });
                });
            });
        if !open {
            outcome = Some(LoginOutcome::Cancel);
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Neutral stand-ins for passwords.
    const SAVED_FIXTURE: &str = "kge-100-saved-fixture";
    const TYPED_FIXTURE: &str = "kge-100-typed-fixture";

    fn submitted(outcome: Option<LoginOutcome>) -> (Login, Option<(Target, String)>) {
        match outcome {
            Some(LoginOutcome::Submit { login, save, .. }) => (login, save),
            _ => panic!("expected a login"),
        }
    }

    #[test]
    fn a_password_saved_for_the_server_is_offered_and_used() {
        let keychain = Keychain::mock();
        let saved = Target::parse("ftp://alice@files.example.com:2121").unwrap();
        keychain.store(&saved, SAVED_FIXTURE).unwrap();
        // Another server and another scheme do not count.
        keychain
            .store(&Target::parse("ftp://bob@other.example.com").unwrap(), "x")
            .unwrap();
        keychain
            .store(
                &Target::parse("sftp://carol@files.example.com:2121").unwrap(),
                "x",
            )
            .unwrap();

        let mut dialog = LoginDialog::open(3, "ftp://files.example.com:2121/a.iso", Some(keychain));
        assert_eq!(dialog.server, "ftp://files.example.com:2121");
        assert_eq!(dialog.saved_users, vec!["alice".to_string()]);
        assert_eq!(dialog.user, "alice");
        assert!(dialog.has_saved());

        let (login, save) = submitted(dialog.submit());
        assert_eq!(login.user, "alice");
        assert_eq!(login.password, SAVED_FIXTURE);
        assert!(
            save.is_none(),
            "an unchanged saved password is not saved again"
        );
    }

    #[test]
    fn a_typed_password_is_saved_only_when_asked_and_with_a_keychain() {
        let mut dialog = LoginDialog::open(1, "https://example.com/a.iso", Some(Keychain::mock()));
        assert!(dialog.user.is_empty());
        assert!(dialog.submit().is_none());
        assert!(dialog.error.is_some());

        dialog.user = " dave ".into();
        assert!(dialog.submit().is_none(), "no password typed or saved");
        dialog.password = TYPED_FIXTURE.into();
        let (login, save) = submitted(dialog.submit());
        assert_eq!(login.user, "dave");
        assert!(save.is_none());

        dialog.save = true;
        let (_, save) = submitted(dialog.submit());
        let (target, secret) = save.unwrap();
        assert_eq!(target.as_str(), "https://dave@example.com");
        assert_eq!(secret, TYPED_FIXTURE);

        // A user name a URL must encode gets the target the job's URL gives.
        dialog.user = "al%41ce@corp".into();
        let (login, save) = submitted(dialog.submit());
        assert_eq!(login.user, "al%41ce@corp");
        assert_eq!(
            save.unwrap().0.as_str(),
            "https://al%2541ce%40corp@example.com"
        );

        // Without a keychain nothing is saved, whatever the box says.
        let mut dialog = LoginDialog::open(1, "sftp://erin@host.example.com/a", None);
        assert_eq!(dialog.user, "erin");
        dialog.password = TYPED_FIXTURE.into();
        dialog.save = true;
        let (_, save) = submitted(dialog.submit());
        assert!(save.is_none());
    }
}
