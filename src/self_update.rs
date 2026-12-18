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
//! On Windows a running executable cannot be replaced or removed, so the
//! package managers (Scoop, winget, cargo) and the `.msi` are started in
//! their own window and `kget update` exits right away; a standalone
//! `kget.exe` is renamed to `kget.exe.old` (removed by the next
//! `kget update`) and the new one takes its name.
//!
//! Under `KGET_TEST`, no package manager, installer or `hdiutil` is run,
//! and a file is replaced only when [`EXE_ENV`] names it: a test never
//! changes the binary that runs it.

use crate::config::ProxyConfig;
use crate::update::{LatestRelease, ReleaseAsset};
use sha2::{Digest, Sha256};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Replaces the path of the running executable (tests).
pub const EXE_ENV: &str = "KGET_UPDATE_EXE";
/// The only place release files are downloaded from, unless
/// `KGET_UPDATE_URL` points at a test server.
pub const DOWNLOAD_PREFIX: &str = "https://github.com/davimf721/KGet/releases/download/";
/// Homebrew formula of the tap.
pub const BREW_FORMULA: &str = "davimf721/kget/kget";
/// winget package identifier.
pub const WINGET_ID: &str = "davimf721.KGet";

/// How this copy of KGet was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// `brew install`, with the Homebrew prefix (`/opt/homebrew`)
    Homebrew { prefix: PathBuf },
    /// `scoop install kget`
    Scoop,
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
}

impl fmt::Display for Install {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Install::Homebrew { .. } => write!(f, "Homebrew"),
            Install::Scoop => write!(f, "Scoop"),
            Install::Msi => write!(f, "the Windows installer (.msi or winget)"),
            Install::Cargo { .. } => write!(f, "cargo install"),
            Install::Deb => write!(f, "the .deb package"),
            Install::Pacman => write!(f, "a pacman package (AUR)"),
            Install::AppImage { path } => write!(f, "an AppImage ({})", path.display()),
            Install::MacApp { bundle } => write!(f, "the macOS app ({})", bundle.display()),
            Install::Standalone { exe } => write!(f, "a standalone binary ({})", exe.display()),
        }
    }
}

/// Package that owns a file, as the Linux package manager reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Dpkg,
    Pacman,
}

/// Facts about the running copy that [`detect`] needs.
#[derive(Debug, Clone)]
pub struct Probe {
    /// The executable, links resolved
    pub exe: PathBuf,
    /// `APPIMAGE`, set by the AppImage runtime
    pub appimage: Option<PathBuf>,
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
        Ok(Self {
            exe,
            appimage: std::env::var_os("APPIMAGE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            cargo_bin,
            os: std::env::consts::OS,
        })
    }
}

