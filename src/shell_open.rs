//! Open a file, folder or link with its default handler on Windows.
//!
//! `cmd /C start` must never be used for this: cmd treats `& | < > ^ %` in
//! a file name as syntax. `ShellExecuteW` takes the target as one UTF-16
//! string; there is no command line and no environment expansion.
//!
//! Paths are made absolute first ([`absolute_target`]), so that no opener
//! looks a bare name up in a search path (`ShellExecuteW`) or reads a
//! leading `-` as an option (macOS `open`).

use std::borrow::Cow;
use std::ffi::OsStr;
use std::io;

/// Whether `target` is a link (`magnet:`, `http:`, ...) rather than a path.
/// A one-letter scheme is a Windows drive (`C:`), so it is a path.
fn is_link(target: &OsStr) -> bool {
    let Some((scheme, _)) = target.to_str().and_then(|t| t.split_once(':')) else {
        return false;
    };
    scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

/// A path made absolute; links are returned as they are.
pub fn absolute_target(target: &OsStr) -> io::Result<Cow<'_, OsStr>> {
    if is_link(target) {
        return Ok(Cow::Borrowed(target));
    }
    Ok(Cow::Owned(std::path::absolute(target)?.into_os_string()))
}

/// The target as a NUL-terminated UTF-16 string, exactly as given.
#[cfg(windows)]
fn to_wide(target: &OsStr) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = target.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path contains a NUL character",
        ));
    }
    wide.push(0);
    Ok(wide)
}

/// Open `target` with the default handler (`ShellExecuteW`, default verb).
/// A path is made absolute first.
#[cfg(windows)]
pub fn open(target: &OsStr) -> io::Result<()> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let target = absolute_target(target)?;
    let target: &OsStr = &target;
    let file = to_wide(target)?;
    // SAFETY: `file` is a NUL-terminated UTF-16 string that outlives the
    // call; a null window, verb (the default one), parameters and directory
    // are allowed.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            std::ptr::null(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // Values above 32 mean success.
    if result as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Windows could not open {} (ShellExecuteW error {})",
            target.to_string_lossy(),
            result as isize
        )))
    }
}

/// Not Windows: callers use `open` / `xdg-open`.
#[cfg(not(windows))]
pub fn open(_target: &OsStr) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "shell_open::open is only used on Windows",
    ))
}

#[cfg(test)]
mod tests {
    /// Paths reach the opener absolute (no search-path lookup, no leading
    /// `-` read as an option); links and absolute paths are unchanged.
    #[test]
    fn paths_are_made_absolute_and_links_are_not() {
        use super::{absolute_target, is_link};
        use std::ffi::OsStr;
        let cwd = std::env::current_dir().unwrap();
        for rel in ["-aCalculator", "calc", "sub/report&calc ^x %PATH%.txt"] {
            let abs = absolute_target(OsStr::new(rel)).unwrap();
            assert!(std::path::Path::new(&*abs).is_absolute(), "{rel}");
            assert_eq!(std::path::Path::new(&*abs), cwd.join(rel), "{rel}");
        }
        for link in [
            "magnet:?xt=urn:btih:a&dn=-x",
            "http://127.0.0.1:9091/transmission/web/",
            "https://e.com/a b",
        ] {
            assert_eq!(absolute_target(OsStr::new(link)).unwrap(), OsStr::new(link));
        }
        let abs = cwd.join("x.iso");
        assert_eq!(absolute_target(abs.as_os_str()).unwrap(), abs.as_os_str());
        assert!(!is_link(OsStr::new("C:\\d\\x.iso")));
        assert!(!is_link(OsStr::new("-a:b")));
    }

    /// Characters that are syntax for cmd.exe reach ShellExecuteW unchanged,
    /// with no quoting added.
    #[cfg(windows)]
    #[test]
    fn the_target_reaches_shell_execute_intact() {
        use std::ffi::OsStr;
        for t in [
            "C:\\Users\\ana\\Downloads\\relatorio&calc",
            "C:\\d\\report&calc ^x %PATH% y.txt",
            "magnet:?xt=urn:btih:a&dn=b^c%PATH%|d e",
        ] {
            let wide = super::to_wide(OsStr::new(t)).unwrap();
            assert_eq!(wide.last(), Some(&0));
            assert_eq!(String::from_utf16(&wide[..wide.len() - 1]).unwrap(), t);
        }
        assert!(super::to_wide(OsStr::new("a\0b")).is_err());
    }

    /// No code starts cmd.exe. Comments are skipped; the patterns are built
    /// at run time so this test does not match itself.
    #[test]
    fn nothing_runs_cmd() {
        let q = '"';
        let patterns = [
            format!("Command::new({q}cmd"),
            format!("{q}cmd.exe{q}"),
            format!("{q}/C{q}"),
            format!("{q}/c{q}"),
            format!("{q}start{q}, {q}{q}"),
        ];
        let mut found = Vec::new();
        let mut stack = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (n, line) in text.lines().enumerate() {
                        let code = line.trim_start();
                        if !code.starts_with("//")
                            && patterns.iter().any(|p| code.contains(p.as_str()))
                        {
                            found.push(format!("{}:{}: {}", path.display(), n + 1, code));
                        }
                    }
                }
            }
        }
        assert!(found.is_empty(), "cmd.exe started in: {found:#?}");
    }
}
