//! `kget update`: install the latest release the same way KGet was
//! installed (KGE-118).
//!
//! 1. [`detect`] works out how this copy was installed from where its
//!    executable is (Homebrew's `Cellar`, Scoop's `apps`, `.cargo/bin`, an
//!    AppImage, `KGet.app`, `Program Files`) and, on Linux, which package
//!    owns it (`dpkg -S`, `pacman -Qo`).
//! 2. [`plan`] turns that into [`Step`]s: run the package manager, or
//!    download a release file and put it in place.
//! 3. [`execute`] runs the steps. Every downloaded file is checked against
//!    the release's `SHA256SUMS-X.Y.Z.txt` before it is used.
//!
//! When the copy is not one KGet installed (an AppImage or a `.app` of
//! another program, a build in `target/`, Nix, an rpm package), detection
//! returns [`Install::Unmanaged`] and nothing is replaced.
//!
//! On Windows a running executable cannot be replaced or removed, so the
//! package managers (Scoop, winget, cargo) and the `.msi` are started in
//! their own window and `kget update` exits right away. The `.msi` (also
//! through winget) is not started while another `kget` or `kget-gui` of the
//! same installation is open: Windows Installer would close it. A standalone
//! `kget.exe` is renamed to `kget.exe.old` (or `kget.exe.old.N` when that
//! one is still in use, for example by the tray app; all are removed by the
//! next `kget update`) and the new one takes its name. Every file is
//! downloaded and checked before the first one is replaced, and `kget-gui`
//! is replaced before `kget`.
//!
//! Under `KGET_TEST`, no package manager, installer or `hdiutil` is run,
//! no server other than GitHub's release downloads is accepted unless
//! `KGET_UPDATE_URL` is set, and a file is replaced only when it is the one
//! [`EXE_ENV`] names (or the `kget-gui` next to it): a test never changes
//! the binary that runs it.
//!
//! The macOS app updates itself through `app_update.rs`, which gets the new
//! app ready while the old one is open and swaps them after it quits.

use crate::app_update::OldDaemon;
use crate::config::ProxyConfig;
use crate::update::{LatestRelease, ReleaseAsset, UpdateError};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Replaces the path of the running executable (tests).
pub const EXE_ENV: &str = "KGET_UPDATE_EXE";
/// The only place release files are downloaded from, unless `KGET_TEST`
/// is set and `KGET_UPDATE_URL` points at a test server.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/davimf721/KGet/releases/download/";
/// Homebrew formula of the tap.
pub const BREW_FORMULA: &str = "davimf721/kget/kget";
/// winget package identifier.
pub const WINGET_ID: &str = "davimf721.KGet";
/// `CFBundleIdentifier` of the macOS app.
pub const APP_BUNDLE_ID: &str = "com.davimf721.kget";

/// How this copy of KGet was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// `brew install`, with the Homebrew prefix (`/opt/homebrew`)
    Homebrew { prefix: PathBuf },
    /// `scoop install kget`; `global` for `scoop install -g` (all users)
    Scoop { global: bool },
    /// The `.msi`, directly or through winget
    Msi,
    /// `cargo install Kget`, with the directory of `cargo`
    Cargo { bin_dir: PathBuf },
    /// The `.deb` package
    Deb,
    /// A pacman package (the AUR)
    Pacman,
    /// An AppImage, with the path of the `.AppImage` file
    AppImage { path: PathBuf },
    /// The macOS app, with the path of `KGet.app`
    MacApp { bundle: PathBuf },
    /// A binary copied by hand (release `.tar.gz`, `.zip` or `.exe`)
    Standalone { exe: PathBuf },
    /// A copy KGet must not replace (inside another program's AppImage or
    /// app, a build in `target/`, Nix, rpm); `reason` says what to do
    Unmanaged { exe: PathBuf, reason: String },
}

impl fmt::Display for Install {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Install::Homebrew { .. } => write!(f, "Homebrew"),
            Install::Scoop { global: false } => write!(f, "Scoop"),
            Install::Scoop { global: true } => write!(f, "Scoop (global)"),
            Install::Msi => write!(f, "the Windows installer (.msi or winget)"),
            Install::Cargo { .. } => write!(f, "cargo install"),
            Install::Deb => write!(f, "the .deb package"),
            Install::Pacman => write!(f, "a pacman package (AUR)"),
            Install::AppImage { path } => write!(f, "an AppImage ({})", path.display()),
            Install::MacApp { bundle } => write!(f, "the macOS app ({})", bundle.display()),
            Install::Standalone { exe } => write!(f, "a standalone binary ({})", exe.display()),
            Install::Unmanaged { exe, .. } => {
                write!(f, "a copy kget update does not manage ({})", exe.display())
            }
        }
    }
}

/// Package that owns a file, as the Linux package manager reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Dpkg,
    Pacman,
    Rpm,
}

/// Facts about the running copy that [`detect`] needs.
#[derive(Debug, Clone)]
pub struct Probe {
    /// The executable, links resolved
    pub exe: PathBuf,
    /// `APPIMAGE`, set by the AppImage runtime. Every process started from
    /// an AppImage inherits it (the terminal of an editor shipped as one),
    /// so it only counts when `exe` is under `appdir`.
    pub appimage: Option<PathBuf>,
    /// `APPDIR`, where the AppImage runtime mounted the image
    pub appdir: Option<PathBuf>,
    /// Scoop roots from `SCOOP` and `SCOOP_GLOBAL` (`true` for the global
    /// one), for Scoop installed somewhere other than a `scoop` folder
    pub scoop_roots: Vec<(PathBuf, bool)>,
    /// `$CARGO_HOME/bin` (default `~/.cargo/bin`)
    pub cargo_bin: Option<PathBuf>,
    /// `windows`, `macos`, `linux`, ...
    pub os: &'static str,
}

impl Probe {
    /// The running process.
    pub fn current() -> std::io::Result<Self> {
        let exe = match std::env::var_os(EXE_ENV).filter(|v| !v.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()?,
        };
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        let cargo_bin = std::env::var_os("CARGO_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".cargo")))
            .map(|c| c.join("bin"));
        let var = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let scoop_roots = [("SCOOP", false), ("SCOOP_GLOBAL", true)]
            .into_iter()
            .filter_map(|(name, global)| var(name).map(|p| (p, global)))
            .collect();
        Ok(Self {
            exe,
            appimage: var("APPIMAGE"),
            appdir: var("APPDIR").map(|d| std::fs::canonicalize(&d).unwrap_or(d)),
            scoop_roots,
            cargo_bin,
            os: std::env::consts::OS,
        })
    }
}

/// How the copy described by `probe` was installed. `owner` asks the Linux
/// package manager who owns a file (see [`package_owner`]).
pub fn detect(probe: &Probe, owner: impl Fn(&Path) -> Option<Owner>) -> Install {
    let exe = &probe.exe;
    let unmanaged = |reason: String| Install::Unmanaged {
        exe: exe.clone(),
        reason,
    };
    // APPIMAGE alone is not enough: a kget started from the terminal of
    // another AppImage (an editor) inherits it, and replacing that file
    // would overwrite the other program.
    if let (Some(path), Some(dir)) = (&probe.appimage, &probe.appdir)
        && exe.starts_with(dir)
    {
        return Install::AppImage { path: path.clone() };
    }
    // Compare with forward slashes and, on Windows, without case.
    let mut text = exe.to_string_lossy().replace('\\', "/");
    if probe.os == "windows" {
        // `canonicalize` gives `\\?\C:\...`.
        text = text.trim_start_matches("//?/").to_lowercase();
    }
    if probe.os != "windows" && text.starts_with("/nix/store/") {
        return unmanaged(
            "KGet comes from Nix: update it with Nix (for example nix profile upgrade)".into(),
        );
    }
    if let Some(i) = text.find("/Cellar/kget/") {
        return Install::Homebrew {
            prefix: PathBuf::from(&text[..i]),
        };
    }
    if let Some(i) = text.find(".app/Contents/MacOS/") {
        let bundle = PathBuf::from(&text[..i + ".app".len()]);
        if !is_kget_app(&bundle) {
            return unmanaged(format!(
                "kget runs from inside {}, which is not the KGet app: update that program instead",
                bundle.display()
            ));
        }
        return Install::MacApp { bundle };
    }
    if probe.os == "windows" {
        for (root, global) in &probe.scoop_roots {
            let mut root = root.to_string_lossy().replace('\\', "/").to_lowercase();
            if !root.ends_with('/') {
                root.push('/');
            }
            if text.starts_with(&format!("{root}apps/kget/")) {
                return Install::Scoop { global: *global };
            }
        }
        if text.contains("/scoop/apps/kget/") {
            return Install::Scoop {
                global: text.contains("/programdata/scoop/"),
            };
        }
        if text.contains("/program files/kget/") || text.contains("/program files (x86)/kget/") {
            return Install::Msi;
        }
    }
    if let (Some(bin), Some(dir)) = (&probe.cargo_bin, exe.parent())
        && same_dir(bin, dir)
    {
        return Install::Cargo {
            bin_dir: bin.clone(),
        };
    }
    if built_from_source(&text) {
        return unmanaged(format!(
            "{} was built from source: update it with git pull and cargo build --release",
            exe.display()
        ));
    }
    if probe.os == "linux" {
        match owner(exe) {
            Some(Owner::Dpkg) => return Install::Deb,
            Some(Owner::Pacman) => return Install::Pacman,
            Some(Owner::Rpm) => {
                return unmanaged(
                    "kget belongs to an rpm package: update it with your package manager \
                     (for example dnf upgrade kget or zypper update kget)"
                        .into(),
                );
            }
            None => {}
        }
    }
    Install::Standalone { exe: exe.clone() }
}

/// Is the executable at `path` (with `/` separators) in a cargo build
/// folder (`target/release`, `target/debug`, `target/<triple>/release`)?
pub(crate) fn built_from_source(path: &str) -> bool {
    let mut names: Vec<_> = path.split('/').map(str::to_lowercase).collect();
    names.pop();
    names.iter().rposition(|n| n == "target").is_some_and(|i| {
        names[i + 1..]
            .iter()
            .any(|n| n == "release" || n == "debug")
    })
}

/// Is `bundle` the KGet app? Its `Info.plist` must name
/// [`APP_BUNDLE_ID`] and it must have the `KGet` executable. A binary
/// plist counts as not KGet's (the app ships an XML one).
pub fn is_kget_app(bundle: &Path) -> bool {
    let contents = bundle.join("Contents");
    if !contents.join("MacOS/KGet").is_file() {
        return false;
    }
    let Ok(plist) = std::fs::read_to_string(contents.join("Info.plist")) else {
        return false;
    };
    plist_string(&plist, "CFBundleIdentifier").as_deref() == Some(APP_BUNDLE_ID)
}

/// The `<string>` value after `<key>key</key>` in an XML plist.
fn plist_string(xml: &str, key: &str) -> Option<String> {
    let after = &xml[xml.find(&format!("<key>{key}</key>"))?..];
    let start = after.find("<string>")? + "<string>".len();
    let end = after[start..].find("</string>")?;
    // Only whitespace may separate the key from its value.
    let between = &after[format!("<key>{key}</key>").len()..start - "<string>".len()];
    between
        .trim()
        .is_empty()
        .then(|| after[start..start + end].trim().to_string())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let a = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let b = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    a == b
}

/// Which Linux package manager owns `path`, if any (runs `dpkg -S`,
/// `pacman -Qqo` and `rpm -qf`, without a shell, output discarded).
pub fn package_owner(path: &Path) -> Option<Owner> {
    let quiet = |program: &str, args: &[&std::ffi::OsStr]| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    if quiet("dpkg", &["-S".as_ref(), path.as_os_str()]) {
        return Some(Owner::Dpkg);
    }
    if quiet("pacman", &["-Qqo".as_ref(), path.as_os_str()]) {
        return Some(Owner::Pacman);
    }
    if quiet("rpm", &["-qf".as_ref(), path.as_os_str()]) {
        return Some(Owner::Rpm);
    }
    None
}

/// One thing [`execute`] does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Run a program and wait for it (`brew upgrade`, `sudo apt-get`)
    Run { program: String, args: Vec<String> },
    /// Windows: start a program in its own window, then exit, so it can
    /// replace the running `kget.exe`
    RunAfterExit { program: String, args: Vec<String> },
    /// winget when it knows the package, else download and start the .msi
    WingetOrMsi { asset: String },
    /// Download a release file and put it at `target` (an executable or
    /// an AppImage)
    Replace { asset: String, target: PathBuf },
    /// Download the .deb and install it with `sudo apt-get install`
    InstallDeb { asset: String },
    /// Download the DMG and replace `KGet.app` with the app inside it
    ReplaceApp { asset: String, bundle: PathBuf },
    /// Nothing KGet can do itself: tell the user what to run
    Manual(String),
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Run { program, args } => write!(f, "run: {program} {}", args.join(" ")),
            Step::RunAfterExit { program, args } => {
                write!(f, "start in a new window: {program} {}", args.join(" "))
            }
            Step::WingetOrMsi { asset } => write!(
                f,
                "winget upgrade --id {WINGET_ID} -e, or download and run {asset}"
            ),
            Step::Replace { asset, target } => {
                write!(f, "download {asset} and replace {}", target.display())
            }
            Step::InstallDeb { asset } => {
                write!(
                    f,
                    "download {asset} and run: sudo apt-get install -y ./{asset}"
                )
            }
            Step::ReplaceApp { asset, bundle } => {
                write!(f, "download {asset} and replace {}", bundle.display())
            }
            Step::Manual(m) => write!(f, "{m}"),
        }
    }
}

