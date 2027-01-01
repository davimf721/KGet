//! Running a program KGet was told to run (a rule's `run` command, the
//! when-done command): no shell, no stdin, a time limit, and nothing left
//! behind. [`spawn`] gives the same "nothing left behind" to a program whose
//! output KGet reads while it runs (yt-dlp).
//!
//! - The program gets its own process group on Unix and a Job Object on
//!   Windows. At the time limit, when the job is cancelled, or when KGet
//!   quits on a second Ctrl+C ([`kill_running`]), the program is stopped
//!   with everything it started.
//! - Its output goes to anonymous temporary files, not pipes, and only the
//!   end is read once it exits. Something it leaves running in the
//!   background (a viewer opened by `xdg-open`) may keep those files open:
//!   nothing waits for it, and no reader thread is left behind (the daemon
//!   runs one command per download). Those files have no size limit (the
//!   pipes kept at most 4 KiB in memory): with the temporary folder on a
//!   tmpfs, a chatty background process uses RAM until it closes them.
//! - A program that exits normally keeps what it started in the background:
//!   that is how a viewer stays open.

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Bytes kept from the end of the program's stdout and of its stderr.
pub(crate) const OUTPUT_TAIL: u64 = 2048;

/// A program [`run`] ran to the end.
#[derive(Debug)]
pub(crate) struct Finished {
    /// The program, as given
    pub program: String,
    pub status: std::process::ExitStatus,
    /// End of its standard output (empty unless asked for)
    pub stdout: String,
    /// End of its standard error
    pub stderr: String,
}

/// How [`run`] runs a program.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Options<'a> {
    pub timeout: Duration,
    /// Keep the end of stdout (else it is discarded)
    pub keep_stdout: bool,
    /// Working folder
    pub cwd: Option<&'a std::path::Path>,
    /// Stop the program when this becomes true (the job was cancelled)
    pub cancel: Option<&'a AtomicBool>,
}

impl Options<'_> {
    pub fn timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            keep_stdout: false,
            cwd: None,
            cancel: None,
        }
    }
}

/// Programs [`run`] is waiting for, for [`kill_running`].
static RUNNING: Mutex<Vec<Tree>> = Mutex::new(Vec::new());

/// What stops a program and everything it started: its process group
/// (Unix) or its Job Object (Windows).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tree {
    #[cfg(unix)]
    pgid: libc::pid_t,
    /// The Job Object's handle, as a number (0 = none)
    #[cfg(windows)]
    job: usize,
    #[cfg(not(any(unix, windows)))]
    _none: (),
}

