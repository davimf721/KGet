//! Unfinished downloads of the app's own queue, kept across restarts.
//!
//! When downloads run in this process (no `kget daemon`), the queue lives in
//! memory and ends with the app. The app keeps every unfinished download it
//! started here in `gui-downloads.json` in the config directory, and lists
//! them again when it opens with the local queue: Resume (or Retry) starts
//! the job again, and it continues from its `.part` file (and the `.kget`
//! state of a turbo download).
//!
//! The file never holds a password: a password in the URL is dropped (the
//! user name stays, so a password saved in the keychain is found again), and
//! a login typed in the app is not written. Nor does it hold the secret of a
//! link (`?token=...`), unless `privacy.hide_link_secrets` is off: such a
//! download comes back asking for its link. Jobs of the daemon are not kept
//! here; the daemon keeps its own queue.
//!
//! Writes are atomic (a temporary file, flushed, then renamed), so a crash
//! leaves the old list or the new one.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

/// File name in the config directory.
pub const FILE_NAME: &str = "gui-downloads.json";

/// Version of the file's layout.
const VERSION: u32 = 1;

/// How a kept download had ended when the list was last written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedState {
    /// Queued, running or paused: the app closed before it finished
    Interrupted,
    Failed,
    Cancelled,
}

/// The recording a paused live stream left.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedRecording {
    pub path: String,
    pub bytes: u64,
}

/// One unfinished download.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedDownload {
    /// URL without a password or the secrets of its query
    pub url: String,
    pub output_path: String,
    pub filename: String,
    pub is_advanced: bool,
    pub verify_integrity: bool,
    #[serde(default)]
    pub expected_sha256: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub torrent: kget::torrent::TorrentJobOptions,
    #[serde(default)]
    pub scheduled_at: Option<u64>,
    pub state: SavedState,
    #[serde(default)]
    pub error: Option<String>,
    /// Size of the whole file, when known
    #[serde(default)]
    pub total: Option<u64>,
    /// Whole percent done when last written
    #[serde(default)]
    pub percent: u8,
    /// Shown again while paused; `output_path` is where Resume records
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<SavedRecording>,
}

#[derive(Serialize, Deserialize)]
struct SavedFile {
    version: u32,
    downloads: Vec<SavedDownload>,
}

/// Where the list is kept (`None` without a config directory).
pub fn default_path() -> Option<PathBuf> {
    kget::config::config_dir().ok().map(|d| d.join(FILE_NAME))
}

/// The kept downloads; none when the file does not exist. A file that
/// cannot be read is an error (and is left alone).
pub fn load(path: &Path) -> io::Result<Vec<SavedDownload>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let file: SavedFile =
        serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if file.version > VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("written by a newer KGet (version {})", file.version),
        ));
    }
    Ok(file.downloads)
}

/// Replace the list atomically. An empty list removes the file.
pub fn save(path: &Path, downloads: &[SavedDownload]) -> io::Result<()> {
    if downloads.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let file = SavedFile {
        version: VERSION,
        downloads: downloads.to_vec(),
    };
    let text = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    write_atomic(path, &text)
}

/// A temporary file next to `path`, flushed to disk, then renamed over it.
fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
    }
    // Error messages may quote URLs: keep the file to its owner.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `url` without its password (the user name stays).
pub fn without_password(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) if u.password().is_some() => {
            let _ = u.set_password(None);
            u.to_string()
        }
        Ok(_) => url.to_string(),
        // Not a valid URL (a port too high), but it can hold a password.
        Err(_) => kget::queue::redact_url(url),
    }
}

/// `url` as it is saved: without its password, and without the secrets of its
/// query while `privacy.hide_link_secrets` is on. Without one of those it no
/// longer downloads ([`kget::privacy::link_secret_removed`]).
pub fn without_secrets(url: &str) -> String {
    let url = without_password(url);
    if !url.contains(['?', '#']) {
        return url;
    }
    let hidden = kget::queue::redact_url(&url);
    if kget::privacy::link_secret_removed(&hidden) {
        return hidden;
    }
    // What follows the # is not sent: without its secret the link still works.
    match (url.split_once('#'), hidden.split_once('#')) {
        (Some((link, _)), Some((_, fragment))) => format!("{link}#{fragment}"),
        _ => url,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Neutral stand-in for a password in a URL.
    const URL_FIXTURE: &str = "kge-100-url-fixture";

    fn item(url: &str) -> SavedDownload {
        SavedDownload {
            url: url.into(),
            output_path: "/downloads/a.iso".into(),
            filename: "a.iso".into(),
            is_advanced: true,
            verify_integrity: false,
            expected_sha256: None,
            tags: vec!["linux".into()],
            torrent: Default::default(),
            scheduled_at: None,
            state: SavedState::Interrupted,
            error: None,
            total: Some(1000),
            percent: 40,
            recording: None,
        }
    }

    #[test]
    fn a_list_from_before_recordings_were_kept_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let old = r#"{"version":1,"downloads":[{"url":"https://example.com/a.iso",
            "output_path":"/downloads/a.iso","filename":"a.iso","is_advanced":true,
            "verify_integrity":false,"tags":["linux"],"state":"interrupted",
            "total":1000,"percent":40}]}"#;
        std::fs::write(&path, old).unwrap();
        assert_eq!(
            load(&path).unwrap(),
            vec![item("https://example.com/a.iso")]
        );
        // Without a recording, the file is as an older version writes it.
        save(&path, &[item("https://example.com/a.iso")]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("recording"), "{text}");
    }

    #[test]
    fn the_list_survives_a_round_trip_and_an_empty_one_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(FILE_NAME);
        assert!(load(&path).unwrap().is_empty());

        let list = vec![item("https://example.com/a.iso")];
        save(&path, &list).unwrap();
        assert_eq!(load(&path).unwrap(), list);
        // No temporary file is left next to it.
        let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from(FILE_NAME)]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        save(&path, &[]).unwrap();
        assert!(!path.exists());
        save(&path, &[]).unwrap();
    }

    #[test]
    fn a_broken_or_newer_file_is_an_error_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");

        std::fs::write(&path, r#"{"version":99,"downloads":[]}"#).unwrap();
        assert!(load(&path).is_err());
    }

    #[test]
    fn passwords_are_dropped_from_urls_and_users_stay() {
        let url = format!("ftp://alice:{URL_FIXTURE}@files.example.com/a.iso");
        assert_eq!(
            without_password(&url),
            "ftp://alice@files.example.com/a.iso"
        );
        assert_eq!(
            without_password("https://example.com/a.iso"),
            "https://example.com/a.iso"
        );
        assert_eq!(
            without_password("magnet:?xt=urn:btih:abc"),
            "magnet:?xt=urn:btih:abc"
        );
        assert_eq!(
            without_password(&format!("http://me:{URL_FIXTURE}@host:99999/f")),
            "http://host:99999/f"
        );
        assert_eq!(without_password("/data/a@b.meta4"), "/data/a@b.meta4");
    }
}