/// Release name of the CPU (`x64`, `arm64`), as in the file names.
fn arch_name(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" => Some("x64"),
        "aarch64" => Some("arm64"),
        _ => None,
    }
}

/// Release file of the `kget` executable for this system, or `None` when
/// the release has none.
pub fn binary_asset(version: &str, os: &str, arch: &str, static_build: bool) -> Option<String> {
    let a = arch_name(arch)?;
    match (os, a) {
        ("macos", _) => Some(format!("kget-{version}-macos-{a}")),
        ("linux", "x64") if static_build => Some(format!("kget-{version}-linux-x64-static")),
        ("linux", _) => Some(format!("kget-{version}-linux-{a}")),
        ("windows", "x64") => Some(format!("kget-{version}-windows-x64.exe")),
        _ => None,
    }
}

/// Release file of the `kget-gui` executable for this system, if any.
pub fn gui_asset(version: &str, os: &str, arch: &str) -> Option<String> {
    match (os, arch) {
        ("linux", "x86_64") => Some(format!("kget-{version}-linux-x64-gui")),
        ("windows", "x86_64") => Some(format!("kget-{version}-windows-x64-gui.exe")),
        _ => None,
    }
}

/// The steps that update `install` to `version` on `os`/`arch`.
/// `static_build` is true for the static (musl) Linux binary.
pub fn plan(
    install: &Install,
    version: &str,
    os: &str,
    arch: &str,
    static_build: bool,
) -> Vec<Step> {
    let windows = os == "windows";
    let manual_download = || {
        Step::Manual(format!(
            "The release has no file for this system ({os}, {arch}): download it from \
             {DOWNLOAD_PREFIX}v{version}/"
        ))
    };
    match install {
        Install::Homebrew { prefix } => vec![Step::Run {
            program: prefix.join("bin/brew").to_string_lossy().into_owned(),
            args: vec!["upgrade".into(), BREW_FORMULA.into()],
        }],
        // A global install needs an administrator terminal.
        Install::Scoop { global: true } => vec![Step::Manual(
            "KGet was installed with Scoop for all users: run scoop update -g kget in a \
             terminal opened as administrator"
                .into(),
        )],
        Install::Scoop { global: false } => vec![Step::RunAfterExit {
            program: "powershell".into(),
            args: vec![
                "-NoProfile".into(),
                "-Command".into(),
                "Start-Sleep -Seconds 2; scoop update kget; Read-Host 'Done. Press Enter to close'"
                    .into(),
            ],
        }],
        Install::Msi => vec![Step::WingetOrMsi {
            asset: format!("KGet-{version}-windows-x64.msi"),
        }],
        Install::Cargo { bin_dir } => {
            let cargo = bin_dir
                .join(if windows { "cargo.exe" } else { "cargo" })
                .to_string_lossy()
                .into_owned();
            let args = cargo_install_args(bin_dir);
            if windows {
                vec![Step::RunAfterExit {
                    program: cargo,
                    args,
                }]
            } else {
                vec![Step::Run {
                    program: cargo,
                    args,
                }]
            }
        }
        Install::Deb if arch == "x86_64" => vec![Step::InstallDeb {
            asset: format!("kget_{version}_amd64.deb"),
        }],
        Install::Deb => vec![manual_download()],
        Install::Pacman => vec![Step::Manual(
            "KGet was installed with pacman (the AUR): update it with your AUR helper, \
             for example: yay -Syu kget"
                .into(),
        )],
        Install::AppImage { path } if arch == "x86_64" => vec![Step::Replace {
            asset: format!("KGet-{version}-x86_64.AppImage"),
            target: path.clone(),
        }],
        Install::AppImage { .. } => vec![manual_download()],
        // The DMG is built for Apple Silicon.
        Install::MacApp { bundle } if arch == "aarch64" => vec![Step::ReplaceApp {
            asset: format!("KGet-{version}-macOS-Native.dmg"),
            bundle: bundle.clone(),
        }],
        Install::MacApp { .. } => vec![manual_download()],
        Install::Standalone { exe } => {
            let steps = standalone_steps(exe, is_gui_name(exe), version, os, arch, static_build);
            steps.unwrap_or_else(|| vec![manual_download()])
        }
        Install::Unmanaged { reason, .. } => vec![Step::Manual(reason.clone())],
    }
}

/// Is `exe` the desktop app, by its name? `kget-gui`, or the name of the
/// release file (`kget-1.10.0-linux-x64-gui`).
pub(crate) fn is_gui_name(exe: &Path) -> bool {
    // Not `file_stem`: it would cut `kget-1.10.0-linux-x64-gui` at a dot.
    exe.file_name().is_some_and(|n| {
        let name = n.to_string_lossy().to_lowercase();
        name.strip_suffix(".exe").unwrap_or(&name).ends_with("-gui")
    })
}

/// The files to replace for a binary copied by hand: `exe`, which is the
/// desktop app if `gui`, and the other of `kget` and `kget-gui` when it is
/// next to it, because both come from the same release. `None`: the release
/// has no such file for this system.
pub(crate) fn standalone_steps(
    exe: &Path,
    gui: bool,
    version: &str,
    os: &str,
    arch: &str,
    static_build: bool,
) -> Option<Vec<Step>> {
    let suffix = if os == "windows" { ".exe" } else { "" };
    let beside = |name: &str| {
        let path = exe.with_file_name(format!("{name}{suffix}"));
        (path != exe && path.is_file()).then_some(path)
    };
    let replace = |asset: String, target: PathBuf| Step::Replace { asset, target };
    let binary = || binary_asset(version, os, arch, static_build);
    let app = || gui_asset(version, os, arch);
    // The app goes first: on Windows it is the one an open tray app can
    // hold, and a failure there must not leave a new kget with an old GUI.
    let mut steps = Vec::new();
    if gui {
        steps.push(replace(app()?, exe.to_path_buf()));
        if let (Some(target), Some(asset)) = (beside("kget"), binary()) {
            steps.push(replace(asset, target));
        }
    } else {
        let asset = binary()?;
        if let (Some(target), Some(asset)) = (beside("kget-gui"), app()) {
            steps.push(replace(asset, target));
        }
        steps.push(replace(asset, exe.to_path_buf()));
    }
    Some(steps)
}

/// `cargo install` for the KGet in `bin_dir`, with the features it was
/// installed with: without them, an update would take the GUI or the
/// torrent client away.
pub(crate) fn cargo_install_args(bin_dir: &Path) -> Vec<String> {
    let mut args: Vec<String> = ["install", "Kget", "--locked", "--force"]
        .map(String::from)
        .to_vec();
    let record = bin_dir.with_file_name(".crates2.json");
    if let Ok(text) = std::fs::read_to_string(record) {
        args.extend(cargo_features(&text));
    }
    args
}

/// The feature options of `Kget` in cargo's record of installed programs
/// (`.crates2.json`).
fn cargo_features(record: &str) -> Vec<String> {
    let Ok(record) = serde_json::from_str::<serde_json::Value>(record) else {
        return Vec::new();
    };
    let Some(kget) = record["installs"]
        .as_object()
        .and_then(|all| all.iter().find(|(name, _)| name.starts_with("Kget ")))
        .map(|(_, v)| v)
    else {
        return Vec::new();
    };
    let mut args = Vec::new();
    if kget["no_default_features"] == true {
        args.push("--no-default-features".to_string());
    }
    if kget["all_features"] == true {
        args.push("--all-features".to_string());
    }
    let names: Vec<_> = kget["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .collect();
    if !names.is_empty() {
        args.push("--features".into());
        args.push(names.join(","));
    }
    args
}

/// Error of [`execute`].
#[derive(Debug)]
pub struct UpdateFailed(pub String);

impl fmt::Display for UpdateFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UpdateFailed {}

fn fail<T>(message: impl Into<String>) -> Result<T, UpdateFailed> {
    Err(UpdateFailed(message.into()))
}

/// Code of the errors about [`others_open`].
pub(crate) const IN_USE: &str = "update_in_use";
/// A program that is ending may take this long to be gone.
const ENDING: Duration = Duration::from_secs(2);
/// A daemon may take this long to write its process id: one that has just
/// been started first waits for the one that is stopping.
const STARTING: Duration = crate::daemon::client::START_TIMEOUT;
/// winget may take this long to say whether it has KGet. Without an answer
/// the .msi updates the same installation.
const WINGET_ANSWER: Duration = Duration::from_secs(20);
/// How msiexec installs the update: without questions, and without restarting
/// Windows, which `/passive` alone does when a file was in use, with no warning.
pub(crate) const MSI_OPTIONS: [&str; 2] = ["/passive", "/norestart"];

/// The least an update must download to go on. The time limit of the client is
/// for each read, so one byte now and then would go on for ever.
const SLOWEST: Pace = Pace {
    bytes: 60 * 1024,
    within: Duration::from_secs(60),
};

/// `bytes` in every `within`. There is no limit for the whole download: a slow
/// connection that goes on is not stopped.
#[derive(Debug, Clone, Copy)]
struct Pace {
    bytes: u64,
    within: Duration,
}

/// Why [`execute_steps`] did not update.
#[derive(Debug)]
pub(crate) enum NotUpdated {
    /// Another `kget` of the installation is open ([`others_open`])
    InUse(String),
    /// A download failed in a way that may not happen again
    TryAgain(UpdateFailed),
    Failed(UpdateFailed),
}

impl From<UpdateError> for NotUpdated {
    fn from(e: UpdateError) -> Self {
        let failed = UpdateFailed(e.message);
        if e.retryable {
            Self::TryAgain(failed)
        } else {
            Self::Failed(failed)
        }
    }
}

impl From<UpdateFailed> for NotUpdated {
    fn from(e: UpdateFailed) -> Self {
        Self::Failed(e)
    }
}

/// A `kget` or `kget-gui` that is running.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Running {
    pid: u32,
    name: String,
    /// `None` when Windows does not tell, for example for another user's
    exe: Option<PathBuf>,
    /// Since it was started; `None` when Windows does not tell
    age: Option<Duration>,
}

/// The other programs open from the installation of `exe`, as a message that
/// says what to close; `None` when there are none. Windows Installer closes
/// them without asking, and sends a Ctrl+C to everything in their terminal.
///
/// The native hosts of the browser extension do not count: they download
/// nothing, have no terminal and are started again by the extension. `app`:
/// the app that updates itself, which stops its daemon and starts it again
/// (the extension may have started it meanwhile), so the daemon does not
/// count either. `skip`: more processes that do not.
pub(crate) fn others_open(
    exe: &Path,
    app: bool,
    skip: &[u32],
) -> Result<Option<String>, UpdateFailed> {
    let paths = crate::daemon::DaemonPaths::resolve().ok();
    others_among(running_kgets, exe, app, skip, paths.as_ref())
}

