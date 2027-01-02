//! One writer for each destination.
//!
//! Two KGet on the same file (the same link started twice, or a `kget` left
//! running after its app closed) both wrote to `<file>.part`: with `-c` each
//! appended to it, and the first one ended well with a file that was too
//! long. Whoever is about to write to a destination takes its lock first, and
//! fails with [`DestinationInUse`] when another one has it, before `.part`,
//! `.kget` or the file itself are touched.
//!
//! The lock is the operating system's, on a hidden file next to the
//! destination (`.<name>.kget-lock`): it belongs to the process and goes with
//! it, however it ends. The file is deleted when the download ends; after a
//! kill it may stay, and means nothing by being there.
//!
//! No download fails because of the lock itself: where the file cannot be
//! made or the file system has no locks, the download goes on without one.

use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// End of the name of the lock file of a destination.
pub(crate) const LOCK_SUFFIX: &str = ".kget-lock";

/// Another KGet, or another download of this one, is writing to the
/// destination (code `destination_in_use`). Nothing was changed.
#[derive(Debug)]
pub(crate) struct DestinationInUse {
    path: PathBuf,
    /// The process that has the lock, when its lock file could be read.
    holder: Option<u32>,
}

impl std::fmt::Display for DestinationInUse {
    /// Shown as it is by the apps too: the first sentences are for someone
    /// who uses no terminal.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.path.display();
        match self.holder {
            Some(pid) if pid == std::process::id() => write!(
                f,
                "Another download of this KGet is already writing this file: {path}. Nothing \
                 was changed. Wait for it to finish, or stop it, and try again"
            ),
            Some(pid) => write!(
                f,
                "Another KGet (process {pid}) is already downloading this file: {path}. \
                 Nothing was changed. Wait for it to finish, or stop it, and try again. If you \
                 see no other KGet, one may have stayed running after its window closed: look \
                 for process {pid} in Activity Monitor, in Task Manager or with `ps -p {pid}` \
                 (`kget queue list` shows the downloads of the background daemon). Ending it \
                 keeps the partial download, and the next try continues it"
            ),
            None => write!(
                f,
                "Another KGet is already downloading this file: {path}. Nothing was changed. \
                 Wait for it to finish, or stop it, and try again. If you see no other KGet, \
                 one may have stayed running after its window closed: look for `kget` in \
                 Activity Monitor, in Task Manager or with `ps -ax` (`kget queue list` shows \
                 the downloads of the background daemon). Ending it keeps the partial \
                 download, and the next try continues it"
            ),
        }
    }
}

impl std::error::Error for DestinationInUse {}

/// The lock file of `dest`: `.<name>.kget-lock`, next to it.
pub(crate) fn lock_path_for(dest: &Path) -> Option<PathBuf> {
    let mut name = OsString::from(".");
    name.push(dest.file_name()?);
    name.push(LOCK_SUFFIX);
    Some(dest.with_file_name(name))
}

/// The lock of one destination, held until this is dropped. It may hold
/// nothing: see the module.
#[derive(Debug)]
pub(crate) struct DestLock(Option<Held>);

#[derive(Debug)]
struct Held {
    file: File,
    path: PathBuf,
}

impl DestLock {
    /// Whether the destination is really locked.
    pub(crate) fn is_held(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // Deleted only by who has the lock, and only while having it: see
        // `acquire` for the one that opened this file before and waits.
        if same_file(&self.file, &self.path) {
            let _ = std::fs::remove_file(&self.path);
        }
        // The lock goes when `file` is closed.
    }
}

/// Take the lock of `dest`. An error only when another one has it.
pub(crate) fn acquire(dest: &Path) -> Result<DestLock, DestinationInUse> {
    acquire_with(dest, || {})
}

/// Delete the lock file that a KGet that was killed left for `dest`. One that
/// is held is left alone, and none is made.
pub(crate) fn clear_stale(dest: &Path) {
    if lock_path_for(dest).is_some_and(|path| path.exists()) {
        drop(acquire(dest));
    }
}

/// [`acquire`], with `opened` called each time the lock file was opened and
/// before its lock is asked for (for the tests).
fn acquire_with(dest: &Path, mut opened: impl FnMut()) -> Result<DestLock, DestinationInUse> {
    let Some(path) = lock_path_for(dest) else {
        return Ok(DestLock(None));
    };
    for _ in 0..100 {
        let Ok(file) = open(&path) else {
            return Ok(DestLock(None));
        };
        opened();
        if let Err(e) = try_lock(&file) {
            if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() {
                return Err(DestinationInUse {
                    path: dest.to_path_buf(),
                    holder: holder_of(&path),
                });
            }
            // A file system without locks.
            return Ok(DestLock(None));
        }
        // The one that had the lock may have deleted this file between the
        // open and the lock, and a third one may hold the lock of a new file
        // with the same name: this lock is then of a file nobody else sees.
        // The name must still lead to the file that was opened.
        if same_file(&file, &path) {
            let _ = file.set_len(0);
            let _ = (&file).write_all(std::process::id().to_string().as_bytes());
            return Ok(DestLock(Some(Held { file, path })));
        }
    }
    Ok(DestLock(None))
}

