# KGet Architecture

KGet should evolve as a shared Rust download engine with thin platform-specific
frontends. The Rust crate owns protocols, queue orchestration, configuration,
progress events, cancellation, integrity checks, and persistence. macOS, iOS,
iPadOS, Windows, and Linux clients should consume that engine through stable
commands and events instead of reimplementing download behavior.

## Current Shape

**Core library** (`src/lib.rs` re-exports everything):

| Module | Responsibility |
|--------|---------------|
| `src/download.rs` | Single-stream HTTP/HTTPS download with retry, SHA-256 verification, `Content-Disposition` support, 408/429/5xx-vs-4xx retry policy; bodies are saved byte-for-byte (no transparent decompression); `validate_filename` (separators, null bytes, >255 bytes, Windows reserved names) |
| `src/advanced_download.rs` | Resumable multi-connection HTTP downloader (`AdvancedDownloader`); splits the file into byte ranges and downloads them as tokio tasks with async reqwest on a shared runtime; idle connections split the range that would finish last; several mirrors at once; global `TokenBucket` throttle; `ResumePolicy` enum |
| `src/builder.rs` | `DownloadBuilder` + `BatchBuilder` — fluent entry points (`kget::builder()`, `kget::batch()`); `.download()`, `.spawn()`, `.download_to_bytes()`, `.download_async()`; `BatchBuilder::download_all` runs on a rayon pool |
| `src/runner.rs` | `run_job(DownloadJob, RunContext, Reporter)` — the dispatcher behind every frontend: protocol, resume, checksum, smart rules, history, extraction; `--batch` runs on a rayon pool (with `builder.rs`, the only direct uses of rayon) |
| `src/place.rs` | Gives a complete `.part` its final name without covering a file that another program puts there at that moment (exclusive rename or swap of each system, and a reserved name where the disk has neither). `FinalName::save` in `runner.rs` is the only caller: every single-file engine saves through it. Only the download itself is ever called `<name>.part`, also if KGet is killed there: a file on its way out is `.kget-<id>.swap`, which the next job for that name removes or gives a visible name back |
| `src/dest_lock.rs` | One writer for each destination: whoever is about to write to a file takes the operating system's lock on the hidden `.<name>.kget-lock` next to it, before `.part`, `.kget` or the file are touched, and a second one fails with `destination_in_use`. The lock goes with the process; the file is deleted at the end and means nothing if a kill leaves it there. Single-stream HTTP and WebDAV, turbo (so Metalink and the model downloads), FTP and SFTP take it. A video has no file name until yt-dlp has read the page: it takes the lock of the folder and a hash of its link (`.kget-video-<hash>.kget-lock`, or `.kget-audio-<hash>.kget-lock` for the audio alone, which is another file), before yt-dlp is started, and lets it go when yt-dlp says the video is a live stream, whose recordings have a file each. Torrents take none. Where the lock file cannot be made, the download goes on without one |
| `src/jobs.rs` | `JobManager` — in-process download queue with bounded concurrency, pause/resume and `JobEvent` subscribers |
| `src/daemon/` | Background daemon: serves a `JobManager` over a local socket, persistent queue, client (see below) |
| `src/mcp/` | MCP server for AI agents (see below) |
| `src/native_host/` | Native-messaging host between the browser extension and the daemon |
| `src/error.rs` | `KgetError` typed enum with `From` impls for `reqwest::Error`, `io::Error`, `Box<dyn Error>` |
| `src/self_update.rs` | `kget update`: finds out how KGet was installed and plans the update for it |
| `src/app_update.rs` | Update of an open desktop app: `support`, `start` and `last_result` for the app, and the hidden mode (`--wait-pid`) that downloads, waits for the app to quit, puts the new version in place and opens it again |
| `src/events.rs` | `DownloadEvent` channel variants (`Progress`, `Status`, `Completed`, `Error`) and `JsonEvent`, the versioned `--jsonl` protocol (see below) |
| `src/http.rs` | Shared reqwest client construction: proxy (HTTP/HTTPS/SOCKS5, never silently bypassed), timeouts, user agent |
| `src/protocol.rs` | `detect(url)` → `Protocol` routing used by every frontend |
| `src/checksum.rs` | `ChecksumAlgorithm` enum + `compute_checksum()` — SHA-256, SHA-512, SHA-1, MD5, BLAKE3 |
| `src/ftp/` | FTP protocol adapter (suppaftp) |
| `src/sftp/mod.rs` | SFTP protocol adapter (ssh2); SSH host-key verification against `~/.ssh/known_hosts`; `CheckResult::Failure` hard-errors |
| `src/webdav/mod.rs` | WebDAV adapter — rewrites `webdav(s)://` to `http(s)://`, extracts Basic auth credentials, re-exported `is_webdav_url()` |
| `src/ytdlp/mod.rs` | yt-dlp integration — `is_video_url()`, `VideoQuality` enum, `download_video()`, `ytdlp_binary()` |
| `src/torrent/` | Torrent support: `native.rs` (librqbit, `torrent-native` feature), `transmission.rs` (Transmission RPC, `torrent-transmission` feature), `external.rs`, `mod.rs` dispatcher |
| `src/metalink/mod.rs` | Metalink RFC 5854 parser + `download_metalink()` — fetches chunks from all mirrors at once, then tries them one by one in priority order if that fails; verifies SHA-256, SHA-512 or MD5 |
| `src/hf/`, `src/ollama/` | Hugging Face (`hf://`) and Ollama (`ollama://`) sources |
| `src/fetch.rs` | Multi-file transfers shared by the AI model sources |
| `src/queue.rs` | Persistent download history (`DownloadHistory`, `HistoryEntry`, `EntryStatus`, `HistoryQuery`, `HistoryStore`) backed by SQLite (`history.db`; `history.json` is migrated) |
| `src/rules/`, `src/organize.rs`, `src/dedupe.rs` | Smart rules (folders, tags, per-download settings) and duplicate detection |
| `src/credentials.rs` | Passwords in the OS credential store (`keychain` feature) |
| `src/config.rs` | JSON config persisted to the OS config dir; owns proxy, optimization, torrent, FTP/SFTP, yt-dlp, rules and daemon settings |
| `src/optimization.rs` | `Optimizer` holds the speed limit and the connection count from the config |
| `src/progress.rs` | indicatif progress bar factory |
| `src/utils.rs` | Filename extraction and sanitizing (`sanitize_filename`), output path resolution, `auto_extract` |
| `src/app.rs` | `DownloadCommand`/`WorkerToGuiMessage` channel contract + `spawn_download_worker`; thin adapter over `JobManager` used by the egui GUI |

