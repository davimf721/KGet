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
    /// `path` is the folder a video is downloaded to, not a file.
    video: bool,
}

impl DestinationInUse {
    /// The same refusal for a video, whose file has no name yet: `folder` is
    /// where it is going.
    pub(crate) fn of_video(self, folder: &Path) -> Self {
        Self {
            path: folder.to_path_buf(),
            holder: self.holder,
            video: true,
        }
    }
}

impl std::fmt::Display for DestinationInUse {
    /// Shown as it is by the apps too: the first sentences are for someone
    /// who uses no terminal.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = self.path.display();
        let (writing, downloading) = if self.video {
            ("downloading this video to", "this video to")
        } else {
            ("writing this file", "this file")
        };
        match self.holder {
            Some(pid) if pid == std::process::id() => write!(
                f,
                "Another download of this KGet is already {writing}: {path}. Nothing \
                 was changed. Wait for it to finish, or stop it, and try again"
            ),
            Some(pid) => write!(
                f,
                "Another KGet (process {pid}) is already downloading {downloading}: {path}. \
                 Nothing was changed. Wait for it to finish, or stop it, and try again. If you \
                 see no other KGet, one may have stayed running after its window closed: look \
                 for process {pid} in Activity Monitor, in Task Manager or with `ps -p {pid}` \
                 (`kget queue list` shows the downloads of the background daemon). Ending it \
                 keeps the partial download, and the next try continues it"
            ),
            None => write!(
                f,
                "Another KGet is already downloading {downloading}: {path}. Nothing was changed. \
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

/// The longest name of a file, in bytes, on the file systems KGet writes to.
const NAME_MAX: usize = 255;

/// How many times a lock that another one has is asked for again, and how
/// long between two of them: a KGet that only looks at a lock file left
/// behind has it for an instant, and that is not a download.
const BUSY_TRIES: u32 = 15;
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_millis(10);

/// The lock file of `dest`: `.<name>.kget-lock`, next to it. A name too long
/// for that gets its start and a hash of the whole of it, so that it has a
/// lock file too.
pub(crate) fn lock_path_for(dest: &Path) -> Option<PathBuf> {
    let name = dest.file_name()?;
    let mut lock = OsString::from(".");
    if 1 + name.len() + LOCK_SUFFIX.len() <= NAME_MAX {
        lock.push(name);
    } else {
        use sha2::Digest;
        let text = name.to_string_lossy();
        let mut cut = text.len().min(200);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let hash = sha2::Sha256::digest(name.as_encoded_bytes());
        lock.push(&text[..cut]);
        lock.push(".");
        lock.push(hex::encode(&hash[..8]));
    }
    lock.push(LOCK_SUFFIX);
    Some(dest.with_file_name(lock))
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
    #[cfg(test)]
    pub(crate) fn is_held(&self) -> bool {
        self.0.is_some()
    }

    /// Whether this is the lock of `dest` too: another way to write the same
    /// name (its case, the form of its accents) leads to the same lock file
    /// where it leads to the same file.
    fn covers(&self, dest: &Path) -> bool {
        match (&self.0, lock_path_for(dest)) {
            (Some(held), Some(path)) => same_file(&held.file, &path),
            _ => false,
        }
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
    acquire_with(dest, BUSY_TRIES, || {}, try_lock)
}

/// Delete the lock file that a KGet that was killed left for `dest`. One that
/// is held is left alone, and none is made.
pub(crate) fn clear_stale(dest: &Path) {
    if lock_path_for(dest).is_some_and(|path| path.exists()) {
        drop(acquire_with(dest, 1, || {}, try_lock));
    }
}

/// [`acquire`], asking `tries` times for a lock that another one has, with
/// `opened` called each time the lock file was opened and before its lock is
/// asked for, and `lock` in place of the system's (both for the tests).
fn acquire_with(
    dest: &Path,
    tries: u32,
    mut opened: impl FnMut(),
    lock: impl Fn(&File) -> std::io::Result<()>,
) -> Result<DestLock, DestinationInUse> {
    let Some(path) = lock_path_for(dest) else {
        return Ok(DestLock(None));
    };
    let mut busy = 0;
    for _ in 0..100 {
        let Ok(file) = open(&path) else {
            return Ok(DestLock(None));
        };
        opened();
        if let Err(e) = lock(&file) {
            if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() {
                busy += 1;
                if busy < tries {
                    drop(file);
                    std::thread::sleep(BUSY_WAIT);
                    continue;
                }
                return Err(DestinationInUse {
                    path: dest.to_path_buf(),
                    holder: holder_of(&path),
                    video: false,
                });
            }
            // A file system without locks. The file just made locks nothing
            // and would stay for ever; one with a number in it is of
            // another KGet, whose lock the system did give.
            if file.metadata().is_ok_and(|m| m.len() == 0) {
                drop(file);
                let _ = std::fs::remove_file(&path);
            }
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

/// The lock of one download, which follows its name: the one known before
/// the server answers, then the one the server gave.
#[derive(Debug, Default)]
pub(crate) struct DestLocks(Option<DestLock>);

impl DestLocks {
    /// A download that has the lock of its destination already.
    pub(crate) fn holding(lock: Option<DestLock>) -> Self {
        Self(lock)
    }

    /// Take the lock of `dest`, the name of this download from now on. The
    /// lock it has is kept when it is the one of `dest` too, and let go
    /// when `dest` is another file: another link may have the same first
    /// name.
    pub(crate) fn take(&mut self, dest: &Path) -> Result<(), DestinationInUse> {
        if self.0.as_ref().is_some_and(|held| held.covers(dest)) {
            return Ok(());
        }
        let lock = acquire(dest)?;
        self.0 = Some(lock);
        Ok(())
    }

    /// Take the lock of `dest`, the name known before the server answers,
    /// when it is `last`: the name the file will have, or one whose `.part`
    /// is about to be used. When it is not, nothing of that name is used
    /// before the server gives the real one, and no lock is taken: the name
    /// may be the one another link ends with.
    pub(crate) fn take_first(&mut self, dest: &Path, last: bool) -> Result<(), DestinationInUse> {
        if !last {
            return Ok(());
        }
        self.take(dest)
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
            video: false,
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

        // A video has no file yet: the folder is named, not what stands for
        // the video in it.
        let key = dir.path().join("kget-video-0123456789abcdef");
        let _video = acquire(&key).unwrap();
        let text = acquire(&key).unwrap_err().of_video(dir.path()).to_string();
        let folder = dir.path().display().to_string();
        assert!(
            text.contains(&format!("downloading this video to: {folder}. ")),
            "{text}"
        );
        assert!(!text.contains("kget-video-"), "{text}");
        assert!(text.contains("Nothing was changed"), "{text}");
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
        let second = acquire_with(
            &dest,
            1,
            || {
                opens += 1;
                if opens == 1 {
                    // Between the open and the lock of the second one.
                    first = None;
                    third = Some(acquire(&dest).unwrap());
                }
            },
            try_lock,
        );
        assert!(third.as_ref().unwrap().is_held());
        assert!(second.is_err(), "two of them have the lock");
        assert_eq!(opens, 2, "the second one looked again");
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);

        // And with nobody left, the one that looked again gets it.
        let mut first = Some(acquire(&dir.path().join("b.bin")).unwrap());
        let mut opens = 0;
        let second = acquire_with(
            &dir.path().join("b.bin"),
            1,
            || {
                opens += 1;
                first = None;
            },
            try_lock,
        )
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

    /// The name of a download changes when the server gives one. The lock
    /// follows it: the one of the first name is let go, for another link
    /// that has the same first name.
    #[test]
    fn the_lock_of_a_download_follows_its_name() {
        let dir = TempDir::new().unwrap();
        let mut locks = DestLocks::default();
        // A first name that may change takes no lock: it may be the name
        // another link ends with.
        locks
            .take_first(&dir.path().join("download"), false)
            .unwrap();
        assert_eq!(names(&dir), Vec::<String>::new());
        locks
            .take_first(&dir.path().join("download"), true)
            .unwrap();
        locks.take(&dir.path().join("download")).unwrap();
        assert_eq!(names(&dir), [".download.kget-lock"]);
        locks.take(&dir.path().join("a.zip")).unwrap();
        assert_eq!(names(&dir), [".a.zip.kget-lock"]);
        assert!(acquire(&dir.path().join("a.zip")).is_err());

        // Another link with the same first name: it goes on, and stops only
        // at a name that is taken.
        let first = acquire(&dir.path().join("download")).unwrap();
        let mut other = DestLocks::default();
        assert!(
            other
                .take_first(&dir.path().join("download"), true)
                .is_err()
        );
        other
            .take_first(&dir.path().join("download"), false)
            .unwrap();
        assert!(other.take(&dir.path().join("download")).is_err());
        assert!(other.take(&dir.path().join("a.zip")).is_err());
        other.take(&dir.path().join("b.zip")).unwrap();
        drop((locks, other, first));
        assert_eq!(names(&dir), Vec::<String>::new());
    }

    /// The server gives the same name written in another way. Where that is
    /// the same file, it is the same lock, and the download has it.
    #[test]
    fn a_download_is_not_refused_by_its_own_lock() {
        let dir = TempDir::new().unwrap();
        for (first, then) in [
            ("File.zip", "file.zip"),
            ("caf\u{e9}.zip", "cafe\u{301}.zip"),
        ] {
            let mut locks = DestLocks::default();
            locks.take_first(&dir.path().join(first), true).unwrap();
            locks.take(&dir.path().join(then)).unwrap();
            assert_eq!(names(&dir).len(), 1, "{first}: {:?}", names(&dir));
            // It is the lock of the name the file has.
            assert!(acquire(&dir.path().join(then)).is_err(), "{first}");
            drop(locks);
            assert_eq!(names(&dir), Vec::<String>::new(), "{first}");
        }
    }

    /// Where the system gives no lock the download goes on, and the file
    /// made to ask for it does not stay.
    #[test]
    fn no_lock_file_is_left_where_the_system_has_no_locks() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let no_locks = |_: &File| Err(std::io::Error::from(std::io::ErrorKind::Unsupported));
        let lock = acquire_with(&dest, BUSY_TRIES, || {}, no_locks).unwrap();
        assert!(!lock.is_held());
        assert_eq!(names(&dir), Vec::<String>::new());

        // The one of a KGet that has a lock is not touched.
        let held = acquire(&dest).unwrap();
        let lock = acquire_with(&dest, BUSY_TRIES, || {}, no_locks).unwrap();
        assert!(!lock.is_held());
        assert_eq!(names(&dir), [".a.bin.kget-lock"]);
        assert!(acquire(&dest).is_err());
        drop(held);
    }

    /// A name so long that `.<name>.kget-lock` is not a name any more has a
    /// lock all the same.
    #[test]
    fn a_long_name_has_a_lock_too() {
        let dir = TempDir::new().unwrap();
        for len in [244, 245, 255] {
            let dest = dir.path().join("n".repeat(len - 4) + ".bin");
            let same_start = dir.path().join("n".repeat(len - 4) + ".iso");
            let path = lock_path_for(&dest).unwrap();
            assert!(path.file_name().unwrap().len() <= NAME_MAX, "{len}");
            assert_ne!(path, lock_path_for(&same_start).unwrap(), "{len}");

            let held = acquire(&dest).unwrap();
            assert!(held.is_held(), "{len}");
            assert_eq!(names(&dir).len(), 1, "{len}");
            assert!(acquire(&dest).is_err(), "{len}");
            assert!(acquire(&same_start).unwrap().is_held(), "{len}");
            drop(held);
            assert_eq!(names(&dir), Vec::<String>::new(), "{len}");
        }
        // The name that fits is the one it always had.
        let short = lock_path_for(&dir.path().join("n".repeat(244))).unwrap();
        assert_eq!(short.file_name().unwrap().len(), 255);
        assert!(short.to_string_lossy().ends_with("n.kget-lock"));
        // And one that is not cut in the middle of a letter.
        let accents = lock_path_for(&dir.path().join("\u{e9}".repeat(150))).unwrap();
        assert!(accents.file_name().unwrap().len() <= NAME_MAX);
    }

    /// A KGet that clears a lock file left behind has the lock for an
    /// instant: a download that starts then is not refused for that.
    #[test]
    fn a_look_at_a_lock_left_behind_refuses_no_download() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !stop.load(Ordering::SeqCst) {
                    let _ = std::fs::write(lock_path_for(&dest).unwrap(), "4242");
                    clear_stale(&dest);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            });
            let refused = (0..2_000).filter(|_| acquire(&dest).is_err()).count();
            stop.store(true, Ordering::SeqCst);
            assert_eq!(refused, 0);
        });
    }

    /// And a download that has the lock is refused for good, soon.
    #[test]
    fn a_real_refusal_takes_no_time() {
        let dir = TempDir::new().unwrap();
        let dest = dir.path().join("a.bin");
        let _held = acquire(&dest).unwrap();
        let begun = std::time::Instant::now();
        assert!(acquire(&dest).is_err());
        assert!(begun.elapsed() < std::time::Duration::from_millis(900));
    }
}