/// [`others_open`] among the programs that `list` finds.
fn others_among(
    mut list: impl FnMut() -> std::io::Result<Vec<Running>>,
    exe: &Path,
    app: bool,
    skip: &[u32],
    paths: Option<&crate::daemon::DaemonPaths>,
) -> Result<Option<String>, UpdateFailed> {
    let exe = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let start = std::time::Instant::now();
    loop {
        // Before the process ids are read: one in this list may have written
        // its own by then.
        let running = list().map_err(|e| {
            UpdateFailed(format!(
                "cannot see whether another KGet is open: {e}; nothing was changed"
            ))
        })?;
        let daemon = paths.and_then(|p| p.read_pid());
        let hosts = paths
            .map(|p| crate::native_host::open_hosts(&p.runtime_dir))
            .unwrap_or_default();
        let mut skip = [skip, &hosts].concat();
        if app {
            skip.extend(daemon);
        }
        let others = of_the_installation(&exe, running, &skip);
        if others.is_empty() {
            return Ok(None);
        }
        // One that has just been started may be the daemon, or the kget of the
        // extension, and not have said so yet. With a limit for all of them: new
        // ones may go on being opened.
        let starting = start.elapsed() < STARTING
            && others
                .iter()
                .any(|r| Some(r.pid) != daemon && r.age.is_some_and(|age| age < STARTING));
        if !starting && start.elapsed() >= ENDING {
            return Ok(Some(close_them(&others, daemon, !hosts.is_empty())));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Those in the folder of `exe`. One whose folder is not known counts: the
/// installer would close it too if it is from there.
fn of_the_installation(exe: &Path, running: Vec<Running>, skip: &[u32]) -> Vec<Running> {
    let folder = |exe: &Path| {
        let path = exe.to_string_lossy().replace('\\', "/").to_lowercase();
        let path = path.trim_start_matches("//?/");
        path.rsplit_once('/').map(|(folder, _)| folder.to_string())
    };
    let ours = folder(exe);
    running
        .into_iter()
        .filter(|r| r.pid != std::process::id() && !skip.contains(&r.pid))
        .filter(|r| r.exe.as_deref().is_none_or(|exe| folder(exe) == ours))
        .collect()
}

/// `extension`: a native host is open too.
fn close_them(others: &[Running], daemon: Option<u32>, extension: bool) -> String {
    let list: Vec<_> = others
        .iter()
        .map(|r| format!("{} (PID {})", r.name, r.pid))
        .collect();
    let mut message = format!(
        "KGet was not updated, because the installer would close what is still open: {}. Close it \
         and update again.",
        list.join(", ")
    );
    for r in others.iter().filter(|r| r.exe.is_none()) {
        message += &format!(
            " PID {} counts because Windows does not let KGet read its folder; it may be another \
             user's.",
            r.pid
        );
    }
    if let Some(r) = others.iter().find(|r| Some(r.pid) == daemon) {
        message += &format!(
            " PID {} is the daemon: stop it with kget daemon stop; its downloads go on when it \
             starts again.",
            r.pid
        );
        if extension {
            message += " The browser extension is using it and may start it again: close the \
                        browser first.";
        }
    }
    message
}

#[cfg(windows)]
fn running_kgets() -> std::io::Result<Vec<Running>> {
    use std::io::Error;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    let mut found = Vec::new();
    // SAFETY: an all-zero PROCESSENTRY32W is valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: the handle is checked, used and closed here; `entry` has its
    // size set, as these calls ask.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return Err(Error::last_os_error());
        }
        let mut more = Process32FirstW(all, &mut entry);
        if more == 0 {
            let e = Error::last_os_error();
            CloseHandle(all);
            return Err(e);
        }
        while more != 0 {
            let name = &entry.szExeFile;
            let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
            found.push((entry.th32ProcessID, String::from_utf16_lossy(&name[..len])));
            more = Process32NextW(all, &mut entry);
        }
        CloseHandle(all);
    }
    Ok(found
        .into_iter()
        .filter(|(_, name)| {
            ["kget.exe", "kget-gui.exe"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n))
        })
        // One that ended stays in the list while somebody holds its handle.
        .filter(|(pid, _)| crate::app_update::is_running(*pid))
        .map(|(pid, name)| Running {
            pid,
            name,
            exe: crate::app_update::executable_of(pid)
                .map(|exe| std::fs::canonicalize(&exe).unwrap_or(exe)),
            age: age_of(pid),
        })
        .collect())
}

/// How long ago the process was started.
#[cfg(windows)]
fn age_of(pid: u32) -> Option<Duration> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut started, mut ended, mut kernel, mut user, mut now) = (zero, zero, zero, zero, zero);
    // SAFETY: the handle is checked, used and closed here; every pointer is
    // to a FILETIME of this function.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let found = GetProcessTimes(process, &mut started, &mut ended, &mut kernel, &mut user);
        CloseHandle(process);
        if found == 0 {
            return None;
        }
        GetSystemTimeAsFileTime(&mut now);
    }
    // Both in units of 100 ns. After the clock was set back there is no age.
    let units = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    let age = units(now).checked_sub(units(started))?;
    Some(Duration::from_micros(age / 10))
}

/// Elsewhere a running program does not get in the way of the update.
#[cfg(not(windows))]
fn running_kgets() -> std::io::Result<Vec<Running>> {
    Ok(Vec::new())
}

/// What [`execute`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The new version is in place
    Updated,
    /// A package manager ran and succeeded (`brew upgrade`, `cargo
    /// install`); it may not have had the new version yet
    Finished { program: String },
    /// An installer or package manager was started in its own window; it
    /// finishes after `kget` exits
    Started,
    /// Nothing was done: the user has to run what [`Step::Manual`] says
    Manual(String),
}

/// Runs the steps of [`plan`]. `status` gets one line per thing done;
/// `jsonl` keeps the output of the programs run off stdout.
pub fn execute(
    steps: &[Step],
    release: &LatestRelease,
    proxy: &ProxyConfig,
    jsonl: bool,
    status: &dyn Fn(String),
) -> Result<Outcome, UpdateFailed> {
    execute_steps(steps, release, proxy, jsonl, status).map_err(|e| match e {
        NotUpdated::InUse(message) => UpdateFailed(message),
        NotUpdated::TryAgain(e) | NotUpdated::Failed(e) => e,
    })
}

/// [`execute`], which tells an installation in use from other failures.
pub(crate) fn execute_steps(
    steps: &[Step],
    release: &LatestRelease,
    proxy: &ProxyConfig,
    jsonl: bool,
    status: &dyn Fn(String),
) -> Result<Outcome, NotUpdated> {
    let test = cfg!(test) || std::env::var_os(crate::system_open::TEST_ENV).is_some();
    // Another download server only for tests: outside them the checksum
    // would come from that same server and prove nothing.
    let custom_server =
        test && std::env::var_os(crate::update::UPDATE_URL_ENV).is_some_and(|v| !v.is_empty());
    // winget runs the same installer.
    let nothing_open = || {
        let probe = Probe::current()
            .map_err(|e| UpdateFailed(format!("cannot find the kget executable: {e}")))?;
        match others_open(&probe.exe, false, &[])? {
            Some(message) => Err(NotUpdated::InUse(message)),
            None => Ok(()),
        }
    };
    // Before an installer closes them.
    let extension = crate::daemon::DaemonPaths::resolve()
        .is_ok_and(|p| !crate::native_host::open_hosts(&p.runtime_dir).is_empty());
    let mut outcome = Outcome::Updated;
    let sums = std::cell::OnceCell::new();
    let fetch = |asset: &str, dir: &Path| -> Result<tempfile::NamedTempFile, NotUpdated> {
        if sums.get().is_none() {
            let _ = sums.set(release_sums(release, proxy, custom_server)?);
        }
        let sums = sums
            .get()
            .ok_or_else(|| UpdateFailed("cannot read the release's SHA256SUMS".into()))?;
        let url = asset_url(release, asset, custom_server)?;
        let expected = expected_sum(sums, asset)?;
        status(format!("Downloading {asset}"));
        let file = download_to(&url, dir, proxy, &mut |_, _| true)?;
        status(format!("Checking the SHA-256 of {asset}"));
        check_sum(file.path(), asset, expected)?;
        Ok(file)
    };
    if let Some(m) = steps.iter().find_map(|s| match s {
        Step::Manual(m) => Some(m),
        _ => None,
    }) {
        return Ok(Outcome::Manual(m.clone()));
    }
    // Download and check every file to put in place before replacing the
    // first one, so a bad download leaves everything as it was.
    let mut fetched = std::collections::HashMap::new();
    for (i, step) in steps.iter().enumerate() {
        if let Step::Replace { asset, target } = step {
            if test && !test_may_replace(target, std::env::var_os(EXE_ENV).as_deref()) {
                fail(format!(
                    "{} is set, so kget update replaces only the file {EXE_ENV} names, not {}",
                    crate::system_open::TEST_ENV,
                    target.display()
                ))?;
            }
            let dir = target
                .parent()
                .ok_or_else(|| UpdateFailed(format!("{} has no folder", target.display())))?;
            let file = fetch(asset, dir).map_err(|e| match e {
                NotUpdated::Failed(e) => NotUpdated::Failed(writable_hint(e, dir)),
                e => e,
            })?;
            fetched.insert(i, file);
        }
    }
    for (i, step) in steps.iter().enumerate() {
        match step {
            Step::Manual(m) => return Ok(Outcome::Manual(m.clone())),
            Step::Run { program, args } => {
                refuse_in_test(test, step)?;
                status(format!("Running: {program} {}", args.join(" ")));
                run_and_wait(program, args, jsonl)?;
                outcome = Outcome::Finished {
                    program: program_name(program),
                };
            }
            Step::RunAfterExit { program, args } => {
                refuse_in_test(test, step)?;
                status(format!(
                    "Starting in a new window: {program} {}",
                    args.join(" ")
                ));
                start_detached(program, args)?;
                outcome = Outcome::Started;
            }
            Step::WingetOrMsi { asset } => {
                refuse_in_test(test, step)?;
                nothing_open()?;
                let mut via_winget = false;
                if winget_has_package(&winget_list(), WINGET_ANSWER, status) {
                    let args: Vec<String> = ["upgrade", "--id", WINGET_ID, "-e"]
                        .map(String::from)
                        .to_vec();
                    status(format!(
                        "Starting in a new window: winget {}",
                        args.join(" ")
                    ));
                    // If winget cannot be started after all, the .msi
                    // updates the same installation.
                    match start_detached("winget", &args) {
                        Ok(()) => via_winget = true,
                        Err(e) => status(format!("{e}; using the installer instead")),
                    }
                }
                if !via_winget {
                    let dir = std::env::temp_dir();
                    let file = fetch(asset, &dir)?;
                    let msi = dir.join(asset);
                    file.persist(&msi)
                        .map_err(|e| UpdateFailed(format!("cannot save {asset}: {e}")))?;
                    let args = msi_args(&msi);
                    // Again: the download may have taken long.
                    nothing_open()?;
                    status(format!(
                        "Starting the installer: msiexec {}",
                        args.join(" ")
                    ));
                    start_detached("msiexec", &args)?;
                    // kget ends before the installer does, so it never sees
                    // the exit code that asks for a restart (3010).
                    status(
                        "The installer does not restart Windows. If a file was in use, the old \
                         version stays until you restart it yourself."
                            .into(),
                    );
                }
                outcome = Outcome::Started;
            }
            Step::Replace { target, .. } => {
                let file = fetched
                    .remove(&i)
                    .ok_or_else(|| UpdateFailed("bug: the file was not downloaded".into()))?;
                status(format!("Replacing {}", target.display()));
                let moved_aside = cfg!(windows);
                replace_file(file, target, moved_aside)?;
                let gui = target
                    .file_stem()
                    .is_some_and(|n| n.eq_ignore_ascii_case("kget-gui"));
                if moved_aside && gui {
                    status(
                        "If KGet's window or tray icon is open, it keeps the old version \
                         until you close it and open it again"
                            .into(),
                    );
                }
            }
            Step::InstallDeb { asset } => {
                refuse_in_test(test, step)?;
                // A folder of its own, not a fixed name in the shared /tmp.
                let work = tempfile::tempdir()
                    .map_err(|e| UpdateFailed(format!("cannot create a temporary folder: {e}")))?;
                let file = fetch(asset, work.path())?;
                let deb = work.path().join(asset);
                file.persist(&deb)
                    .map_err(|e| UpdateFailed(format!("cannot save {asset}: {e}")))?;
                let root = is_root();
                let (program, mut args) = if root {
                    ("apt-get".to_string(), Vec::new())
                } else {
                    ("sudo".to_string(), vec!["apt-get".to_string()])
                };
                args.extend([
                    "install".into(),
                    "-y".into(),
                    deb.to_string_lossy().into_owned(),
                ]);
                status(format!("Running: {program} {}", args.join(" ")));
                run_and_wait(&program, &args, jsonl)?;
            }
            Step::ReplaceApp { asset, bundle } => {
                // Checked again here: detect() only chose the bundle.
                if !is_kget_app(bundle) {
                    return Ok(Outcome::Manual(format!(
                        "{} is not the KGet app, so kget update leaves it alone",
                        bundle.display()
                    )));
                }
                refuse_in_test(test, step)?;
                if app_is_running(bundle) {
                    fail(
                        "The KGet app is open: quit it (KGet menu, Quit) and run kget update again",
                    )?;
                }
                let work = tempfile::tempdir()
                    .map_err(|e| UpdateFailed(format!("cannot create a temporary folder: {e}")))?;
                let dmg = fetch(asset, work.path())?;
                status(format!("Replacing {}", bundle.display()));
                let fresh = copy_new_app(dmg.path(), work.path(), bundle)?;
                swap_app(&fresh, bundle).inspect_err(|_| {
                    let _ = std::fs::remove_dir_all(&fresh);
                })?;
            }
        }
    }
    let old = crate::app_update::old_daemon(&updated_files(steps), &release.info.latest);
    if let Some(notice) = daemon_notice(old.as_ref(), &outcome, extension) {
        status(notice);
    }
    Ok(outcome)
}

/// What the daemon of this installation runs from.
fn updated_files(steps: &[Step]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = Probe::current().map(|p| p.exe).into_iter().collect();
    files.extend(steps.iter().filter_map(|step| match step {
        Step::Replace { target, .. } => Some(target.clone()),
        Step::ReplaceApp { bundle, .. } => Some(bundle.clone()),
        _ => None,
    }));
    files
}

