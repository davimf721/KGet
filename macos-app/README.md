# KGet Native macOS App

A native macOS frontend for KGet built with SwiftUI, providing deep system integration. Requires macOS 13.0+.

## Features

### SwiftUI Interface
- `NavigationSplitView` layout with collapsible sidebar
- Sidebar: All Downloads / Active / Completed / Failed / History, with live count badges
- Clean URL input bar with inline Turbo toggle
- Thin progress bar with shimmer animation
- Download cards: type badges (Turbo / ISO / Torrent), pause / resume / stop / retry actions, verifying and extracting states
- Empty state with protocol chips

### Download Features
- **Drag-and-drop URLs** — drag any HTTP/HTTPS/FTP/SFTP/WebDAV/magnet link into the window to fill the URL bar
- **Clipboard monitor** — detects new URLs every 1.5s, shows dismissable banner with one-click download
- **Speed sparkline** — 44×16pt real-time speed graph per active download (last 30 samples)
- **History tab** — the latest 1,000 entries of the shared history, from `kget-bin --history --json`; hover to re-download
- **Torrents** — per-file progress and a swarm summary (peers, upload speed, ratio) with the built-in client
- **yt-dlp auto-detection** — video URLs routed through yt-dlp; quality picker in Settings
- **Links with a pattern** — `file[01-10].zip` or `{a,b}.zip` shows how many files it stands for and their list before
  the download, which goes to the queue. Patterns contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14))
- **WebDAV support** — `webdav://` and `webdavs://` auto-detected from URL scheme
- **Auto-extract archives** — toggle in Settings → Downloads

### System Integration
- **Download queue** — shows and controls the queue of the background daemon (`kget daemon`), shared with the command
  line and the browser extension; the app starts the daemon when it opens, and sends it every new download. They go on with
  the window closed. When you quit with downloads in progress, the app asks: continue in the background, pause them, or
  cancel. **Download Again and Replace File**, in the menu of a completed download,
  puts the new file in the place of the first one once it is complete. For a video, torrent or model the item is
  **Download Again**, in the same folder: a video that is still there is not downloaded again, and the download ends as
  completed with the old file. The app runs a download itself only when the daemon cannot take it, and says why
- **Download queue service** — Settings and the menu bar panel show whether the daemon runs, its version and whether
  another program started it, with **Restart Queue**. After an update, a daemon still on the old version restarts by
  itself if the app started it and nothing is downloading; otherwise the app offers it, and asks first if another
  program started it
- **Menu bar icon** — always accessible, with the number of downloads running; its panel lists the active downloads and
  takes a URL
- **Updates** — looks for a new version once a day and with KGet > Check for Updates...; after a click on Update,
  `kget-bin update --wait-pid` downloads and checks it, and replaces the app when you restart it. Active downloads
  pause and go on in the new version. The app must be in a folder you can write to, such as Applications
- **Share Extension** — share URLs from Safari (or any app) to KGet's New Download sheet
- **URL scheme** — `kget://download?url=<encoded>` opens KGet with the link in the New Download sheet; the download
  starts when you click Download, never on its own
- **Torrents** — `.torrent` files and `magnet:` links open in KGet's New Download sheet
- **Services menu** — "Download with KGet" for a selected URL in any app
- **Native notifications** — download completion and error notifications

## Building

```bash
# Build CLI backend + Swift app + DMG
./build-native-macos.sh
```

The script:
1. Builds the Rust binary with the native torrent client (`--features torrent-native`)
2. Compiles the Swift app with `swiftc` (Apple Silicon, `arm64`)
3. Assembles `KGet.app` bundle with the Rust binary renamed to `kget-bin`
4. Compiles and embeds `KGetShareExtension.appex` into `Contents/PlugIns/`, linked like Xcode links an app
   extension (`-application-extension`, entry point `NSExtensionMain`); a failure stops the build
5. Signs inside out, without `--deep`: `kget-bin`, then the extension with
   `ShareExtension/ShareExtension.entitlements` (App Sandbox, which macOS requires before it registers an extension),
   then the app with `KGet/KGet.entitlements`; the build stops if the signed extension lacks the App Sandbox
6. Creates `release/KGet-<version>-macOS-Native.dmg`

## Requirements

- macOS 13.0+
- Xcode 15+ (or Swift 5.9+ command line tools)
- Rust toolchain (`rustup.rs`)

## App Bundle Layout

```
KGet.app/
├── Contents/
│   ├── MacOS/
│   │   ├── KGet          # Swift frontend
│   │   └── kget-bin      # Rust backend
│   ├── Resources/
│   │   └── AppIcon.icns
│   ├── PlugIns/
│   │   └── KGetShareExtension.appex
│   └── Info.plist
```

The Swift frontend handles:
- UI rendering (SwiftUI + AppKit integration)
- System integration (URL schemes, Share Extension, notifications, drag-and-drop)
- Its own download list and history display
- Clipboard monitoring and sparkline charting

The Rust backend (`kget-bin`) handles:
- All actual file downloads (HTTP/HTTPS, FTP, SFTP, WebDAV, torrent)
- Progress, verification/extraction phases and errors via the versioned `--jsonl` protocol (`src/events.rs`); the app never parses human-readable text
- yt-dlp subprocess management
- History persistence (SQLite `history.db`, shared with the CLI)

## Key Source Files

| File | Purpose |
|------|---------|
| `KGet/ContentView.swift` | Main `NavigationSplitView` UI, sidebar, download list |
| `KGet/DownloadManager.swift` | ObservableObject driving Rust subprocess, clipboard monitor, history |
| `KGet/DaemonQueue.swift` | JSON-RPC client of the daemon's socket; its jobs in the download list |
| `KGet/MenuBarView.swift` | Menu bar extra: quick URL field and active downloads |
| `KGet/SettingsView.swift` | Settings panel (turbo by default, speed limit, ISO verification, yt-dlp quality and path, auto-extract, diagnostics) |
| `KGet/KGetApp.swift` | App entry point, URL scheme handler (`kget://download?url=`) |
| `ShareExtension/ShareViewController.swift` | Share Extension entry point |
| `Package.swift` | Swift package manifest |

## Development

1. **Swift-side changes**: edit files in `macos-app/KGet/`
2. **Rust-side changes**: edit files in `src/`
3. Rebuild with `./build-native-macos.sh`

Debugging:
```bash
# Test Rust backend directly
./target/release/kget --jsonl https://example.com/file.zip

# Watch JSONL events
./target/release/kget --jsonl -a https://example.com/file.zip | jq .
```

## License

MIT — see [LICENSE](../LICENSE)