impl Tree {
    /// Put `child` (just started) in a tree of its own.
    fn of(child: &Child) -> Self {
        #[cfg(unix)]
        {
            // process_group(0) made the child the leader of its group.
            Self {
                pgid: libc::pid_t::try_from(child.id()).unwrap_or(0),
            }
        }
        #[cfg(windows)]
        {
            Self {
                job: windows_job::assign(child),
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = child;
            Self { _none: () }
        }
    }

    /// Ask every process in the tree to stop by itself, as Ctrl+C in a
    /// terminal does. `false` where that cannot be asked (Windows).
    fn interrupt(self) -> bool {
        #[cfg(unix)]
        if self.pgid > 0 {
            // SAFETY: plain syscall on a process group KGet created.
            return unsafe { libc::killpg(self.pgid, libc::SIGINT) } == 0;
        }
        false
    }

    /// Stop every process in the tree.
    fn kill(self) {
        #[cfg(unix)]
        if self.pgid > 0 {
            // SAFETY: plain syscall on a process group KGet created.
            unsafe {
                libc::killpg(self.pgid, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        windows_job::terminate(self.job);
    }

    /// Release what the tree holds (the Job Object handle); the processes
    /// go on.
    fn release(self) {
        #[cfg(windows)]
        windows_job::close(self.job);
    }
}

/// Stop every program [`run`] is waiting for, with what it started. Called
/// before KGet quits on a second Ctrl+C, at the end of the daemon's stop and
/// when the desktop app closes, so no command is left running on its own.
pub fn kill_running() {
    for tree in crate::guard::lock(&RUNNING).iter() {
        tree.kill();
    }
}

/// A program started by [`spawn`], with what it starts. While this lives,
/// [`kill_running`] stops it too.
#[derive(Debug)]
pub(crate) struct Started {
    tree: Tree,
}

impl Started {
    /// Ask the program and what it started to stop by themselves (Unix:
    /// `SIGINT` to all of them). `false` where there is no such thing.
    pub fn interrupt(&self) -> bool {
        self.tree.interrupt()
    }

    /// Stop the program and everything it started, at once.
    pub fn kill(&self) {
        self.tree.kill();
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let mut running = crate::guard::lock(&RUNNING);
        if let Some(i) = running.iter().position(|t| *t == self.tree) {
            running.swap_remove(i);
        }
        drop(running);
        self.tree.release();
    }
}

/// Start `cmd` in a tree of its own: a process group on Unix, a Job Object
/// on Windows. A program that starts another one (yt-dlp its ffmpeg) is then
/// stopped together with it, which stopping the program alone does not do.
pub(crate) fn spawn(cmd: &mut Command) -> std::io::Result<(Child, Started)> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    // Registered before it can start anything, so kill_running never
    // misses it (on Unix the group exists from the spawn).
    let mut running = crate::guard::lock(&RUNNING);
    let child = cmd.spawn()?;
    let tree = Tree::of(&child);
    running.push(tree);
    Ok((child, Started { tree }))
}

/// An anonymous file for the program's output: removed when the last
/// handle closes, including one a background process inherited.
fn output_file() -> Result<std::fs::File, String> {
    tempfile::tempfile().map_err(|e| format!("cannot create a temporary file: {e}"))
}

/// The end of `file`, as text.
fn tail(mut file: std::fs::File) -> String {
    let len = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(len.saturating_sub(OUTPUT_TAIL)));
    let mut buf = Vec::new();
    let _ = file.take(OUTPUT_TAIL).read_to_end(&mut buf);
    let text = String::from_utf8_lossy(&buf);
    text.trim().to_string()
}

/// Run `argv` (program first, never empty) with no shell and no stdin (see
/// the module). `Err`: could not start, ran out of time, or was cancelled;
/// in the last two cases it was stopped with everything it started.
pub(crate) fn run(argv: &[OsString], opts: Options) -> Result<Finished, String> {
    let Some((program, args)) = argv.split_first() else {
        return Err("no program to run".into());
    };
    let shown = program.to_string_lossy().into_owned();
    let stderr = output_file()?;
    let stdout = if opts.keep_stdout {
        Some(output_file()?)
    } else {
        None
    };
    let dup = |f: &std::fs::File| {
        f.try_clone()
            .map(Stdio::from)
            .map_err(|e| format!("cannot prepare the output of {shown}: {e}"))
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(match &stdout {
            Some(f) => dup(f)?,
            None => Stdio::null(),
        })
        .stderr(dup(&stderr)?);
    if let Some(dir) = opts.cwd {
        cmd.current_dir(dir);
    }
    let (mut child, tree) = spawn(&mut cmd).map_err(|e| format!("cannot start {shown}: {e}"))?;
    // Our copies of the output files stay in `stdout` / `stderr`; the
    // command's own copies closed with `cmd`.
    drop(cmd);

    let started = Instant::now();
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if opts.cancel.is_some_and(|c| c.load(Ordering::SeqCst)) => {
                break Err(format!("{shown} was stopped: the download was cancelled"));
            }
            Ok(None) if started.elapsed() >= opts.timeout => {
                break Err(format!(
                    "{shown} did not finish in {} s and was stopped",
                    opts.timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => break Err(format!("cannot wait for {shown}: {e}")),
        }
    };
    if outcome.is_err() {
        tree.kill();
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(tree);
    let status = outcome?;
    Ok(Finished {
        program: shown,
        status,
        stdout: stdout.map(tail).unwrap_or_default(),
        stderr: tail(stderr),
    })
}

/// A Job Object per program, so stopping it stops what it started.
#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject,
    };

    /// A new Job Object holding `child`; 0 when that failed (then only the
    /// program itself can be stopped).
    pub fn assign(child: &std::process::Child) -> usize {
        // SAFETY: a fresh unnamed job with default security; the child's
        // handle is valid while `child` lives.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return 0;
            }
            if AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) == 0 {
                CloseHandle(job);
                return 0;
            }
            job as usize
        }
    }

    pub fn terminate(job: usize) {
        if job != 0 {
            // SAFETY: a job handle `assign` returned and `close` not yet closed.
            unsafe {
                TerminateJobObject(job as HANDLE, 1);
            }
        }
    }

