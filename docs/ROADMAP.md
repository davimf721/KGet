# KGet Roadmap

What comes next and what already shipped. Plans can change and have no dates;
the [CHANGELOG](../CHANGELOG.md) has the full list of changes per version.

## Next

### v2.0: later
Candidates, not commitments:
- Browser extension in the browser stores (today it is loaded from `browser-extension/`).
- Packages for winget (in review) and Flathub.

## Ideas

Not planned for a version yet:

- File priorities for torrents.
- Safari version of the browser extension.
- A protocol trait shared by the HTTP, FTP, SFTP, WebDAV and torrent adapters.
- iPhone and iPad app: shared SwiftUI code on top of the UniFFI bindings, share sheet, Files integration.

## Shipped

### v1.11.0
- `kget --remux <format> <file>` copies a media file into another container without re-encoding.
- A torrent that gets no data ends with an error that can be tried again, after a time you choose.
- Each recording of a live stream that was paused and resumed keeps a file of its own, which the apps can open.
- A resumed download is checked against the server, and no longer ends as complete with part of the file missing.
- On Windows, KGet installed with the `.msi` does not update while another KGet is open, and lists what to close.

### v1.10.0
- The macOS app and the desktop app for Windows and Linux update themselves from their own window.
- The macOS app puts its downloads in the daemon's queue: they go on with the window closed, and the menu bar panel
  pauses, resumes and cancels them.
- Links with a pattern (`f[01-10].zip`, `{us,eu}`) in the queue, the terminal UI and both apps.
- See what is inside a ZIP before downloading it, in both apps, the terminal UI and the MCP server.
- A speed limit for the whole queue, and `kget config set`.
- Secrets in links (`?token=...`) are hidden on screen, in logs and in the history.
- Torrents: several at the same time, magnet links that no longer stay at 0%, and the reason when one stands still.

### v1.9.1 to v1.9.3
- `kget update` updates KGet the way it was installed.
- Scoop bucket for Windows, updated by every release.
- URL patterns (`--glob`), ZIP preview (`--preview-zip`) and an automatic `Referer` in the command line.

### v1.9.0
- Desktop app (`kget-gui`) for Linux and Windows, with a tray icon, notifications, history, settings, rules and tags.
- Installers in every release: `.msi` for Windows, AppImage and `.deb` for Linux. The release workflow can sign
  and notarize the macOS DMG once the Apple signing secrets are set.
- macOS app: Share > KGet works from Safari, and links reuse the open window.
- Scheduled downloads, bandwidth profiles by time of day, a metered mode and an action when the queue finishes,
  in the daemon, the CLI, the TUI, MCP and the desktop app.
- Smart rules can run a command after a download; FTP and SFTP check `--sha256`; update notice;
  `kget --doctor --jsonl`.
- Ready-to-submit manifests for winget, Scoop and the AUR attached to every release.

### v1.8.1
- Release binaries, the crates.io package and the Homebrew formula built and published only by GitHub Actions.
- Dependency updates for published security advisories.
- Smaller development builds and tools to free build disk space.
- Documentation brought up to date with 1.8.

### v1.8.0
- Persistent daemon and local MCP server for agents, plus a browser native-messaging extension.
- `hf://` / `ollama://` model sources, async turbo downloads with HTTP/2 and experimental HTTP/3,
  parallel Metalink mirrors, and a ratatui terminal UI.
- SQLite history with search filters, smart organization rules, tags, duplicate handling, OS keychain credentials
  and UniFFI bindings.
- Torrent file selection, seeding limits and swarm stats.
- Hardened archive extraction, FTP input validation, fuzz targets and panic containment in the library.

### v1.7.1
- **Safe resume** — `.part` + `.kget` state for turbo mode, validated chunks, retry from exact offset, Ctrl+C keeps progress.
- **CLI flags no longer persisted** — `--save-config`, never stores proxy passwords; `KGET_CONFIG_DIR`.
- **Unified HTTP client** — HTTP/HTTPS/SOCKS5 proxies for all targets, no transparent decompression.
- **yt-dlp** — found outside `PATH` (Homebrew/MacPorts/pipx), `KGET_YTDLP_PATH`, real progress and output path.
- **New flags** — `-c`, `--no-clobber`, `--retries`, `--timeout`, `-j`, `--checksum`, `--checksum-url`, `--doctor`.
- **Versioned JSONL protocol** — used by the macOS app (pause/resume, real file names).
- **`.torrent` files**, Metalink v3, FTP/SFTP resume and timeouts, atomic multi-process history.
- **CI + automated releases** — GitHub Actions for Linux/macOS/Windows, crates.io and Homebrew.

### v1.7.0
- **Batch download (`--batch urls.txt`)** — parallel, one URL per line, `#` = comment.
- **Download scheduling (`--at "HH:MM"`)** — sleep until local wall-clock time.
- **Custom HTTP headers (`-H "Name: Value"`)** — injected into all download modes.
- **Auto-extract archives (`--extract`)** — unzip/tar/7z after download.
- **yt-dlp integration (`--ytdlp`, auto-detected)** — YouTube, Vimeo, Twitch, TikTok…, `--quality` preset.
- **WebDAV support (`webdav://`, `webdavs://`)** — RFC 4918; Basic auth from URL.
- **Share Extension** — macOS Share sheet → KGet, `kget://download?url=` scheme.
- **Public library API overhaul** — `kget::builder()`, `kget::batch()`, `KgetError`, `DownloadEvent` channel, typed checksums, `RetryConfig`, async API.
- **macOS app — complete redesign** — `NavigationSplitView`, sidebar filter nav, shimmer progress bar, drag-and-drop, clipboard monitor, speed sparkline, history tab.
- **egui GUI — complete redesign** — Apple-inspired colors, sidebar, shimmer bar, system-adaptive dark/light.
- **Security/bug fixes** — `AdvancedDownloader::new()` → `Result`; global `TokenBucket` throttle; `ResumePolicy`; correct ISO MIME; `validate_filename` security hardening; 4xx no retry; SFTP host-key hard-error.

### v1.6.3
- **Persistent download history** — `history.json`; `--history` / `--history-clear`. _(v1.6.3)_
- **Metalink / mirror fallback** — `.meta4` / `.metalink`, priority-ordered mirrors, SHA-256 verification. _(v1.6.3)_
- **SFTP SSH host-key verification** — checks `~/.ssh/known_hosts`. _(v1.6.3)_
- **JSONL events** — `--jsonl` for scripts and agents. _(v1.6.3)_
- **Content-Disposition filename** — uses server-suggested names. _(v1.6.3)_
- **Speed throttling** — token-bucket rate limiter for HTTP downloads. _(v1.6.3)_
