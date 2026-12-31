//! The browser extension, embedded so that any kget binary can hand it to
//! the user without a source checkout.

use std::io;
use std::path::{Path, PathBuf};

macro_rules! embed {
    ($($name:literal),* $(,)?) => {
        &[$(($name, include_bytes!(concat!("../../browser-extension/", $name)) as &[u8])),*]
    };
}

/// Relative path and contents of every file the browser loads.
const FILES: &[(&str, &[u8])] = embed![
    "manifest.json",
    "background.js",
    "content.js",
    "lib.js",
    "options.html",
    "options.js",
    "popup.html",
    "popup.js",
    "style.css",
    "icons/icon-16.png",
    "icons/icon-32.png",
    "icons/icon-48.png",
    "icons/icon-128.png",
];

/// Where [`export`] puts the extension by default. The folder must stay in
/// place: browsers load an unpacked extension from it at every start.
pub fn default_dir() -> io::Result<PathBuf> {
    Ok(crate::config::config_dir()?.join("browser-extension"))
}

/// Write the extension to `dir`, updating only the files that differ.
pub fn export(dir: &Path) -> io::Result<()> {
    for (name, contents) in FILES {
        let path = dir.join(name);
        if std::fs::read(&path).is_ok_and(|current| current == *contents) {
            continue;
        }
        crate::config::write_atomic(&path, contents, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files in `browser-extension/` that are not part of the extension.
    const NOT_SHIPPED: &[&str] = &[".gitignore", "README.md", "package.sh"];

    #[test]
    fn every_extension_file_is_embedded() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("browser-extension");
        for sub in ["", "icons"] {
            for entry in std::fs::read_dir(src.join(sub)).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                if entry.path().is_dir() || NOT_SHIPPED.contains(&name.as_str()) {
                    continue;
                }
                let rel = if sub.is_empty() {
                    name
                } else {
                    format!("{sub}/{name}")
                };
                assert!(
                    FILES.iter().any(|(f, _)| *f == rel),
                    "{rel} is not embedded"
                );
            }
        }
    }

    #[test]
    fn export_writes_and_repairs_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ext");
        export(&dir).unwrap();
        std::fs::write(dir.join("popup.js"), "stale").unwrap();
        export(&dir).unwrap();
        for (name, contents) in FILES {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), *contents, "{name}");
        }
    }
}