**Binary** (`src/main.rs`):
- Parses CLI args with clap
- Routes to: interactive REPL (`src/interactive.rs`), egui GUI (feature-gated, `src/gui.rs`), terminal UI (feature-gated, `src/tui/`), the `daemon`/`queue`/`mcp`/`native-host` subcommands, or CLI mode
- JSONL event emission (`--jsonl` flag)
- Batch download (`--batch`), scheduling (`--at "HH:MM"`), header injection (`-H`)

**macOS native app** (`macos-app/`):
- SwiftUI shell around `kget-bin` (the Rust binary renamed): new downloads go to the daemon over its socket
  (`QueueDownloads.swift`); without a daemon, the app spawns `kget-bin` for each one
- Runs `kget-bin <url> --jsonl` and consumes the JSONL protocol; it never parses human-readable text
- `DownloadManager.swift` drives the Rust process
- `ContentView.swift` — `NavigationSplitView` main UI
- `MenuBarView.swift` — menu bar extra with a quick URL field and the active downloads
- `SettingsView.swift` — settings panel with yt-dlp quality, auto-extract, advanced-by-default
- `ShareExtension/ShareViewController.swift` — Share Extension encoding `kget://download?url=`

**egui GUI** (`src/gui.rs`):
- Feature-gated behind `gui`
- `gui::run` opens the window; both `kget --gui` and the standalone `kget-gui` binary (`src/bin/kget-gui.rs`) call it. Linux and Windows releases ship `kget-gui`, which on Windows uses the GUI subsystem (no console window)
- Apple-inspired system-adaptive design: `Colors` struct with `light()`/`dark()` palettes
- Left `SidePanel` (180px): Library nav + per-category count badges + dark/light toggle
- Download cards: 10px radius, status dot, type badges, 3px shimmer progress bar
- Status bar: live counts + Clear Completed action
- Tabs beside the downloads: History (`src/gui_history.rs`, `history.db` with the `kget --history` filters) and Rules & Tags (`src/gui_rules.rs`, the smart rules in `config.json`, read with the `kget --rules add` parser)
- Torrents (`src/gui_torrent.rs`): file choice from `torrent::list_files` (the `--select` numbers) and the swarm panel from the `torrent_stats` event

**FFI bindings** (`crates/kget-ffi`): UniFFI bindings (Swift, Kotlin) over `JobManager`, generated with `scripts/gen-bindings.sh`. `mobile/ios` is the smallest iOS app over them; its README lists what the bindings still lack.

