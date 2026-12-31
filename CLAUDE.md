# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## What This Project Is

KGet is a Rust download manager published both as a CLI binary and a reusable library (`crate name: Kget`). It supports HTTP/HTTPS, FTP, SFTP, WebDAV, Metalink, magnet/torrent links, video sites (through yt-dlp) and AI models (`hf://`, `ollama://`). It also has a background daemon, an MCP server, a terminal UI and a browser extension (`browser-extension/`). There is also a native macOS SwiftUI shell in `macos-app/` that wraps the Rust binary.

## Build Commands

```bash
# CLI only (no GUI)
cargo build --release

# With egui desktop GUI
cargo build --release --features gui

# With native torrent client only
cargo build --release --features torrent-native

# Native macOS app + DMG (requires Xcode/swift)
./build-native-macos.sh

# Check that main is ready to release; changes nothing
./release.sh --dry-run

# Rehearse the whole Release workflow on the current (pushed) branch; publishes nothing
./release.sh --rehearse
```

Changelog entries go in `changelog.d/<card>.md` (English, Portuguese and Spanish; format in `changelog.d/README.md`), never directly in the CHANGELOG files; `python3 scripts/changelog.py check` validates them and `assemble X.Y.Z` writes them into the three CHANGELOGs in the version-bump PR.

Releases (including Linux/Windows binaries, the `kget-gui` desktop app for both, the Linux `.deb`/AppImage from `packaging/linux/` via `scripts/build-linux-packages.sh` and the Windows `.msi` from `packaging/windows/kget.wxs` via `scripts/build-windows-installer.ps1`) are built only by GitHub Actions: `./release.sh` validates `main` and starts `release.yml`, which creates the tag. Never push a release tag by hand. `./release.sh --rehearse` runs `release.yml` with `dry_run` on the current pushed branch: every build, package and test job runs with the Cargo.toml version, and the `rehearsal-check` job compares the files with `scripts/release-files.sh` (update that list when the release gains or loses a file); no tag, release, crates.io, Homebrew or Scoop push happens, and the files stay as the run's `release-rehearsal` artifact. The Homebrew formula lives only in the `davimf721/homebrew-kget` tap. Manifests for winget, Scoop and the AUR are templates in `packaging/` (see `packaging/README.md`); `release.yml` fills them, attaches them to the release and pushes the Scoop one to the `davimf721/scoop-kget` bucket (secret `SCOOP_BUCKET_TOKEN`); submitting to winget and the AUR is a manual step.

The Rust binary is `target/release/kget`. The macOS `.app` bundle and `.dmg` go to `release/`.

## Running

```bash
./target/release/kget --gui                    # egui GUI (requires --features gui)
./target/release/kget-gui                      # same GUI as its own executable (requires --features gui)
./target/release/kget <url>                    # basic HTTP download
./target/release/kget -a <url>                 # turbo mode (parallel, resumable)
./target/release/kget --ftp ftp://...          # FTP
./target/release/kget --sftp sftp://...        # SFTP
./target/release/kget "magnet:?xt=urn:btih:…" # torrent
./target/release/kget --interactive            # REPL mode
./target/release/kget --jsonl <url>            # machine-readable JSONL events
./target/release/kget tui                      # terminal UI
./target/release/kget daemon                   # background daemon (manage with `kget queue ...`)
./target/release/kget mcp                      # MCP server on stdio
```

## Testing

Set `KGET_CONFIG_DIR` to a scratch directory before any `cargo test` or `cargo run`: without it, `config_dir()` panics under `KGET_TEST` instead of opening the real configuration and history. Tests start `kget` only through `common::command()`/`common::isolated()`, and call `common::isolate()` before using the library's configuration or history (`tests/isolation_tests.rs` checks it).

```bash
export KGET_CONFIG_DIR="$(mktemp -d)"
cargo test                                      # all tests
cargo test --lib --test unit_tests             # unit tests only
cargo test --test cli_tests                    # CLI integration tests
cargo test --test mock_server_tests            # wiremock HTTP tests
cargo test --test resume_tests                 # .part/.kget resume, truncation, retry, proxy regressions
cargo test --test contract_tests               # --jsonl and daemon contract (tests/contract/)
cargo test --test torrent_tests                # torrent tests
cargo test --test torrent_tests --features torrent-native
cargo check --features gui                     # verify GUI compiles
cargo clippy --all-targets -- -D warnings      # lint
cargo fmt -- --check                           # format check
./run-tests.sh                                 # full automated suite (all of the above)
```

Tests never open anything with the system. Every `open`/`xdg-open`/`explorer`/`cmd /C start` call goes through `system_open::allow` (`src/system_open.rs`; a unit test fails if a new one does not). `.cargo/config.toml` sets `KGET_TEST=1` for everything cargo runs, and then kget refuses the system opener unless `KGET_OPEN_COMMAND` is `none`, `record:<file>` (write what would be opened, for assertions) or `system` (use that under `cargo run` to try the real opener). Without the guard, a magnet test opened KGet.app, the Mac's magnet handler, on every run.

## Architecture

The root package is the published `Kget` crate, with both a `lib` and a `bin` target. The workspace also has `crates/kget-ffi` (UniFFI bindings for Swift and Kotlin); plain `cargo build`/`test` skip it, so use `-p kget-ffi`. `fuzz/` is outside the workspace.

