//! Give a complete file its final name without losing a file that another
//! program puts there at the same moment. To look first and rename later
//! leaves a moment in between: here the system does both in one step.

use crate::jobs::{file_mark, is_marked};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Rename `from` to `to`, only if nothing has that name: else the error is
/// [`ErrorKind::AlreadyExists`] and nothing changes.
///
/// exFAT and FAT on macOS, and some network disks, cannot do it in one step.
/// There the name is first reserved with an empty file. What another program
/// writes over that very file in the instant before the rename is lost.
pub(crate) fn rename_new(from: &Path, to: &Path) -> Result<()> {
    match exclusive(from, to) {
        Err(e) if unsupported(&e) => {}
        done => return done,
    }
    // Also in one step, and with the same file number.
    #[cfg(unix)]
    if !tests_refuse() {
        match std::fs::hard_link(from, to) {
            Ok(()) => return std::fs::remove_file(from),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(e),
            Err(_) => {}
        }
    }
    reserve_and_rename(from, to)
}

fn reserve_and_rename(from: &Path, to: &Path) -> Result<()> {
    drop(std::fs::File::create_new(to)?);
    let reserved = file_mark(to);
    let ours = || {
        std::fs::metadata(to).is_ok_and(|m| m.is_file() && m.len() == 0)
            && file_mark(to).is_some_and(|there| is_marked(&there, reserved.as_deref()))
    };
    #[cfg(test)]
    tests::act(tests::Moment::Reserved, to);
    if !ours() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    std::fs::rename(from, to).inspect_err(|_| {
        if ours() {
            let _ = std::fs::remove_file(to);
        }
    })
}

/// Put `from` in the place of the file `to` that has the mark `mark`.
/// `false`: `to` is another file by now. It stays, and so does `from`.
pub(crate) fn replace_marked(from: &Path, to: &Path, mark: &str) -> Result<bool> {
    let new = file_mark(from);
    match swap(from, to) {
        Ok(()) => {
            if is_the_file(from, Some(mark)) {
                std::fs::remove_file(from)?;
                return Ok(true);
            }
            // Of another program: back to its name.
            swap(from, to)?;
            if is_the_file(from, new.as_deref()) {
                return Ok(false);
            }
            Err(Error::other(format!(
                "another program keeps changing {}",
                to.display()
            )))
        }
        Err(e) if e.kind() == ErrorKind::NotFound && from.exists() => Ok(false),
        Err(e) if unsupported(&e) => replace_in_steps(from, to, mark),
        Err(e) => Err(e),
    }
}

/// [`replace_marked`] where two files cannot swap names.
fn replace_in_steps(from: &Path, to: &Path, mark: &str) -> Result<bool> {
    let aside = aside_path(to);
    match rename_new(to, &aside) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        moved => moved?,
    }
    let put_back = || match rename_new(&aside, to) {
        // Yet another file is there: both stay.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            rename_new(&aside, &crate::utils::numbered_path(to, Path::exists))
        }
        done => done,
    };
    if !is_the_file(&aside, Some(mark)) {
        return put_back().map(|()| false);
    }
    match rename_new(from, to) {
        // The first file was to be replaced, and another program did it.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            std::fs::remove_file(&aside).map(|()| false)
        }
        Err(e) => {
            let _ = put_back();
            Err(e)
        }
        Ok(()) => std::fs::remove_file(&aside).map(|()| true),
    }
}

fn is_the_file(path: &Path, mark: Option<&str>) -> bool {
    file_mark(path).is_some_and(|there| is_marked(&there, mark))
}

/// A free name for the first file while the new one takes its place. Short,
/// as `<name>.old` could be too long for the file system.
fn aside_path(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let id = hex::encode(&<sha2::Sha256 as sha2::Digest>::digest(name.as_bytes())[..6]);
    let path = file.with_file_name(format!(".kget-{id}.swap"));
    if path.exists() {
        return crate::utils::numbered_path(&path, Path::exists);
    }
    path
}

/// The disk or the system cannot do it: not an answer about the files.
fn unsupported(e: &Error) -> bool {
    #[cfg(unix)]
    if let Some(code) = e.raw_os_error() {
        // EPERM: how Android refuses a system call to an app.
        return [
            libc::ENOTSUP,
            libc::EOPNOTSUPP,
            libc::EINVAL,
            libc::ENOSYS,
            libc::EPERM,
        ]
        .contains(&code);
    }
    e.kind() == ErrorKind::Unsupported
}