**Browser extension** (`browser-extension/`): Manifest V3 extension for Chromium browsers and Firefox; talks to the daemon through `kget native-host`.

## Daemon and MCP

`kget daemon` is one long-lived process that owns a `JobManager` and serves it
to local clients: `kget queue`, `kget --via-daemon`, `kget tui`, `kget mcp` and
the browser extension's native host.

- **Transport:** newline-delimited JSON-RPC 2.0 over a Unix socket
  (`daemon.sock`, mode `0600`, in a `0700` directory). On Windows it is TCP on
  `127.0.0.1` with a random token kept in an owner-only file (`daemon.tcp`).
- **Queue:** queued, running and paused jobs are saved in `jobs.db` (SQLite),
  so a restarted daemon resumes them. A lock file keeps a single instance.
  Events are saved a moment after they happen, so two facts are written at
  once, before the job goes on: that its `.part` has data, and the mark of the
  complete `.part` right before it gets the final name (column `partial` of
  `jobs.db`; it is not in `JobInfo` nor in what clients get). A
  rename keeps the mark, so a daemon that was killed knows its own files from
  those of another program. A file of another program with the final name is
  kept; a `.part` that is not the job's is not continued, and the job starts
  again over it, as a new job does. The mark has the file number, which FAT and
  exFAT on Linux give anew at each mount: after a power cut there, the job's
  own `.part` looks like another one and the download starts from zero. A row
  that an older KGet writes keeps the column as it was, so the mark holds the
  row's `updated_at` too, and one that does not match is "not known", which is
  how 1.10.0 treated every job.
- **Scheduled jobs:** `submit` with `scheduled_at` (Unix seconds) keeps a job
  `queued` until that time without taking a slot; `JobManager` holds them in
  a time-ordered set and a timer thread starts them. The time is part of the
  saved snapshot (and a `scheduled_at` column, schema v2), so a restart keeps
  it; a time that passed while the daemon was stopped starts the job at once.
- **Bandwidth:** every job of a `JobManager` shares one `RateLimiter`
  (`src/bandwidth.rs`), a token bucket whose limit can change mid-transfer.
  The same timer thread applies the time-of-day profile in force
  (`config.bandwidth.profiles`), else the fixed `bandwidth.limit`; metered mode (`throttle.set`, saved in the
  `settings` table of `jobs.db`) overrides it or pauses the queue.
- **Config:** `config.reload` rereads `config.json` and hands it to
  `JobManager::set_config` (rules, tags, bandwidth and profiles for jobs
  started from then on); `kget daemon reload`, `kget --rules ...`,
  `kget config set` and the desktop app call it after saving. The `daemon` section (download folder,
  path policy, concurrency) stays as the daemon started, and a file that does
  not parse changes nothing (`Config::load_strict`).
- **Limits:** outputs stay inside `daemon.download_dir` unless
  `daemon.allow_outside_download_dir` is set. Secrets are redacted from
  responses and from `daemon.log`.
- **Reference:** the methods and their JSON shapes are documented in
  `src/daemon/protocol.rs`.

`kget mcp` speaks the Model Context Protocol on stdin/stdout. It uses a running
daemon when there is one, so downloads outlive the agent session; otherwise it
runs them on an in-process `JobManager`. Every write, and every file read by
`verify_checksum` and `preview_zip`, is confined to `--root` (default: the daemon's download
directory).

## Target Architecture

```text
clients/
  macos-swiftui/        native macOS shell
  apple-shared/         Swift package for iOS/iPadOS/macOS UI code
  desktop-egui/         optional Rust-native desktop UI
  windows/              future native shell or Tauri shell
  linux/                future native shell or Tauri shell

crates/
  kget-core/            download domain, jobs, protocols, storage-free logic
  kget-app/             queue, commands, events, cancellation, settings
  kget-cli/             command line parsing and terminal progress
  kget-ffi/             C ABI or UniFFI bindings for Swift/Kotlin/C#/Tauri
```

The repository does not need to jump to this layout in one commit. Move toward
it by extracting stable modules when a feature needs them.

## Boundaries

- Core download code must not depend on GUI crates.
- Frontends should run downloads through `JobManager` or `run_job` and react to their events (the egui GUI does it through `DownloadCommand`).
- Protocol modules should return structured errors where possible.
- CLI output intended for app parsing should be machine-stable JSONL, not localized human text.
- Platform shells should own platform UX only: menus, notifications, sharing, file pickers, permissions, and window/navigation behavior.

## JSONL Protocol

`kget --jsonl` prints one `JsonEvent` (`src/events.rs`) per line, tagged by
`event` and carrying the protocol version `"v": 1`. In `--batch` mode every
event also has the `url` it belongs to.

