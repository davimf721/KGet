# KGet desktop app (Linux and Windows)

**English** | [Português (Brasil)](../translations/DESKTOP.pt-BR.md) | [Español](../translations/DESKTOP.es.md)

The desktop app is a window for KGet's download engine: the same protocols, history, rules and settings as the
`kget` command line, which it shares `config.json` and `history.db` with. It runs on Linux and Windows. On macOS,
use the native app (`KGet-<version>-macOS-Native.dmg`) instead.

![The main window: the sidebar, the URL field and the download cards](images/desktop-main-light.png)

- [Install](#install)
- [The main window](#the-main-window)
- [Adding a download](#adding-a-download)
- [Download cards](#download-cards)
- [Scheduling and bandwidth](#scheduling-and-bandwidth)
- [Tray and notifications](#tray-and-notifications)
- [History](#history)
- [Torrents](#torrents)
- [Rules and tags](#rules-and-tags)
- [Settings](#settings)
- [Browser extension](#browser-extension)
- [Logging in to FTP, SFTP, WebDAV and HTTP servers](#logging-in-to-ftp-sftp-webdav-and-http-servers)
- [Unfinished downloads after a restart](#unfinished-downloads-after-a-restart)
- [Using the app with the daemon](#using-the-app-with-the-daemon)
- [When the queue finishes](#when-the-queue-finishes)
- [kget:// links](#kget-links)
- [Known limits](#known-limits)

## Install

Every release on the [Releases page](https://github.com/davimf721/KGet/releases) has these files for the app
(`<version>` is the release number):

| System | File | What it does |
|--------|------|--------------|
| Windows | `KGet-<version>-windows-x64.msi` | Installer: the app (`kget-gui.exe`) and the `kget` command, a Start menu shortcut, the `kget://` link handler and, optionally, `kget` on the PATH |
| Windows | `kget-<version>-windows-x64-gui.exe` (or `.zip`) | The app alone, nothing to install |
| Linux (Debian, Ubuntu) | `kget_<version>_amd64.deb` | Both programs, the menu entry and the `kget://` link handler: `sudo apt install ./kget_<version>_amd64.deb` |
| Linux (any) | `KGet-<version>-x86_64.AppImage` | The app in one file: `chmod +x` it and run it |
| Linux (any) | `kget-<version>-linux-x64-gui` (or `.tar.gz`) | The app alone, as a plain executable |

On Windows, package managers install the app too:

- **Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget`, then `scoop install kget`. It installs
  `kget` and the app (Start menu, under Scoop Apps), but does not register `kget://` links.
- **winget:** `winget install davimf721.KGet` installs the `.msi`, with `kget://` links. The package is in review
  ([winget-pkgs#509773](https://github.com/microsoft/winget-pkgs/pull/509773)) and is not available until it is
  merged.

The executable is `kget-gui`. A `kget` built from source with `--features gui` opens the same window with
`kget --gui`. `kget-gui --doctor` prints the version, the system, the config folder and the helper tools found,
like `kget --doctor`.

On Linux, the `.deb` recommends `zenity` and `xdg-desktop-portal` (the folder picker and error dialogs use them)
and `xdg-utils` (opening files and folders).

## The main window

<img src="images/desktop-sidebar.png" alt="The sidebar: the filters with their counts, Rules &amp; Tags, Settings and the queue status" width="180">

The sidebar on the left has:

- **Library**: All Downloads, Active, Completed and Failed, each with its count. They filter the download cards,
  including the ones [kept from the last session](#unfinished-downloads-after-a-restart) and the daemon's jobs.
  Active also counts queued and paused downloads; Failed also counts cancelled ones.
  **History** is the [history](#history) of every download KGet recorded, from the app or the command line.
- **Organize**: [Rules & Tags](#rules-and-tags) and [Settings](#settings).
- At the bottom: where downloads run ("Downloads run in this app" or "Downloads run in the daemon"), the speed
  limit in force (see [Scheduling and bandwidth](#scheduling-and-bandwidth)), the **Metered network** switch, with the
  daemon [what happens when the queue finishes](#when-the-queue-finishes), **Suggest copied links** and the
  Light/Dark theme button.

The status bar at the bottom counts the running, queued and completed downloads. Once a download has completed, it also
has **Clear Completed**, which takes every finished card off the list: completed, failed and cancelled (the history
keeps them).

When a newer KGet is out, the status bar also shows a notice, "KGet 1.10.0 is available", with two buttons:

- **Update** downloads the new version and checks it while you go on using KGet; **Cancel** leaves nothing behind.
  **Restart to Update** then closes KGet, puts the new version in place and opens it again. Windows or Linux may ask
  for permission or your password. Downloads that run in the app stop, and **Resume** continues them; a daemon is
  started again with its queue. If the update fails, the old version opens and says why. When something else has to
  update KGet, such as the AUR or `cargo install`, the button is **How to Update** and shows the command.
  Installed with the Windows `.msi` or winget, KGet does not update while another `kget` of the same installation is
  open, and the window lists what to close. The browser extension does not get in the way.
- **×** hides the notice until the next start.

The text of the notice is a link to the release page, with what is new. Nothing is downloaded before you click
**Update**. The app asks GitHub at most once a day, through the proxy in [Settings](#settings), and remembers the answer
in `update-check.json` in the config folder. **Updates** in Settings turns the check off (`gui.check_updates`);
`kget --check-update` asks from the command line.

KGet runs once: opening it again (or opening a `kget://` link, or a file you open with it) brings the open window to
the front, shows the Downloads tab and puts the link in its URL field.

## Adding a download

Put a link in the URL field at the top and press **Download** (or Enter). The field takes `http://`, `https://`,
`ftp://`, `sftp://`, `webdav://`, `webdavs://` and `magnet:` links, video pages, Hugging Face and Ollama models
(`hf://`, `ollama://`), and the path of a `.torrent` or Metalink file. Video pages need
[yt-dlp](https://github.com/yt-dlp/yt-dlp) installed (the `.deb` only suggests it).

Other ways to fill the field:

- **Paste**, next to the field, puts whatever text the clipboard has.
- Ctrl+V, when no text field has the focus, takes an `http(s)://`, `ftp://`, `sftp://`, `webdav(s)://` or
  `magnet:?` link.
- Drag a `.torrent`, `.meta4` or `.metalink` file onto the window: its path goes in the field. Any other text file
  up to 64 KiB is read for the first such link in it (a Windows `.url`, a Linux `.desktop` or a macOS `.webloc`
  shortcut, a plain list).
- **Suggest copied links** (sidebar): while the app is open, an `http(s)://`, `ftp://`, `sftp://`, `webdav(s)://`
  or `magnet:?` link you copy anywhere shows a "Link copied to the clipboard" bar with a **Download** button. The
  choice is saved in `config.json` (`gui.clipboard_monitor`).

A link that arrives from outside is only put in the field: the download starts when you press Download.

The row under the field sets the download:

- **Save to**: the folder. Click it to choose another; the app remembers it (`gui.download_dir`). Without one, it
  starts in the daemon's folder (`daemon.download_dir`) when that is set, else the system Downloads folder.
- **Turbo**: several connections at once, resumable (`kget -a`). On by default.
- **Verify** (on by default): checks the SHA-256 of the file when it finishes. Without an expected checksum, only
  ISO files are hashed. With it on, a **SHA256** field takes the expected checksum, and a mismatch fails the
  download and removes the file, FTP and SFTP included.
- **Start**: empty starts now; `03:00` starts at the next 03:00; `2026-12-20 03:00` on that day (see
  [Scheduling](#scheduling-and-bandwidth)).
- **Tags**: comma-separated, recorded in the history like `--tag`.
- For a torrent, **Choose Files…** (see [Torrents](#torrents)).
- For an `http` or `https` link to a `.zip`, **Show Files…** lists what is inside, with the size of each file and
  the total, without downloading the archive. **Cancel** stops the reading. The preview was contributed by
  [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Links with a pattern

A link such as `https://example.com/f[01-10].zip` or `https://example.com/{us,eu}/f.zip` stands for several files (the
patterns of `kget --glob`: `[01-10]`, `[a-z]`, `[1-9:2]`, `{us,eu}`, up to 10,000 files). The form says how many and
lists them before anything starts, and **Download** adds them all, each with its own file. **Start** and **Tags** apply
to every one; **SHA256** is for a single file. A pattern that cannot be used says why. Tick **Download the link exactly
as written** when the brackets or braces are part of the name.

Without the daemon, the app runs 8 downloads at a time and the others wait as Queued. With it, the daemon's limit
applies (`daemon.max_concurrent`), and the files must go inside its folder.

The patterns were contributed by [yehia2amer](https://github.com/yehia2amer)
([#14](https://github.com/davimf721/KGet/pull/14)).

## Download cards

![Download cards: downloading with the speed graph, completed with its SHA256, failed with its error, and paused](images/desktop-cards.png)

Each download is a card with its name, its type (TORRENT, ISO, TURBO), its state and its link. A running download
shows the progress bar, the percent, a small speed graph, the speed and the time left. The buttons depend on the
state:

| State | Buttons |
|-------|---------|
| Downloading, Verifying | Cancel |
| Queued | Remove |
| Completed | Open, Show in Folder, Remove; Copy SHA256 when it was verified |
| Failed, Cancelled | Retry, Remove (Log In instead of Retry when the server refused the login) |
| Paused | Resume, Remove |

Every card has **Copy URL**. A failed card shows its error, with **Copy Error** for the whole text. When a
[rule's command](#rules-and-tags) ran after the download, the card says so ("Rule 'Notify' ran notify-send"), or,
in a warning color, why it failed; pointing at the line shows the end of what it printed.

Cancel, Pause All and Quit keep what was downloaded: Retry and Resume continue from the partial file (`.part`, and
the `.kget` state of a turbo download) instead of starting over.

## Scheduling and bandwidth

**Start** in the add row delays a download: the card says "Starts 03:00" (Queued) and the download waits in the
queue until then. A scheduled download that comes back [after a restart](#unfinished-downloads-after-a-restart) is
Paused: Resume keeps its start time if it is still to come.

<img src="images/desktop-bandwidth.png" alt="The bottom of the sidebar: a 2.0 MB/s limit from the Daytime profile, when it changes, and the Metered network switch" width="180">

The bottom of the sidebar shows the speed limit in force: "No speed limit", "Limit 2.0 MB/s" with the time-of-day
profile in force, and when it changes next. In metered mode it says "Metered network: 256 KB/s" or "Metered
network: downloads paused". The profiles and the metered settings live in the `bandwidth` section of
`config.json`, the same ones the daemon and `kget queue throttle` use (see the
[README](../README.md#bandwidth-by-time-of-day-and-metered-networks)).

**Metered network** switches metered mode on and off: downloads slow down to the metered limit, or pause, as
`bandwidth.metered` says. The per-download speed limit is in [Settings](#settings).

## Tray and notifications

On Windows, and on Linux desktops with a tray, KGet puts an icon in the system tray. Its menu shows how many
downloads are active and has **Open KGet**, **Pause All** and **Quit KGet**; a left click opens the window.

![The tray menu on Xfce: 2 active downloads, Open KGet, Pause All and Quit KGet](images/desktop-tray.png)

Closing the window then keeps KGet running in the tray, and downloads continue (a notification says so the first
time). **Quit KGet** ends the app. When downloads run in the app and some are running or queued, the app asks first,
because quitting stops them; what was downloaded is kept, and they are listed again the next time you open KGet.
With the daemon it does not ask: its downloads go on.

Without a tray (see [Known limits](#known-limits)), closing the window quits the app, with the same question.

The app shows a system notification when a download completes or fails.

## History

![The history with the search field and the extra filters open](images/desktop-history.png)

**History**, in the sidebar, lists the recorded downloads, newest first, with the filters of `kget --history`. Times
are those of your computer's clock. It shows at most 500 at once and says "(first 500 shown)" when more match.

- a search field (URL or file name) and the state (Completed, Failed, Cancelled, Handed off);
- the order: newest, oldest, largest, smallest, name, fastest;
- **More Filters**: type (`video`, `iso,zip`...), domain, protocol, tags, and since/until (`7d`, a date...).

Each entry has **Download Again** (starts it again into the current folder), **Copy URL**, **Show in Folder** and
**Open** when the file is there, and **Remove**, which takes it out of the history and leaves the file. **Reload**
reads the history again; downloads from the command line show up too.

An entry marked **link saved without its secret** had a token, key or password in its link, which KGet does not keep,
for your safety. **Download Again** then asks for the link: copy it from the site again and press **Paste Link**.
**Copy URL** copies it with `***`, which does not download. After an update that cleaned old links, the app says once
how many. The setting is in [Settings](#settings), **Privacy**.

## Torrents

Torrents download in the app (the built-in BitTorrent client). For a magnet link or a `.torrent` file, **Choose
Files…** reads the file list (from the swarm, for a magnet) and lets you tick the files to download, like
`--select`; **All** and **None** tick everything or nothing.

With the built-in client, a file you did not select can still appear in the download folder, sometimes with its full
size: a torrent's pieces cross file boundaries, so the piece shared with a selected file is written into its neighbor
too. Only that piece takes disk space on file systems with sparse files (APFS, ext4, Btrfs, NTFS). On exFAT, FAT32
(many USB drives and memory cards) or HFS+ (older Mac external disks) the file takes its full size, so pick a folder
on another file system or make room for it. You can delete the files you did not select once the download and any
seeding are done: that shared piece is needed to seed or check the torrent again.

![The Choose Files window with some of the torrent's files ticked](images/desktop-torrent-files.png)

A running torrent's card shows its peers, upload speed and ratio. **Swarm** opens the details (**Hide Swarm**
closes them): peers, seeders and leechers, speeds, downloaded and uploaded, ratio, seeding time, files and tracker.

When a torrent receives nothing for 15 seconds, its card says why and for how long: nobody sent the file list of the
magnet link yet, no peers were found, no peer can be reached (the network may block BitTorrent, or the peers are
offline), or a peer is connected but sends nothing. KGet connects again by itself; there is nothing to press.

## Rules and tags

**Rules & Tags** shows and changes the smart rules, as `kget --rules` does. They sort downloads into folders and
tag them by domain, extension, category, protocol, MIME type, URL pattern or size.

![The rules list and the New rule form](images/desktop-rules.png)

- **Organize downloads** turns the rules on or off; **Built-in rules** turns on the rules that come with KGet,
  which are listed under yours and apply after them.
- **Add Rule** opens the form: **When** (domains, extensions, categories, protocols, MIME types, URL glob or regex,
  minimum and maximum size) and **Then** (folder, such as `ISOs/{domain}/{date:%Y-%m}`, tags, connections, speed
  limit, extract, refuse without a checksum, a command to run).
- Each rule can be turned off, edited, moved up or down (the first match wins) or deleted.
- **Test a URL** shows which rule a link matches and where the file would go, like `kget --rules test`. It does
  not ask the server, so rules by MIME type or size never match in the test.

Changes are saved in `config.json` at once. If the rules changed outside the app since the tab read them, the change
is refused and the tab reloads them. Tags typed in the add row are recorded together with the tags of the matching
rule.

**Run** starts a program once the matching download is saved, like `run` in `kget --rules add`. Type the program and its
arguments on one line, split like the command line splits them (quotes group words); the form shows the list it reads,
`program: notify-send [Downloaded] [{path}]`. On Windows, put a path with backslashes in single quotes
(`'C:\Tools\scan.exe' {path}`): outside quotes a backslash is dropped, and the form warns when that happens; inside
double quotes it still escapes the next character, so `\\server\share` would lose one. In the arguments, `{path}` is the
saved file, `{name}` its name, `{url}` the link (without a user name or password) and `{size}` its size in bytes. The
program runs without a shell (`$VAR`, `|` and `;` mean nothing), in the file's folder, with no input, and is stopped
after **Run time limit** seconds (600 when empty, at most 3600). It does not run when the file was skipped (a duplicate,
or a file kept as it was). A program that fails is a warning on the download's card, never a failed download. The form
refuses what `kget --rules add` refuses: an unknown placeholder, a placeholder as the program, a time limit without a
command.

## Settings

![The Settings tab](images/desktop-settings.png)

**Settings** holds settings the command line saves with `kget --save-config`, and two of the app's own:

- **Proxy**: on or off, type (HTTP, HTTPS, SOCKS5), host, port, user name and password. The password goes to the
  system keychain, never to `config.json`.
- **Speed**: the speed limit of each download (`500K`, `2MB`, `1.5G`; empty for none) and the connections of a
  turbo download (1 to 32).
- **Torrent**: the listening port. Empty means automatic: the first free one from 6881 to 6889, then any free one. A
  port set here is the only one used, so torrents run one at a time.
- **Downloads folder**, with **Browse…**: the app's **Save to** folder (`gui.download_dir`, which
  `--save-config` does not set).
- **Privacy**: **Send Referer automatically** (`optimization.auto_referer`, on by default). It tells a site that the
  download comes from its own address; some sites refuse downloads without it.
  **Hide secrets in links** (`privacy.hide_link_secrets`, on by default) shows and saves `***` in place of a token,
  key or password in a link. The cost: such a file cannot be downloaded again from the history. Turning it on asks
  first, because it also cleans the links already saved, right away and with no way back. Turning it off keeps new
  links whole and does not bring back the old ones.
- **Updates**: **Look for a new version of KGet once a day** (`gui.check_updates`, on by default), for the notice in
  the [status bar](#the-main-window).

**Save** writes them to `config.json`; **Revert** drops the changes. If one of these settings changed outside the
app since the tab read it, the save is refused and the tab reloads. Downloads started after a save use the new
settings; with the daemon, see [Using the app with the daemon](#using-the-app-with-the-daemon).

## Browser extension

At the end of **Settings**, **Browser extension** connects KGet to Chrome, Chromium, Edge, Brave and Firefox. The
extension adds "Download with KGet" to the browser's right-click menu, and can take over its downloads (see its
[README](../browser-extension/README.md)). The buttons act at once, without **Save**.

1. **Connect** registers KGet with the browser, like `kget native-host install`; **Disconnect** undoes it. All the
   browsers start the same KGet, so connecting one also moves the ones connected to another copy. **Use this KGet**
   shows when a browser starts another copy, or one that is no longer there: a new AppImage with the version in its
   name needs it.
2. **Copy folder path** or **Open folder** writes the extension to `browser-extension`, beside `config.json`. Load
   that folder in the browser with the steps shown for each one. Keep it there: the browser reads it at every start.

The app brings that folder up to date when it opens after an update. The browser uses the new files after it
restarts, or after you reload the extension in its extensions page.

Downloads sent from a browser run in the daemon, which the extension starts if needed. They show in the extension's
popup, and in the app if the daemon was running when the app opened.

## Logging in to FTP, SFTP, WebDAV and HTTP servers

When a server refuses the login (or asks for one), the download fails and a **Log In** window opens: type the user
name and password and press **Log In**, and the download starts again with them. The card's **Log In** button opens
the window again.

![The Log In window with a user name filled in and the keychain box](images/desktop-login.png)

- **Save the password in the system keychain** saves it (Windows Credential Manager, or the Secret Service on
  Linux) once the server accepts it. It uses the same entry as `kget --credentials add`, such as
  `ftp://alice@files.example.com`.
- When the keychain already has a password for that server, the window fills in the user name; leave the password
  empty to use the saved one.
- An FTP, SFTP or WebDAV link that names the user (`ftp://alice@host/file`) finds a saved password by itself, as on
  the command line. HTTP does not read the keychain by itself: the window opens when the server answers 401, with the
  saved password offered.
- SFTP also tries your SSH agent and keys before asking. The first time you connect to a server, its key is added
  to `~/.ssh/known_hosts`; a key that changed later is refused.

A password typed without saving is kept in memory for that download (with the daemon, in the daemon's private queue
file until the job is removed). It never goes to the app's list of
[unfinished downloads](#unfinished-downloads-after-a-restart), so after a restart you log in again (or save the
password the first time).

## Unfinished downloads after a restart

When downloads run in the app, the unfinished ones (queued, running, paused, failed or cancelled) come back when
you open KGet again: they are listed as Paused (Failed and Cancelled keep their state), and **Resume** or
**Retry** continues each one from its partial file.

The list is kept in `gui-downloads.json` in the config folder (`%APPDATA%\kget` on Windows, `~/.config/kget` on
Linux). It holds no passwords. Downloads of the daemon are not kept there; the daemon keeps its own queue.

## Using the app with the daemon

If `kget daemon` is running when the app opens, downloads go to the daemon's queue: the sidebar says "Downloads run
in the daemon", and downloads continue when the window and the app are closed. The daemon's queued, running
and finished jobs show up as cards, including the ones added by other clients, such as `kget queue add`.

- The app does not start the daemon for its own downloads. Start it with `kget daemon` before opening the app (see the
  [README](../README.md#daemon-and-queue)). The [browser extension](#browser-extension) starts it when it needs it.
- The daemon saves only inside its folder (`daemon.download_dir`, the system Downloads folder by default), and the
  app warns when **Save to** is outside it. A daemon started with `--allow-outside-download-dir` saves anywhere.
- Saving in Settings or Rules & Tags makes the daemon reread `config.json` (like `kget daemon reload`): the
  downloads it starts next use the new rules, tags, bandwidth and settings. Only its own `daemon` section (folder,
  concurrency) waits for a restart. If the daemon cannot reread the file, the app says so.
- If the daemon stops, the app says so and runs new downloads itself. Retry or Resume on one of the daemon's cards
  asks the daemon again: when it answers, the app goes back to it (a download is never started twice).

Without the daemon, downloads run in the app ("Downloads run in this app") and stop when you quit it.

## When the queue finishes

![The When the queue finishes window with Shut down chosen, and the countdown with Cancel](images/desktop-when-done.png)

With the daemon, the bottom of the sidebar says what the daemon does once no download is left queued, scheduled,
running or paused: "When done: nothing", "When done: shut down (once)". **Change** opens the **When the queue
finishes** window, the same setting as `kget queue when-done`:

- **Nothing**, **Shut down the computer**, **Put the computer to sleep** or **Run a command**. A command is the
  program and its arguments on one line, split like the command line splits them; it runs without a shell (`$VAR`,
  `|` and `;` mean nothing) and is stopped after 10 minutes.
- **Every time the queue finishes** keeps the choice; otherwise it happens once and goes back to Nothing.

The daemon keeps the choice, so it happens even with the app closed, and after a daemon restart. Without the
daemon there is no such line: downloads that run in the app stop when it closes.

Shutdown and sleep wait 60 seconds first (by default). Meanwhile a bar on top of every tab says "Shutting down in 42 s"
(or "Going to sleep") with **Cancel**, and the app asks the system to draw attention to its window.
`kget queue when-done cancel` stops it too, and so does saving a new choice. When the action failed the last time (the
system refused, the command failed), pointing at the line in the sidebar says why; the daemon also writes it to
`daemon.log`.

## kget:// links

The Windows installer and the `.deb` register the `kget://` scheme, so links like
`kget://download?url=<percent-encoded link>` (and the older `kget://host/path`, read as `https://host/path`) open
KGet with the link in the URL field. The download starts only when you press Download.

## Known limits

- **Names in other scripts**: file names in Chinese, Japanese, Korean, Arabic, Hebrew, Thai and Hindi are drawn with a
  font of the system. On Linux, install one if they show as squares (such as `fonts-noto-cjk`). Arabic and Hebrew
  letters show from left to right and not joined; Hindi ones are not joined either.
- **Tray on Linux**: the icon needs a desktop with a system tray (KDE, Xfce, Cinnamon, MATE, Ubuntu's GNOME). Stock
  GNOME needs the AppIndicator extension. Without a tray, closing the window quits KGet.
- **Dragging links from a browser**: the window only receives files. Dragging a link from a web page does nothing,
  and on Wayland no drop reaches the app. Copy the link instead (with **Suggest copied links** on, the app offers
  it), or paste it with Ctrl+V.
- The AppImage and the plain executables do not register `kget://` links; the `.deb` and the Windows installer do.
