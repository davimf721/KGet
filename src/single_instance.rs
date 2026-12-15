//! One desktop app per user.
//!
//! The egui app keeps running in the tray after its window closes, so a
//! second launch (Start menu, `.desktop` file, a `kget://` link) must not
//! start a second app with its own tray icon, worker and empty list. The
//! first instance becomes the *primary*: it holds a lock file and listens on
//! a local endpoint. A later launch finds the lock taken, sends its URL and a
//! "show the window" request to the primary, and exits.
//!
//! The endpoint is the daemon's transport (see [`crate::daemon::transport`]):
//! a Unix socket only the user can open, or on Windows loopback TCP with a
//! random token in a private file. It lives in a `gui` subdirectory of the
//! daemon's runtime directory, so it never collides with the daemon.
//!
//! The lock decides who is primary; socket and endpoint files left by a
//! crashed instance are replaced, because a free lock proves nobody uses them.

use crate::daemon::DaemonPaths;
use crate::daemon::transport::{
    Endpoint, Line, Listener, Stream, TransportKind, read_line_limited, tokens_match,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// Longest request line accepted (a URL plus a little JSON).
const MAX_REQUEST: usize = 64 * 1024;
/// How long a second instance waits for a primary that holds the lock but is
/// not listening yet (it is still starting).
const CONNECT_ATTEMPTS: u32 = 30;
const CONNECT_PAUSE: Duration = Duration::from_millis(100);
/// A client that connects and then says nothing is dropped after this.
const IO_TIMEOUT: Duration = Duration::from_secs(2);

/// What a later launch asks the primary to do: show its window, and fill in
/// `url` when the launch had one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// URL or file from the command line (already resolved by the caller)
    pub url: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Wire {
    v: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
    #[serde(flatten)]
    request: Request,
}

/// Result of [`claim`].
#[derive(Debug)]
pub enum Claim {
    /// This process is the primary; call [`Primary::serve`].
    Primary(Primary),
    /// Another instance is running and got the request: exit.
    Forwarded,
}

/// The single instance: holds the lock and the endpoint until dropped.
#[derive(Debug)]
pub struct Primary {
    listener: Listener,
    _lock: File,
}

/// Paths of the desktop app's endpoint: `gui/` under the daemon's runtime
/// directory (`$XDG_RUNTIME_DIR/kget/gui` on Linux, the config directory
/// elsewhere; `KGET_RUNTIME_DIR` overrides it).
pub fn gui_paths() -> io::Result<DaemonPaths> {
    let daemon = DaemonPaths::resolve()?;
    Ok(DaemonPaths::in_dirs(
        &daemon.config_dir,
        daemon.runtime_dir.join("gui"),
    ))
}

/// Become the primary, or hand `request` to the running one.
///
/// `kind` is the transport a primary listens on
/// ([`TransportKind::from_env`] in the app; tests pick one).
pub fn claim(paths: &DaemonPaths, kind: TransportKind, request: &Request) -> io::Result<Claim> {
    crate::daemon::create_private_dir(&paths.runtime_dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(paths.lock())?;
    let _ = crate::daemon::restrict_to_owner(&paths.lock());
    if lock.try_lock_exclusive().is_ok() {
        let listener = Listener::bind(kind, paths)?;
        return Ok(Claim::Primary(Primary {
            listener,
            _lock: lock,
        }));
    }
    forward(paths, request)?;
    Ok(Claim::Forwarded)
}

/// Send `request` to the primary and wait for its answer.
fn forward(paths: &DaemonPaths, request: &Request) -> io::Result<()> {
    let mut last_error = io::Error::new(io::ErrorKind::NotFound, "no KGet instance answered");
    for _ in 0..CONNECT_ATTEMPTS {
        if let Some(endpoint) = Endpoint::discover(paths) {
            match send(&endpoint, request) {
                Ok(()) => return Ok(()),
                Err(e) => last_error = e,
            }
        }
        std::thread::sleep(CONNECT_PAUSE);
    }
    Err(last_error)
}

fn send(endpoint: &Endpoint, request: &Request) -> io::Result<()> {
    let mut stream = endpoint.connect()?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    let wire = Wire {
        v: 1,
        token: endpoint.token().map(str::to_owned),
        request: request.clone(),
    };
    let mut line = serde_json::to_vec(&wire).map_err(io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()?;
    match read_line_limited(&mut BufReader::new(stream), 16)? {
        Line::Data(answer) if answer == "ok" => Ok(()),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the running KGet refused the request",
        )),
    }
}

/// Answers requests on a background thread until dropped.
#[derive(Debug)]
pub struct Server {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Primary {
    /// Start answering later launches; `on_request` runs on the server
    /// thread for every valid request. Keep the returned [`Server`] alive as
    /// long as the app runs.
    pub fn serve(self, on_request: impl Fn(Request) + Send + 'static) -> io::Result<Server> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("kget-gui-instance".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        match self.listener.poll_accept() {
                            Ok(Some(stream)) => {
                                if let Some(request) = self.answer(stream) {
                                    on_request(request);
                                }
                            }
                            Ok(None) | Err(_) => std::thread::sleep(CONNECT_PAUSE),
                        }
                    }
                })?
        };
        Ok(Server {
            stop,
            thread: Some(thread),
        })
    }

    /// Read one request, check it and confirm it. `None` when it is invalid
    /// (wrong token, too long, not JSON, unknown version).
    fn answer(&self, stream: Stream) -> Option<Request> {
        stream.set_read_timeout(Some(IO_TIMEOUT)).ok()?;
        let mut writer = stream.try_clone().ok()?;
        let mut reader = BufReader::new(stream);
        let Ok(Line::Data(line)) = read_line_limited(&mut reader, MAX_REQUEST) else {
            return None;
        };
        let wire: Wire = serde_json::from_str(&line).ok()?;
        let authorized = match self.listener.token() {
            Some(expected) => wire
                .token
                .as_deref()
                .is_some_and(|t| tokens_match(t, expected)),
            None => true,
        };
        if wire.v != 1 || !authorized {
            return None;
        }
        writer.write_all(b"ok\n").ok()?;
        Some(wire.request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn paths(dir: &tempfile::TempDir) -> DaemonPaths {
        DaemonPaths::in_dirs(dir.path(), dir.path().join("gui"))
    }

    fn kinds() -> Vec<TransportKind> {
        if cfg!(unix) {
            vec![TransportKind::Unix, TransportKind::Tcp]
        } else {
            vec![TransportKind::Tcp]
        }
    }

    fn url(u: &str) -> Request {
        Request {
            url: Some(u.into()),
        }
    }

    #[test]
    fn a_second_launch_hands_its_url_to_the_first() {
        for kind in kinds() {
            let dir = tempfile::tempdir().unwrap();
            let paths = paths(&dir);
            let Claim::Primary(primary) = claim(&paths, kind, &Request::default()).unwrap() else {
                panic!("{kind:?}: the first launch must be the primary");
            };
            let (tx, rx) = mpsc::channel();
            let _server = primary
                .serve(move |r| {
                    let _ = tx.send(r);
                })
                .unwrap();

            let second = claim(&paths, kind, &url("https://example.com/a.iso")).unwrap();
            assert!(matches!(second, Claim::Forwarded), "{kind:?}");
            let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(got, url("https://example.com/a.iso"), "{kind:?}");

            // A plain relaunch only asks to show the window.
            claim(&paths, kind, &Request::default()).unwrap();
            let got = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(got, Request::default(), "{kind:?}");
        }
    }

    #[test]
    fn files_left_by_a_crashed_instance_do_not_block_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir);
        std::fs::create_dir_all(&paths.runtime_dir).unwrap();
        // Endpoint files with nobody behind them, and a free lock.
        std::fs::write(paths.socket(), b"stale").unwrap();
        std::fs::write(paths.tcp_endpoint(), br#"{"port":1,"token":"x"}"#).unwrap();
        let claim = claim(&paths, TransportKind::Tcp, &Request::default()).unwrap();
        assert!(matches!(claim, Claim::Primary(_)));
    }

    #[test]
    fn the_primary_ignores_a_request_without_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir);
        let Claim::Primary(primary) =
            claim(&paths, TransportKind::Tcp, &Request::default()).unwrap()
        else {
            panic!("first launch must be the primary");
        };
        let (tx, rx) = mpsc::channel();
        let _server = primary
            .serve(move |r| {
                let _ = tx.send(r);
            })
            .unwrap();

        let Some(Endpoint::Tcp(mut endpoint)) = Endpoint::discover(&paths) else {
            panic!("no TCP endpoint");
        };
        endpoint.token = "0".repeat(64);
        assert!(send(&Endpoint::Tcp(endpoint), &url("https://evil.example/x")).is_err());
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }

    #[test]
    fn with_no_primary_listening_forwarding_gives_up() {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir);
        std::fs::create_dir_all(&paths.runtime_dir).unwrap();
        // Hold the lock as a primary that never starts listening would.
        let lock = File::create(paths.lock()).unwrap();
        lock.try_lock_exclusive().unwrap();
        let started = std::time::Instant::now();
        assert!(claim(&paths, TransportKind::Tcp, &Request::default()).is_err());
        assert!(started.elapsed() >= CONNECT_PAUSE * (CONNECT_ATTEMPTS - 1));
    }
}