/// What `kget update` says about the daemon, which it does not stop. `old`:
/// one that is running, if it is not of the latest release. After
/// [`Outcome::Started`] an installer goes on, and the browser `extension`, if it
/// is in use, may start the old daemon again meanwhile.
fn daemon_notice(old: Option<&OldDaemon>, outcome: &Outcome, extension: bool) -> Option<String> {
    let started = *outcome == Outcome::Started;
    let restart =
        "run kget daemon stop. It starts again when it is needed, and its downloads go on.";
    let old = match old {
        // `kget daemon stop` does not reach it either.
        Some(OldDaemon::Silent(pid)) => {
            return Some(format!(
                "The KGet daemon that is running (process {pid}) does not answer, and may go on \
                 in the old version until it is restarted: end that process or, if it answers \
                 again, {restart}"
            ));
        }
        Some(OldDaemon::Version(version)) => Some(version),
        None => None,
    };
    if let (Some(old), Outcome::Finished { .. }) = (old, outcome) {
        // The package manager may not have had the new version: then the
        // daemon is as new as `kget`.
        return Some(format!(
            "The KGet daemon that is running is {old}. If kget --version shows another version \
             now, {restart}"
        ));
    }
    if let Some(old) = old {
        let when = if started {
            "once the update ends, "
        } else {
            ""
        };
        return Some(format!(
            "The KGet daemon that is running is still {old} and goes on in that version until it \
             is restarted: {when}{restart}"
        ));
    }
    (started && extension).then(|| {
        format!(
            "The browser extension is using KGet and may start the old daemon again during the \
             update. It would go on in the old version until it is restarted: once the update \
             ends, {restart}"
        )
    })
}

fn release_sums(
    release: &LatestRelease,
    proxy: &ProxyConfig,
    custom_server: bool,
) -> Result<Vec<(String, String)>, UpdateError> {
    let name = format!("SHA256SUMS-{}.txt", release.info.latest);
    let url = asset_url(release, &name, custom_server).map_err(|e| UpdateError::fatal(e.0))?;
    Ok(parse_sums(&download_text(SLOWEST, &url, proxy)?))
}

fn expected_sum<'a>(sums: &'a [(String, String)], asset: &str) -> Result<&'a str, UpdateFailed> {
    sums.iter()
        .find(|(_, n)| n == asset)
        .map(|(h, _)| h.as_str())
        .ok_or_else(|| UpdateFailed(format!("{asset} is not in the release's SHA256SUMS")))
}

pub(crate) fn check_sum(file: &Path, asset: &str, expected: &str) -> Result<(), UpdateFailed> {
    let got = sha256_file(file)?;
    if !got.eq_ignore_ascii_case(expected) {
        return fail(format!(
            "{asset} does not match the release's SHA256SUMS (expected {expected}, got {got}); \
             nothing was changed"
        ));
    }
    Ok(())
}

/// Downloads `asset` into `dir` and checks it as [`execute`] does.
/// `go_on` is asked between the list of hashes and `asset`: `false` stops
/// there, and `asset` is not requested. `progress` gets the bytes so far and
/// the total, and stops the download by returning `false`; `checking` is
/// called between the download and the check.
pub(crate) fn fetch_release_file(
    release: &LatestRelease,
    proxy: &ProxyConfig,
    asset: &str,
    dir: &Path,
    go_on: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
    checking: &dyn Fn(),
) -> Result<Fetched, FetchFailed> {
    // As in `execute`: another server only for tests.
    let custom_server = std::env::var_os(crate::system_open::TEST_ENV).is_some()
        && std::env::var_os(crate::update::UPDATE_URL_ENV).is_some_and(|v| !v.is_empty());
    let other = FetchFailed::Other;
    let download = |e: UpdateError| other(UpdateFailed(e.message));
    let sums = release_sums(release, proxy, custom_server).map_err(download)?;
    let sha256 = expected_sum(&sums, asset).map_err(other)?.to_string();
    let url = asset_url(release, asset, custom_server).map_err(other)?;
    if !go_on() {
        return Err(other(UpdateFailed("the update was cancelled".into())));
    }
    let file = download_to(&url, dir, proxy, progress).map_err(download)?;
    checking();
    check_sum(file.path(), asset, &sha256).map_err(FetchFailed::Checksum)?;
    Ok(Fetched { file, sha256 })
}

/// A release file and the SHA-256 the release gives for it.
pub(crate) struct Fetched {
    pub file: tempfile::NamedTempFile,
    pub sha256: String,
}

/// Why [`fetch_release_file`] has no file.
#[derive(Debug)]
pub(crate) enum FetchFailed {
    /// It is not the file the release announced
    Checksum(UpdateFailed),
    Other(UpdateFailed),
}

/// Under `KGET_TEST`: is `target` the file `named` ([`EXE_ENV`]), or the
/// `kget-gui` next to it?
pub(crate) fn test_may_replace(target: &Path, named: Option<&std::ffi::OsStr>) -> bool {
    let Some(named) = named.filter(|v| !v.is_empty()) else {
        return false;
    };
    let named = PathBuf::from(named);
    let named = std::fs::canonicalize(&named).unwrap_or(named);
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if canonical(target) == named {
        return true;
    }
    let gui = target
        .file_stem()
        .is_some_and(|n| n.eq_ignore_ascii_case("kget-gui"));
    gui && target.parent().map(canonical).as_deref() == named.parent()
}

/// `brew` from `/opt/homebrew/bin/brew`.
fn program_name(program: &str) -> String {
    Path::new(program)
        .file_stem()
        .map_or_else(|| program.to_string(), |n| n.to_string_lossy().into_owned())
}

fn refuse_in_test(test: bool, step: &Step) -> Result<(), UpdateFailed> {
    if test {
        return fail(format!(
            "{} is set, so kget update does not {step}",
            crate::system_open::TEST_ENV
        ));
    }
    Ok(())
}

fn writable_hint(e: UpdateFailed, dir: &Path) -> UpdateFailed {
    if e.0.contains("ermission denied") || e.0.contains("Access is denied") {
        UpdateFailed(format!(
            "{} (KGet cannot write to {}; run kget update with sudo, or as an administrator)",
            e.0,
            dir.display()
        ))
    } else {
        e
    }
}

/// URL of the release file `name`; only KGet's own release downloads,
/// unless `custom_server` (a test server, see [`execute`]).
fn asset_url(
    release: &LatestRelease,
    name: &str,
    custom_server: bool,
) -> Result<String, UpdateFailed> {
    let asset: &ReleaseAsset = release
        .assets
        .iter()
        .find(|a| a.name == name)
        .ok_or_else(|| {
            UpdateFailed(format!(
                "the release {} has no file {name}",
                release.info.latest
            ))
        })?;
    let url = &asset.browser_download_url;
    if !custom_server && !url.starts_with(DOWNLOAD_PREFIX) {
        return fail(format!("refusing to download {name} from {url}"));
    }
    Ok(url.clone())
}

fn client(proxy: &ProxyConfig) -> Result<reqwest::blocking::Client, UpdateFailed> {
    let opts = crate::http::ClientOptions {
        connect_timeout: Duration::from_secs(15),
        io_timeout: Some(Duration::from_secs(60)),
        ..Default::default()
    };
    crate::http::build_client(proxy, &opts).map_err(|e| UpdateFailed(e.to_string()))
}

fn get(url: &str, proxy: &ProxyConfig) -> Result<reqwest::blocking::Response, UpdateError> {
    let resp = client(proxy)
        .map_err(|e| UpdateError::fatal(e.0))?
        .get(url)
        .send()
        .map_err(|e| UpdateError::retry(format!("cannot download {url}: {e}")))?;
    if !resp.status().is_success() {
        let status = resp.status().as_u16();
        return Err(UpdateError {
            message: format!("cannot download {url}: HTTP {status}"),
            retryable: matches!(status, 408 | 429 | 500..=599),
        });
    }
    Ok(resp)
}

/// Gives what `resp` sends to `take`, which may stop it with an error. One
/// slower than `slowest` fails.
fn read_all(
    slowest: Pace,
    url: &str,
    mut resp: reqwest::blocking::Response,
    take: &mut dyn FnMut(&[u8]) -> Result<(), UpdateError>,
) -> Result<(), UpdateError> {
    let mut buffer = vec![0; 64 * 1024];
    let (mut since, mut bytes) = (std::time::Instant::now(), 0);
    loop {
        let n = match resp.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            // What reqwest says of it ("error decoding response body") does
            // not help anyone.
            Err(_) => {
                return Err(UpdateError::retry(format!(
                    "cannot download {url}: the download stopped before the end; try again later"
                )));
            }
        };
        take(&buffer[..n])?;
        bytes += n as u64;
        if since.elapsed() >= slowest.within {
            if bytes < slowest.bytes {
                return Err(UpdateError::retry(format!(
                    "cannot download {url}: too slow, less than {} KB in {} s; try again later",
                    slowest.bytes / 1024,
                    slowest.within.as_secs()
                )));
            }
            (since, bytes) = (std::time::Instant::now(), 0);
        }
    }
}

/// A short text: [`SLOWEST`] gives it a minute in all.
fn download_text(slowest: Pace, url: &str, proxy: &ProxyConfig) -> Result<String, UpdateError> {
    let mut text = Vec::new();
    read_all(slowest, url, get(url, proxy)?, &mut |part| {
        text.extend_from_slice(part);
        if text.len() > 1 << 20 {
            return Err(UpdateError::fatal(format!("{url} is too long")));
        }
        Ok(())
    })?;
    String::from_utf8(text).map_err(|e| UpdateError::fatal(format!("cannot read {url}: {e}")))
}

/// Download `url` into a new temporary file in `dir`. `progress` gets the
/// bytes so far and the total, and stops the download by returning `false`.
/// One slower than [`SLOWEST`] fails.
fn download_to(
    url: &str,
    dir: &Path,
    proxy: &ProxyConfig,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<tempfile::NamedTempFile, UpdateError> {
    download_at(SLOWEST, url, dir, proxy, progress)
}

/// [`download_to`] with another limit, for the tests.
fn download_at(
    slowest: Pace,
    url: &str,
    dir: &Path,
    proxy: &ProxyConfig,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> Result<tempfile::NamedTempFile, UpdateError> {
    let mut file = tempfile::Builder::new()
        .prefix(".kget-update-")
        .tempfile_in(dir)
        .map_err(|e| UpdateError::fatal(format!("cannot write to {}: {e}", dir.display())))?;
    let path = file.path().to_path_buf();
    let cannot_write =
        |e: std::io::Error| UpdateError::fatal(format!("cannot write {}: {e}", path.display()));
    let resp = get(url, proxy)?;
    let (mut bytes, total) = (0, resp.content_length());
    read_all(slowest, url, resp, &mut |part| {
        file.as_file_mut().write_all(part).map_err(cannot_write)?;
        bytes += part.len() as u64;
        if !progress(bytes, total) {
            return Err(UpdateError::fatal("the update was cancelled"));
        }
        Ok(())
    })?;
    file.as_file_mut().flush().map_err(cannot_write)?;
    Ok(file)
}

/// `(hash, file name)` pairs of a `SHA256SUMS` file (`<hash>  <name>`,
/// or `<hash> *<name>`).
pub fn parse_sums(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (hash, name) = l.trim().split_once(char::is_whitespace)?;
            let name = name.trim_start().trim_start_matches('*');
            (hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && !name.is_empty())
                .then(|| (hash.to_ascii_lowercase(), name.to_string()))
        })
        .collect()
}

fn sha256_file(path: &Path) -> Result<String, UpdateFailed> {
    let mut f = std::fs::File::open(path)
        .map_err(|e| UpdateFailed(format!("cannot read {}: {e}", path.display())))?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)
        .map_err(|e| UpdateFailed(format!("cannot read {}: {e}", path.display())))?;
    Ok(format!("{:x}", h.finalize()))
}

/// Path a replaced Windows executable is moved to.
pub fn old_path(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    target.with_file_name(name)
}

/// Is `name` one of the files a replaced `base` was moved to
/// (`base.old` or `base.old.N`)?
pub(crate) fn is_old_of(name: &str, base: &str) -> bool {
    let Some(rest) = name.strip_prefix(base).and_then(|r| r.strip_prefix(".old")) else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('.')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Where to move `target` aside: `target.old`, or the first free
/// `target.old.N` when an older one cannot be removed (Windows keeps a
/// running image, such as an open tray app, from being deleted).
fn free_old_path(target: &Path) -> Result<PathBuf, UpdateFailed> {
    let first = old_path(target);
    for n in 0..100 {
        let path = if n == 0 {
            first.clone()
        } else {
            let mut name = first.file_name().unwrap_or_default().to_os_string();
            name.push(format!(".{n}"));
            target.with_file_name(name)
        };
        let _ = std::fs::remove_file(&path);
        if std::fs::symlink_metadata(&path).is_err() {
            return Ok(path);
        }
    }
    fail(format!(
        "cannot move {} aside: too many old copies next to it",
        target.display()
    ))
}

/// Remove what earlier updates left (`kget.exe.old`, `kget-gui.exe.old.1`,
/// ... next to the running executable). Files still in use stay.
pub fn cleanup_old(exe: &Path) {
    let Some(dir) = exe.parent() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if ["kget.exe", "kget-gui.exe", "kget", "kget-gui"]
            .iter()
            .any(|base| is_old_of(&name, base))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Put the downloaded `file` at `target`, keeping it executable.
/// `move_aside` (Windows) renames the old file first instead of writing
/// over it.
fn replace_file(
    file: tempfile::NamedTempFile,
    target: &Path,
    move_aside: bool,
) -> Result<(), UpdateFailed> {
    make_executable(&file)?;
    if move_aside && target.exists() {
        // A running .exe cannot be overwritten, but it can be renamed.
        let old = free_old_path(target)?;
        std::fs::rename(target, &old)
            .map_err(|e| UpdateFailed(format!("cannot move {} aside: {e}", target.display())))?;
        if let Err(e) = file.persist(target) {
            let _ = std::fs::rename(&old, target);
            return fail(format!("cannot write {}: {}", target.display(), e.error));
        }
        return Ok(());
    }
    // Unix: rename over the old file; a running program keeps its copy.
    file.persist(target)
        .map(|_| ())
        .map_err(|e| UpdateFailed(format!("cannot write {}: {}", target.display(), e.error)))
}

fn make_executable(file: &tempfile::NamedTempFile) -> Result<(), UpdateFailed> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o755))
            .map_err(|e| UpdateFailed(format!("cannot make the new file executable: {e}")))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// Puts every file at its target, or none: when one fails, the old files