    pub fn close(job: usize) {
        if job != 0 {
            // SAFETY: as above; closing without KILL_ON_JOB_CLOSE leaves the
            // processes running.
            unsafe {
                CloseHandle(job as HANDLE);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn sh(script: &str) -> Vec<OsString> {
        #[cfg(unix)]
        {
            vec!["/bin/sh".into(), "-c".into(), script.into()]
        }
        #[cfg(windows)]
        {
            vec![
                "powershell.exe".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                script.into(),
            ]
        }
    }

    /// A script that starts a background process which creates `marker`
    /// after three seconds, then waits a long time itself.
    fn leaves_a_child(marker: &std::path::Path) -> Vec<OsString> {
        #[cfg(unix)]
        {
            sh(&format!(
                "(sleep 3; touch '{}') & sleep 30",
                marker.display()
            ))
        }
        #[cfg(windows)]
        {
            sh(&format!(
                "Start-Process -WindowStyle Hidden powershell.exe -ArgumentList \
                 '-NoProfile','-Command','Start-Sleep 3; New-Item -ItemType File -Path ''{}'''; \
                 Start-Sleep 30",
                marker.display()
            ))
        }
    }

    fn opts(timeout: Duration) -> Options<'static> {
        Options {
            timeout,
            keep_stdout: true,
            cwd: None,
            cancel: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn exit_status_and_the_end_of_the_output() {
        let done = run(
            &sh("echo out; echo err >&2; exit 3"),
            opts(Duration::from_secs(10)),
        )
        .unwrap();
        assert_eq!(done.status.code(), Some(3));
        assert_eq!(done.stdout, "out");
        assert_eq!(done.stderr, "err");

        let done = run(
            &sh("i=0; while [ $i -lt 20000 ]; do echo line$i; i=$((i+1)); done; echo last"),
            opts(Duration::from_secs(30)),
        )
        .unwrap();
        assert!(
            done.stdout.len() <= OUTPUT_TAIL as usize,
            "{}",
            done.stdout.len()
        );
        assert!(done.stdout.ends_with("last"));
    }

    /// A background process holding the output does not hold `run`, and
    /// leaves no thread behind (the daemon runs one command per download).
    #[cfg(unix)]
    #[test]
    fn a_background_child_holds_nothing() {
        #[cfg(target_os = "linux")]
        let threads = || std::fs::read_dir("/proc/self/task").unwrap().count();
        #[cfg(target_os = "linux")]
        let before = threads();
        for _ in 0..5 {
            let started = Instant::now();
            let done = run(
                &sh("echo started; sleep 30 & exit 0"),
                opts(Duration::from_secs(60)),
            )
            .unwrap();
            assert!(done.status.success());
            assert_eq!(done.stdout, "started");
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "{:?}",
                started.elapsed()
            );
        }
        #[cfg(target_os = "linux")]
        assert!(threads() <= before, "threads: {before} -> {}", threads());
    }

    /// The time limit, a cancel and kill_running stop the program with
    /// everything it started.
    #[test]
    fn stopping_kills_what_the_program_started() {
        let dir = tempfile::tempdir().unwrap();
        let check =
            |marker: &std::path::Path, r: Result<Finished, String>, took: Duration, why: &str| {
                let err = r.unwrap_err();
                assert!(err.contains(why), "{err}");
                assert!(took < Duration::from_secs(10), "{why}: took {took:?}");
                std::thread::sleep(Duration::from_secs(5));
                assert!(!marker.exists(), "{why}: a child outlived the program");
            };

        let marker = dir.path().join("timeout");
        let started = Instant::now();
        let r = run(&leaves_a_child(&marker), opts(Duration::from_millis(2500)));
        check(&marker, r, started.elapsed(), "did not finish");

        let marker = dir.path().join("cancel");
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2500));
            flag.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let r = run(
            &leaves_a_child(&marker),
            Options {
                cancel: Some(&cancel),
                ..opts(Duration::from_secs(60))
            },
        );
        t.join().unwrap();
        check(&marker, r, started.elapsed(), "cancelled");
    }

    /// kill_running stops every program of the process, so its test runs
    /// alone in a process of its own: this test binary again, with only
    /// [`kill_running_alone`].
    #[test]
    fn kill_running_stops_a_program_in_progress() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::kill_running_alone",
                "--ignored",
                "--test-threads=1",
            ])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("1 passed"), "{text}");
    }

    #[test]
    #[ignore = "run by kill_running_stops_a_program_in_progress, alone in its own process"]
    fn kill_running_alone() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("quit");
        let argv = leaves_a_child(&marker);
        let started = Instant::now();
        let t = std::thread::spawn(move || run(&argv, opts(Duration::from_secs(60))));
        std::thread::sleep(Duration::from_millis(2500));
        kill_running();
        let r = t.join().unwrap();
        assert!(
            r.is_ok_and(|d| !d.status.success()),
            "the program was not stopped"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_secs(5));
        assert!(!marker.exists(), "a child outlived kill_running");
    }

    #[test]
    fn the_program_runs_in_cwd() {
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let argv = vec!["/bin/pwd".into(), "-P".into()];
        #[cfg(windows)]
        let argv = sh("(Get-Location).Path");
        let done = run(
            &argv,
            Options {
                cwd: Some(dir.path()),
                ..opts(Duration::from_secs(30))
            },
        )
        .unwrap();
        assert_eq!(
            std::fs::canonicalize(done.stdout).unwrap(),
            std::fs::canonicalize(dir.path()).unwrap()
        );
    }
}