/// How the copy described by `probe` was installed. `owner` asks the Linux
/// package manager who owns a file (see [`package_owner`]).
pub fn detect(probe: &Probe, owner: impl Fn(&Path) -> Option<Owner>) -> Install {
    if let Some(path) = &probe.appimage {
        return Install::AppImage { path: path.clone() };
    }
    let exe = &probe.exe;
    // Compare with forward slashes and, on Windows, without case.
    let mut text = exe.to_string_lossy().replace('\\', "/");
    if probe.os == "windows" {
        text = text.to_lowercase();
    }
    if let Some(i) = text.find("/Cellar/kget/") {
        return Install::Homebrew {
            prefix: PathBuf::from(&text[..i]),
        };
    }
    if let Some(i) = text.find(".app/Contents/MacOS/") {
        return Install::MacApp {
            bundle: PathBuf::from(&text[..i + ".app".len()]),
        };
    }
    if probe.os == "windows" {
        if text.contains("/scoop/apps/kget/") {
            return Install::Scoop;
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
    if probe.os == "linux" {
        match owner(exe) {
            Some(Owner::Dpkg) => return Install::Deb,
            Some(Owner::Pacman) => return Install::Pacman,
            None => {}
        }
    }
    Install::Standalone { exe: exe.clone() }
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let a = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let b = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    a == b
}

/// Which Linux package manager owns `path`, if any (runs `dpkg -S` and
/// `pacman -Qqo`, without a shell, output discarded).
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
        Install::Scoop => vec![Step::RunAfterExit {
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
            let args = vec![
                "install".into(),
                "Kget".into(),
                "--locked".into(),
                "--force".into(),
            ];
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
            let Some(asset) = binary_asset(version, os, arch, static_build) else {
                return vec![manual_download()];
            };
            let mut steps = vec![Step::Replace {
                asset,
                target: exe.clone(),
            }];
            // A kget-gui next to kget comes from the same release.
            let gui = exe.with_file_name(if windows { "kget-gui.exe" } else { "kget-gui" });
            if gui.is_file()
                && let Some(asset) = gui_asset(version, os, arch)
            {
                steps.push(Step::Replace { asset, target: gui });
            }
            steps
        }
    }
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

/// What [`execute`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The new version is in place
    Updated,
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
    let test = cfg!(test) || std::env::var_os(crate::system_open::TEST_ENV).is_some();
    let mut outcome = Outcome::Updated;
    let sums = std::cell::OnceCell::new();
    let checksums = || -> Result<&Vec<(String, String)>, UpdateFailed> {
        if sums.get().is_none() {
            let name = format!("SHA256SUMS-{}.txt", release.info.latest);
            let url = asset_url(release, &name)?;
            let _ = sums.set(parse_sums(&download_text(&url, proxy)?));
        }
        sums.get()
            .ok_or_else(|| UpdateFailed("cannot read the release's SHA256SUMS".into()))
    };
    let fetch = |asset: &str, dir: &Path| -> Result<tempfile::NamedTempFile, UpdateFailed> {
        let expected = checksums()?
            .iter()
            .find(|(_, n)| n == asset)
            .map(|(h, _)| h.clone())
            .ok_or_else(|| UpdateFailed(format!("{asset} is not in the release's SHA256SUMS")))?;
        let url = asset_url(release, asset)?;
        status(format!("Downloading {asset}"));
        let file = download_to(&url, dir, proxy)?;
        status(format!("Checking the SHA-256 of {asset}"));
        let got = sha256_file(file.path())?;
        if !got.eq_ignore_ascii_case(&expected) {
            return fail(format!(
                "{asset} does not match the release's SHA256SUMS (expected {expected}, got {got}); \
                 nothing was changed"
            ));
        }
        Ok(file)
    };
    for step in steps {
        match step {
            Step::Manual(m) => return Ok(Outcome::Manual(m.clone())),
            Step::Run { program, args } => {
                refuse_in_test(test, step)?;
                status(format!("Running: {program} {}", args.join(" ")));
                run_and_wait(program, args, jsonl)?;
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
                if winget_has_package() {
                    let args: Vec<String> = ["upgrade", "--id", WINGET_ID, "-e"]
                        .map(String::from)
                        .to_vec();
                    status(format!(
                        "Starting in a new window: winget {}",
                        args.join(" ")
                    ));
                    start_detached("winget", &args)?;
                } else {
                    let dir = std::env::temp_dir();
                    let file = fetch(asset, &dir)?;
                    let msi = dir.join(asset);
                    file.persist(&msi)
                        .map_err(|e| UpdateFailed(format!("cannot save {asset}: {e}")))?;
                    let args = vec![
                        "/i".to_string(),
                        msi.to_string_lossy().into_owned(),
                        "/passive".to_string(),
                    ];
                    status(format!(
                        "Starting the installer: msiexec {}",
                        args.join(" ")
                    ));
                    start_detached("msiexec", &args)?;
                }
                outcome = Outcome::Started;
            }
            Step::Replace { asset, target } => {
                if test && std::env::var_os(EXE_ENV).is_none() {
                    return fail(format!(
                        "{} is set, so kget update replaces nothing unless {EXE_ENV} names the file",
                        crate::system_open::TEST_ENV
                    ));
                }
                let dir = target
                    .parent()
                    .ok_or_else(|| UpdateFailed(format!("{} has no folder", target.display())))?;
                let file = fetch(asset, dir).map_err(|e| writable_hint(e, dir))?;
                status(format!("Replacing {}", target.display()));
                replace_file(file, target)?;
            }
            Step::InstallDeb { asset } => {
                refuse_in_test(test, step)?;
                let dir = std::env::temp_dir();
                let file = fetch(asset, &dir)?;
                let deb = dir.join(asset);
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
                let result = run_and_wait(&program, &args, jsonl);
                let _ = std::fs::remove_file(&deb);
                result?;
            }
            Step::ReplaceApp { asset, bundle } => {
                refuse_in_test(test, step)?;
                if app_is_running(bundle) {
                    return fail(
                        "The KGet app is open: quit it (KGet menu, Quit) and run kget update again",
                    );
                }
                let parent = bundle
                    .parent()
                    .ok_or_else(|| UpdateFailed(format!("{} has no folder", bundle.display())))?;
                let work = tempfile::tempdir()
                    .map_err(|e| UpdateFailed(format!("cannot create a temporary folder: {e}")))?;
                let dmg = fetch(asset, work.path())?;
                status(format!("Replacing {}", bundle.display()));
                replace_app(dmg.path(), work.path(), bundle, parent)?;
            }
        }
    }
    Ok(outcome)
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
/// unless `KGET_UPDATE_URL` points at another server (tests).
fn asset_url(release: &LatestRelease, name: &str) -> Result<String, UpdateFailed> {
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
    let custom_server =
        std::env::var_os(crate::update::UPDATE_URL_ENV).is_some_and(|v| !v.is_empty());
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

fn get(url: &str, proxy: &ProxyConfig) -> Result<reqwest::blocking::Response, UpdateFailed> {
    let resp = client(proxy)?
        .get(url)
        .send()
        .map_err(|e| UpdateFailed(format!("cannot download {url}: {e}")))?;
    if !resp.status().is_success() {
        return fail(format!(
            "cannot download {url}: HTTP {}",
            resp.status().as_u16()
        ));
    }
    Ok(resp)
}

fn download_text(url: &str, proxy: &ProxyConfig) -> Result<String, UpdateFailed> {
    let mut text = String::new();
    get(url, proxy)?
        .take(1 << 20)
        .read_to_string(&mut text)
        .map_err(|e| UpdateFailed(format!("cannot read {url}: {e}")))?;
    Ok(text)
}

/// Download `url` into a new temporary file in `dir`.
fn download_to(
    url: &str,
    dir: &Path,
    proxy: &ProxyConfig,
) -> Result<tempfile::NamedTempFile, UpdateFailed> {
    let mut file = tempfile::Builder::new()
        .prefix(".kget-update-")
        .tempfile_in(dir)
        .map_err(|e| UpdateFailed(format!("cannot write to {}: {e}", dir.display())))?;
    let mut resp = get(url, proxy)?;
    std::io::copy(&mut resp, file.as_file_mut())
        .map_err(|e| UpdateFailed(format!("cannot download {url}: {e}")))?;
    file.as_file_mut()
        .flush()
        .map_err(|e| UpdateFailed(format!("cannot write {}: {e}", file.path().display())))?;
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

/// Remove what an earlier update left (`kget.exe.old`, `kget-gui.exe.old`
/// next to the running executable). Errors are ignored.
pub fn cleanup_old(exe: &Path) {
    for name in ["kget.exe", "kget-gui.exe", "kget", "kget-gui"] {
        let _ = std::fs::remove_file(old_path(&exe.with_file_name(name)));
    }
}

/// Put the downloaded `file` at `target`, keeping it executable.
fn replace_file(file: tempfile::NamedTempFile, target: &Path) -> Result<(), UpdateFailed> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o755))
            .map_err(|e| UpdateFailed(format!("cannot make the new file executable: {e}")))?;
    }
    if cfg!(windows) && target.exists() {
        // A running .exe cannot be overwritten, but it can be renamed.
        let old = old_path(target);
        let _ = std::fs::remove_file(&old);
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

/// Mount `dmg`, copy its `KGet.app` next to `bundle`, swap the two and
/// remove the old app. The DMG is always detached.
fn replace_app(dmg: &Path, work: &Path, bundle: &Path, parent: &Path) -> Result<(), UpdateFailed> {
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
        let fresh = parent.join(".KGet.app.kget-update");
        let old = parent.join(".KGet.app.old");
        let _ = std::fs::remove_dir_all(&fresh);
        let _ = std::fs::remove_dir_all(&old);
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
        std::fs::rename(bundle, &old)
            .map_err(|e| UpdateFailed(format!("cannot move {} aside: {e}", bundle.display())))?;
        if let Err(e) = std::fs::rename(&fresh, bundle) {
            let _ = std::fs::rename(&old, bundle);
            return fail(format!(
                "cannot put the new app at {}: {e}",
                bundle.display()
            ));
        }
        let _ = std::fs::remove_dir_all(&old);
        Ok(())
    })();
    let _ = Command::new("hdiutil")
        .args(["detach", "-quiet"])
        .arg(&mount)
        .stdin(Stdio::null())
        .status();
    result
}