| Event | Fields | Meaning |
|-------|--------|---------|
| `started` | `url`, `protocol`, `advanced`, `output` | Job started |
| `meta` | `total`, `filename`, `resumable` | Remote metadata became known |
| `progress` | `bytes`, `total`, `percent`, `speed_bps`, `eta_secs`, `progress` | Throttled to ~5/s |
| `status` | `message` | Human text for logs only; never match on it |
| `files` / `file_progress` | `files` | Torrent contents and per-file progress |
| `zip_preview` | `files`, `size`, `compressed_size`, `entries` | The one line of `--preview-zip` |
| `url_list` | `count`, `urls`, `outputs` (same order as `urls`) | The one line of `--expand-url`; a bad pattern is an `error` with code `invalid_url_pattern` or `too_many_urls`, and `-O` naming an existing file (with several URLs) one with `output_is_a_file` |
| `torrent_stats` | peers, speeds, `ratio`, `seeding`, trackers, `stall` and `stalled_secs` (why nothing comes) | Swarm statistics, about once per second (one event only while the files on disk are checked) |
| `rule` | `name`, `output`, `tags` | A smart rule matched (before `started`) |
| `duplicate` | `kind` (`url` \| `content`), `action`, `path`, `existing_id`, `sha256` | The download duplicates an earlier one |
| `phase` | `phase` (`verifying` \| `extracting`), `algorithm` (verifying only) | Post-transfer phase started. HTTP, WebDAV, FTP and SFTP check the file while it is still `<file>.part`; the final path exists from `saved` on (from `extracting` with `--extract`) |
| `verified` | `algorithm`, `hash`, `ok` | Checksum result |
| `saved` | `path`, `bytes`, `kept_existing` | File in its final location. Usually followed by `completed`; a live stream that is paused or cancelled closes its recording and sends `saved` in a run that then ends as cancelled (an `error` with code `cancelled` in `--jsonl`), without `kept_existing` |
| `completed` | — | Job succeeded |
| `error` | `code`, `message`, `retryable` | Job failed |

The `code` of `error` comes from `KgetError::code`: `network`, `io`,
`checksum_mismatch`, `protocol`, `cancelled`, `http_<status>` (`http_404`,
`http_401`…), `sidecar`, `auth_failed` (the FTP or SFTP server refused the
login; HTTP and WebDAV use `http_401`), `link_secret_removed` (the link was
saved without its secret, `?token=***`; see below) or `error`. Three codes are not of a
`KgetError`: `torrent_stalled` (no data from any peer for the time the torrent waits),
`end_not_confirmed` (a server that names no size answered the request after the last
bytes with an error; the partial download is kept) and `destination_in_use` (another
KGet, or another download of the same one, is writing to that file, or downloading
that video to that folder; nothing was changed). New codes may be added, so
treat an unknown one like `error`.

`kget --via-daemon --jsonl` relays the daemon job's download events in the
same shape (each daemon `download` event goes through `JsonEvent::to_line`),
and adds two `DaemonJobEvent`s about the job itself:

| Event | Fields | Meaning |
|-------|--------|---------|
| `queued` | `job_id`, `scheduled_at` (Unix seconds or `null`) | First line: the daemon accepted the job |
| `detached` | `job_id`, `state`, `scheduled_at` (while still waiting) | Last line on Ctrl+C (exit 130); the job stays in the daemon |

With `--glob`, there is one job per URL: every line, these two included, also
has the `url` and `job_id` it belongs to, and each job has its own last line.

Without a detach, the stream always ends with `completed` or `error`. A job
that ends without a download event of its own (cancelled or paused before it
started, removed from the queue) gets a final `error`: a cancel has code
`cancelled`, as in a local download; a pause has `paused`, a removal `removed`.

`kget config set <key> <value> --json` prints one line:

| Event | Fields | Meaning |
|-------|--------|---------|
| `config` | `key`, `value` (`null` = the default; always `true` or `false` for `optimization.auto_referer` and `privacy.hide_link_secrets`), `daemon`, `daemon_message` (only with `failed`) | The setting was saved (exit 0) |

`daemon` is `reloaded` (it uses the setting now), `not_running`,
`restart_required` (saved, used after a restart: always so for a new
`daemon.download_dir`) or `failed` (saved, but the daemon does not use it:
it did not answer, or it was started with `KGET_YTDLP_PATH`, which wins). When nothing was saved, the line is an `error` (exit 1) with the code
`config_unreadable`, `config_unknown_key`, `config_invalid_value` or
`config_write_failed`.