**Core library** (`src/lib.rs` re-exports everything):
- `src/download.rs` — single-stream HTTP/HTTPS download with retry and optional SHA256 verification; bodies are saved byte-for-byte (no transparent decompression)
- `src/advanced_download.rs` — resumable multi-connection HTTP downloader (`AdvancedDownloader`); splits the file into byte ranges and downloads them as tokio tasks with async reqwest (idle connections split the slowest range)
- `src/runner.rs` — `run_job`, the dispatcher every frontend uses (protocol, resume, checksum, rules, history, extraction); also runs `--batch` on a rayon pool
- `src/jobs.rs` — `JobManager`, the download queue with bounded concurrency behind the GUI worker, daemon, MCP server and TUI
- `src/source.rs` — `JobSource`: one API over the daemon's queue (`DaemonSource`) or an in-process `JobManager` (`LocalSource`); the TUI and the egui GUI worker use it, and so should new frontends
- `src/builder.rs` — fluent API (`kget::builder()`, `kget::batch()`); `BatchBuilder::download_all` uses a rayon pool. This and `runner.rs` are the only direct uses of rayon
- `src/ftp/` and `src/sftp/` — protocol adapters for FTP (suppaftp) and SFTP (ssh2)
- `src/torrent/` — torrent support: `native.rs` (librqbit, behind `torrent-native` feature), `transmission.rs` (Transmission RPC, behind `torrent-transmission` feature), `external.rs`, and `mod.rs` which dispatches
- `src/daemon/`, `src/mcp/`, `src/native_host/` — background daemon (JSON-RPC over a local socket), MCP server and the browser extension's native-messaging host
- `src/hf/`, `src/ollama/`, `src/fetch.rs` — AI model downloads and the multi-file transfer they share
- `src/queue.rs` — download history in SQLite (`history.db`)
- `src/rules/`, `src/organize.rs`, `src/dedupe.rs` — smart rules, tags and duplicate detection
- `src/credentials.rs` — passwords in the OS keychain
- `src/config.rs` — JSON config persisted to the OS config dir; owns proxy, optimization, torrent, FTP/SFTP, rules and daemon settings
- `src/optimization.rs` — `Optimizer` holds the speed limit and the connection count from the config
- `src/events.rs` — `DownloadEvent` (builder channel) and `JsonEvent`, the versioned `--jsonl` protocol (`"v":1`; additive changes keep the version)
- `src/http.rs` — shared reqwest client (proxy, timeouts, user agent) for every HTTP path
- `src/progress.rs` — indicatif progress bar factory
- `src/utils.rs` — filename extraction, output path resolution, print helpers
- `src/app.rs` — `DownloadCommand`/`WorkerToGuiMessage` channel contract + `spawn_download_worker`, a thin adapter over a `JobSource` (the daemon when one runs) used by the egui GUI

**Binary** (`src/main.rs`):
- Parses CLI args with clap
- Routes to: interactive REPL (`src/interactive.rs`), egui GUI (feature-gated, `src/gui.rs`), terminal UI (`src/tui/`, feature-gated), the `daemon`/`queue`/`mcp`/`native-host` subcommands, or CLI mode
- JSONL event emission for machine-readable output (`--jsonl` flag)

**Desktop app binary** (`src/bin/kget-gui.rs`, `required-features = ["gui"]`):
- Opens the same egui window as `kget --gui` through `gui::run`; on Windows it uses the GUI subsystem, so no console opens
- Shipped in Linux and Windows releases so the `kget` CLI does not carry the GUI. New GUI work goes in `src/gui.rs`

**macOS native app** (`macos-app/`):
- SwiftUI shell that spawns `kget-bin` (the Rust binary renamed)
- Runs `kget-bin <url> --jsonl` and consumes the JSONL protocol (`started`, `progress`, `phase`, `verified`, `saved`, `completed`, `error`, …); never parses human text — add a structured event/field to `src/events.rs` instead
- `DaemonQueue.swift` shows and controls the daemon's queue: JSON-RPC over the local socket, no text parsing. Its tests need `KGET_TEST_BIN=<kget binary>` (skipped without it)
- `QueueDownloads.swift` sends new downloads to the daemon; `DownloadManager` runs `kget-bin` itself only when the daemon cannot take one
- `DownloadManager.swift` drives the Rust process; `ContentView.swift` is the main UI; `MenuBarView.swift` is the menu bar extra

## Feature Flags

| Flag | Adds |
|------|------|
| `keychain` (default) | Saved passwords in the OS credential store |
| `tui` (default) | `kget tui` terminal UI (ratatui) |
| `gui` | egui desktop UI, `torrent-native`, desktop notifications |
| `torrent-native` | librqbit BitTorrent client |
| `torrent-transmission` | Transmission RPC client |
| `async` | `download_async()` / `download_all_async()` builder helpers |
| `http3` | Experimental HTTP/3; needs `RUSTFLAGS="--cfg reqwest_unstable"` |

The default build has `keychain` and `tui`. Without a torrent feature, magnet links open in the system's torrent app.

## Architecture Direction

Per `docs/ARCHITECTURE.md`: the goal is a thin `main.rs` that only parses args and launches modes, with all download logic in the library. Frontends should run downloads through `JobManager` or `run_job` (the egui GUI does it through `DownloadCommand`/`WorkerToGuiMessage` in `src/app.rs`), not by parsing text output. CLI output for machine consumers should be JSONL (`--jsonl`), not localized text. Core download code must not import GUI crates.

## Config File Location

- macOS: `~/Library/Application Support/kget/config.json`
- Linux: `~/.config/kget/config.json`
- Windows: `%APPDATA%\kget\config.json`

## Crate Name vs Package Name

The crate name (used in `use` statements) is `kget` (lowercase). The package name on crates.io is `Kget` (capital K). The binary is also `kget`.