/// Tests make every disk refuse, to go through the other ways.
fn tests_refuse() -> bool {
    #[cfg(test)]
    return tests::REFUSE.get();
    #[cfg(not(test))]
    false
}

fn exclusive(from: &Path, to: &Path) -> Result<()> {
    if tests_refuse() {
        return Err(ErrorKind::Unsupported.into());
    }
    #[cfg(target_vendor = "apple")]
    return unix::rename(from, to, libc::RENAME_EXCL);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    return unix::rename(from, to, unix::RENAME_NOREPLACE);
    #[cfg(windows)]
    return move_file(from, to);
    #[allow(unreachable_code)]
    Err(ErrorKind::Unsupported.into())
}

fn swap(a: &Path, b: &Path) -> Result<()> {
    if tests_refuse() {
        return Err(ErrorKind::Unsupported.into());
    }
    #[cfg(target_vendor = "apple")]
    return unix::rename(a, b, libc::RENAME_SWAP);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    return unix::rename(a, b, unix::RENAME_EXCHANGE);
    #[allow(unreachable_code)]
    {
        let _ = (a, b);
        Err(ErrorKind::Unsupported.into())
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
mod unix {
    use super::{Error, Path, Result};
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    // `linux/fs.h`; not in libc for every target.
    #[cfg(not(target_vendor = "apple"))]
    pub(super) const RENAME_NOREPLACE: libc::c_uint = 1;
    #[cfg(not(target_vendor = "apple"))]
    pub(super) const RENAME_EXCHANGE: libc::c_uint = 2;

    pub(super) fn rename(from: &Path, to: &Path, flags: libc::c_uint) -> Result<()> {
        let from = CString::new(from.as_os_str().as_bytes())?;
        let to = CString::new(to.as_os_str().as_bytes())?;
        // SAFETY: both are C strings that live until the call returns.
        #[cfg(target_vendor = "apple")]
        let failed = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), flags) } != 0;
        // The system call, as old C libraries have no function for it.
        // SAFETY: as above.
        #[cfg(not(target_vendor = "apple"))]
        let failed = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                flags,
            )
        } != 0;
        if failed {
            return Err(Error::last_os_error());
        }
        Ok(())
    }
}

/// Without `MOVEFILE_REPLACE_EXISTING`, it fails when `to` exists.
#[cfg(windows)]
fn move_file(from: &Path, to: &Path) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let (from, to) = (long_path(from)?, long_path(to)?);
    // SAFETY: both end with a zero and live until the call returns.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