`kget config privacy --json` prints one line, for the notice an app shows once
after old links were cleaned:

| Event | Fields | Meaning |
|-------|--------|---------|
| `privacy` | `hide_link_secrets`, `link_secrets_cleaned`, `setting_sure` | The setting, and how many saved links lost their secret and the user was not told about (0 = nothing to say). After telling, run `kget config privacy --seen <that number>`. `setting_sure` is false when `config.json` could not be read, or has a name that looks like the setting written wrong: the setting shown may not be what the user wants, and no saved link is cleaned until the file is corrected. `hide_link_secrets` is always the value KGet uses now: when the file could not be read that is the default, `true`, so new links are saved without their secrets. With it false the command still answers (exit 0) |

### Secrets in links

`src/privacy.rs` hides the values of parameters such as `token`, `key` or
`X-Amz-Signature` (`redact_url` and `redact_urls_in_text` in `src/queue.rs` use
it) while `privacy.hide_link_secrets` is on. The whole link stays only where a
download needs it: in memory, and in `jobs.db` and `gui-downloads.json` until
the download completes. `link_secret_removed` in a history entry or a job means
that **the saved link** lost its secret; a job the daemon still has whole says
`false` and can be repeated, although its `url` is shown with `***`. For a lost
link, `submit` and `repeat` answer with the RPC error -32009 and
`data.code = "link_secret_removed"`.

The cleaning of links saved whole has no way back, so `history.db` and `jobs.db`
read `config.json` again right before it and leave everything as it is when the
file cannot be read. Any process that opens the history does it: the app, the
CLI or the daemon. The `notes` table of `history.db` keeps the count, the last
row that was looked at and the version of the rules (`RULES_VERSION`: raise it
with every new name, and all rows are cleaned again). Triggers lower that row
when a process, even an older KGet, writes at or below it. A `.kget` file next
to a partial download has the link with `***` and an HMAC of the whole one, with
a key of this computer (`link-marks.key` in the config directory), so two links
that look the same do not continue each other's data.

Versioning: new event types and new fields are additive and keep `"v": 1`;
consumers must ignore events and fields they do not know. `"v"` is bumped only
for breaking changes (an event or field removed, renamed, or given a different
meaning). When a frontend needs information that is only in a `status`
message, add a structured event or field instead of parsing the text — the
`phase` event replaced the macOS app's `"SHA256"`/`"Calculating"` string match
this way (the app keeps that match only as a fallback for older binaries).

`tests/contract/` lists the events, daemon methods and fields that frontends rely on,
and `tests/contract_tests.rs` fails when one is removed, renamed or changes type.

## Feature Flags

| Flag | Adds |
|------|------|
| `keychain` (default) | Saved passwords in the OS credential store |
| `tui` (default) | `kget tui` terminal UI (ratatui) |
| `gui` | egui desktop UI, `torrent-native`, desktop notifications |
| `torrent-native` | librqbit BitTorrent client |
| `torrent-transmission` | Transmission RPC client |
| `async` | `download_async()` / `download_all_async()` via tokio spawn_blocking |
| `http3` | Experimental HTTP/3 for the turbo engine; needs `RUSTFLAGS="--cfg reqwest_unstable"` |

The default build has `keychain` and `tui`. Without a torrent feature, magnet
links open in the system's torrent app.

## Cross-Platform Plan

For iPhone and iPad, prefer a shared SwiftUI app that calls the Rust engine via
the UniFFI bindings in `crates/kget-ffi`. Keep background downloads in mind early: iOS requires
careful use of background sessions, app groups, file providers, and share sheet
handoff.

For Windows and Linux, the desktop app is the egui GUI (`src/gui.rs`), released as
the `kget-gui` executable and, since 1.9, in the Windows `.msi`, the `.deb` and the AppImage
(see [DESKTOP.md](DESKTOP.md#install)).

## Near-Term Refactor Order

1. Keep shrinking `src/main.rs` until it only parses CLI args and launches modes.
2. ~~Move queue state from individual UIs into an app service.~~ Done in 1.8 (`JobManager`); the macOS app uses the daemon's queue since 1.10.
3. ~~Replace ad hoc text parsing between SwiftUI and Rust with JSONL events.~~ Done (1.7.1; verification/extraction `phase` events in 1.8).
4. Split protocol traits from concrete implementations.
5. ~~Store queue/history in SQLite with schema migrations.~~ Done in 1.8 (`history.db`, `jobs.db`).
6. ~~Introduce FFI only after the app command/event API is stable.~~ Done in 1.8 (`crates/kget-ffi`, over `JobManager`).