fn open(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // A name that starts with a dot is not hidden there.
        options.attributes(windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN);
    }
    options.open(path)
}

/// Ask for the lock of `file`, without waiting for it.
#[cfg(not(windows))]
fn try_lock(file: &File) -> std::io::Result<()> {
    fs2::FileExt::try_lock_exclusive(file)
}

/// Ask for the lock of `file`, without waiting for it. A lock there keeps
/// the other processes from reading the bytes it covers, so it is of one
/// byte far after the number of the process, which they read.
#[cfg(windows)]
fn try_lock(file: &File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    };
    use windows_sys::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
    let mut at = OVERLAPPED {
        Internal: 0,
        InternalHigh: 0,
        Anonymous: OVERLAPPED_0 {
            Anonymous: OVERLAPPED_0_0 {
                Offset: 0,
                OffsetHigh: 1,
            },
        },
        hEvent: std::ptr::null_mut(),
    };
    let flags = LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY;
    let ok = unsafe { LockFileEx(file.as_raw_handle() as _, flags, 0, 1, 0, &mut at) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The process written in the lock file at `path`, for the message only:
/// whether the destination is in use is what the lock says, never this
/// number, which the system gives again to another process. `None` when the
/// file is empty or holds anything else.
fn holder_of(path: &Path) -> Option<u32> {
    let text = std::fs::read(path).ok()?;
    std::str::from_utf8(text.get(..text.len().min(16))?)
        .ok()?
        .parse()
        .ok()
}

/// Whether `path` is, now, the file open in `file`.
#[cfg(unix)]
fn same_file(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (file.metadata(), std::fs::metadata(path)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Whether `path` is, now, the file open in `file`.
#[cfg(windows)]
fn same_file(file: &File, path: &Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let id = |f: &File| {
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let ok = unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut info) };
        (ok != 0).then_some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    };
    match (id(file), File::open(path).ok().as_ref().and_then(id)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Whether `path` is, now, the file open in `file`.
#[cfg(not(any(unix, windows)))]
fn same_file(_file: &File, path: &Path) -> bool {
    path.exists()
}

/// The locks of one download: of the name it was asked for and, when the
/// server chose another, of that one too.
#[derive(Debug, Default)]
pub(crate) struct DestLocks(Vec<(PathBuf, DestLock)>);

impl DestLocks {
    /// Take the lock of `dest`, unless this download has it already.
    pub(crate) fn take(&mut self, dest: &Path) -> Result<(), DestinationInUse> {
        if self.0.iter().any(|(p, l)| p == dest && l.is_held()) {
            return Ok(());
        }
        let lock = acquire(dest)?;
        self.0.push((dest.to_path_buf(), lock));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn names(dir: &TempDir) -> Vec<String> {
        let mut all: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    }

    #[test]
    fn the_second_one_is_refused_and_the_lock_file_goes_with_the_first() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let first = acquire(&dest).unwrap();
        assert!(first.is_held());
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);

        let refused = acquire(&dest).unwrap_err();
        let text = refused.to_string();
        assert!(text.contains("a.bin"), "{text}");
        assert!(text.contains("Nothing was changed"), "{text}");
        // The refusal left the lock file of the first one alone.
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);
        // Another name in the same folder is another lock.
        assert!(acquire(&dir.path().join("b.bin")).unwrap().is_held());

        drop(first);
        assert_eq!(names(&dir), Vec::<String>::new());
        assert!(acquire(&dest).unwrap().is_held());
    }

    /// The message says who has it, when that can be read, and never tells to
    /// end a process that was not looked at.
    #[test]
    fn the_refusal_names_the_process_and_how_to_look_at_it() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let _first = acquire(&dest).unwrap();
        let text = acquire(&dest).unwrap_err().to_string();
        assert!(text.contains("of this KGet"), "{text}");

        let other = DestinationInUse {
            path: dest.clone(),
            holder: Some(1),
        }
        .to_string();
        assert!(other.contains("process 1"), "{other}");
        assert!(other.contains("ps -p 1"), "{other}");
        assert!(other.contains("kget queue list"), "{other}");
        assert!(other.contains("keeps the partial download"), "{other}");
        assert!(other.contains("Activity Monitor"), "{other}");
        // The apps show it as it is: no option of the command line in it.
        assert!(
            !other.contains(" -O") && !other.contains("kget -c"),
            "{other}"
        );
    }

    /// One that was left in the folder of a model is not part of its size.
    #[test]
    fn a_lock_file_is_not_counted_in_the_size_of_a_folder() {
        let dir = TempDir::new().unwrap();
        std::fs::write(dir.path().join("a.bin"), [0u8; 10]).unwrap();
        std::fs::write(lock_path_for(&dir.path().join("a.bin")).unwrap(), "4242").unwrap();
        assert_eq!(crate::fetch::dir_size(dir.path()), 10);
    }

    /// A lock file left by a process that was killed means nothing.
    #[test]
    fn a_lock_file_that_stayed_behind_locks_nothing() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        std::fs::write(lock_path_for(&dest).unwrap(), "4242").unwrap();
        let lock = acquire(&dest).unwrap();
        assert!(lock.is_held());
        drop(lock);
        assert_eq!(names(&dir), Vec::<String>::new());
    }

    /// Explorer does not show it: the name with a dot hides nothing there.
    #[cfg(windows)]
    #[test]
    fn the_lock_file_is_a_hidden_file() {
        use std::os::windows::fs::MetadataExt;
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let held = acquire(&dest).unwrap();
        assert!(held.is_held());
        let attributes = std::fs::metadata(lock_path_for(&dest).unwrap())
            .unwrap()
            .file_attributes();
        let hidden = windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
        assert_eq!(attributes & hidden, hidden, "{attributes:#x}");
    }

    /// The number in the lock file is for the message only. Held, with no
    /// number in it or with anything else: the refusal is the same, and
    /// says no number.
    #[test]
    fn a_lock_file_with_no_number_in_it_is_still_a_lock() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let _held = acquire(&dest).unwrap();
        let path = lock_path_for(&dest).unwrap();
        let long = vec![b'7'; 5_000];
        for text in [
            &b""[..],
            b"not a number",
            b"\xff\xfe\x00",
            b"-1",
            b"12 34",
            &long,
        ] {
            std::fs::write(&path, text).unwrap();
            let refused = acquire(&dest).unwrap_err();
            assert_eq!(refused.holder, None, "{text:?}");
            let said = refused.to_string();
            assert!(said.contains("Another KGet is already"), "{said}");
            assert!(!said.contains("process"), "{said}");
        }
        // One that is not of a process that runs is a lock all the same:
        // nobody looks for the process.
        std::fs::write(&path, "4294967295").unwrap();
        assert_eq!(acquire(&dest).unwrap_err().holder, Some(u32::MAX));
    }

    #[test]
    fn what_a_killed_one_left_is_cleared_and_what_is_held_is_not() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        // Nothing there: nothing is made.
        clear_stale(&dest);
        assert_eq!(names(&dir), Vec::<String>::new());
        std::fs::write(lock_path_for(&dest).unwrap(), "4242").unwrap();
        clear_stale(&dest);
        assert_eq!(names(&dir), Vec::<String>::new());

        let held = acquire(&dest).unwrap();
        clear_stale(&dest);
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);
        assert!(acquire(&dest).is_err());
        drop(held);
    }

    /// The first one ends and deletes the lock file after the second one
    /// opened it; a third one makes a new file with the same name and locks
    /// it. The second one must not go on with the lock of the deleted file.
    #[test]
    fn a_lock_on_a_deleted_file_is_not_a_lock() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let mut first = Some(acquire(&dest).unwrap());
        let mut third = None;
        let mut opens = 0;
        let second = acquire_with(&dest, || {
            opens += 1;
            if opens == 1 {
                // Between the open and the lock of the second one.
                first = None;
                third = Some(acquire(&dest).unwrap());
            }
        });
        assert!(third.as_ref().unwrap().is_held());
        assert!(second.is_err(), "two of them have the lock");
        assert_eq!(opens, 2, "the second one looked again");
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);

        // And with nobody left, the one that looked again gets it.
        let mut first = Some(acquire(&dir.path().join("b.bin")).unwrap());
        let mut opens = 0;
        let second = acquire_with(&dir.path().join("b.bin"), || {
            opens += 1;
            first = None;
        })
        .unwrap();
        assert!(second.is_held());
        assert_eq!(opens, 2);
    }

    /// Where the lock file cannot be made the download goes on without one.
    #[test]
    fn no_lock_file_is_no_reason_to_fail() {
        let dir = TempDir::new().unwrap();
        // A folder that is not there.
        let lock = acquire(&dir.path().join("missing").join("a.bin")).unwrap();
        assert!(!lock.is_held());
        // A folder has the name of the lock file.
        let dest = dir.path().join("a.bin");
        std::fs::create_dir(lock_path_for(&dest).unwrap()).unwrap();
        assert!(!acquire(&dest).unwrap().is_held());
        // No name to lock.
        assert!(!acquire(Path::new("/")).unwrap().is_held());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_takes_no_new_names_is_no_reason_to_fail() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let mode =
            |m| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let lock = acquire(&dir.path().join("a.bin"));
        mode(0o755);
        // Root writes anywhere: there the lock is simply taken.
        assert!(lock.is_ok());
    }

    #[test]
    fn one_download_takes_each_of_its_names_once() {
        let dir = TempDir::new().unwrap();
        let mut locks = DestLocks::default();
        locks.take(&dir.path().join("a.bin")).unwrap();
        locks.take(&dir.path().join("a.bin")).unwrap();
        locks.take(&dir.path().join("b.bin")).unwrap();
        assert_eq!(names(&dir), [".a.bin.kget-lock", ".b.bin.kget-lock"]);
        assert!(acquire(&dir.path().join("b.bin")).is_err());
        drop(locks);
        assert_eq!(names(&dir), Vec::<String>::new());
    }
}