/// are back in their places. An old file still in use (Windows) stays next
/// to the new one until [`cleanup_old`].
pub(crate) fn replace_all(
    files: Vec<(tempfile::NamedTempFile, PathBuf)>,
) -> Result<(), UpdateFailed> {
    // (target, where the old one is)
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut put = |file: tempfile::NamedTempFile, target: PathBuf| {
        make_executable(&file)?;
        let mut old = None;
        if target.exists() {
            let aside = free_old_path(&target)?;
            std::fs::rename(&target, &aside).map_err(|e| {
                UpdateFailed(format!("cannot move {} aside: {e}", target.display()))
            })?;
            old = Some(aside);
        }
        let written = file.persist(&target).map(|_| ()).map_err(|e| e.error);
        let message = written
            .err()
            .map(|e| format!("cannot write {}: {e}", target.display()));
        done.push((target, old));
        message.map_or(Ok(()), fail)
    };
    let result = files.into_iter().try_for_each(|(f, t)| put(f, t));
    for (target, old) in done.into_iter().rev() {
        match old {
            Some(old) if result.is_ok() => {
                let _ = std::fs::remove_file(old);
            }
            Some(old) => {
                // Not over a new file that is there: Windows renames over it
                // too, but only if nothing has it open.
                let _ = std::fs::remove_file(&target);
                let _ = std::fs::rename(old, target);
            }
            None if result.is_err() => {
                let _ = std::fs::remove_file(target);
            }
            None => {}
        }
    }
    result
}

/// Name of the new app next to the old one, until [`swap_app`].
pub(crate) const FRESH_APP: &str = ".KGet.app.kget-update";

/// Mount `dmg` and copy its `KGet.app` next to `bundle`; returns the copy.
/// The DMG is always detached.
pub(crate) fn copy_new_app(
    dmg: &Path,
    work: &Path,
    bundle: &Path,
) -> Result<PathBuf, UpdateFailed> {
    let parent = app_folder(bundle)?;
    let mount = work.join("mnt");
    std::fs::create_dir_all(&mount)
        .map_err(|e| UpdateFailed(format!("cannot create {}: {e}", mount.display())))?;
    let attach = Command::new("hdiutil")
        .args([
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-quiet",
            "-mountpoint",
        ])
        .arg(&mount)
        .arg(dmg)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| UpdateFailed(format!("cannot run hdiutil: {e}")))?;
    if !attach.success() {
        return fail("hdiutil could not open the DMG");
    }
    let result = (|| {
        let name = bundle.file_name().unwrap_or_default();
        let source = ["KGet.app".as_ref(), name]
            .iter()
            .map(|n| mount.join(n))
            .find(|p| p.is_dir())
            .ok_or_else(|| UpdateFailed("the DMG has no KGet.app".into()))?;
        let fresh = parent.join(FRESH_APP);
        let _ = std::fs::remove_dir_all(&fresh);
        let copied = Command::new("ditto")
            .arg(&source)
            .arg(&fresh)
            .stdin(Stdio::null())
            .status()
            .map_err(|e| UpdateFailed(format!("cannot run ditto: {e}")))?;
        if !copied.success() {
            let _ = std::fs::remove_dir_all(&fresh);
            return fail(format!(
                "cannot copy the new app to {} (run kget update with sudo if you cannot write there)",
                parent.display()
            ));
        }
        Ok(fresh)
    })();
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount)
        .stdin(Stdio::null())
        .status();
    result
}

fn app_folder(bundle: &Path) -> Result<&Path, UpdateFailed> {
    bundle
        .parent()
        .ok_or_else(|| UpdateFailed(format!("{} has no folder", bundle.display())))
}

/// Put the app at `fresh` in the place of `bundle` and remove the old one.
/// If that fails, the old app is back in its place.
pub(crate) fn swap_app(fresh: &Path, bundle: &Path) -> Result<(), UpdateFailed> {
    let old = app_folder(bundle)?.join(".KGet.app.old");
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(bundle, &old)
        .map_err(|e| UpdateFailed(format!("cannot move {} aside: {e}", bundle.display())))?;
    if let Err(e) = std::fs::rename(fresh, bundle) {
        let _ = std::fs::rename(&old, bundle);
        return fail(format!(
            "cannot put the new app at {}: {e}",
            bundle.display()
        ));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// `CFBundleShortVersionString` of the app at `bundle`.
#[cfg(target_os = "macos")]
pub(crate) fn app_version(bundle: &Path) -> Option<String> {
    let plist = std::fs::read_to_string(bundle.join("Contents/Info.plist")).ok()?;
    plist_string(&plist, "CFBundleShortVersionString")
}

/// Is the app at `bundle` open? Its main executable is `KGet`.
pub(crate) fn app_is_running(bundle: &Path) -> bool {
    let exe = bundle.join("Contents/MacOS/KGet");
    // pgrep takes a regular expression: a folder such as `Apps (old)`
    // must match itself.
    Command::new("pgrep")
        .arg("-f")
        .arg(ere_escape(&exe.to_string_lossy()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// `text` as an extended regular expression that matches only itself.
fn ere_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\^$.|?*+()[]{}".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The arguments of msiexec that install `msi`.
fn msi_args(msi: &Path) -> Vec<String> {
    let mut args = vec!["/i".to_string(), msi.to_string_lossy().into_owned()];
    args.extend(MSI_OPTIONS.map(String::from));
    args
}

/// The command that asks winget whether it has KGet.
fn winget_list() -> Vec<std::ffi::OsString> {
    let words = ["winget", "list", "--id", WINGET_ID, "-e"];
    let mut command: Vec<_> = words.map(Into::into).to_vec();
    command.push("--disable-interactivity".into());
    command
}

/// Does `list` ([`winget_list`]) say that winget has KGet? One that does not
/// answer within `limit` is ended, with what it started, and counts as no.
fn winget_has_package(
    list: &[std::ffi::OsString],
    limit: Duration,
    status: &dyn Fn(String),
) -> bool {
    let start = std::time::Instant::now();
    match crate::process::run(list, crate::process::Options::timeout(limit)) {
        Ok(finished) => finished.status.success(),
        Err(e) => {
            // Without winget on the machine there is nothing to tell.
            if start.elapsed() >= limit {
                status(format!("{e}; using the installer instead"));
            }
            false
        }
    }
}

#[cfg(unix)]
pub(crate) fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
pub(crate) fn is_root() -> bool {
    false
}

/// Run `program` with the terminal (a sudo prompt works); with `jsonl`
/// its stdout is discarded so the event stream stays clean.
fn run_and_wait(program: &str, args: &[String], jsonl: bool) -> Result<(), UpdateFailed> {
    let status = Command::new(program)
        .args(args)
        .stdout(if jsonl {
            Stdio::null()
        } else {
            Stdio::inherit()
        })
        .status()
        .map_err(|e| UpdateFailed(format!("cannot run {program}: {e}")))?;
    if !status.success() {
        return fail(format!(
            "{program} failed (exit {})",
            status.code().map_or("?".into(), |c| c.to_string())
        ));
    }
    Ok(())
}

/// `args` as one Windows command line, quoted the way
/// `CommandLineToArgvW` and the C runtime split it again: an argument with
/// a space, a tab or a quote (or an empty one) goes in quotes, a quote is
/// escaped, and backslashes before a quote are doubled. No shell reads it.
pub fn windows_command_line<S: AsRef<str>>(args: &[S]) -> String {
    let mut line = String::new();
    for (i, arg) in args.iter().enumerate() {
        let arg = arg.as_ref();
        if i > 0 {
            line.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '"']) {
            line.push_str(arg);
            continue;
        }
        line.push('"');
        let mut backslashes = 0;
        for c in arg.chars() {
            match c {
                '\\' => backslashes += 1,
                '"' => {
                    line.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                    line.push('"');
                    backslashes = 0;
                }
                _ => {
                    line.extend(std::iter::repeat_n('\\', backslashes));
                    line.push(c);
                    backslashes = 0;
                }
            }
        }
        line.extend(std::iter::repeat_n('\\', backslashes * 2));
        line.push('"');
    }
    line
}

/// The executable `program` names: itself when it has a folder, else the
/// first `program` (or `program.exe`) in an absolute folder of `path`
/// (`PATH`). The current folder is never searched. Only `.exe` is tried,
/// not every `PATHEXT` extension, on purpose: the programs started are
/// powershell, winget and msiexec (cargo comes with its full path).
pub fn find_program(program: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let p = Path::new(program);
    if p.components().count() > 1 {
        return is_program_file(p).then(|| p.to_path_buf());
    }
    let names: Vec<String> = if p.extension().is_some() {
        vec![program.to_string()]
    } else {
        vec![format!("{program}.exe"), program.to_string()]
    };
    std::env::split_paths(path?)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|candidate| is_program_file(candidate))
}

/// Is `path` a file, without following a link? winget is usually an app
/// execution alias (`WindowsApps\winget.exe`), a reparse point that
/// `fs::metadata` cannot open; std's own program search accepts it too.
fn is_program_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir())
}

/// Start `program` in a window of its own and do not wait for it. Nothing
/// of kget's stdio reaches it: on Windows it gets a new console and uses
/// that window (see [`start_in_new_console`]); elsewhere its stdio is the
/// null device.
fn start_detached(program: &str, args: &[String]) -> Result<(), UpdateFailed> {
    #[cfg(windows)]
    let started = start_in_new_console(program, args);
    #[cfg(not(windows))]
    let started = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ());
    started.map_err(|e| UpdateFailed(format!("cannot start {program}: {e}")))
}

