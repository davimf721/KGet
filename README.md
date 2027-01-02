<img width="1000" height="500" alt="KGet Banner" src="https://github.com/user-attachments/assets/d0888e3f-90a2-42d6-a9aa-b216dc36f1f4" />

# KGet v1.11.0

**A fast, modern download manager written in Rust.**  
HTTP/HTTPS · FTP/SFTP · WebDAV · BitTorrent · Metalink · yt-dlp · Hugging Face · Ollama · CLI · TUI · GUI · MCP · Library

[English](README.md) | [Português](translations/README.pt-BR.md) | [Español](translations/README.es.md)

[![CI](https://github.com/davimf721/KGet/actions/workflows/ci.yml/badge.svg)](https://github.com/davimf721/KGet/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/Kget.svg)](https://crates.io/crates/Kget)
[![docs.rs](https://docs.rs/Kget/badge.svg)](https://docs.rs/Kget)

> **1.11** makes resuming safer: a resumed download no longer ends as complete with part of the file missing, and each
> recording of a live stream keeps a file of its own. A torrent that gets no data ends with an error instead of waiting
> forever, and `kget --remux` copies a media file into another container without re-encoding.
> **Windows, installed with the `.msi`:** close every KGet before you update from 1.10.0.
> **Updating from 1.9:** secrets such as `?token=...` are removed from the links already in the history, and this cannot
> be undone. To keep them, [turn this off before updating](#secrets-in-links). See the [CHANGELOG](CHANGELOG.md).

---

## Download KGet

| System | Download | How to install |
|--------|----------|----------------|
| macOS 13+ (Apple Silicon) | [KGet for macOS (.dmg)](https://github.com/davimf721/KGet/releases/latest/download/KGet-macOS.dmg) | Open it and drag KGet to Applications |
| Windows 10 / 11 (x64) | [KGet installer (.msi)](https://github.com/davimf721/KGet/releases/latest/download/KGet-windows-x64.msi) | Run it; it adds KGet to the Start menu. It is not signed, so SmartScreen may ask: **More info**, **Run anyway** |
| Windows, with Scoop | `scoop bucket add kget https://github.com/davimf721/scoop-kget`, then `scoop install kget` | Installs the `kget` command and the app (Start menu, under Scoop Apps), no admin rights needed. It does not register `kget://` links |
| Windows, with winget | `winget install davimf721.KGet` | **In review, not available yet:** [winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773). It installs the `.msi` above, with `kget://` links |
| Linux x86_64, any distro | [KGet AppImage](https://github.com/davimf721/KGet/releases/latest/download/KGet-x86_64.AppImage) | `chmod +x KGet-x86_64.AppImage`, then run it |
| Debian, Ubuntu (x86_64) | [KGet package (.deb)](https://github.com/davimf721/KGet/releases/latest/download/kget_amd64.deb) | `sudo apt install ./kget_amd64.deb` |
| Command line only | `brew install davimf721/kget/kget` or `cargo install Kget` | Or a single binary for your system from the [latest release](https://github.com/davimf721/KGet/releases/latest) |

The links always point to the latest release. The Linux packages need glibc 2.35 or newer (Ubuntu 22.04, Debian 12).
Intel Macs: use the command line (Homebrew). Checksums: `SHA256SUMS-<version>.txt` in the [release](https://github.com/davimf721/KGet/releases/latest).
To run the desktop app without installing it, or for a single command-line binary, see [Pre-built binaries](#pre-built-binaries).

---

## Why KGet?

Most download tools are either too simple (single-connection wget-clones) or too bloated (full Electron apps). KGet is a **Rust-native download engine** that gives you:

- **Turbo multi-connection downloads** — splits files into parallel byte ranges (up to 32× speed on fast connections)
- **Full protocol coverage** — HTTP/HTTPS (HTTP/2), FTP/SFTP, WebDAV, magnet links, yt-dlp, and AI models from Hugging Face and Ollama in one binary
- **Many frontends, one engine** — native macOS SwiftUI app, cross-platform egui GUI, terminal UI, a polished CLI, a browser extension and an MCP server for AI agents, all sharing one job queue (optionally a background daemon)
- **A reusable Rust library** — embed the download engine in your own app with a fluent builder API, typed errors, and event channels

---

## Download history

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/downloads/history-dark.svg">
  <img src="docs/downloads/history-light.svg" width="100%" alt="Downloads of KGet since March 2025: running total on crates.io for KGet and for KelpsGet, its former name, and downloads of each GitHub release">
</picture>

Now on crates.io: [![KGet downloads on crates.io](https://img.shields.io/crates/d/Kget?label=KGet&color=257de0)](https://crates.io/crates/Kget)
[![KelpsGet downloads on crates.io](https://img.shields.io/crates/d/kelpsget?label=KelpsGet&color=f47230)](https://crates.io/crates/kelpsget)

<details>
<summary>What is counted</summary>

- **Downloads, not people:** one person can download many times, and mirrors and bots count too.
- **crates.io:** KGet was called KelpsGet until May 2025, and each name has its own count there.
  [Month by month](docs/downloads/crates-io.csv).
- **GitHub:** programs downloaded from the [releases](https://github.com/davimf721/KGet/releases). GitHub keeps only a
  total for each file, so there is no history by date. Checksums and package manifests are left out, and so are, from
  1.9.1 on, the files that this project's own tests download (most of the Windows and Linux programs): GitHub counts
  the tests and the people together. [Each release, with GitHub's full count](docs/downloads/github-releases.csv).
- **Not included:** Homebrew builds KGet from the source code, which GitHub does not count. Scoop downloads the
  Windows programs above.

The picture is updated every week.

</details>

---

## Features

### Download Protocols
| Protocol | Flag | Notes |
|----------|------|-------|
| HTTP / HTTPS | *(auto)* | Multi-connection, resume, HTTP/HTTPS/SOCKS5 proxy, byte-exact files |
| FTP | `ftp://` *(auto)* or `--ftp` | Authenticated or anonymous, resume (`REST`) |
| SFTP | `sftp://` *(auto)* or `--sftp` | Password or key-based; host-key verification; resume |
| WebDAV | `webdav://` *(auto)* or `--webdav` | HTTP Basic auth embedded in URL |
| Magnet / BitTorrent | *(auto-detected)* | Magnet links and `.torrent` files/URLs (`torrent-native` feature) |
| Metalink `.meta4` / `.metalink` | *(auto)* or `--metalink` | v3 + v4 (RFC 5854), multi-mirror, SHA-256/512/MD5 verified |
| Video sites | `--ytdlp` or *(auto-detected)* | YouTube, Vimeo, Twitch, TikTok, Instagram… via yt-dlp |
| HLS streams | *(auto-detected)* | `.m3u8` playlists via yt-dlp; `--http` saves the link itself |
| Hugging Face | `hf://` or `huggingface.co/…` *(auto)* | Models, datasets, spaces; `--include`/`--exclude`, `--revision`, `--hf-cache`; LFS SHA-256 verified |
| Ollama | `ollama://` *(auto)* | Pulls into the Ollama models directory (or plain files with `-O`); digests verified |

### Download Engine
- **Turbo mode** (`-a`) — parallel byte-range connections on an async engine with work stealing; every chunk is validated and retried from its exact offset
- **HTTP/2 and HTTP/3** (`--http-version`) — HTTP/2 negotiated automatically; experimental HTTP/3 behind a build flag
- **Safe resume** — data goes to `<file>.part` (plus a `<file>.kget` state for turbo mode); press Ctrl+C at any time and run the same command again (`-c` for simple downloads)
- **Overwrite control** — `--no-clobber` skips existing files; `--retries N` and `--timeout SECS` tune the network behaviour
- **Batch download** (`--batch urls.txt`, or `--batch -` for stdin) — `-j/--jobs N` parallel downloads, unique file names
- **Download scheduling** (`--at "HH:MM"`) — sleep until a specific local wall-clock time
- **Speed limiting** (`-l <bytes/s>`) — global token-bucket throttle across all parallel threads
- **Custom HTTP headers** (`-H "Name: Value"`) — inject arbitrary headers into any request
- **Auto-extract archives** (`--extract`) — unzip/tar/7z after download (`.zip`, `.tar.gz`, `.7z`, …)
- **SHA-256 verification** (`--sha256 <hash>`) — hard-error on mismatch; never silently accepts corrupt files
- **Any checksum** (`--checksum sha512:<hex>`) and **sidecar files** (`--checksum-url …/SHA256SUMS`) — GNU, BSD and hash-only formats
- **Content-Disposition** — uses server-suggested filenames automatically
- **Filename safety** — server-provided names are sanitized (no traversal, control or reserved characters); `%20` is decoded

### Integrity & Security
- **Multi-algorithm checksums** — SHA-256, SHA-512, SHA-1, MD5, BLAKE3
- **SFTP host-key verification** — checks `~/.ssh/known_hosts`; hard-errors on mismatch
- **Retry policy** — retries 408/429/5xx and network errors with backoff (honours `Retry-After`); fails immediately on other 4xx
- **Saved passwords** — FTP/SFTP/WebDAV/proxy passwords and HF tokens in the OS keychain (`--save-credentials`, `--credentials`); never in `config.json`
- **JSONL events** (`--jsonl`) — versioned (`"v":1`) machine-readable events for every protocol
- **Diagnostics** (`--doctor`) — config path, yt-dlp location, extract tools, compiled features

### History & Persistence
- **Download history** — every download recorded in a SQLite `history.db` (multi-process safe; credentials and
  [secrets in links](#secrets-in-links) left out; `history.json` is migrated); searchable with filters, tags and
  `--json`
- **Smart rules** — auto-organize into folders, tag downloads, skip or hard-link duplicates
- **Background daemon** — `kget daemon` + `kget queue …`: a persistent queue that survives restarts
- **Configuration** — flags apply only to the current run; `--save-config` persists them (proxy passwords are never written). `KGET_CONFIG_DIR` overrides the config directory
- **Interactive REPL** (`--interactive`) — every CLI download option, batch, retry, checksums, Tab completion, persistent history, Ctrl+C to pause

### GUIs
- **Native macOS app** — SwiftUI, `NavigationSplitView` sidebar, clipboard monitor, drag-and-drop URLs, speed sparkline, history tab, ZIP contents before downloading, Share Extension, menu bar
- **Cross-platform egui GUI** (`kget-gui`, or `kget --gui`) — Apple-inspired design, system-adaptive dark/light, sidebar navigation, shimmer progress bar
- **Terminal UI** (`kget tui`) — full-screen queue, details and history in any terminal
- **Browser extension** — Chrome, Edge, Brave, Firefox: send links (or every download) to KGet

### Library
- **Fluent builder API** — `kget::builder(url).connections(8).sha256("…").download()?`
- **Typed errors** — `KgetError` enum with `From` impls for `reqwest::Error`, `io::Error`
- **Event channel** — `.spawn()` returns `(JoinHandle, Receiver<DownloadEvent>)`
- **Async API** — `.download_async()` / `.download_all_async()` behind `--features async`
- **In-memory download** — `.download_to_bytes()` and `.download_to_reader()`
- **Batch builder** — `kget::batch([…]).concurrency(4).download_all()`

---

## Screenshots

| macOS App | CLI | Interactive |
|-----------|-----|-------------|
| <img src="https://github.com/user-attachments/assets/d5603a9c-f1f7-46b9-bdc5-0072d21f96cb" width="400"/> | <img src="docs/images/cli.png" alt="The start of kget --help: commands and options" width="400"/> | <img src="docs/images/interactive.png" alt="The interactive mode with its list of commands" width="400"/> |

Desktop app for Windows and Linux, dark and light:

| Dark | Light |
|------|-------|
| ![The desktop app with downloads in progress, dark theme](docs/images/desktop-main-dark.png) | ![The same window in the light theme](docs/images/desktop-main-light.png) |

---

## Installation

### Homebrew (macOS / Linux)

```bash
brew install davimf721/kget/kget                           # CLI only
brew install davimf721/kget/kget --with-gui                # with egui graphical interface
brew install davimf721/kget/kget --with-torrent            # with native BitTorrent client
brew install davimf721/kget/kget --with-gui --with-torrent # all optional features
```

### Trust the formula or tap

Installing with the full name above already makes Homebrew trust this formula, and
only this formula. To set the trust yourself, choose one of the two options below:

* **Option A (Recommended):** Trust only this specific formula for better security:
```bash
brew trust --formula davimf721/kget/kget

```
* **Option B:** Trust the entire tap (allows all present and future packages from this tap):
```bash
brew trust davimf721/kget

```
**Verification:** Homebrew will successfully record the trust entry without throwing an error message.


### Pre-built binaries

Download the latest release from [Releases](https://github.com/davimf721/KGet/releases):
- **macOS app** — `KGet-1.11.0-macOS-Native.dmg` (native SwiftUI app for Apple Silicon, no Rust needed)
- **Windows installer** — `KGet-1.11.0-windows-x64.msi` (desktop app, Start menu shortcut, optional `kget` in PATH)
- **Linux packages** — `KGet-1.11.0-x86_64.AppImage` (any distro) and `kget_1.11.0_amd64.deb` (Debian, Ubuntu); both need glibc 2.35 or newer
- **Desktop app without installing** — `kget-1.11.0-linux-x64-gui` / `.tar.gz` (Linux x86_64), `kget-1.11.0-windows-x64-gui.exe` / `.zip` (Windows x64)
- **macOS CLI** — `kget-1.11.0-macos-arm64` (Apple Silicon) / `kget-1.11.0-macos-x64` (Intel)
- **Linux CLI** — `kget-1.11.0-linux-x64`, `kget-1.11.0-linux-x64-static` (musl), `kget-1.11.0-linux-arm64`
- **Windows CLI** — `kget-1.11.0-windows-x64.exe` / `.zip`
- Verify with `SHA256SUMS-1.11.0.txt`

### From crates.io

```bash
cargo install Kget --features gui   # with egui GUI
cargo install Kget                  # CLI only
```

### From source

```bash
# Rust toolchain: https://rustup.rs

# Linux dependencies (Debian/Ubuntu)
sudo apt install -y libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
                    libxkbcommon-dev libssl-dev pkg-config

git clone https://github.com/davimf721/KGet.git
cd KGet
cargo build --release --features gui
./target/release/kget-gui        # or ./target/release/kget --gui
```

---

## Usage

### Basic downloads

```bash
# HTTP/HTTPS
kget https://example.com/file.zip

# Save to a specific location
kget -O ~/Downloads/myfile.zip https://example.com/file.zip

# Turbo mode — parallel connections, resumable
kget -a https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso

# Quiet mode
kget -q https://example.com/file.zip

# Interrupted? Run it again — turbo resumes automatically, -c continues a simple download
kget -c https://example.com/big.iso

# Don't overwrite, more retries, shorter timeout
kget --no-clobber --retries 5 --timeout 20 https://example.com/file.zip

# Verify with a checksum file published next to the download
kget --checksum-url https://releases.ubuntu.com/24.04/SHA256SUMS https://releases.ubuntu.com/24.04/ubuntu-24.04-desktop-amd64.iso

# Check your environment (paths, yt-dlp, tools, features)
kget --doctor

# Is there a newer KGet? (the desktop app checks once a day; turn it off with gui.check_updates)
kget --check-update

# Update KGet the way it was installed (--check shows what it would do)
kget update
```

`kget update` finds out how KGet was installed and updates it that way: Homebrew, Scoop and `cargo install`
run their own upgrade; winget is used when it has the package, else the `.msi` is downloaded and started; the
`.deb` is installed with `sudo apt-get`; an AppImage, the macOS app (Apple Silicon DMG) and a binary copied by
hand are replaced in place. For a binary copied by hand, KGet asks first: `--yes` skips the question, and is
needed without a terminal or with `--jsonl`. Every downloaded file is checked against the release's `SHA256SUMS` first. An AUR
install is left to your AUR helper, and so is anything `kget update` did not install (a build in `target/`, Nix, an
rpm package, a global Scoop install, a `kget` inside another program's AppImage or app): it says what to run
instead. On Windows, the installer or package manager opens in its own window and
`kget` exits so it can be replaced. The macOS app also updates itself: it looks for a new version once a day (Settings >
General turns that off) or with KGet > Check for Updates..., and downloads it only after you click Update. The
[desktop app for Windows and Linux](docs/DESKTOP.md#the-main-window) does the same from its status bar.
`cargo install` keeps the features KGet was installed with.

**Windows, installed with the `.msi` or winget:** KGet does not update while another `kget` or the app of the same
installation is open, because the Windows installer would close it without asking and interrupt the other programs of
its terminal. It lists what to close, with the process IDs, and ends with an error (`update_in_use` with `--jsonl`).
Stop the daemon with `kget daemon stop` (close the browser first if its extension is downloading); the app stops and
starts its daemon by itself. `winget upgrade` and a `.msi` that you open yourself do not go through KGet, so they still
close whatever is open: close KGet first.

### Protocols

```bash
# FTP (anonymous or authenticated) — detected from the scheme
kget ftp://ftp.gnu.org/gnu/emacs/emacs-28.2.tar.gz
kget ftp://user:pass@server/file.zip

# SFTP (password or key-based); /~/ is relative to your home directory
kget sftp://user:pass@server/path/to/file.dat
kget sftp://user@server/~/backups/file.dat

# WebDAV (auto-detected from scheme)
kget webdav://files.myserver.com/share/report.pdf
kget webdavs://user:pass@nas.local/backups/db.tar.gz

# Magnet link or .torrent file/URL (auto-detected)
kget "magnet:?xt=urn:btih:HASH&dn=filename"
kget ~/Downloads/debian.iso.torrent

# Metalink (v3 or v4) — tries mirrors in priority order, verifies size and hash
kget --metalink ubuntu-24.04.meta4
kget https://releases.ubuntu.com/ubuntu.meta4
```

### AI models (Hugging Face, Ollama)

```bash
kget hf://Qwen/Qwen2.5-0.5B-Instruct                          # whole repo into ./Qwen2.5-0.5B-Instruct/
kget hf://TheBloke/Llama-2-7B-GGUF --include "*Q4_K_M.gguf"    # only matching files
kget hf://org/repo --revision v1.0 --exclude "*fp32*" -j 8     # tag/branch/commit, 8 files at a time
kget hf://datasets/org/name/data/train.parquet                 # one file of a dataset
kget hf://org/repo --hf-cache                                  # into ~/.cache/huggingface/hub for transformers
kget ollama://llama3.2:3b                                      # into ~/.ollama/models, ready for `ollama run`
kget ollama://llama3.2 -O ./models/                            # plain files instead
```

Gated or private repos use `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, the `hf auth login` token, or a token saved
with `kget --credentials add hf://token@huggingface.co`. Interrupted model downloads skip completed files on the
next run.

### Torrent file selection and seeding

```bash
kget --list-files "magnet:?xt=urn:btih:HASH"                   # numbered file list, then exit
kget --select 1,3-5 "magnet:?xt=urn:btih:HASH"                 # only these files
kget --select-glob "*.mkv" ~/Downloads/show.torrent            # only matching paths
kget --seed-ratio 1.5 --seed-time 2h "magnet:?xt=urn:btih:HASH"  # keep seeding afterwards
```

Selection, `--list-files` and `--seed-time` need the native client (`--features torrent-native`); the
Transmission backend supports `--select` and `--seed-ratio`. With `--jsonl`, `torrent_stats` events report peers,
seeders, speeds, ratio and trackers.

For a magnet link, KGet asks the peers for the file list up to four times and gives up after 5 minutes without an
answer. It accepts peers on the first free port from 6881 to 6889 (then any free one), so several torrents run at the
same time; a port set in the config is the only one used. Both were contributed by [Zaick99](https://github.com/Zaick99).

If a torrent receives nothing for 15 seconds, KGet says why: no peers found, no peer can be reached, or connected but
waiting for a peer to send. With `--jsonl` the reason is `stall` in `torrent_stats`. A peer that is silent for 1 minute
is dropped and tried again later. When nothing comes from anybody, KGet can also start all connections again, but only
if the peers can be found without the tracker (through the DHT, or from the magnet link), and never for a private
torrent. Most torrents have trackers: they get one restart after 90 seconds of silence, and after it at most one every 30
minutes, because each one also announces to the trackers. Without trackers it comes after 20 seconds if the peers had
been sending, after 1 minute if they never did, and then less and less often. A peer that was only downloading from you
is disconnected too, and has to come back.

Two limits of the built-in client come from its BitTorrent engine (librqbit); both were diagnosed by
[Zaick99](https://github.com/Zaick99). It has no encrypted connections (MSE/PE), so it cannot use peers that accept
only those, and a network that recognizes BitTorrent can block it. And when one peer stops sending while others go on,
the parts asked of that peer can take a while to be asked again, so the download may be slower than in other clients.
Transmission (`KGET_TORRENT_BACKEND=transmission`) has encrypted connections.

With the built-in client, a file you did not select can still appear in the download folder, sometimes with its full
size: a torrent's pieces cross file boundaries, so the piece shared with a selected file is written into its neighbor
too. Only that piece takes disk space on file systems with sparse files (APFS, ext4, Btrfs, NTFS). On exFAT, FAT32
(many USB drives and memory cards) or HFS+ (older Mac external disks) the file takes its full size, so pick a folder
on another file system or make room for it. You can delete the files you did not select once the download and any
seeding are done: that shared piece is needed to seed or check the torrent again.

### Video downloads

```bash
# Auto-detected from URL host
kget https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Explicit flag with quality
kget --ytdlp --quality 1080p https://vimeo.com/123456
kget --ytdlp --quality audio https://www.youtube.com/watch?v=dQw4w9WgXcQ

# Qualities: best, 1080p, 720p, 480p, 360p, audio

# HLS stream (.m3u8); -O is a folder
kget -H "Authorization: Bearer TOKEN" -O videos https://example.com/live/index.m3u8

# Save the .m3u8 itself, such as a list of TV or radio channels
kget --http -O channels.m3u8 https://example.com/channels.m3u8
```

For videos, `-O` is always a folder: `-O video.mp4` creates a folder with that name. The name of an HLS stream ends with
a short code made from its link, because many sites call every playlist `index.m3u8`.

yt-dlp uses the proxy of KGet and the headers given with `-H`. It sends those headers to every host that the video uses,
except `Cookie`. They are not in the command line of yt-dlp, but for a live stream yt-dlp puts them in the one of ffmpeg,
which other programs of the computer can read. Live streams work only without a proxy or with an `http://` one.

yt-dlp is looked up in `PATH`, then in `/opt/homebrew/bin`, `/usr/local/bin`,
`/opt/local/bin` and `~/.local/bin` (so the macOS app finds Homebrew installs
when opened from the Dock). On Windows, the folders of winget, Scoop,
Chocolatey, pipx and `pip --user` are searched after `PATH` instead. Set
`KGET_YTDLP_PATH=/path/to/yt-dlp` to use a specific binary. ffmpeg, which
yt-dlp needs to join the video and audio of the best formats, is looked up in `KGET_FFMPEG_PATH`, then in the folder of that
yt-dlp, then in the same places. Without it, KGet downloads a format that comes
as one file, which may be lower quality. The daemon and the apps look for
ffmpeg once, so restart them after installing it.

### Batch & scheduling

```bash
# Batch — one URL per line, # = comment; 8 at a time
kget --batch urls.txt -O ~/Downloads/ -j 8
cat urls.txt | kget --batch - -O ~/Downloads/

# Patterns, only with --glob: [01-10], [a-z], [1-9:2], {us,eu}; -O is a directory
kget --glob "https://example.com/{us,eu}/part[01-20].zip" -O parts/

# Schedule for tonight at 11pm (this terminal waits until then)
kget --at "23:00" -a https://example.com/large-file.iso

# Same, kept by the daemon even if the terminal is closed
kget queue add --at "23:00" -a https://example.com/large-file.iso

# Kept by the daemon, and this terminal follows it (Ctrl+C stops following; the job stays scheduled)
kget --via-daemon --at "23:00" -a https://example.com/large-file.iso
```

### Checksums & verification

```bash
# Verify against expected SHA-256 (or any algorithm)
kget --sha256 abc123def456... https://example.com/file.iso
kget --checksum sha512:9f86d08… https://example.com/file.iso
kget --checksum-url https://example.com/file.iso.sha256 https://example.com/file.iso

# The file is checked as <file>.part and gets its name only if the checksum is right (HTTP, WebDAV, FTP, SFTP)

# Auto-extract after download
kget --extract https://example.com/archive.tar.gz

# Custom headers (useful for authenticated APIs)
kget -H "Authorization: Bearer token123" -H "Accept: application/json" https://api.example.com/export
```

### History search

```bash
kget --history                    # list last 50 downloads
kget --history --status failed --domain example.com --since 7d
kget --history --type video --sort largest --history-limit 10
kget --history --search ubuntu --tag linux --until 2026-10-01
kget --history --json             # JSON array (with --jsonl: one object per line)
kget --history-clear              # remove all entries
kget --history-clear completed    # keep only failures
kget --history-clear failed       # remove only failures
```

Filters: `--status` (completed, failed, cancelled, handed_off), `--domain` (includes subdomains), `--type`
(video, audio, image, archive, document, disk, package, or extensions), `--protocol`, `--since`/`--until`
(`today`, `7d`, `12h`, `YYYY-MM-DD`; UTC), `--search`, `--tag`; `--sort newest|oldest|largest|smallest|name|fastest`,
`--history-limit`, `--history-offset`. The REPL `history` command takes the same filters.

### Smart rules, tags and duplicates

```bash
kget --rules add name=ISOs ext=iso domain=ubuntu.com,debian.org folder="ISOs/{domain}" tags=linux
kget --rules add name=Notify ext=iso 'run=/usr/local/bin/notify --file {path}'   # a command after each download
kget --rules test https://releases.ubuntu.com/24.04/ubuntu.iso   # which rule matches, and where it would go
kget --rules enable                     # organize every download (or --organize for one run)
kget --rules enable builtins            # also use the built-in Videos/Music/Images/… folders
kget --rules list                       # also: remove <name>, disable [name]
kget --rules suggest                    # rules suggested from your history (--ai asks Claude, --apply adds them)
kget --tag work --tag q4 https://example.com/report.pdf
kget --duplicates skip https://example.com/file.zip   # already downloaded? skip | ask | download | link
kget --dedupe https://example.com/copy.iso            # identical content already saved? hard-link it
```

Rules live in `config.json` and are tried in order (first match wins). They match on domain, URL regex/glob,
extension, category, MIME type, size or protocol, and can set a folder (`{category}`, `{domain}`, `{ext}`,
`{protocol}`, `{date:%Y-%m}`), tags, connections, speed limit, extraction or a required checksum. `-O` always wins
over a rule's folder. `--rules suggest --ai` needs `ANTHROPIC_API_KEY` and sends only aggregated counts, after you
confirm. Without `--duplicates`, KGet asks on a terminal and downloads again otherwise.

A rule's `run` action (`"run": ["program", "arg", ...]` in `config.json`) runs a command once the file is in place,
with `{path}`, `{name}`, `{url}` (without the user name and password, and with `***` for [secrets](#secrets-in-links))
and `{size}` replaced in its arguments. It runs with no shell, no stdin and a time limit (`run_timeout`, 600 seconds
by default), for a file the job saved: not for a failed download or a file `--no-clobber` kept. A non-zero exit is a
warning (and a `rule_command` event in `--jsonl`, and a line in the daemon's log); the download still succeeds. Only
`config.json` sets it: jobs sent through the MCP server, the browser extension or the daemon cannot. On Windows a
`.bat` or `.cmd` runs through `cmd.exe`; name an `.exe` to avoid that. The command runs in the file's folder. `{name}`
comes from the server and may start with `-`, which a program can take for an option: prefer `{path}`, which is
absolute.

### Saved passwords (keychain)

```bash
kget --save-credentials sftp://alice@server/backups/db.tar.gz   # prompts once, saves in the keychain
kget sftp://alice@server/backups/db.tar.gz                      # next time: no prompt
kget --credentials add ftp://bob@files.example.com              # save ahead of time
kget --credentials list                                         # targets only, never passwords
kget --credentials delete ftp://bob@files.example.com
kget --credentials status                                       # which keychain is used
```

Passwords go to the macOS Keychain, Windows Credential Manager or Secret Service (Linux/BSD). Targets are
`scheme://user@host[:port]` (sftp, ftp, webdav, webdavs, or a proxy URL), `ssh-key:///path/to/key` for a key
passphrase, or `hf://token@huggingface.co`. `--save-config` also puts the proxy password there. Set
`KGET_KEYCHAIN=off` to disable it.

### Secrets in links

Some links carry a secret after the `?`: `?token=...`, `?key=...`, `?password=...`, `?X-Amz-Signature=...`. Whoever has
such a link can download the file, so KGet shows and records `***` in place of the secret: in messages, `--jsonl`
events, logs, titles, the history, and the commands typed in the interactive mode. The download itself uses the
whole link.

**A link saved without its secret cannot be downloaded again from the history.** KGet says so (error code
`link_secret_removed`) instead of trying a link that does not work: copy the link from the site again. A download that
has not finished, or a job the daemon still has in memory, keeps the whole link and resumes as usual. The daemon's
queue (`jobs.db`) and the desktop app's list of unfinished downloads (`gui-downloads.json`) hold it on disk until the
download completes; only your user can read these files.

**Updating from KGet 1.9 or older cleans the links that are already saved.** The first time KGet 1.10 or newer opens the
history, it removes the secrets from the old links in `history.db`, in what is left of `history.json`
(`history.json.bak`, `history.json.corrupt`), in the daemon's completed downloads and its log, and in the commands
typed in the interactive mode (`repl_history.txt`). **Downloads that failed or were cancelled are cleaned too**, if
they are only in the history: to try one again, copy its link from the site. Only what is still in a queue keeps its
link. **This cannot be undone**, and there is no copy, because the copy would have the secrets. KGet tells you once
how many links it cleaned.

To keep whole links, turn this off **before updating**. KGet 1.9 has no command for it:

1. Quit KGet and stop the daemon (`kget daemon stop`).
2. Open `config.json` (create it if there is none) and put `"privacy": {"hide_link_secrets": false}` in it:
   - macOS: `~/Library/Application Support/kget/config.json`
   - Linux: `~/.config/kget/config.json`
   - Windows: `%APPDATA%\kget\config.json`

   ```json
   {
     "privacy": {"hide_link_secrets": false}
   }
   ```

   If the file already has settings, add only the `"privacy"` line inside the outer braces, with a comma between it
   and the next setting. Copy the names exactly. If KGet finds a similar name, or this one in the wrong place, it
   cleans nothing until you correct it, and `kget config privacy` tells you.
3. Update right away, before using KGet 1.9 again: it does not know this setting, and `--save-config` or `config set` in
   its interactive mode write the file without it.

With KGet 1.10 or newer installed:

```bash
kget config set privacy.hide_link_secrets false   # keep whole links from now on
kget config set privacy.hide_link_secrets true    # hide them again; also cleans the ones saved meanwhile
kget config privacy                               # the setting, and how many old links were cleaned
```

User names and passwords in front of the host (`https://user:password@host/`) are never shown or kept in the history,
with either setting. Secrets are recognized by the name of the parameter, so one in the path of a link or in a
parameter with an unusual name is not hidden. A link inside a parameter is looked into too, but not one without a `/`
or encoded twice. A `key` that is a file name (`key=pub/a.iso`) stays. A damaged history that KGet put aside
(`history.db.corrupt`) is not cleaned.

### HTTP/2 and HTTP/3

```bash
kget -a https://example.com/big.iso                       # auto: HTTP/2 via ALPN when offered, else HTTP/1.1
kget -a --http-version 1.1 https://example.com/big.iso    # never HTTP/2
kget -a --http-version 2 http://h2c.example.com/big.iso   # HTTP/2 prior knowledge (also cleartext)
```

Set a default with `optimization.http_version` in `config.json`. `--http-version 3` (QUIC) is experimental and
needs `RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3`; other builds reject it with a
clear message. Metalink downloads fetch chunks from every mirror at once and drop mirrors that fail.

### Daemon and queue

```bash
kget daemon                          # start the background daemon (detaches; --foreground to stay attached)
kget queue add -a https://example.com/big.iso --wait   # queue a download and follow it
kget queue add https://example.com/big.iso --at "03:00"   # start at 03:00, even with the terminal closed
kget queue add --glob "https://example.com/part[01-20].zip"   # one job per URL of the pattern
kget queue list                      # also: status <id>, pause, resume, cancel, rm, watch [ids]
kget https://example.com/file.zip --via-daemon         # any download through the daemon (Ctrl+C leaves it running)
kget daemon status                   # exit code 3 if not running
kget daemon stop                     # unfinished jobs resume on the next start
kget daemon reload                   # reread config.json (rules, bandwidth); `kget --rules add/remove/...` does it for you
```

The daemon keeps a persistent queue (`jobs.db`), runs `daemon.max_concurrent` jobs at a time (`-j`), and saves into
`daemon.download_dir` (default `~/Downloads`); clients cannot write outside it unless
`daemon.allow_outside_download_dir` is set. The macOS app saves its download folder, speed limit and yt-dlp path
in the same `config.json`. It listens on a `0600` Unix socket (loopback TCP with a token on Windows).
See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#daemon-and-mcp) for the protocol and security model.

A job of the queue never writes over a file it was not told to replace, even one that another program creates while
it finishes: the download gets a free name, such as `file (1).iso`. On disks that cannot rename in one step (exFAT and
FAT32 on macOS), one case is left: another program that writes over the final name in the last instant loses its file.

`kget queue add --at` takes `HH:MM` (the next time the clock shows it) or a local date and time
(`"2026-12-20 03:00"`). The job waits in the daemon's queue: `kget queue list` shows it as `scheduled` with its start
time, it survives a daemon restart, and `kget queue cancel <id>` before the time means it never starts. A date in the
past is rejected; a time that passes while the daemon is stopped starts the job when the daemon starts again.
`kget --via-daemon --at "HH:MM"` also hands the schedule to the daemon, then follows the job to the end with the usual
exit codes. The first Ctrl+C only stops following: the job stays scheduled, and `kget queue list` and
`kget queue cancel <id>` manage it. `kget --at` without `--via-daemon` still waits in this terminal, and Ctrl+C
cancels it; when a daemon is running, it prints a hint to add `--via-daemon`.

#### Bandwidth by time of day and metered networks

The daemon's queue shares one global speed limit. Set it per local time range in `config.json`:

```json
"bandwidth": {
  "limit": 4194304,
  "profiles": [{"name": "work", "start": "08:00", "end": "18:00", "limit": 2097152}],
  "metered": {"mode": "limit", "limit": 262144}
}
```

`limit` is in bytes per second (`null` or `0` = unlimited). A range can cross midnight (`"23:00"` to `"06:00"`); where
ranges overlap the lowest limit wins, and outside every range the fixed `bandwidth.limit` holds, if there is one. The daemon switches ranges on
time and running downloads follow the new speed without restarting. Edit the file, then run `kget daemon reload`.

```bash
kget queue throttle on               # metered network: limit the queue (bandwidth.metered.limit, default 256 KiB/s)
kget queue throttle on --limit 500K  # ... at another rate
kget queue throttle on --pause       # ... or pause it
kget queue throttle off              # back to the profiles; resumes the jobs it paused
kget config set bandwidth.limit 2M   # fixed limit for the whole queue, while no range holds ("" removes it)
kget queue throttle                  # show the limit in force (also in `kget queue list` and `kget --doctor`)
```

HTTP(S), FTP and SFTP transfers are limited; torrents and yt-dlp use their own engines and are not.

#### When the queue finishes

```bash
kget queue when-done shutdown                 # shut down once the queue finishes (after a 60 s countdown)
kget queue when-done sleep --always           # suspend every time it finishes (default: once, then off)
kget queue when-done command "notify-send KGet done"   # run a program, without a shell
kget queue when-done cancel                   # stop a countdown in progress
kget queue when-done off                      # nothing; `kget queue when-done` shows the setting
```

The queue has finished when a download ends (or a paused one is removed) and none is left queued, scheduled, running or
paused. Shutdown and sleep use the system's own command (System Events and `pmset` on macOS, `systemctl` on Linux,
`shutdown` on Windows); if the daemon may not do it, the reason goes to `daemon.log`. On macOS the first shutdown asks
for Automation permission (System Settings, Privacy & Security, Automation); without it the log shows error -1743. A
command runs with its arguments as given (no `$VAR`, pipes or `;`) and is stopped after 10 minutes; on Windows a `.bat`
or `.cmd` file still goes through `cmd.exe`, so prefer an `.exe`. The setting survives a daemon restart and shows in
`kget queue list`, the TUI and `kget --doctor`. The MCP server and the browser extension cannot set it.

### Use from AI agents (MCP)

```bash
claude mcp add kget -- kget mcp                           # Claude Code
claude mcp add kget -- kget mcp --root ~/Downloads/agent  # restrict the agent to one folder
```

`kget mcp` speaks the Model Context Protocol on stdin/stdout. Tools: `download`, `download_status`,
`list_downloads`, `cancel_download`, `pause_download`, `resume_download`, `search_history`, `verify_checksum`,
`preview_zip`, `get_config`. Every write (and every file `verify_checksum` or `preview_zip` reads) stays inside `--root` (default: the daemon's
download directory). It uses a running daemon, so downloads outlive the agent session (`--start-daemon` starts
one; `--no-daemon` keeps everything in-process).

### Desktop app (Linux and Windows)

`kget-gui` is a window for the same engine: add links by pasting, dropping or copying them, schedule them, follow
them in cards, and browse the history, rules and settings. It logs in to FTP, SFTP, WebDAV and HTTP servers (with
the system keychain), lists unfinished downloads again after a restart, and uses the daemon when it runs. Install it
with the Windows `.msi`, the Linux `.deb` or AppImage, or the plain `-gui` executables from the release. The
[desktop app guide](docs/DESKTOP.md) explains every part of it.

### Terminal UI

```bash
kget tui            # uses the daemon if it is running, else runs downloads in this process
kget tui --daemon   # start/use the daemon: downloads continue after you quit
kget tui --local    # always in-process
```

Keys: `a` add a URL, `p`/Space pause or resume, `c` cancel, `r` retry, `d` remove, `o` open, `1`/`2` queue or
history, `/` search history, `f` filter by status, `?` help, `q` quit. Included in default builds (`tui` feature).

A pattern such as `https://example.com/f[01-10].zip` or `{a,b}.zip` (see `--glob`) asks before it adds all its links;
`t` adds the text as one link. `z` lists the files inside the selected ZIP without downloading it, and Tab does the same
for the link being typed.

### Browser extension

```bash
kget native-host install                    # register with every installed browser
kget native-host install --browser firefox  # or chrome, chromium, edge, brave
kget native-host uninstall
```

Then load `browser-extension/` as an unpacked extension (Chrome, Edge, Brave, Chromium) or a temporary add-on
(Firefox 128+). It adds "Download with KGet" to the context menu, a popup with live progress, and optional
interception of browser downloads and media detection. Downloads go through the daemon (started automatically). See
[browser-extension/README.md](browser-extension/README.md).

### Interactive REPL

```bash
kget --interactive
```

```
kget> https://example.com/file.zip          # pasting a URL downloads it
kget> cd ~/Downloads                        # where this session saves files
kget> set turbo on                          # session defaults: turbo, quality, retries, timeout
kget> download -a -o "ubuntu.iso" --checksum-url https://host/SHA256SUMS https://releases.ubuntu.com/...
kget> download -l 1048576 -p socks5://127.0.0.1:1080 https://example.com/big.iso   # this download only
kget> download --ytdlp --quality 720p https://youtube.com/watch?v=...
kget> batch urls.txt -j 8                   # parallel downloads from a file
kget> info https://example.com/file.zip     # size, type, resumable? (no download)
kget> history failed                        # also: history 20 | completed | search <text> | clear
kget> retry 2                               # re-run an entry; resumes its .part file
kget> open last                             # also: reveal, extract, checksum, verify
kget> config set connections 8              # saved to config.json (config show | path | reset)
kget> doctor
kget> help download
```

Tab completes commands, flags, config keys and paths; ↑/↓ browse previous commands (saved across
sessions). Ctrl+C stops the running download and keeps partial data — `retry last` continues it.

### JSONL events (for scripts and agents)

```bash
kget --jsonl -a https://example.com/file.iso | jq -c 'select(.event=="progress") | .percent'
```

Every line is one JSON object with `"v": 1` and an `event` field:

```jsonc
{"v":1,"event":"rule","name":"ISOs","output":"ISOs/ubuntu.com/","tags":["linux"]}  // smart rule matched
{"v":1,"event":"started","url":"…","protocol":"http","advanced":true,"output":"…"}
{"v":1,"event":"progress","bytes":524288,"total":1048576,"percent":50.0,"speed_bps":3145728,"eta_secs":12}
{"v":1,"event":"status","message":"Calculating SHA256 hash..."}           // human text, may change
{"v":1,"event":"files","files":[{"name":"a.mkv","size":123}]}            // torrents
{"v":1,"event":"zip_preview","files":1,"size":9,"compressed_size":7,"entries":[{"name":"a.txt",…}]} // --preview-zip
{"v":1,"event":"url_list","count":2,"urls":["https://…/f1","https://…/f2"],"outputs":["/abs/f1","/abs/f2"]} // --expand-url
{"v":1,"event":"file_progress","files":[{"idx":0,"downloaded":64,"size":123,"pct":52.0}]}
{"v":1,"event":"torrent_stats","peers":12,"upload_bps":40960,"ratio":0.4,"seeding":false,…} // torrents
{"v":1,"event":"phase","phase":"verifying","algorithm":"sha256"}         // hashing started
{"v":1,"event":"verified","algorithm":"sha256","hash":"…","ok":true}
{"v":1,"event":"phase","phase":"extracting"}                             // --extract
{"v":1,"event":"saved","path":"/abs/path/file.iso","bytes":1048576,"kept_existing":false}
{"v":1,"event":"duplicate","kind":"content","action":"linked","path":"/abs/older/copy.iso"} // --dedupe
{"v":1,"event":"completed"}
{"v":1,"event":"error","code":"http_404","message":"…","retryable":false}
```

Match on `event` and the structured fields, never on `status` messages. New event types and fields
are added without changing `"v"`, so ignore the ones you don't know; `"v"` is bumped only when an
existing event or field is removed or changes meaning. In `--batch` mode every event also carries
the `url` it belongs to.

With `--via-daemon`, the download events above come from the daemon in the same shape, and two more events
identify the daemon job:

```jsonc
{"v":1,"event":"queued","job_id":7,"scheduled_at":1797631200}   // first line; scheduled_at is null without --at
{"v":1,"event":"detached","job_id":7,"state":"queued","scheduled_at":1797631200} // Ctrl+C: last line, exit 130
```

`job_id` is the id for `kget queue status|cancel <id>`; `scheduled_at` is Unix seconds. After `detached`, the job
stays in the daemon in the given `state`. Otherwise the stream ends with `completed` or `error`, also when the job is
cancelled (`code` `cancelled`), paused (`paused`) or removed (`removed`) in the daemon before it starts.

Exit codes: `0` success, `1` error, `130` cancelled (Ctrl+C — partial data is kept for resume).

### All CLI flags

Run `kget --help` for the full list.

| Flag | Description |
|------|-------------|
| `-a, --advanced` | Turbo mode — parallel connections, resumable |
| `--http-version <v>` | Turbo HTTP version: `auto` (HTTP/2 via ALPN), `1.1`, `2`, `3` (needs an `http3` build); config: `optimization.http_version` |
| `-O, --output <path>` | Output file or directory |
| `-q, --quiet` | Minimal output |
| `-c, --continue` | Continue a partial download (`<file>.part`) |
| `--no-clobber` | Skip the download if the file already exists |
| `--retries <n>` | Attempts per request (default 3) |
| `--timeout <secs>` | Connect / per-read timeout (default 60) |
| `-p, --proxy <url>` | HTTP, HTTPS or SOCKS5 proxy (`socks5://host:1080`); used for HTTP and HTTPS targets |
| `--proxy-user`, `--proxy-pass` | Proxy credentials (the password is never written to `config.json`) |
| `--proxy-type <t>` | `http`, `https`, `socks5` (inferred from the proxy URL when omitted) |
| `-l, --limit <bytes/s>` | Speed limit in bytes per second (`0` = unlimited) |
| `--save-config` | Persist proxy/limit/torrent flags to `config.json` (proxy password → keychain) |
| `--save-credentials` | Save the passwords this download uses in the system keychain |
| `--credentials <action> [target]` | `list`, `status`, `add <target>`, `delete <target>` |
| `-H, --header "Name: Value"` | Extra HTTP header (repeatable) |
| `--no-auto-referer` | Do not send the URL's origin as `Referer` with HTTP downloads and `--preview-zip`; config: `optimization.auto_referer` |
| `--sha256 <hash>` | Verify SHA-256 after download |
| `--checksum <alg:hex>` | Verify with sha256, sha512, sha1, md5 or blake3 |
| `--checksum-url <url>` | Verify against a checksum file (GNU, BSD or hash-only) |
| `--extract` | Auto-extract archives after download |
| `--at "HH:MM"` | Schedule download for a specific local time |
| `--batch <file\|->` | Download all URLs from a file (or stdin) |
| `--glob` | Expand `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}` in http/https/ftp/sftp URLs (at most 10000; `\[` is literal; `-O` becomes a directory) |
| `-j, --jobs <n>` | Parallel downloads in batch mode, files at a time for `hf://`/`ollama://` (default 4) |
| `--include`, `--exclude <glob>` | `hf://`: only / skip matching files (repeatable) |
| `--revision <rev>` | `hf://`: branch, tag or commit |
| `--hf-cache` | `hf://`: write into the Hugging Face hub cache |
| `-t, --torrent` | Force torrent |
| `--list-files` | Torrent: print the numbered file list and exit (`torrent-native`) |
| `--remux <format>` | Copy a local media file into another container with ffmpeg, without re-encoding, keeping every video, audio and subtitle track; data tracks, such as a camera's timecode, are left out (`-O` sets the output and must end in the same format; `--no-clobber` keeps an existing one). A track the new container cannot hold makes ffmpeg fail: an MKV with SRT subtitles does not become an MP4, and the error suggests `mkv` |
| `--expand-url` | Print the URLs a `--glob` pattern stands for, without downloading (with `--jsonl`, one `url_list` event that also has the path of each file). A user name and password in the URL are shown: do not log the output |
| `--preview-zip` | List the files of a remote or local ZIP without downloading it (needs HTTP `Range` for files over 8 MiB; honours `-H`, proxy and `--timeout`; with `--jsonl`, one `zip_preview` event) |
| `--select <list>`, `--select-glob <pattern>` | Torrent: download only some files (repeatable) |
| `--seed-ratio <r>`, `--seed-time <d>` | Torrent: keep seeding until a ratio / for a duration (`30m`, `2h`) |
| `--torrent-stall-timeout <d>` | Torrent: give up (error `torrent_stalled`, what was downloaded is kept) after this long without any data (`30m`, `2h`; `0` waits forever). Default: 10 minutes with nothing downloaded, 60 with some data. `kget queue add` and `--via-daemon` take it too, for that job. `KGET_TORRENT_STALL_TIMEOUT=<duration>` sets it for every download, also in the daemon and the apps; in both, a number without a unit is minutes. `"stall_timeout_secs"` (seconds) in the `torrent` section of `config.json` does the same and is saved with the settings. The option comes first, then the variable, then the configuration |
| `--max-peers`, `--max-seeds`, `--torrent-port`, `--no-dht` | Torrent client settings; `--max-peers` is per torrent (default 128). `--save-config` saves it as `peer_limit`, which wins over a `max_peers` edited by hand |
| `--organize`, `--no-organize` | Apply (or skip) the smart rules for this download |
| `--rules <action> …` | `list`, `test <url>`, `add key=value…`, `remove <name>`, `enable\|disable [name\|builtins]`, `suggest` (`--ai`, `--apply`) |
| `--tag <tag>` | Tag recorded in the history (repeatable); with `--history`: filter by tag |
| `--duplicates <policy>` | Already downloaded: `skip`, `ask`, `download`, `link` |
| `--dedupe` | Hard-link identical content already in the history |
| `--via-daemon` | Run the download through the background daemon (with `--glob`, one job per URL) |
| `--doctor` | Print diagnostics and exit |
| `--check-update` | Say whether a newer KGet is available (asks GitHub, 3 s at most; with `--jsonl`, one `update` event) |
| `update [--check] [--yes]` | Update KGet the way it was installed; `--check` only shows the steps (with `--jsonl`: `update`, `status`, `completed` or `error` events); `--yes` replaces a standalone binary without asking |
| `--ftp`, `--sftp`, `--webdav` | Force FTP / SFTP / WebDAV |
| `--ytdlp` | Route through yt-dlp (auto-detected for video sites and `.m3u8` links) |
| `--http` | Download the link itself as a file, without yt-dlp (an `.m3u8` channel list, for example) |
| `--quality <q>` | yt-dlp quality: `best`, `1080p`, `720p`, `480p`, `360p`, `audio` |
| `--metalink` | Download from a Metalink manifest |
| `--history` | Show download history (filters: `--status`, `--domain`, `--type`, `--protocol`, `--since`, `--until`, `--search`, `--tag`, `--sort`, `--history-limit`, `--history-offset`, `--json`) |
| `--history-clear [completed\|failed]` | Clear history |
| `--jsonl` | Emit JSON Lines events to stdout |
| `--gui` | Launch egui graphical interface |
| `-i, --interactive` | Interactive REPL mode |

| Subcommand | Description |
|------------|-------------|
| `kget daemon [--foreground] [status\|stop]` | Background download daemon |
| `kget config set KEY VALUE [--json]` | Save `daemon.download_dir`, `ytdlp_path`, `bandwidth.limit` (whole queue), `optimization.auto_referer` or `privacy.hide_link_secrets` (`true` or `false`) in `config.json` and tell the running daemon |
| `kget config privacy [--seen COUNT] [--json]` | Whether [secrets in links](#secrets-in-links) are hidden, and how many old links lost theirs |
| `kget queue add\|list\|status\|cancel\|pause\|resume\|rm\|watch` | Manage the daemon's queue |
| `kget mcp [--root DIR]` | MCP server for AI agents (stdio) |
| `kget tui [--daemon\|--local]` | Terminal UI |
| `kget native-host install\|uninstall` | Register the browser extension's native host |

---

## Library Usage

KGet is also a reusable Rust library. Add it to your project:

```toml
[dependencies]
Kget = "1.11.0"

# Optional: torrent client
Kget = { version = "1.11.0", features = ["torrent-native"] }

# Optional: async API
Kget = { version = "1.11.0", features = ["async"] }
```

### Builder API (recommended)

```rust
use kget::KgetError;

// Simple download
kget::builder("https://example.com/file.zip")
    .output("./downloads/")
    .connections(8)
    .sha256("abc123...")
    .download()?;

// Parallel batch with event channel
let results = kget::batch([
    "https://mirror1.example.com/file.iso",
    "https://mirror2.example.com/other.tar.gz",
])
.concurrency(4)
.output_dir("./downloads/")
.download_all();

for r in results {
    match r.result {
        Ok(d) => println!("✓ {} — {:.1} MB/s avg", r.url, d.avg_speed_bps as f64 / 1e6),
        Err(e) => eprintln!("✗ {}: {}", r.url, e),
    }
}

// Event channel
let (handle, rx) = kget::builder("https://example.com/large.iso")
    .connections(4)
    .spawn();

for event in rx {
    match event {
        kget::DownloadEvent::Progress { percent, .. } => print!("\r{:.1}%", percent),
        kget::DownloadEvent::Completed { path, .. } => println!("\nSaved to {}", path),
        kget::DownloadEvent::Error(e) => eprintln!("Error: {}", e),
        _ => {}
    }
}
handle.join().ok();
```

Beyond the builder, the library exposes the same job queue the daemon and GUIs use (`kget::JobManager`),
the shared dispatcher (`kget::runner`), history search (`kget::queue::HistoryQuery`), the keychain
(`kget::credentials`), Hugging Face/Ollama downloads (`kget::hf`, `kget::ollama`) and a daemon client.
See [LIB.md](LIB.md) for the complete library reference.

---

## Building

```bash
# CLI only (no GUI)
cargo build --release

# With egui GUI (Linux/Windows/macOS)
cargo build --release --features gui

# With native torrent client
cargo build --release --features torrent-native

# Everything except HTTP/3
cargo build --release --features gui,torrent-native,torrent-transmission

# Minimal CLI (no keychain, no terminal UI)
cargo build --release --no-default-features

# Experimental HTTP/3 (QUIC)
RUSTFLAGS="--cfg reqwest_unstable" cargo build --release --features http3

# UniFFI bindings (Swift/Kotlin) for native apps
./scripts/gen-bindings.sh            # into bindings/
./scripts/build-xcframework.sh       # macOS/iOS XCFramework
./mobile/ios/run-simulator.sh        # smallest iOS app, tested in the simulator

# Native macOS app + DMG (requires Xcode)
./build-native-macos.sh
```

Linux and Windows binaries are built by GitHub Actions; see [Releases](#releases).

Builds take several GB. `./scripts/clean-space.sh` shows what they use and offers to
delete it; see [CONTRIBUTING.md](CONTRIBUTING.md#disk-space-and-target).

### Feature flags

| Flag | Default | Adds |
|------|---------|------|
| `keychain` | Yes | Saved passwords in the OS credential store (pure Rust) |
| `tui` | Yes | `kget tui` terminal UI (ratatui, pure Rust) |
| `gui` | | egui desktop UI, `torrent-native`, desktop notifications |
| `torrent-native` | | Built-in BitTorrent client (librqbit): file selection, seeding, swarm stats |
| `torrent-transmission` | | Transmission RPC client |
| `http3` | | Experimental HTTP/3; needs `RUSTFLAGS="--cfg reqwest_unstable"` |
| `async` | | `download_async()` / `download_all_async()` builder helpers |

### Releases

Releases are built by GitHub Actions (`.github/workflows/release.yml`), never on a
developer machine. `./release.sh` validates `main` and starts the workflow, which
builds Linux, macOS and Windows binaries, the Linux and Windows desktop app
(`kget-gui`), Linux `.deb` and AppImage packages (from `packaging/linux/`), the Windows installer (`.msi`, from
`packaging/windows/`) and the macOS DMG, creates the `vX.Y.Z`
tag and the GitHub release with `SHA256SUMS`, publishes the crate to crates.io and
updates the Homebrew tap. See [CONTRIBUTING.md](CONTRIBUTING.md#releasing-maintainers).

## Testing

```bash
export KGET_CONFIG_DIR="$(mktemp -d)" # never your own configuration
cargo test                          # all tests
cargo test --lib --test unit_tests  # unit tests only
cargo test --test mock_server_tests # HTTP mock server tests
cargo test --test resume_tests      # resume / truncation / retry regressions
cargo test --test robustness_tests  # disk full, cancel mid-chunk, changing files, Range ignored, stalls
cargo test --test daemon_tests --test mcp_tests --test native_host_tests
cargo test -p kget-ffi              # UniFFI engine tests
node --test browser-extension/tests/
cargo fuzz run url                  # fuzzing (cargo-fuzz, nightly; see fuzz/)
./run-tests.sh                      # full suite with lint and format check
```

Tests use a temporary `KGET_CONFIG_DIR`, so they never change your real configuration.

---

## Platform Support

| Platform | CLI / TUI / daemon | egui GUI | Native App | Browser extension |
|----------|--------------------|----------|------------|-------------------|
| macOS | Yes | Yes | SwiftUI DMG | Chromium browsers, Firefox |
| Linux | Yes | Yes | — | Chromium browsers, Firefox |
| Windows | Yes | Yes | — | Chromium browsers, Firefox |

---

## Links

- [Changelog](CHANGELOG.md)
- [Library Reference (LIB.md)](LIB.md)
- [Architecture](docs/ARCHITECTURE.md)
- [crates.io](https://crates.io/crates/Kget)
- [Contributing](CONTRIBUTING.md)
- [Security](SECURITY.md)
- [Privacy policy](PRIVACY.md)

## Contributors

Thank you to everyone who has contributed to KGet, including [Zaick99](https://github.com/Zaick99),
[yehia2amer](https://github.com/yehia2amer) and [gladson](https://github.com/gladson).
[CONTRIBUTORS.md](CONTRIBUTORS.md) lists what each person brought.

## License

MIT — see [LICENSE](LICENSE)