/// Is the app at `bundle` open? Its main executable is `KGet`.
fn app_is_running(bundle: &Path) -> bool {
    let exe = bundle.join("Contents/MacOS/KGet");
    Command::new("pgrep")
        .arg("-f")
        .arg(exe.as_os_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn winget_has_package() -> bool {
    Command::new("winget")
        .args(["list", "--id", WINGET_ID, "-e", "--disable-interactivity"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(unix)]
fn is_root() -> bool {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

#[cfg(not(unix))]
fn is_root() -> bool {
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

/// Start `program` in a window of its own and do not wait for it.
fn start_detached(program: &str, args: &[String]) -> Result<(), UpdateFailed> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| UpdateFailed(format!("cannot start {program}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(exe: &str, os: &'static str) -> Probe {
        Probe {
            exe: PathBuf::from(exe),
            appimage: None,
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
                &probe("/Applications/KGet.app/Contents/MacOS/kget-bin", "macos"),
                no_owner
            ),
            Install::MacApp {
                bundle: "/Applications/KGet.app".into()
            }
        );
        assert_eq!(
            detect(
                &probe(r"C:\Users\Ana\scoop\apps\kget\1.9.0\kget.exe", "windows"),
                no_owner
            ),
            Install::Scoop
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
        assert_eq!(
            detect(&p, |_| Some(Owner::Dpkg)),
            Install::AppImage {
                path: "/home/ana/KGet.AppImage".into()
            }
        );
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
            plan(&Install::Scoop, "1.9.1", "windows", "x86_64", false)[..],
            [Step::RunAfterExit { .. }]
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
        assert_eq!(
            both[1],
            Step::Replace {
                asset: "kget-1.9.1-linux-x64-gui".into(),
                target: dir.path().join("kget-gui")
            }
        );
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

    #[test]
    fn old_path_appends_old() {
        assert_eq!(
            old_path(Path::new("/x/kget.exe")),
            PathBuf::from("/x/kget.exe.old")
        );
    }
}