/// The environment of the new window, as the block `CreateProcessW` takes
/// (`NAME=value`, each ended by a NUL, and one more NUL): `vars` without
/// `PSModulePath`. PowerShell 7 puts its own modules in that variable; the
/// Windows PowerShell 5.1 of the window would load those, lose
/// `Get-FileHash`, and Scoop would refuse the new version with "Hash check
/// failed!". Without the variable, 5.1 uses its own modules.
#[cfg(any(windows, test))]
fn window_environment(
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    encode: impl Fn(&std::ffi::OsStr) -> Vec<u16>,
) -> Vec<u16> {
    let mut block = Vec::new();
    for (name, value) in vars {
        if name.eq_ignore_ascii_case("PSModulePath") {
            continue;
        }
        block.extend(encode(&name));
        block.push(u16::from(b'='));
        block.extend(encode(&value));
        block.push(0);
    }
    // An empty block is two NULs.
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

/// `CreateProcessW` with `CREATE_NEW_CONSOLE`, no inherited handles and no
/// `STARTF_USESTDHANDLES`, so the program reads and writes its new window.
/// `std::process::Command` always passes kget's handles instead: the
/// output would go to kget's terminal (or into the `--jsonl` pipe) and the
/// window would stay empty. No shell is involved (see
/// `system_open::tests::nothing_runs_cmd`).
#[cfg(windows)]
fn start_in_new_console(program: &str, args: &[String]) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, PROCESS_INFORMATION,
        STARTUPINFOW,
    };

    let exe = find_program(program, std::env::var_os("PATH").as_deref()).ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, format!("{program} not found"))
    })?;
    let mut words = vec![exe.to_string_lossy().into_owned()];
    words.extend(args.iter().cloned());
    let application: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut command_line: Vec<u16> = windows_command_line(&words)
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let environment: Vec<u16> =
        window_environment(std::env::vars_os(), |s| s.encode_wide().collect());
    // SAFETY: both structs are plain data for which all zeros is valid.
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the strings are NUL-terminated UTF-16 that outlive the call,
    // the command line buffer is writable as CreateProcessW requires, the
    // environment is a UTF-16 block ended by two NULs, as its flag says, and
    // the null pointers are the documented defaults.
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            std::ptr::null(),
            &startup,
            &mut info,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateProcessW succeeded, so both handles are open and ours.
    unsafe {
        CloseHandle(info.hProcess);
        CloseHandle(info.hThread);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(pid: u32, name: &str, exe: Option<&str>) -> Running {
        Running {
            pid,
            name: name.into(),
            exe: exe.map(PathBuf::from),
            age: None,
        }
    }

    /// What [`others_among`] says of one kget that is `age` old at first and
    /// writes its id as the daemon's after `writes`, and how long it took.
    fn one_open(app: bool, age: Duration, writes: Option<Duration>) -> (Option<String>, Duration) {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::daemon::DaemonPaths::in_dirs(dir.path(), dir.path());
        let start = std::time::Instant::now();
        let list = || {
            if writes.is_some_and(|after| start.elapsed() >= after) {
                std::fs::write(paths.pid(), "12").unwrap();
            }
            let mut other = running(12, "kget.exe", Some("/kget/kget.exe"));
            other.age = Some(age + start.elapsed());
            Ok(vec![other])
        };
        let found = others_among(list, Path::new("/kget/kget.exe"), app, &[], Some(&paths));
        (found.unwrap(), start.elapsed())
    }

    /// The browser extension starts the daemon again while KGet updates.
    #[test]
    fn waits_for_a_daemon_that_has_just_been_started() {
        let late = ENDING + Duration::from_millis(500);
        let (message, _) = one_open(true, Duration::ZERO, Some(late));
        assert_eq!(message, None);
        // `kget update` does not stop it, so it says how to.
        let (message, _) = one_open(false, Duration::ZERO, Some(late));
        let message = message.expect("the daemon counts");
        assert!(message.contains("PID 12 is the daemon"), "{message}");
    }

    #[test]
    fn does_not_wait_longer_for_a_kget_that_has_been_open() {
        let (message, took) = one_open(true, STARTING, None);
        assert!(message.is_some_and(|m| m.contains("kget.exe (PID 12)")));
        assert!(took < STARTING / 2, "{took:?}");
        // One that never says what it is stops counting as new.
        let almost = STARTING - ENDING - Duration::from_millis(500);
        let (message, took) = one_open(true, almost, None);
        assert!(message.is_some_and(|m| m.contains("kget.exe (PID 12)")));
        assert!(took >= ENDING && took < STARTING, "{took:?}");
    }

    /// A script that runs `kget` again and again does not hold the update.
    #[test]
    fn does_not_wait_forever_for_new_ones() {
        let start = std::time::Instant::now();
        let list = || {
            assert!(start.elapsed() < STARTING * 2, "it still waits");
            let mut other = running(
                100 + start.elapsed().as_secs() as u32,
                "kget.exe",
                Some("/kget/kget.exe"),
            );
            other.age = Some(Duration::ZERO);
            Ok(vec![other])
        };
        let found = others_among(list, Path::new("/kget/kget.exe"), true, &[], None);
        assert!(found.unwrap().is_some());
        assert!(start.elapsed() >= STARTING);
    }

    #[test]
    fn only_the_others_of_the_installation_are_in_the_way() {
        let exe = Path::new(r"\\?\C:\Program Files\KGet\kget.exe");
        let all = vec![
            running(
                std::process::id(),
                "kget.exe",
                Some(r"C:\Program Files\KGet\kget.exe"),
            ),
            running(10, "kget.exe", Some(r"\\?\C:\Program Files\KGet\kget.exe")),
            running(
                11,
                "KGET-GUI.EXE",
                Some(r"c:\program files\kget\KGET-GUI.EXE"),
            ),
            running(
                12,
                "kget-gui.exe",
                Some(r"C:\Program Files\KGet\kget-gui.exe"),
            ),
            // Other copies: by hand, Scoop, one whose folder starts the same,
            // and the copy that updates the app.
            running(20, "kget.exe", Some(r"C:\Users\ana\Downloads\kget.exe")),
            running(
                21,
                "kget.exe",
                Some(r"C:\Users\ana\scoop\apps\kget\1.10.0\kget.exe"),
            ),
            running(22, "kget.exe", Some(r"C:\Program Files\KGet2\kget.exe")),
            running(
                23,
                "kget-gui.exe",
                Some(r"C:\Program Files\KGet\old\kget-gui.exe"),
            ),
            running(30, "kget.exe", None),
        ];
        // 12 is the app that asked for the update.
        let pids: Vec<_> = of_the_installation(exe, all.clone(), &[12])
            .iter()
            .map(|r| r.pid)
            .collect();
        assert_eq!(pids, [10, 11, 30]);
        let elsewhere = all.into_iter().filter(|r| r.pid / 10 == 2).collect();
        assert_eq!(of_the_installation(exe, elsewhere, &[]), []);
    }

    #[test]
    fn says_what_to_close_and_how() {
        let gui = running(11, "kget-gui.exe", Some("x"));
        let daemon = running(12, "kget.exe", Some("x"));
        let hidden = running(13, "kget.exe", None);
        let has = |message: &str, texts: [&str; 4]| texts.map(|t| message.contains(t));
        let texts = [
            "is the daemon",
            "kget daemon stop",
            "close the browser",
            "read its folder",
        ];

        let message = close_them(&[gui.clone(), daemon.clone()], Some(12), false);
        assert!(
            message.contains("kget-gui.exe (PID 11), kget.exe (PID 12)."),
            "{message}"
        );
        assert_eq!(
            has(&message, texts),
            [true, true, false, false],
            "{message}"
        );
        let message = close_them(&[daemon], Some(12), true);
        assert_eq!(has(&message, texts), [true, true, true, false], "{message}");
        let message = close_them(&[gui], Some(12), true);
        assert_eq!(has(&message, texts), [false; 4], "{message}");
        let message = close_them(&[hidden], None, false);
        assert_eq!(
            has(&message, texts),
            [false, false, false, true],
            "{message}"
        );
        assert!(message.contains("PID 13 counts because"), "{message}");
    }

    /// The real list. The other kget is a copy of this test program.
    #[cfg(windows)]
    #[test]
    fn finds_another_kget_of_the_same_folder_and_not_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("kget.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        assert_eq!(others_open(&exe, false, &[]).unwrap(), None);
        let mut other = Command::new(&exe)
            .args([
                "--exact",
                "self_update::tests::waits_to_be_ended",
                "--ignored",
            ])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let pid = other.id();
        let age = running_kgets().unwrap().into_iter().find(|r| r.pid == pid);
        let found = others_open(&exe, false, &[]);
        let skipped = others_open(&exe, false, &[pid]);
        let elsewhere = others_open(&dir.path().join("other").join("kget.exe"), false, &[]);
        other.kill().unwrap();
        other.wait().unwrap();
        // `other` still holds its handle here: it ended, so it does not count.
        let ended = others_open(&exe, false, &[]);
        let age = age.expect("not in the list").age.expect("no age");
        assert!(age < STARTING, "{age:?}");
        let message = found.unwrap().expect("not found");
        assert!(
            message.contains(&format!("kget.exe (PID {pid})")),
            "{message}"
        );
        assert_eq!(skipped.unwrap(), None);
        assert_eq!(elsewhere.unwrap(), None);
        assert_eq!(ended.unwrap(), None);
    }

    /// Not a test: the other kget of the one above, and a winget that hangs.
    #[test]
    #[ignore = "a program that other tests start"]
    fn waits_to_be_ended() {
        std::thread::sleep(Duration::from_secs(60));
    }

    /// A winget that never answers, one that fails and one that is not there.
    /// The first is this test program, in `waits_to_be_ended`.
    #[test]
    fn a_winget_that_does_not_answer_is_ended_and_the_installer_used() {
        let ask = |list: &[std::ffi::OsString], limit: Duration| {
            let said = std::cell::RefCell::new(Vec::new());
            let start = std::time::Instant::now();
            let has = winget_has_package(list, limit, &|m| said.borrow_mut().push(m));
            (has, said.into_inner(), start.elapsed())
        };
        let this = std::env::current_exe().unwrap();
        let program = |words: &[&str]| {
            let mut list = vec![this.clone().into_os_string()];
            list.extend(words.iter().map(Into::into));
            list
        };
        let hangs = program(&[
            "--exact",
            "self_update::tests::waits_to_be_ended",
            "--ignored",
        ]);
        let (has, said, took) = ask(&hangs, Duration::from_secs(1));
        assert!(!has);
        assert!(took < Duration::from_secs(20), "{took:?}");
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].ends_with("did not finish in 1 s and was stopped; using the installer instead"),
            "{said:?}"
        );

        let long = Duration::from_secs(60);
        let (has, said, _) = ask(&program(&["--no-such-option"]), long);
        assert!(!has && said.is_empty(), "{said:?}");
        let (has, said, _) = ask(&["kget-no-such-winget".into()], long);
        assert!(!has && said.is_empty(), "{said:?}");
        let (has, said, _) = ask(&program(&["--list", "--exact", "none"]), long);
        assert!(has && said.is_empty(), "{said:?}");
    }

    /// A server that sends one byte every 50 ms, `size` in all.
    fn drips(size: usize) -> String {
        sends(size, size)
    }

    /// [`drips`], but it says `size` and ends after `sent`.
    fn sends(size: usize, sent: usize) -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut client, _) = server.accept().unwrap();
            let _ = client.read(&mut [0; 4096]);
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n");
            let _ = client.write_all(head.as_bytes());
            for _ in 0..sent {
                std::thread::sleep(Duration::from_millis(50));
                if client.write_all(b"x").is_err() {
                    break;
                }
            }
        });
        url
    }

    #[test]
    fn a_download_that_stops_midway_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (url, proxy) = (sends(100, 3), ProxyConfig::default());
        let stopped = download_to(&url, dir.path(), &proxy, &mut |_, _| true).unwrap_err();
        let expected = "the download stopped before the end; try again later";
        assert!(stopped.message.ends_with(expected), "{stopped}");
        assert!(stopped.retryable);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_download_that_only_drips_is_stopped_and_a_slow_one_is_not() {
        let download = |size: usize, slowest: Pace| {
            let url = drips(size);
            let dir = tempfile::tempdir().unwrap();
            let start = std::time::Instant::now();
            let proxy = ProxyConfig::default();
            let done = download_at(slowest, &url, dir.path(), &proxy, &mut |_, _| true)
                .map(|file| std::fs::metadata(file.path()).unwrap().len());
            let left = std::fs::read_dir(dir.path()).unwrap().count();
            (done, start.elapsed(), left)
        };
        let within = Duration::from_secs(1);
        // At most 20 bytes a second; the whole file would take 30 s.
        let (done, took, left) = download(
            600,
            Pace {
                bytes: 1024,
                within,
            },
        );
        let message = done.unwrap_err().to_string();
        assert!(
            message.ends_with("too slow, less than 1 KB in 1 s; try again later"),
            "{message}"
        );
        assert!(took < Duration::from_secs(15), "{took:?}");
        assert_eq!(left, 0, "the part that was downloaded is removed");
        // The list of hashes has the same rule.
        let (url, proxy) = (drips(600), ProxyConfig::default());
        let start = std::time::Instant::now();
        let slow = download_text(
            Pace {
                bytes: 1024,
                within,
            },
            &url,
            &proxy,
        )
        .unwrap_err();
        assert!(
            slow.retryable && slow.message.contains("too slow"),
            "{slow}"
        );
        assert!(start.elapsed() < Duration::from_secs(15));
        // Longer than `within`, and never below the limit.
        let (done, took, _) = download(50, Pace { bytes: 2, within });
        assert_eq!(done.unwrap(), 50);
        assert!(took > 2 * within, "{took:?}");
    }

    #[test]
    fn tells_about_a_daemon_that_goes_on_in_the_old_version() {
        let (updated, started) = (Outcome::Updated, Outcome::Started);
        let old = OldDaemon::Version("1.0".into());
        let running = daemon_notice(Some(&old), &updated, false).unwrap();
        assert!(running.contains("still 1.0"), "{running}");
        // Now, not once something ends.
        assert!(
            running.contains("restarted: run kget daemon stop."),
            "{running}"
        );
        // With an installer, also about one that may come back.
        for old in [Some(&old), None] {
            let later = daemon_notice(old, &started, true).unwrap();
            assert!(
                later.contains("once the update ends, run kget daemon stop."),
                "{later}"
            );
        }
        // Nothing to say.
        assert_eq!(daemon_notice(None, &started, false), None);
        assert_eq!(daemon_notice(None, &updated, false), None);
        // The files are in place already: what it starts is the new one.
        assert_eq!(daemon_notice(None, &updated, true), None);
    }

    /// Homebrew ends well too when it does not have the new version yet.
    #[test]
    fn does_not_call_a_daemon_old_when_it_may_be_the_version_installed() {
        let brew = Outcome::Finished {
            program: "brew".into(),
        };
        let old = OldDaemon::Version("1.0".into());
        let notice = daemon_notice(Some(&old), &brew, true).unwrap();
        assert!(!notice.contains("still"), "{notice}");
        assert!(
            notice.contains("If kget --version shows another"),
            "{notice}"
        );
        assert!(notice.contains("run kget daemon stop."), "{notice}");
        assert_eq!(daemon_notice(None, &brew, true), None);
    }

    #[test]
    fn the_installer_never_restarts_windows() {
        let msi = Path::new("C:\\Users\\Ana Maria\\KGet-9.9.9-windows-x64.msi");
        let mut words = vec!["msiexec".to_string()];
        words.extend(msi_args(msi));
        assert_eq!(
            windows_command_line(&words),
            "msiexec /i \"C:\\Users\\Ana Maria\\KGet-9.9.9-windows-x64.msi\" /passive /norestart"
        );
    }

    #[test]
    fn the_desktop_app_is_never_replaced_by_the_command_line_tool() {
        let dir = tempfile::tempdir().unwrap();
        for (os, suffix) in [("linux", ""), ("windows", ".exe")] {
            let at = |name: &str| dir.path().join(format!("{name}{suffix}"));
            let gui_file = format!("kget-9.9.9-{os}-x64-gui{suffix}");
            let cli_file = format!("kget-9.9.9-{os}-x64{suffix}");
            let steps = |exe: PathBuf| -> Vec<(String, PathBuf)> {
                plan(&Install::Standalone { exe }, "9.9.9", os, "x86_64", false)
                    .into_iter()
                    .map(|s| match s {
                        Step::Replace { asset, target } => (asset, target),
                        other => panic!("{other:?}"),
                    })
                    .collect()
            };
            // Alone, under the usual name or the one it was downloaded with.
            for name in ["kget-gui", "kget-1.10.0-linux-x64-gui"] {
                assert_eq!(steps(at(name)), [(gui_file.clone(), at(name))]);
            }
            // With the other one beside it, both are replaced, the app first.
            let both = [(gui_file, at("kget-gui")), (cli_file, at("kget"))];
            std::fs::write(at("kget"), "").unwrap();
            assert_eq!(steps(at("kget-gui")), both);
            std::fs::write(at("kget-gui"), "").unwrap();
            assert_eq!(steps(at("kget")), both);
        }
    }

    #[test]
    fn cargo_install_keeps_the_features() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let plain = ["install", "Kget", "--locked", "--force"];
        assert_eq!(cargo_install_args(&bin), plain);
        let record = |kget: &str| {
            format!(
                r#"{{"installs":{{"Kgetter 1.0.0 (x)":{{"features":["other"]}},"Kget 1.9.3 (registry)":{kget}}}}}"#
            )
        };
        let args = |kget: &str| cargo_features(&record(kget)).join(" ");
        let features =
            r#"{"features":["gui","http3"],"all_features":false,"no_default_features":false}"#;
        assert_eq!(args(features), "--features gui,http3");
        let none = r#"{"features":[],"all_features":false,"no_default_features":true}"#;
        assert_eq!(args(none), "--no-default-features");
        let all = r#"{"features":[],"all_features":true,"no_default_features":false}"#;
        assert_eq!(args(all), "--all-features");
        assert!(cargo_features("not json").is_empty());
        std::fs::write(dir.path().join(".crates2.json"), record(features)).unwrap();
        assert_eq!(cargo_install_args(&bin)[4..], ["--features", "gui,http3"]);
    }

    #[test]
    fn several_files_are_replaced_together_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let new = |text: &str| {
            let mut f = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            f.write_all(text.as_bytes()).unwrap();
            f
        };
        let at = |name: &str| dir.path().join(name);
        let read = |name: &str| std::fs::read_to_string(at(name)).unwrap();
        std::fs::write(at("kget-gui"), "old gui").unwrap();
        std::fs::write(at("kget"), "old kget").unwrap();
        // The second one cannot be put in a folder that does not exist.
        let e = replace_all(vec![
            (new("new gui"), at("kget-gui")),
            (new("new kget"), at("missing/kget")),
        ])
        .unwrap_err();
        assert!(e.0.contains("cannot write"), "{e}");
        assert_eq!(
            (read("kget-gui"), read("kget")),
            ("old gui".into(), "old kget".into())
        );

        replace_all(vec![
            (new("new gui"), at("kget-gui")),
            (new("new kget"), at("kget")),
        ])
        .unwrap();
        assert_eq!(
            (read("kget-gui"), read("kget")),
            ("new gui".into(), "new kget".into())
        );
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            2,
            "nothing left behind"
        );
    }

    fn probe(exe: &str, os: &'static str) -> Probe {
        Probe {
            exe: PathBuf::from(exe),
            appimage: None,
            appdir: None,
            scoop_roots: Vec::new(),
            cargo_bin: Some(PathBuf::from("/home/ana/.cargo/bin")),
            os,
        }
    }

    fn no_owner(_: &Path) -> Option<Owner> {
        None
    }

    #[test]
    fn detects_each_install() {
        assert_eq!(
            detect(
                &probe("/opt/homebrew/Cellar/kget/1.9.0/bin/kget", "macos"),
                no_owner
            ),
            Install::Homebrew {
                prefix: "/opt/homebrew".into()
            }
        );
        assert_eq!(
            detect(
                &probe(
                    "/home/linuxbrew/.linuxbrew/Cellar/kget/1.9.0/bin/kget",
                    "linux"
                ),
                no_owner
            ),
            Install::Homebrew {
                prefix: "/home/linuxbrew/.linuxbrew".into()
            }
        );
        assert_eq!(
            detect(
                &probe(r"C:\Users\Ana\scoop\apps\kget\1.9.0\kget.exe", "windows"),
                no_owner
            ),
            Install::Scoop { global: false }
        );
        assert_eq!(
            detect(
                &probe(r"C:\ProgramData\scoop\apps\kget\1.9.0\kget.exe", "windows"),
                no_owner
            ),
            Install::Scoop { global: true }
        );
        assert_eq!(
            detect(
                &probe(r"C:\Program Files\KGet\kget.exe", "windows"),
                no_owner
            ),
            Install::Msi
        );
        assert_eq!(
            detect(&probe("/usr/bin/kget", "linux"), |_| Some(Owner::Dpkg)),
            Install::Deb
        );
        assert_eq!(
            detect(&probe("/usr/bin/kget", "linux"), |_| Some(Owner::Pacman)),
            Install::Pacman
        );
        assert_eq!(
            detect(&probe("/home/ana/bin/kget", "linux"), no_owner),
            Install::Standalone {
                exe: "/home/ana/bin/kget".into()
            }
        );
        let mut p = probe("/tmp/.mount_KGet/usr/bin/kget", "linux");
        p.appimage = Some("/home/ana/KGet.AppImage".into());
        p.appdir = Some("/tmp/.mount_KGet".into());
        assert_eq!(
            detect(&p, |_| Some(Owner::Dpkg)),
            Install::AppImage {
                path: "/home/ana/KGet.AppImage".into()
            }
        );
    }

    #[test]
    fn appimage_counts_only_for_an_exe_inside_it() {
        // kget run from the terminal of an editor shipped as an AppImage:
        // APPIMAGE and APPDIR are the editor's.
        let mut p = probe("/home/ana/bin/kget", "linux");
        p.appimage = Some("/home/ana/Applications/Cursor.AppImage".into());
        p.appdir = Some("/tmp/.mount_CursorAb12".into());
        assert_eq!(
            detect(&p, no_owner),
            Install::Standalone {
                exe: "/home/ana/bin/kget".into()
            }
        );
        // APPIMAGE without APPDIR is not trusted either.
        p.appdir = None;
        assert!(matches!(detect(&p, no_owner), Install::Standalone { .. }));
        // A sibling folder whose name starts the same is not inside.
        let mut q = probe("/tmp/.mount_KGet2/usr/bin/kget", "linux");
        q.appimage = Some("/home/ana/KGet.AppImage".into());
        q.appdir = Some("/tmp/.mount_KGet".into());
        assert!(matches!(detect(&q, no_owner), Install::Standalone { .. }));
    }

    /// `name.app` in `dir` with `id` as its bundle identifier.
    fn fake_app(dir: &Path, name: &str, id: &str) -> PathBuf {
        let bundle = dir.join(format!("{name}.app"));
        let macos = bundle.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("KGet"), b"app").unwrap();
        std::fs::write(macos.join("kget-bin"), b"cli").unwrap();
        std::fs::write(
            bundle.join("Contents/Info.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
                 \t<key>CFBundleExecutable</key>\n\t<string>KGet</string>\n\
                 \t<key>CFBundleIdentifier</key>\n\t<string>{id}</string>\n</dict>\n</plist>\n"
            ),
        )
        .unwrap();
        bundle
    }

    #[test]
    fn only_kgets_own_app_is_a_mac_app() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let kget = fake_app(dir.path(), "KGet", APP_BUNDLE_ID);
        assert_eq!(
            detect(
                &probe(&format!("{root}/KGet.app/Contents/MacOS/kget-bin"), "macos"),
                no_owner
            ),
            Install::MacApp {
                bundle: PathBuf::from(format!("{root}/KGet.app"))
            }
        );
        assert!(is_kget_app(&kget));
        // Another app that ships a kget, even one named KGet.
        fake_app(dir.path(), "Foo", "com.example.foo");
        let foo = format!("{root}/Foo.app/Contents/MacOS/kget-bin");
        assert!(matches!(
            detect(&probe(&foo, "macos"), no_owner),
            Install::Unmanaged { .. }
        ));
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        let fake = fake_app(&other, "KGet", "com.example.kget");
        assert!(!is_kget_app(&fake));
        // A bundle without Info.plist is not KGet's either.
        std::fs::remove_file(kget.join("Contents/Info.plist")).unwrap();
        assert!(!is_kget_app(&kget));
        // Unmanaged plans nothing but a message.
        assert!(matches!(
            plan(
                &detect(&probe(&foo, "macos"), no_owner),
                "1.9.1",
                "macos",
                "aarch64",
                false
            )[..],
            [Step::Manual(_)]
        ));
    }

    #[test]
    fn reads_a_plist_string() {
        let xml = "<dict><key>A</key>\n  <string> x </string><key>CFBundleIdentifier</key><string>id</string></dict>";
        assert_eq!(plist_string(xml, "A").as_deref(), Some("x"));
        assert_eq!(
            plist_string(xml, "CFBundleIdentifier").as_deref(),
            Some("id")
        );
        assert_eq!(plist_string(xml, "B"), None);
        // The next <string> belongs to another key.
        assert_eq!(
            plist_string("<key>A</key><true/><key>B</key><string>b</string>", "A"),
            None
        );
    }

    #[test]
    fn copies_kget_update_must_not_replace() {
        let um = |exe: &str, os: &'static str, owner: Option<Owner>| {
            matches!(
                detect(&probe(exe, os), |_| owner),
                Install::Unmanaged { .. }
            )
        };
        assert!(um("/home/ana/src/KGet/target/release/kget", "linux", None));
        assert!(um(
            "/home/ana/src/KGet/target/x86_64-unknown-linux-musl/release/kget",
            "linux",
            None
        ));
        assert!(um(r"C:\src\KGet\target\debug\kget.exe", "windows", None));
        assert!(um("/nix/store/abc-kget-1.9.0/bin/kget", "linux", None));
        assert!(um("/usr/bin/kget", "linux", Some(Owner::Rpm)));
        // A folder called target that is not a cargo build is fine.
        assert!(!um("/srv/target/kget", "linux", None));
    }

    #[test]
    fn scoop_roots_from_the_environment() {
        let mut p = probe(r"D:\Tools\apps\kget\1.9.0\kget.exe", "windows");
        assert!(matches!(detect(&p, no_owner), Install::Standalone { .. }));
        p.scoop_roots = vec![(r"D:\Tools".into(), false)];
        assert_eq!(detect(&p, no_owner), Install::Scoop { global: false });
        p.scoop_roots = vec![(r"d:\tools\".into(), true)];
        assert_eq!(detect(&p, no_owner), Install::Scoop { global: true });
    }

    #[test]
    fn detects_cargo_install() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = probe("", "linux");
        p.exe = dir.path().join("kget");
        p.cargo_bin = Some(dir.path().to_path_buf());
        assert_eq!(
            detect(&p, |_| Some(Owner::Dpkg)),
            Install::Cargo {
                bin_dir: dir.path().to_path_buf()
            }
        );
    }

    #[test]
    fn package_owner_is_asked_only_on_linux() {
        let asked = std::cell::Cell::new(false);
        let owner = |_: &Path| {
            asked.set(true);
            Some(Owner::Dpkg)
        };
        assert!(matches!(
            detect(&probe("/usr/local/bin/kget", "macos"), owner),
            Install::Standalone { .. }
        ));
        assert!(!asked.get());
    }

    #[test]
    fn release_file_names() {
        assert_eq!(
            binary_asset("1.9.1", "macos", "aarch64", false).as_deref(),
            Some("kget-1.9.1-macos-arm64")
        );
        assert_eq!(
            binary_asset("1.9.1", "macos", "x86_64", false).as_deref(),
            Some("kget-1.9.1-macos-x64")
        );
        assert_eq!(
            binary_asset("1.9.1", "linux", "x86_64", true).as_deref(),
            Some("kget-1.9.1-linux-x64-static")
        );
        assert_eq!(
            binary_asset("1.9.1", "linux", "aarch64", false).as_deref(),
            Some("kget-1.9.1-linux-arm64")
        );
        assert_eq!(
            binary_asset("1.9.1", "windows", "x86_64", false).as_deref(),
            Some("kget-1.9.1-windows-x64.exe")
        );
        assert_eq!(binary_asset("1.9.1", "windows", "aarch64", false), None);
        assert_eq!(binary_asset("1.9.1", "freebsd", "x86_64", false), None);
        assert_eq!(
            gui_asset("1.9.1", "linux", "x86_64").as_deref(),
            Some("kget-1.9.1-linux-x64-gui")
        );
    }

    #[test]
    fn plans() {
        let brew = plan(
            &Install::Homebrew {
                prefix: "/opt/homebrew".into(),
            },
            "1.9.1",
            "macos",
            "aarch64",
            false,
        );
        assert_eq!(
            brew,
            vec![Step::Run {
                // Path::join uses the platform's separator.
                program: Path::new("/opt/homebrew")
                    .join("bin/brew")
                    .to_string_lossy()
                    .into_owned(),
                args: vec!["upgrade".into(), BREW_FORMULA.into()],
            }]
        );
        assert!(matches!(
            plan(
                &Install::Scoop { global: false },
                "1.9.1",
                "windows",
                "x86_64",
                false
            )[..],
            [Step::RunAfterExit { .. }]
        ));
        assert!(matches!(
            plan(
                &Install::Scoop { global: true },
                "1.9.1",
                "windows",
                "x86_64",
                false
            )[..],
            [Step::Manual(_)]
        ));
        assert_eq!(
            plan(&Install::Msi, "1.9.1", "windows", "x86_64", false),
            vec![Step::WingetOrMsi {
                asset: "KGet-1.9.1-windows-x64.msi".into()
            }]
        );
        assert_eq!(
            plan(&Install::Deb, "1.9.1", "linux", "x86_64", false),
            vec![Step::InstallDeb {
                asset: "kget_1.9.1_amd64.deb".into()
            }]
        );
        assert!(matches!(
            plan(&Install::Deb, "1.9.1", "linux", "aarch64", false)[..],
            [Step::Manual(_)]
        ));
        assert!(matches!(
            plan(&Install::Pacman, "1.9.1", "linux", "x86_64", false)[..],
            [Step::Manual(_)]
        ));
        assert_eq!(
            plan(
                &Install::MacApp {
                    bundle: "/Applications/KGet.app".into()
                },
                "1.9.1",
                "macos",
                "aarch64",
                false
            ),
            vec![Step::ReplaceApp {
                asset: "KGet-1.9.1-macOS-Native.dmg".into(),
                bundle: "/Applications/KGet.app".into()
            }]
        );
        assert!(matches!(
            plan(
                &Install::MacApp {
                    bundle: "/Applications/KGet.app".into()
                },
                "1.9.1",
                "macos",
                "x86_64",
                false
            )[..],
            [Step::Manual(_)]
        ));
        assert!(matches!(
            plan(
                &Install::Cargo {
                    bin_dir: "C:/Users/a/.cargo/bin".into()
                },
                "1.9.1",
                "windows",
                "x86_64",
                false
            )[..],
            [Step::RunAfterExit { .. }]
        ));
    }

    #[test]
    fn standalone_plan_includes_a_gui_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("kget");
        std::fs::write(&exe, b"old").unwrap();
        let only = plan(
            &Install::Standalone { exe: exe.clone() },
            "1.9.1",
            "linux",
            "x86_64",
            false,
        );
        assert_eq!(only.len(), 1);
        std::fs::write(dir.path().join("kget-gui"), b"old").unwrap();
        let both = plan(
            &Install::Standalone { exe },
            "1.9.1",
            "linux",
            "x86_64",
            false,
        );
        // The GUI goes first.
        assert_eq!(
            both[0],
            Step::Replace {
                asset: "kget-1.9.1-linux-x64-gui".into(),
                target: dir.path().join("kget-gui")
            }
        );
        assert!(matches!(&both[1], Step::Replace { asset, .. } if asset == "kget-1.9.1-linux-x64"));
    }

    #[test]
    fn parses_sha256sums() {
        let h = "a".repeat(64);
        let text =
            format!("{h}  kget-1.9.1-macos-arm64\n{h} *KGet-1.9.1-windows-x64.msi\nnot a line\n");
        assert_eq!(
            parse_sums(&text),
            vec![
                (h.clone(), "kget-1.9.1-macos-arm64".to_string()),
                (h, "KGet-1.9.1-windows-x64.msi".to_string())
            ]
        );
    }

    fn release_with(url: &str) -> LatestRelease {
        LatestRelease {
            info: crate::update::UpdateInfo {
                current: "1.9.0".into(),
                latest: "1.9.1".into(),
                newer: true,
                url: String::new(),
            },
            assets: vec![ReleaseAsset {
                name: "kget-1.9.1-linux-x64".into(),
                browser_download_url: url.into(),
            }],
        }
    }

    #[test]
    fn downloads_only_from_kgets_releases() {
        let ours = format!("{DOWNLOAD_PREFIX}v1.9.1/kget-1.9.1-linux-x64");
        let name = "kget-1.9.1-linux-x64";
        assert_eq!(asset_url(&release_with(&ours), name, false).unwrap(), ours);
        for other in [
            "http://127.0.0.1:9/dl/kget-1.9.1-linux-x64",
            "https://github.com/someone/KGet/releases/download/v1.9.1/kget",
            "https://github.com/davimf721/KGet/releases/downloadX/kget",
        ] {
            assert!(
                asset_url(&release_with(other), name, false).is_err(),
                "{other}"
            );
        }
        // A test server is accepted only when execute() allows it.
        assert!(asset_url(&release_with("http://127.0.0.1:9/dl/x"), name, true).is_ok());
        assert!(asset_url(&release_with(&ours), "missing", false).is_err());
    }

    #[test]
    fn tests_replace_only_the_named_file() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("kget");
        std::fs::write(&exe, b"old").unwrap();
        let named = Some(exe.as_os_str());
        assert!(test_may_replace(&exe, named));
        assert!(test_may_replace(&dir.path().join("kget-gui"), named));
        assert!(test_may_replace(&dir.path().join("kget-gui.exe"), named));
        assert!(!test_may_replace(&dir.path().join("other"), named));
        assert!(!test_may_replace(Path::new("/usr/bin/kget"), named));
        assert!(!test_may_replace(&exe, None));
        assert!(!test_may_replace(&exe, Some("".as_ref())));
    }

    #[test]
    fn names_of_old_copies() {
        assert!(is_old_of("kget.exe.old", "kget.exe"));
        assert!(is_old_of("kget.exe.old.3", "kget.exe"));
        assert!(!is_old_of("kget.exe.old.", "kget.exe"));
        assert!(!is_old_of("kget.exe.old.x", "kget.exe"));
        assert!(!is_old_of("kget.exe.older", "kget.exe"));
        assert!(!is_old_of("kget.exe", "kget.exe"));
        assert!(!is_old_of("kget-gui.exe.old", "kget.exe"));
    }

    #[test]
    fn a_second_update_with_an_old_copy_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("kget-gui.exe");
        std::fs::write(&target, b"v1").unwrap();
        // A .old that cannot be removed, as a running tray app's image on
        // Windows (here a folder, which remove_file cannot delete).
        std::fs::create_dir(old_path(&target)).unwrap();
        std::fs::write(old_path(&target).join("x"), b"").unwrap();
        let new = |bytes: &[u8]| {
            let mut f = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
            f.write_all(bytes).unwrap();
            f
        };
        replace_file(new(b"v2"), &target, true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"v2");
        assert_eq!(
            std::fs::read(dir.path().join("kget-gui.exe.old.1")).unwrap(),
            b"v1"
        );
        // And again: .old.1 is free (removable) and is reused.
        replace_file(new(b"v3"), &target, true).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"v3");
        assert_eq!(
            std::fs::read(dir.path().join("kget-gui.exe.old.1")).unwrap(),
            b"v2"
        );
        // cleanup_old removes the old copies it can and leaves the rest.
        std::fs::write(dir.path().join("kget.exe.old.7"), b"").unwrap();
        std::fs::write(dir.path().join("notes.old"), b"").unwrap();
        cleanup_old(&dir.path().join("kget.exe"));
        assert!(!dir.path().join("kget-gui.exe.old.1").exists());
        assert!(!dir.path().join("kget.exe.old.7").exists());
        assert!(dir.path().join("notes.old").exists());
        assert!(old_path(&target).is_dir());
        assert_eq!(std::fs::read(&target).unwrap(), b"v3");
    }

    #[test]
    fn escapes_regex_characters() {
        assert_eq!(
            ere_escape("/Apps (old)+[x]/K.app"),
            r"/Apps \(old\)\+\[x\]/K\.app"
        );
        assert_eq!(ere_escape("plain/path"), "plain/path");
    }

    /// pgrep finds an app whose folder has regex characters in its name.
    #[cfg(unix)]
    #[test]
    fn finds_a_running_app_in_a_folder_with_regex_characters() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Apps (old)+[1]").join("KGet.app");
        let macos = bundle.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe = macos.join("KGet");
        // A script, not a copy of sleep: some sleep binaries are multi-call
        // ones that look at their own name (uutils on Ubuntu) and would
        // exit at once as "KGet". Its command line contains the path.
        std::fs::write(&exe, "#!/bin/sh\nwhile :; do sleep 1; done\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(!app_is_running(&bundle));
        // On Linux, a fork by another test thread while the script was
        // still open for writing makes exec fail with ETXTBSY: try again.
        let mut child = (0..50)
            .find_map(|_| match Command::new(&exe).spawn() {
                Err(e) if e.raw_os_error() == Some(26) => {
                    std::thread::sleep(Duration::from_millis(50));
                    None
                }
                other => Some(other.unwrap()),
            })
            .expect("spawn the fake app");
        let mut seen = false;
        for _ in 0..50 {
            if app_is_running(&bundle) {
                seen = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert!(seen, "pgrep did not find {}", exe.display());
    }

    #[test]
    fn quotes_a_windows_command_line() {
        assert_eq!(
            windows_command_line(&[
                r"C:\Users\Ana Maria\.cargo\bin\cargo.exe",
                "install",
                "Kget",
            ]),
            r#""C:\Users\Ana Maria\.cargo\bin\cargo.exe" install Kget"#
        );
        // The Scoop step: one argument with spaces, semicolons and quotes.
        assert_eq!(
            windows_command_line(&["powershell", "-Command", "a; Read-Host 'x y'"]),
            r#"powershell -Command "a; Read-Host 'x y'""#
        );
        assert_eq!(windows_command_line(&["a", ""]), r#"a """#);
        assert_eq!(windows_command_line(&[r#"say "hi""#]), r#""say \"hi\"""#);
        // Backslashes count only before a quote.
        assert_eq!(windows_command_line(&[r"C:\a b\"]), r#""C:\a b\\""#);
        assert_eq!(windows_command_line(&[r#"x\"y z"#]), r#""x\\\"y z""#);
        assert_eq!(windows_command_line(&[r"C:\no\space"]), r"C:\no\space");
        // Shell characters are plain text: no shell reads this line.
        assert_eq!(windows_command_line(&["a&b|c"]), "a&b|c");
    }

    /// Only `PSModulePath` is taken out, whatever its case (KGE-133).
    #[test]
    fn the_new_window_gets_the_environment_without_psmodulepath() {
        let block = |vars: &[(&str, &str)]| {
            let vars = vars.iter().map(|(k, v)| (k.into(), v.into()));
            let units = window_environment(vars, |s| {
                s.to_str().unwrap().encode_utf16().collect::<Vec<u16>>()
            });
            String::from_utf16(&units).unwrap()
        };
        assert_eq!(
            block(&[
                ("=C:", r"C:\Users"),
                ("Path", r"C:\a;C:\b"),
                ("PSModulePath", r"C:\Program Files\PowerShell\7\Modules"),
                ("PSMODULEPATH", "x"),
                ("PSModulePathOld", "kept"),
                ("SCOOP", "D:\\ação"),
            ]),
            "=C:=C:\\Users\0Path=C:\\a;C:\\b\0PSModulePathOld=kept\0SCOOP=D:\\ação\0\0"
        );
        assert_eq!(block(&[("PSModulePath", "x")]), "\0\0");
    }

    #[test]
    fn finds_a_program_on_the_path_but_not_in_the_current_folder() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("winget.exe"), b"").unwrap();
        std::fs::write(bin.join("tool"), b"").unwrap();
        let path = std::env::join_paths([Path::new("relative"), bin.as_path()]).unwrap();
        assert_eq!(
            find_program("winget", Some(&path)),
            Some(bin.join("winget.exe"))
        );
        assert_eq!(find_program("tool", Some(&path)), Some(bin.join("tool")));
        assert_eq!(find_program("missing", Some(&path)), None);
        assert_eq!(find_program("winget", None), None);
        // A relative folder in PATH (here the current one) is skipped.
        let cwd_only = std::env::join_paths([Path::new(".")]).unwrap();
        assert_eq!(find_program("Cargo.toml", Some(&cwd_only)), None);
        // A link that cannot be followed (as winget's app execution alias)
        // still counts.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("nowhere"), bin.join("alias.exe")).unwrap();
            assert!(std::fs::metadata(bin.join("alias.exe")).is_err());
            assert_eq!(
                find_program("alias", Some(&path)),
                Some(bin.join("alias.exe"))
            );
        }
        // A folder is not a program.
        std::fs::create_dir(bin.join("folder.exe")).unwrap();
        assert_eq!(find_program("folder", Some(&path)), None);
        // A program with a folder is taken as is.
        let full = bin.join("tool");
        assert_eq!(
            find_program(&full.to_string_lossy(), Some(&path)),
            Some(full.clone())
        );
    }

    #[test]
    fn old_path_appends_old() {
        assert_eq!(
            old_path(Path::new("/x/kget.exe")),
            PathBuf::from("/x/kget.exe.old")
        );
    }
}