/// `path` for a Windows function, in the form that may pass 260 characters.
#[cfg(windows)]
fn long_path(path: &Path) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = std::path::absolute(path)?
        .as_os_str()
        .encode_wide()
        .collect();
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let (prefix, rest) = if path.starts_with(&wide(r"\\?\")) || path.starts_with(&wide(r"\\.\")) {
        (Vec::new(), &path[..])
    } else if path.starts_with(&wide(r"\\")) {
        (wide(r"\\?\UNC\"), &path[2..])
    } else {
        (wide(r"\\?\"), &path[..])
    };
    Ok(prefix.iter().chain(rest).copied().chain(Some(0)).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Mutex;

    thread_local! {
        pub(super) static REFUSE: Cell<bool> = const { Cell::new(false) };
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Moment {
        /// The name was chosen and the file does not have it yet
        Chosen,
        /// The empty file has the name
        Reserved,
    }

    type Act = Box<dyn FnOnce() + Send>;
    static ACTS: Mutex<Vec<(Moment, PathBuf, Act)>> = Mutex::new(Vec::new());

    /// What another program does at that moment for the name `path`, once.
    pub(crate) fn on(moment: Moment, path: &Path, act: impl FnOnce() + Send + 'static) {
        ACTS.lock()
            .unwrap()
            .push((moment, real(path), Box::new(act)));
    }

    pub(crate) fn act(moment: Moment, path: &Path) {
        let mut acts = ACTS.lock().unwrap();
        let path = real(path);
        let at = (acts.iter()).position(|(m, p, _)| *m == moment && *p == path);
        let found = at.map(|i| acts.remove(i));
        drop(acts);
        if let Some((_, _, act)) = found {
            act();
        }
    }

    fn real(path: &Path) -> PathBuf {
        crate::utils::real_folder(path).join(path.file_name().unwrap())
    }

    struct Files(tempfile::TempDir);

    impl Files {
        fn new(files: &[(&str, &str)]) -> Self {
            // A real disk that cannot rename in one step, when given.
            let dir = match std::env::var_os("KGET_TEST_DISK") {
                Some(disk) => tempfile::tempdir_in(disk),
                None => tempfile::tempdir(),
            };
            let dir = dir.unwrap();
            for (name, text) in files {
                std::fs::write(dir.path().join(name), text).unwrap();
            }
            Files(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.path().join(name)
        }

        fn all(&self) -> Vec<(String, String)> {
            let mut all: Vec<_> = std::fs::read_dir(self.0.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                // macOS adds these on disks without extended attributes.
                .filter(|name| !name.starts_with("._"))
                .map(|name| {
                    let text = std::fs::read_to_string(self.path(&name)).unwrap();
                    (name, text)
                })
                .collect();
            all.sort();
            all
        }

        fn has(&self, want: &[(&str, &str)], case: &str) {
            let want: Vec<_> = (want.iter())
                .map(|(n, t)| (n.to_string(), t.to_string()))
                .collect();
            assert_eq!(self.all(), want, "{case}");
        }
    }

    fn each_way(test: impl Fn(&str)) {
        test("the disk can");
        REFUSE.set(true);
        test("the disk cannot");
        REFUSE.set(false);
    }

    #[test]
    fn a_new_name_never_covers_a_file() {
        each_way(|case| {
            let f = Files::new(&[("a", "new")]);
            let mark = file_mark(&f.path("a"));
            rename_new(&f.path("a"), &f.path("b")).unwrap();
            f.has(&[("b", "new")], case);
            assert_eq!(file_mark(&f.path("b")), mark, "{case}: the mark stays");

            for theirs in ["theirs", ""] {
                let f = Files::new(&[("a", "new"), ("b", theirs)]);
                let e = rename_new(&f.path("a"), &f.path("b")).unwrap_err();
                assert_eq!(e.kind(), ErrorKind::AlreadyExists, "{case}: {e}");
                f.has(&[("a", "new"), ("b", theirs)], case);
            }

            let f = Files::new(&[]);
            let e = rename_new(&f.path("a"), &f.path("b")).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::NotFound, "{case}: {e}");
            f.has(&[], case);
        });
    }

    #[test]
    fn a_file_that_takes_the_reserved_name_stays() {
        REFUSE.set(true);
        let f = Files::new(&[("a", "new"), ("t", "theirs")]);
        let (theirs, to) = (f.path("t"), f.path("b"));
        let name = to.clone();
        on(Moment::Reserved, &to, move || {
            std::fs::rename(&theirs, &name).unwrap();
        });
        let e = rename_new(&f.path("a"), &to).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::AlreadyExists, "{e}");
        f.has(&[("a", "new"), ("b", "theirs")], "reserved");
    }

    #[test]
    fn only_the_marked_file_is_replaced() {
        each_way(|case| {
            let f = Files::new(&[("a", "new"), ("b", "old")]);
            let mark = file_mark(&f.path("b")).unwrap();
            assert!(replace_marked(&f.path("a"), &f.path("b"), &mark).unwrap());
            f.has(&[("b", "new")], case);

            let f = Files::new(&[("a", "new"), ("b", "old"), ("t", "theirs")]);
            let mark = file_mark(&f.path("b")).unwrap();
            std::fs::rename(f.path("t"), f.path("b")).unwrap();
            assert!(!replace_marked(&f.path("a"), &f.path("b"), &mark).unwrap());
            f.has(&[("a", "new"), ("b", "theirs")], case);

            let f = Files::new(&[("a", "new")]);
            assert!(!replace_marked(&f.path("a"), &f.path("b"), &mark).unwrap());
            f.has(&[("a", "new")], case);
        });
    }

    #[test]
    fn long_and_unusual_names_work() {
        each_way(|case| {
            let f = Files::new(&[]);
            let deep = (0..5).fold(f.path("d"), |d, _| d.join("p".repeat(60)));
            std::fs::create_dir_all(&deep).unwrap();
            let (a, b) = (deep.join("a.part"), deep.join("ação ü.bin"));
            std::fs::write(&a, "new").unwrap();
            rename_new(&a, &b).unwrap();
            assert_eq!(std::fs::read(&b).unwrap(), b"new", "{case}");
        });
    }
}
