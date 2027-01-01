# Changelog

[English](CHANGELOG.md) | [Português](translations/CHANGELOG.pt-BR.md) | [Español](translations/CHANGELOG.es.md)

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0.html),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.11.0] - 2027-01-01

**Windows, installed with the `.msi`: close KGet before you update from 1.10.0.** The installer closes what is open
without asking. From 1.11.0 on, KGet refuses to update while another one is open and lists what to close.
Leia em português: [CHANGELOG.pt-BR](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.pt-BR.md).
Lee en español: [CHANGELOG.es](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.es.md).
Also in this version: a resumed download no longer ends as complete with part of the file missing, a torrent that gets
no data ends with an error instead of waiting forever, each recording of a live stream keeps a file of its own, more
cases in which KGet could touch the file of another program are fixed, and `kget --remux` copies a media file into
another container without re-encoding.

### Added
- **Privacy policy:** [PRIVACY.md](https://github.com/davimf721/KGet/blob/main/PRIVACY.md) says what KGet keeps on your
  computer, what it sends and to whom, and how to delete it. The winget package links to it.
- **Remux:** `kget --remux <format> <file>` copies a local media file into another container
  with ffmpeg, without re-encoding, keeping every video, audio and subtitle track. Data
  tracks, such as the timecode of a camera or phone `.mov`, are left out. It never writes
  over its own input, a failed or cancelled run (Ctrl+C) leaves existing files as they were
  and no partial file behind, and an `-O` name of another format than the one asked for is
  refused. For library users: `kget::remux_lossless` does the same, and
  `remux_lossless_until` can be cancelled.
  Contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#17](https://github.com/davimf721/KGet/pull/17)).
- **The time a torrent waits without data, in more places:** `kget queue add --torrent-stall-timeout <duration>`
  sets it for one job of the daemon, and `--via-daemon` now passes the option on (it was refused). The daemon's
  `submit` takes `torrent_stall_timeout_secs`, and so does the `download` tool of the MCP server. To choose it once
  for every torrent, set `"stall_timeout_secs"` (seconds) in the `torrent` section of `config.json`. The job's own
  time comes first, then `KGET_TORRENT_STALL_TIMEOUT`, then the configuration. `0` still waits forever, and without
  any of them the time is 10 minutes for a torrent that has nothing and 60 for one that has some data.

### Changed
- **Updating the Windows `.msi` installation asks you to close KGet first:** `kget update` and the app's **Update**
  button no longer start the installer while another `kget` or `kget-gui` of the same installation is open. The
  installer closed it without asking, and stopped the other programs of its terminal as a Ctrl+C does. Now KGet lists
  what to close, with the process IDs, and ends with an error (`update_in_use` with `--jsonl`). The daemon counts: stop
  it with `kget daemon stop` (the app stops its daemon itself). The browser extension does not: it starts KGet again.
  `winget upgrade` and a `.msi` that you open yourself do not go through KGet and still close whatever is open.
- **Resume verification:** continuing a `.part` with `-c` downloads its last 4 KB again and
  compares them with the file on disk; if the server's content changed, the download starts
  over. A `206` answer with a missing or unexpected `Content-Range` is never appended. Contributed by
  [yehia2amer](https://github.com/yehia2amer) ([#15](https://github.com/davimf721/KGet/pull/15)).
- **A torrent with no data no longer waits forever:** a torrent that got nothing for 10 minutes, or that stopped
  midway for 60 minutes, now ends with the error `torrent_stalled`, which says so and can be tried again. What was
  downloaded is kept, and trying again continues from there. `--torrent-stall-timeout <duration>` changes the time
  (`0` waits forever, as before); `KGET_TORRENT_STALL_TIMEOUT=<duration>` does it for every download, also in the
  daemon and the apps. In both, a number without a unit is minutes.
- `kget queue list` shows, under a running torrent, why it gets nothing and for how long, as the apps do.

### Fixed
- **A file of another program is no longer deleted by a wrong checksum:** with `--checksum`, `--checksum-url`, and
  `--sha256` in FTP and SFTP, the file already had its final name while it was checked. If another program put its own
  file there in the meantime and the checksum was wrong, KGet deleted that file. Now the download is checked while it
  is still a `.part` file and only gets its name if the checksum is right. A file it was to replace is not touched
  until then.
- **A file created at the last instant is no longer lost:** when another program created a file with the name of a
  download in the moment the download finished, KGet wrote over it. Now that file stays and the download gets a free
  name, such as `name (1)`. It applies to HTTP, turbo, FTP, SFTP and WebDAV. On disks that cannot rename in one step
  (exFAT and FAT32 on macOS), one case is left: a program that writes over the final name in the last instant loses
  its file.
- **A killed daemon no longer takes files of other programs for its own:** if `kget daemon` was killed while a download
  connected, and another program then put a file with that name in the folder, the restarted download replaced it, or
  continued a `.part` that was not its own. Now the daemon notes on the disk which file is the download's before it
  gets its name. A file of another program with the final name stays, and the download gets a free name. A `.part`
  that is not the download's is no longer continued: the download starts again, over it, as a new download does.
  One limit: on a FAT or exFAT disk on Linux, a `.part` is not known as the download's after the disk is mounted
  again (a power cut, for one), so that download starts again from zero.
  While a finished download takes the place of a file, that file is for a moment a hidden `.kget-<id>.swap` next to it.
  If KGet is killed right then, the hidden file can stay; the next download to that name removes it, or gives it a
  visible name back.
- **Pause and Resume of a live stream (yt-dlp):** each recording of a live stream now has a file of its own, with the
  second of its start in the name (`Title 2026-12-31 17_21_05.mp4`). Before, Resume in the same minute found the
  first recording and ended the job as completed, without recording anything more. What stays in the folder when a
  live stream is paused or cancelled: if yt-dlp and ffmpeg close the file within five seconds, a playable `.mp4`
  with its final name; otherwise a `.part`. Resume records from that moment into another file: what was broadcast
  in between is not recorded, and the earlier files are not touched. The history lists a paused recording with its
  file.
- **The list while a live stream is paused (macOS app and `kget-gui`):** a paused or cancelled recording shows the
  name and size of its file, and Resume clears them, because the next recording is another file. In the macOS app,
  "Remove and Delete File" while it records again deletes no file: the earlier recordings and the one in progress stay
  in the folder. It does not delete a stopped recording either, and says so. For library users of `kget::app`: the new
  `WorkerToGuiMessage::Saved` carries the path and size.
- **The end of a download in the macOS app, without the queue:** the last line from the engine could be lost when it
  ended, so the row missed the name of the saved file or the error message.
- **Open a live stream that was stopped (macOS app and `kget-gui`):** a paused or cancelled recording whose file is
  there has "Open" and "Show in Finder" ("Show in Folder" in `kget-gui`). Other stopped downloads do not: their file is
  not complete. In the macOS app, "Remove and Delete File" while it records, without the queue, now also says that the
  recording stayed, and the notice of a queue that is not available no longer hides that message. For library users of
  `kget::app`: `WorkerToGuiMessage::Saved` also carries `kept_existing`.
- **Resume in the macOS app, without the queue:** Resume right as the paused download ended could show it as cancelled
  and not start it again. Versions 1.9.0 to 1.10.0 have this defect.
- **A completed download's link could stay in the queue file until the daemon started again:** the queue removes the
  secrets of a link when its download completes, but an older copy of that row could stay in unused space of
  `jobs.db`. Only the next start of the daemon removed it. The file is now rewritten when the queue has nothing left
  to do and when the daemon stops. The file was always readable only by its owner.
- **A resumed download could end as complete with part of the file missing:** with a server that does not say the
  size of the file when it answers a resume, and that sends less than what was asked for, `kget -c` took the end of
  that answer for the end of the file. It now asks for the rest, piece by piece, until the server says there is no
  more. A server that sends a file of known size in pieces no longer runs out of attempts either. If such a server
  refuses that last request (a link that works once, for example), the download ends with its error and the
  `.part` is kept: an error is not taken for the end of the file.
- **Desktop app, Rules & Tags:** the folder of a rule no longer has an empty square before it; the line now reads
  `folder=ISOs tags=linux`.
- **A cancelled app update no longer asks for the new version:** if you cancelled while the desktop app was still
  getting the list of checksums, KGet requested the new version and only then stopped. Now it stops before that
  request. Nothing was installed in either case.
- **Cancelling a video stops its ffmpeg too:** when yt-dlp downloaded through ffmpeg (a live stream, for one),
  cancelling or pausing stopped only yt-dlp. ffmpeg went on downloading, the job was shown as cancelled, and
  `kget`, Resume and quitting the app waited until ffmpeg ended by itself. Now yt-dlp and everything it started are
  stopped together, also when the daemon stops or the app is closed. On macOS and Linux they are first asked to stop,
  so that ffmpeg closes its file, and stopped at once after five seconds.
- **yt-dlp on Windows:** KGet also looks for yt-dlp and ffmpeg in the folders of winget, Scoop, Chocolatey, pipx and
  `pip --user`, and no longer in macOS folders. When yt-dlp is missing, the message says how to install it on your
  system instead of always suggesting `brew`.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#167](https://github.com/davimf721/KGet/pull/167)).

### Security
- **Linux, safer connection to the desktop:** another program of the same user could cut KGet off from D-Bus, the
  channel it uses for saved passwords, notifications, the tray icon and screen readers, or make the desktop app use a
  lot of memory (RUSTSEC-2026-0740, RUSTSEC-2026-0741). KGet now uses fixed versions of the `zbus` and `zvariant`
  libraries. They also bring the fix for RUSTSEC-2026-0724 that the tray icon and the screen reader support still
  waited for. The flaw gave no access to files or passwords, and macOS and Windows were not affected.
- **Linux, newer `zbus`:** the library that KGet uses to talk to the desktop had a flaw that could make a program stop
  answering it (RUSTSEC-2026-0752). In KGet that could only affect the tray icon and the screen reader support of the
  desktop app, and we know of no case. Fixed versions are now used; macOS and Windows were not affected.

### Developer
- **Desktop app guide:** `docs/DESKTOP.md` and its translations now show the screens they describe, taken from 1.10.0.
- **Tests never touch your own KGet:** some tests of versions up to 1.10.0 opened the real history of the computer
  they ran on, and could remove secrets from the links saved there. Now each test has a temporary configuration, and
  KGet stops with a message if `KGET_TEST` is set and `KGET_CONFIG_DIR` is not. This includes `cargo run` in this
  repository: set `KGET_CONFIG_DIR` to a directory for tests. `run-tests.sh` creates one.
- **macOS app tests:** the helper processes of the tests end by themselves when a run is interrupted, and every test
  class uses a configuration folder of its own.
- **No withdrawn dependencies:** seven packages were at versions that their authors withdrew from crates.io (`serde`,
  `serde_core`, `serde_derive`, `async-executor`, `clipboard-win`, `owned_ttf_parser` and `pin-project-lite`). They are
  now at fixed versions. The one in `async-executor`, used by the Linux desktop app, could in rare cases use memory
  already freed when a D-Bus connection closed.

### Upgrade notes
- **Windows, installed with the `.msi` or winget: close everything before this update.** The update from 1.10.0 is still
  done by 1.10.0, which does not check what is open. Wait for your downloads or pause them, quit the desktop app, close
  any `kget` in a terminal and run `kget daemon stop`. Otherwise the installer closes them, and other programs in the
  same terminal as a `kget` can be stopped too, as with Ctrl+C. If you update from the app's own window, leave only
  that window open.
- **Torrents that get no data now end with an error:** after 10 minutes with nothing, or 60 minutes stopped midway. What
  was downloaded stays, and trying again continues from there. To wait forever, as before, put
  `"stall_timeout_secs": 0` in the `torrent` section of `config.json`, or use `--torrent-stall-timeout 0` for one
  download.
- **Check files that you resumed with `kget -c`:** with a server that does not say the size of the file when it answers
  a resume, and sends less than what was asked for, earlier versions could save an incomplete file as complete. This is
  rare, and this version cannot repair those files. If one does not open, or its checksum is wrong, download it again.
- **The daemon:** if it was running during the update, restart it (`kget daemon stop`, then `kget daemon`) so that it
  uses the new version.
- **Library (breaking):** three structs have a new public field: `DownloadJob` and `SubmitParams` have
  `torrent_stall_timeout_secs`, and `TorrentConfig` has `stall_timeout_secs`. Code that builds one of them with a
  struct literal that names every field no longer compiles: add the field, or end the literal with
  `..Default::default()`. Code that starts from `DownloadJob::new(url)`, `SubmitParams::new(url)` or
  `TorrentConfig::default()` and changes fields needs no change. Saved configurations and JSON clients of the
  daemon are not affected: the three fields are optional.

## [1.10.0] - 2026-12-27

**Read this before updating.** The first time KGet 1.10.0 opens the history, it removes secrets such as `?token=...`
from the links that are already saved there. **This cannot be undone.** To keep those links, quit KGet and put the line
`"privacy": {"hide_link_secrets": false}` in `config.json` before you update; where that file is, and the other steps,
are in the Upgrade notes below. KGet 1.9 has no command for this.
Leia em português: [CHANGELOG.pt-BR](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.pt-BR.md).
Lee en español: [CHANGELOG.es](https://github.com/davimf721/KGet/blob/main/translations/CHANGELOG.es.md).
**1.10.0 also fixes a loss of files that affects versions 1.8.0 to 1.9.3:** a download in the background queue could
replace another file with the same name, or mix with it. The Upgrade notes say which files to check.
Also new: the apps for macOS, Windows and Linux update themselves from their own window, downloads in the macOS app go
on with the window closed, links with a pattern and the content of a ZIP are shown before the download, and torrents
no longer stay at 0% in silence.

### Added
- **List the URLs of a pattern:** `kget --expand-url "https://example.com/f[01-10].zip"` prints
  the URLs that `--glob` would download, without downloading. With `--jsonl` it is one
  `url_list` event with the path of each file, for apps that use the CLI. In the library,
  `expand_url_jobs` returns the downloads and `UrlPatternError` says what is wrong. Based on
  the `--glob` patterns contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **macOS app, one set of settings:** the download folder, the speed limit and the yt-dlp path chosen
  in Settings are now saved in `config.json` too, so the download queue and the browser extension use
  them. The speed limit is shared by all downloads in the queue. If the queue cannot save in the chosen
  folder yet, Settings says so and offers to restart it; its downloads pause and go on.
- **URL patterns in the daemon queue:** `kget queue add --glob "https://example.com/f[01-10].zip"`
  and `kget --glob --via-daemon` queue one job per URL. `-O` is then the folder, and no file is
  replaced. Uses the `--glob` patterns contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **MCP server:** the new read-only tool `preview_zip` lists the files of a ZIP, from a URL or from a
  file inside the allowed folder, without downloading it. `download` takes `auto_referer`. The ZIP
  preview and the automatic `Referer` were contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16), [#13](https://github.com/davimf721/KGet/pull/13)).
- **Desktop app (Windows and Linux): see what is inside a ZIP before downloading it.** For an `http` or `https` link
  to a `.zip`, **Show Files…** lists the name and size of each file and the total. Based on the ZIP preview
  contributed by [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).
- **macOS app, automatic `Referer`:** Settings > Downloads > Privacy has a switch to turn it off, for the
  downloads of the app and of the daemon. `kget config set optimization.auto_referer false` does the same.
  The automatic `Referer` was contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **macOS app: see what is inside a ZIP before downloading it.** For an `http` or `https` link to
  a `.zip`, the New Download window has **Show Files…**, with the name and size of each file and
  the total. Based on the ZIP preview contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#16](https://github.com/davimf721/KGet/pull/16)).
- **Terminal UI:** a URL pattern such as `f[01-10].zip` or `{a,b}.zip` shows how many links it adds
  and asks first. `z` lists the files inside the selected ZIP without downloading it; Tab does the
  same for the link being typed. Both build on work contributed by
  [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14),
  [#16](https://github.com/davimf721/KGet/pull/16)).
- **macOS app, download queue:** the app now shows the queue of the background daemon, with downloads added by
  `kget queue add` or the browser extension, and can pause, resume, cancel and remove them. They go on with the
  window closed, and the menu bar icon shows how many are running. If the queue stops or does not start, the app
  says why and offers to start it.
- **macOS app, Delete File Also** never deletes a file that was already there before the download, which then
  downloaded nothing.
- **Desktop app (Windows and Linux), automatic Referer:** Settings has a **Send Referer automatically** switch, on by
  default. The automatic `Referer` was contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **macOS app, updates:** KGet now updates itself. It looks for a new version once a day, or with KGet > Check for
  Updates..., and after a click on Update it downloads the new version, checks it and asks to restart. Active downloads
  pause and continue in the new version; if anything fails, the current version stays. Settings > General turns the
  daily check off.
- **Desktop app (Windows and Linux): update KGet from its own window.** The notice of a new version has an **Update**
  button: the new version is downloaded and checked while you go on using KGet, and **Restart to Update** puts it in
  place and opens it. When something else updates KGet, such as the AUR, **How to Update** shows the command.
- **macOS app, links with a pattern:** a link such as `https://example.com/f[01-10].zip` opens New Download, which
  shows how many files it stands for and their list; Download adds them all to the queue. A switch downloads the
  link exactly as written. The patterns were contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **Desktop app (Windows and Linux), links with a pattern:** a link such as `https://example.com/f[01-10].zip` shows
  how many files it stands for and their list before anything starts; Download adds them all. A box downloads the
  link exactly as written. The patterns were contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#14](https://github.com/davimf721/KGet/pull/14)).
- **`kget config set KEY VALUE`** saves `daemon.download_dir`, `ytdlp_path` or `bandwidth.limit` in
  `config.json`, keeps the rest of the file and tells the running daemon. With `--json` it prints one
  line that says whether the daemon follows or needs a restart.
- **Speed limit for the whole queue:** `bandwidth.limit` holds while no time-of-day profile is in
  force and metered mode is off. Running downloads follow a change at once.
- **Repeat a completed download:** programs that use the daemon can ask it (`repeat`) to download a completed
  job again with the same options and headers. The first file is kept and the new one becomes
  `name (1)`; with `replace: true` the new file takes its place once it is complete.
- **Download Again in the macOS app:** right-click a completed download of the queue. For an ordinary file the
  item is **Download Again and Replace File**, and the new file takes the place of the first one only once it is
  complete. For a video, a torrent or an AI model it is **Download Again**; a video that is still in the folder is
  not downloaded twice. If the item is not there after an update, restart the queue when the app offers it.
- **macOS app, quitting with downloads in progress:** the app now asks what to do: continue in the
  background, pause them, or not quit. With nothing downloading, it quits at once. While links are still
  being added to the queue, it shows how many are left and how many are lost by quitting now. Downloads
  that run in the app itself stop, and go on when KGet opens again;
  the question says when one needs its link added again, because sign-in details are not kept.
- **macOS app, the download queue service:** Settings and the menu bar panel show whether the background service
  runs, its version and whether another program started it, with a **Restart Queue** button. Downloads pause and then
  go on. After an update of the app, a service still on the old version restarts by itself when the app started it and
  nothing is downloading; otherwise KGet offers to restart it. If another program started it, KGet asks first.
- **macOS app, after an update:** the first time a new version opens, the window says so once, with **What's New**. In
  Settings > Downloads, the options for archives and ISO files are now together in **After Download**, and long paths
  no longer cut the buttons next to them.
- **Apps say why a torrent stands still:** after 15 seconds without data, the card in the Mac app and in the
  Windows/Linux app names the reason and for how long (no peers found, no peer can be reached, waiting for a peer), and
  no longer keeps the last speed on screen. Diagnosed by [Zaick99](https://github.com/Zaick99).

### Changed
- **Desktop app (Windows and Linux):** button names now match the macOS app (**Show in Folder**, **Download Again**,
  **Copy Error**), **History** is in the Library section of the sidebar, and small text is easier to read in the light
  theme.
- **ZIP previews can be cancelled:** the new library function `preview_zip` stops at once when
  its cancel flag is set, even if the server is not answering. Based on the preview contributed
  by [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).
- **macOS app, downloads go to the queue:** a download started in the app now goes to the queue of the background
  daemon, with turbo, SHA-256, extraction, video quality and torrents as before. Three run at a time (you can change
  that), and they go on with the window closed. The list and the progress are there when the app opens again. If the
  file name is taken, the new file is saved as `name (1)`.
- If the queue does not start, cannot save in the chosen folder, or was started by a `kget` without torrent support,
  the app downloads by itself as before and says why.
- **Desktop app (Windows and Linux):** without the daemon, the app runs 8 downloads at a time and the others wait as
  Queued. Before, all of them ran at once.
- **macOS app, links on the screen:** the download list, the history and the clipboard notice show links without the
  user name and password, and **Copy URL** copies them that way. The text fields still show what you type.
- **Long lists go to the daemon much faster:** a pattern of 1,000 links in the terminal UI joins the
  queue in a few seconds, instead of more than a minute, and each new link no longer takes longer
  than the last. In our test on a Mac, 10,000 links took about 15 seconds.
- **A download that could not be checked says so:** when the file of `--checksum-url` cannot be read, the
  error now tells what became of the download: kept but not checked, or discarded because the file that
  was there before came back. It used to stay in the folder without a word.
- **macOS app:** the same names as in the Windows and Linux app (**Retry**, **Download Again**, **Remove**), sizes use
  the same base as speeds (1 KB is 1024 bytes), so Finder shows slightly larger numbers, and a queue that does not
  work is shown before the news of a version, which leaves more room for the list.

### Fixed
- **Desktop app (Windows and Linux):** file names in Chinese, Japanese, Korean, Arabic and other scripts no longer show
  as squares; they are drawn with a font of the system. A few icons that were squares too are gone.
- **Desktop app (Windows and Linux):** the filters of the history are wide enough to read, its times are in your time
  zone, and long names no longer run over the status. The login window is no longer as high as the app, the button that
  takes back a shutdown is always in sight, and names of magnet links show spaces and not "+".
- **`--glob` and `--batch` with many URLs ending in the same name** start at once; choosing the
  names took longer with every URL. On macOS and Windows, names that differ only in case no
  longer share a file.
- **`--preview-zip` on servers that need a `Referer`:** it now sends the same automatic `Referer`
  as downloads (`optimization.auto_referer`; off with `--no-auto-referer`). The automatic
  `Referer` was contributed by [yehia2amer](https://github.com/yehia2amer)
  ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Two queued downloads with the same file name** no longer write to the same file in the daemon
  when smart rules are on, or when the names differ only in case.
- **macOS app, Delete File Also** deletes only the file that download saved. Before, a download that had not finished
  could delete an older file with the same name.
- **`kget update` keeps the desktop app and the features you chose.** A `kget-gui` copied by hand
  is recognized as the desktop app, so its update is the new `kget-gui`, not the command-line
  `kget`. After `cargo install`, the update keeps the features KGet was installed with, such as
  `gui` or `torrent-native`.
- **Desktop app (Windows and Linux), content cut at the right edge:** the URL panel was wider than the window at any
  size, so **Download** and the SHA256 field were cut, and **Tags** disappeared in a narrow window. The panel now
  fits, and its options go to a second line when needed. With no downloads, the message is in the middle again and
  shows all five kinds of link. In a download card, a long name no longer goes under the buttons
  ([#100](https://github.com/davimf721/KGet/issues/100)).
- **macOS app, repeated link:** adding a link with a password again while it is still downloading no longer starts a
  second download.
- **A failed checksum no longer costs the file being replaced:** when a download replaces a file and
  its checksum does not match, or the checksum file cannot be read, the first file comes back, also
  when only the server gives the file name. It was lost before.
- **Downloads with the same name:** two links ending in the same file name, added to the terminal UI
  or the desktop app before the first one finished, wrote to the same file. The second one now gets
  a free name (`name (1).ext`), as in the daemon.
- **One folder written in two ways:** the same happened, also in the daemon, when one download used
  a folder and the other a symbolic link to it. The first one ended with the content of the other.
- **Sidebar in a small window (desktop app, Windows and Linux):** at the smallest window size, Rules & Tags and
  Settings were under the theme button and the options below it. The sections now come closer together, and scroll
  when they still do not fit.
- **`--max-peers` did nothing with the built-in torrent client:** it now limits the peers of each torrent. Without it
  the limit stays at 128. The `max_peers` of 50 that older versions saved in `config.json` is not taken for a choice.
- **Torrent peers over IPv6:** the built-in client now accepts connections over IPv6 too, not only IPv4.
- **Magnet links that stay at 0%:** a peer that was busy when KGet asked for the file list was never asked again, and
  the download waited for good. KGet now asks again, up to four times, and after 5 minutes without an answer it ends
  with a clear error. Contributed by [Zaick99](https://github.com/Zaick99).
- **Two torrents at the same time:** every torrent wanted port 6881, so the second one failed. KGet now takes the first
  free port from 6881 to 6889, then any free one. A port you chose in the settings is still the only one used.
  Contributed by [Zaick99](https://github.com/Zaick99).
- **Torrents that stop and never go on:** when a peer stopped sending in the middle, or answered later than 10 seconds,
  the download could stay at 0 B/s. KGet now waits longer for a peer's turn, connects again when that is safe, and
  says why it is waiting (`stall` in the `torrent_stats` event of `--jsonl`, and in the terminal UI). Diagnosed by
  [Zaick99](https://github.com/Zaick99).
- **macOS app, name of the file:** when a download starts with another file name, such as
  `file (1).zip`, because its own is taken, the list shows the right file at once. It could
  show the file of the other download until the new one paused or finished.
- **macOS app:** Esc in the question about removing a download now only cancels; it could take the download off the
  list. A long error can be read whole (point at it), selected and copied (**Copy Error** in the menu), the menu bar
  panel shows the progress of a checksum, and a failed download in the history no longer says "Zero KB".
- **A download could replace the file of another one, in versions 1.8.0 to 1.9.3 too:** it happened in the background
  queue with two links that have the same file name: pause the first one, let the second finish, and resume the first,
  which was written over the file of the second. If you did this, check those files. Now a paused download keeps its
  name, two programs that add downloads at the same moment never get the same one, and an HTTP, FTP, SFTP or WebDAV
  download leaves the file that is already there alone, unless it is its own or replacing it was asked for. In a queue
  saved by an older version, a download that finds a file with its name on the disk gets a new name. A rare case is
  left for 1.10.1: a file that another program creates with the same name almost at the instant KGet gives the
  download its final name is still replaced. So may be one written there after the download started, if the background
  service is killed while the download is still connecting.
- **With a smart rule that chooses the folder, a turbo, FTP or SFTP download could replace a file that was already
  there, in versions 1.8.0 to 1.9.3 too:** it happened in the background queue, with no pause or failure, when that
  folder had a file with the same name. With a wrong checksum, the old file could be deleted. If you use rules that
  choose the folder, check those files. Now the download gets a free name, such as `file (1).zip`, as a simple HTTP
  download already did. The same goes for a duplicate saved as a link, and for library users who ask for
  `OverwritePolicy::Rename`.
- **Two downloads with the same file name at the same time could mix their data, in versions 1.8.0 to 1.9.3 too:** it
  happened in the background queue, with a smart rule that chooses the folder and simple HTTP downloads: both wrote to
  one partial file, so one ended as completed with the wrong content and the other failed. If you did this, download
  those files again. Now the queue reserves the name before anything is written, also when the server gives it.
- **An FTP or SFTP file could get data of another one, in versions 1.8.0 to 1.9.3 too:** when a download was cancelled
  or failed half way, another one with the same file name, from another server, could go on from its partial file and
  end as completed with the wrong content. It happened if the second one was paused, or the background service
  restarted, before it started; with a smart rule that chooses the folder, it could happen with no pause at all. If
  this may have happened to you, compare the checksum of the file with the one the site publishes, or download it
  again. A download that wrote nothing yet now always starts from the beginning, and a cancelled or failed one keeps
  its name while its partial file is there.

### Security
- **Hide secrets in links, in the apps:** a setting in **Privacy**, on by default. A download whose link was saved
  without its secret is marked in the history, and **Download Again** says why it needs the link and offers **Paste
  Link**. After the update, the apps say once how many old links were cleaned. Turning the setting on asks first,
  because it cleans the saved links right away, with no way back.
- **Secrets in links are hidden everywhere:** KGet shows and records `***` in place of a token, signature, key or
  password in a link (`?token=...`, `?X-Amz-Signature=...`) in messages, `--jsonl` events, logs, titles and the
  history. The download uses the whole link. A link saved this way cannot be downloaded again from the history, for
  your safety: KGet says so, and you copy the link from the site again. The setting is
  `privacy.hide_link_secrets`, on by default.
- **Passwords typed in the interactive mode are not saved:** `repl_history.txt`, the commands for the arrow keys, no
  longer keeps the password or the secret of a link.
- **Linux, D-Bus:** with a malformed D-Bus message, another program of the same user could cut KGet off from the
  passwords saved in the system, and the desktop app from its notifications (RUSTSEC-2026-0724). Both now use a fixed
  version of the `zbus` library. The tray icon and the screen reader support of the desktop app still wait for one.

### Developer
- **CI no longer downloads the winget and Scoop schemas to check the manifests:** they are in `packaging/schemas/`,
  so an outage of GitHub's file server does not fail the job. `scripts/package-schemas.sh` checks and updates them.
- The contract in `tests/contract/` has the events, fields and error codes new in this version, and the tests now fail
  when an event or a field is added to `--jsonl` or to a job without being listed there.
- `mobile/ios/run-device.sh`: builds the small iPhone app of the bindings, installs it on an iPhone connected
  by cable, with a free Apple ID, and says in Portuguese what is missing. Now with an Xcode project.
- `mobile/ios`: the smallest iPhone app over the `kget-ffi` bindings, with a script that builds it, downloads
  a file in the iOS simulator and compares it. Its README lists what the bindings still lack for a real app.
- Contract tests for `--jsonl` and the daemon: removing, renaming or changing the type of a field or method that the
  apps use now fails the tests; adding one does not. The list is in `tests/contract/`.
- The daemon's `version` answer has a new field, `torrent_native`.
- **JSONL and daemon:** the `saved` event and a job in the daemon's answers have a new field, `kept_existing`: true
  when the file was there before the job, which downloaded nothing.
- CI runs the unit tests of the `torrent-native` feature, and fails if one of them opens something with the system.
- **Updating an open desktop app on Windows and Linux:** `kget::app_update` now works on every
  system. `support()` says whether the app can update this installation or which command to show,
  `start()` runs the update with the same events as on macOS, and `last_result()` tells the app
  that opens next how it ended. New `error` codes: `update_no_permission`, `update_bad_checksum`
  and `update_no_pkexec`.
- `release.sh` stops when `SECURITY.md` does not list the version about to ship as supported.
- Contract tests for the messages between the browser extension and `kget native-host`; the tests of the extension
  use the same list, in `tests/contract/native-host-v1.json`.

### Upgrade notes
- **Read before updating: old links in the history are cleaned, and there is no way back.** The first time this
  version opens the history, it removes the secrets (tokens, signatures, keys, passwords) from the links that are
  already saved: in `history.db`, `history.json.bak`, `history.json.corrupt`, the daemon's completed downloads and its
  log, and the commands typed in the interactive mode (`repl_history.txt`). The reason is that whoever reads those
  files could use the links. An old item whose link needs its secret can no longer be downloaded again from the
  history. No copy is kept, because it would have the secrets. KGet tells you once how many links it cleaned.
  **Downloads that failed or were cancelled are cleaned too**, if they are only in the history: finish them before
  updating, or copy their links. Links without a secret and downloads still in a queue are not touched.
- **To keep the old links, turn this off before updating.** Quit KGet, stop the daemon (`kget daemon stop`), and put
  `"privacy": {"hide_link_secrets": false}` inside the outer braces of `config.json`, with a comma before the next
  setting (without it, KGet ignores the whole file). The file is `~/Library/Application Support/kget/config.json` on
  macOS, `~/.config/kget/config.json` on Linux and `%APPDATA%\kget\config.json` on Windows; if there is none, create it
  with `{"privacy": {"hide_link_secrets": false}}`. Copy the names exactly; if KGet finds a similar name, or this one in
  the wrong place, it cleans nothing until you correct it. Then update right away: KGet 1.9 does not know this setting,
  and `--save-config` or `config set` in its interactive mode write the file without it. After updating,
  `kget config set privacy.hide_link_secrets false` does the same, but only for new links.
- **Check your files if you used the background queue in 1.8.0 to 1.9.3.** In the cases below, a file could be
  lost or end with the wrong content, and KGet did not say so:
  - **Rules that choose the folder:** a turbo, FTP or SFTP download could replace a file with the same name that was
    already in that folder, even one that did not come from KGet. With a wrong checksum, the old file could be deleted.
  - **Rules that choose the folder, two downloads at once:** two simple HTTP downloads with the same file name could mix
    their data. One ended as completed with the wrong content, and the other failed.
  - **A paused download:** when resumed, it could replace the finished file of another with the same file name.
  - **An FTP or SFTP download:** it could go on from the partial file of another with the same file name that was
    cancelled or failed, and end as completed with the wrong content. It happened if the download was paused, or the
    background service restarted, before it started. With rules that choose the folder, it could happen with no pause
    at all.

  This version fixes all of them, but cannot bring back or repair those files. To check a file, compare its checksum
  with the one the site publishes, if there is one; if there is none, or it does not match, download the file again. A
  file that was replaced can only come from a new download or a backup. Two rare cases are left for 1.10.1. A file with
  the same name can still be replaced if another program creates it almost at the instant KGet gives the download its
  final name, or if it is written there after the download started and the background service is killed while the
  download is still connecting. The details are under Fixed.
- **Rules that run a command:** `{url}` now has `***` in place of the secret of a link. A script that used it to
  download the file again needs the link from somewhere else, or this setting off.
- **Desktop apps:** 1.9.3 cannot update itself from its own window yet, so install this version once by hand. On macOS,
  download the DMG and drag KGet to Applications. On Windows and Linux, download the file for your system, or run
  `kget update`. The next versions come from the window of the app.
- **Daemon:** if you use `kget daemon`, restart it after updating: `kget daemon stop`, then `kget daemon`. A daemon that
  still runs 1.9 goes on saving whole links in the history.
- **Library (breaking):** `Config`, `TorrentConfig`, `BandwidthConfig`, `TorrentStats`, `JobInfo`, `HistoryEntry` and
  `cli::DoctorBandwidth` have new public fields, and so does `JsonEvent::Saved` (`kept_existing`). The one of `JobInfo`
  that says which file a job may replace is `replaces`; use `None` when you build it by hand. Code that builds one of
  them field by field, or matches `Saved` without `..`, no longer compiles. `KgetError` has a new variant,
  `LinkSecretRemoved`, and so does `UpdateEvent`, `UpdateReady`: a `match` on them without a `_` arm no longer compiles
  either.

## [1.9.3] - 2026-12-26

**Security update: everyone should update.** It fixes two flaws, described under Security below:
KGet showed and saved the password of a URL such as `https://user:password@host/file` (if you used one, change that
password), and with `--hf-cache` a malicious server could create or delete files outside the cache.
On Windows with Scoop, coming from 1.9.1 or 1.9.2, run `scoop update kget` instead of `kget update`.
If you use `kget daemon`, restart it after updating: `kget daemon stop`, then `kget daemon`.

### Fixed
- **`kget update` with Scoop:** started from PowerShell 7, it said that the update went on in a new window, but Scoop
  stopped there with "Hash check failed!" and the old version stayed. In 1.9.1 and 1.9.2, run `scoop update kget`
  instead.
- **Desktop app (Linux and Windows):** a long file or folder name with accents, or in another
  alphabet, could crash the window. Names are now cut between characters.
- **Interactive mode:** an unknown command such as `não`, or Tab after a no-break space, no longer
  ends `kget --interactive` with a crash.
- **Hugging Face:** a revision name in another alphabet no longer crashes a download,
  and in the library `HfRef::parse` returns an error for such text instead of a panic.
- **Daemon:** an error message with a link right after a curly quote or an accented letter stopped
  the daemon from saving its queue, and later downloads were lost if it was killed.

### Security
- **Passwords in URLs were shown and saved:** the user name and password of a URL such as
  `https://user:password@host/file` were repeated in error messages (a refused login, for example), on the terminal,
  in `--jsonl`, in the errors of the daemon and of the download history, in the `.kget` file of a partial download,
  and in the progress the MCP server sends to an AI agent. They are now left out of all of these. This affects you
  only if you typed a password inside a URL.
- **What this version cleans:** the download history (`history.db`) the first time it is opened, and the completed
  downloads of the daemon's queue (`jobs.db`) when the daemon starts.
- **What it cannot clean:** saved logs and terminal output, the history of your shell, backups, a damaged history kept
  as `history.db.corrupt`, and what an AI agent already received. The `.kget` file of an old partial download is
  cleaned only when the download is resumed; if you gave up on it, delete the `.part` and `.kget` files. Queued,
  paused, failed and cancelled jobs keep the password in `jobs.db`, because they need it to start again;
  `kget queue cancel <id>` (if it has not ended) and `kget queue remove <id>` delete it. If a password of yours was in
  a URL, change it.
- **Old `daemon.log` and `daemon.log.1`:** they can hold passwords too, and this version does not clean them. If you
  used a password in a URL with the daemon, stop it, delete both files and change the password.
- **Unfinished downloads of the desktop app (Linux and Windows):** the names and error texts saved in
  `gui-downloads.json` by 1.9.0 to 1.9.2 can hold a password. They are cleaned when the window opens while the daemon
  is not running.
- **`--hf-cache` with a malicious server:** KGet used the commit id sent by the Hugging Face server as a folder name
  without checking it. A malicious server could make KGet create or delete files outside the cache and, on Windows or
  on a file system without symbolic links, write a file with content of its choice. This affects 1.8.0 to 1.9.2, only
  with `--hf-cache` (or `hf_cache` in the daemon and the library), and matters most if `HF_ENDPOINT` or
  `KGET_HF_ENDPOINT` points to a mirror you do not control. The id must now be a real commit id.

### Developer
- CI runs a real `kget update` on Windows: from 1.9.1 to the latest release, for a standalone `kget.exe`, the `.msi`
  and Scoop, both with the published 1.9.1 and with the code of the pull request.

## [1.9.2] - 2026-12-25

### Added
- **Automatic `Referer`:** HTTP and HTTPS file downloads send the URL's origin
  (`scheme://host[:port]/`) as `Referer`, for mirrors that reject requests without one. A
  `Referer` given with `-H` wins; `--no-auto-referer` or `optimization.auto_referer: false`
  turns it off.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#13](https://github.com/davimf721/KGet/pull/13)).
- **Browser extension, media detection:** off by default. When turned on (and access to sites
  granted), the popup lists the page's video and audio files with a Download button that sends
  the page as referrer. `blob:` streams are not listed.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#19](https://github.com/davimf721/KGet/pull/19)).
- **URL patterns:** with `--glob`, `[01-10]`, `[a-z]`, `[1-9:2]` and `{us,eu}` in http, https,
  ftp and sftp URLs expand into several downloads, also in `--batch` files. More than 10000
  URLs is an error before anything is downloaded; `\[` and `\{` stand for literal brackets.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#14](https://github.com/davimf721/KGet/pull/14)).
- **ZIP preview:** `kget --preview-zip <URL|file>` lists the files of a ZIP archive, ZIP64
  included, by reading only its central directory (HTTP `Range` requests for remote files).
  With `--jsonl` it prints one `zip_preview` event.
  Contributed by [yehia2amer](https://github.com/yehia2amer) ([#16](https://github.com/davimf721/KGet/pull/16)).

### Changed
- **`kget update` asks before replacing a standalone binary:** a `kget` copied by hand is only
  replaced after a confirmation in the terminal. `--yes` (`-y`) skips the question; without a
  terminal, or with `--jsonl`, nothing is replaced unless `--yes` is given.

### Fixed
- **Torrent progress no longer shows 100% while the files are being checked:** the bar, the
  `--jsonl` events and the `PROGRESS:` line stay at 0% with the status "Checking files..."
  until the download starts. In the desktop app the bar could stay at 100% to the end.
- **Clear error when `-O` is an existing file and there are several URLs** (`--glob`,
  `--batch`): it names the file and says that `-O` is a folder there.
- **`--preview-zip` with servers that answer 416 or 304:** small files on servers such as
  WEBrick, which refuse a range longer than the file, are listed too.
- **Browser extension, media detection:** the popup reads the list of detected media when it opens and when the list
  changes, no longer at every progress event of a download. A detection script registered by another version of the
  extension is now replaced.
- **Browser extension:** the popup reconnects when the browser stops the extension's background script.

### Security
- **A redirect no longer reveals the previous URL:** when a server sent a download to another
  host, that host received the whole previous URL as `Referer`, even with a token in its query.
  It now gets at most the origin (`scheme://host[:port]/`), also for a `Referer` given with
  `-H`, and nothing when the redirect goes from `https` to `http`.

### Developer
- The release workflow updates the Scoop bucket (`davimf721/scoop-kget`) by itself after the GitHub release, like the
  Homebrew tap. It needs the `SCOOP_BUCKET_TOKEN` secret (see `packaging/README.md`); without it, the step is skipped
  with a warning.
- CI and the release workflow pull their Ubuntu 22.04 and Arch Linux containers from `mirror.gcr.io`, Google's cache of
  Docker Hub (same digests), instead of `public.ecr.aws`, whose quota for anonymous downloads made jobs fail with
  "Data limit exceeded".

## [1.9.1] - 2026-12-18

### Added
- **`kget update`:** updates KGet the way it was installed. Homebrew, Scoop and `cargo install` run their own
  upgrade; winget is used when it has the package, else the `.msi` is downloaded and started; the `.deb` is installed
  with `sudo apt-get`; an AppImage, the macOS app and a binary copied by hand are replaced in place, and the old
  version is removed. Every downloaded file is checked against the release's `SHA256SUMS` first. `kget update --check`
  only shows what it would do; `--jsonl` prints events. A copy it did not install (a build in `target/`, Nix, an rpm
  package, a global Scoop install, a `kget` inside another program's AppImage or app) is left alone, with what to run
  instead.
- **Install on Windows with Scoop:** `scoop bucket add kget https://github.com/davimf721/scoop-kget`, then
  `scoop install kget`, installs the `kget` command and the desktop app (Start menu, under Scoop Apps). It does not
  register `kget://` links. A winget package (`winget install davimf721.KGet`, the MSI with `kget://` links) is in
  review at microsoft/winget-pkgs#509773.

### Changed
- **Torrent file selection:** the README and the desktop guide explain why a file left out with `--select` (or
  **Choose files...**) can still appear with its full size: the piece it shares with a chosen file is written into it.
  It takes only that piece of disk space on APFS, ext4, Btrfs and NTFS, and its full size on exFAT, FAT32 or HFS+.

### Fixed
- **Videos from the macOS app:** opened from the Finder, the app found yt-dlp but not ffmpeg, so a video came as
  two files (picture and sound) and KGet reported a file that did not exist. KGet now finds ffmpeg next to yt-dlp
  and in the same places as yt-dlp, and passes it on. Without ffmpeg it downloads a format that comes as one file,
  says so, and `kget --doctor` shows where ffmpeg is. A download that reports a missing file now fails with the
  reason.
- **Scoop install note:** it said the browser extension uses `kget://` links. The extension uses native messaging;
  the note now says to run `kget native-host install` for it.
- **Torrents:** the built-in client could say "Download complete" before downloading anything, right after it checked
  the files already on disk, leaving the chosen files empty. A torrent now counts as done only when librqbit is past
  that check and the chosen files are complete.

## [1.9.0] - 2026-12-17

### Added
- **Desktop app for Linux and Windows in every release:** `kget-<version>-linux-x64-gui` (with a `.tar.gz`) and
  `kget-<version>-windows-x64-gui.exe` (with a `.zip`). It is a separate `kget-gui` executable, so the CLI downloads
  stay the same size. On Windows it opens without a console window. The Linux build runs on Ubuntu 22.04, Debian 12
  or newer (x86_64, X11 or Wayland); its folder picker uses xdg-desktop-portal (or `zenity`), and its error dialogs need
  `zenity`.
- `kget-gui <url>` opens with the URL already filled in, which also covers dropping a file on the app. Startup errors,
  including a bad argument, appear in a dialog.
- Building with `--features gui` now also produces `kget-gui`; `kget --gui` keeps working.
- **Windows installer:** `KGet-<version>-windows-x64.msi` installs KGet into Program Files with a Start menu
  shortcut, adds `kget` to PATH (optional, on by default), registers `kget://` links and uninstalls from Apps and
  features. It is not code-signed yet, so SmartScreen may ask for confirmation.
- `kget-gui` accepts `kget://download?url=<percent-encoded URL>` and `kget://host/path` links, the same ones the macOS
  app reads, and fills in the URL they point to.
- **Linux packages in every release:** `KGet-<version>-x86_64.AppImage` runs on any x86_64 distribution with glibc
  2.35 or newer (`chmod +x` and open it), and `kget_<version>_amd64.deb` installs `kget` and `kget-gui` on Debian 12,
  Ubuntu 22.04 and newer, with an app menu entry, the KGet icon and `kget://` links. The `.deb` declares the libraries
  the app loads (X11, Wayland, xkbcommon, OpenGL) and recommends `zenity`.
- **Tray icon for the desktop app on Linux and Windows:** its menu shows how many downloads are active and offers
  Open KGet, Pause All and Quit KGet; a left click opens the window. Paused downloads show a Resume button that
  continues from the partial file.
- Closing the window keeps KGet running in the tray, and downloads continue. On Linux this needs a tray host
  (KDE, Xfce, Cinnamon, MATE and Ubuntu's GNOME have one); on GNOME without the AppIndicator extension, closing the
  window quits KGet as before. The Linux tray needs no GTK or libappindicator. macOS is unchanged.
- **Notifications** when a download finishes or fails, also while the window is closed.
- **One app per user:** opening KGet again (menu, desktop file, a link) shows the running app's window instead of
  starting a second one, and passes along the URL it was opened with.
- `kget-gui --doctor` prints the same diagnostics as `kget --doctor`.
- **Download KGet** at the top of the README and of the release notes: one row per system with the file to get (macOS
  DMG, Windows installer, Linux AppImage or .deb, command line) and how to install it. Each release also carries
  `KGet-macOS.dmg`, `KGet-windows-x64.msi`, `KGet-x86_64.AppImage` and `kget_amd64.deb`, copies without the version
  in the name, so the README links (`releases/latest/download/...`) always open the latest version.
- **Scheduled downloads in the daemon queue:** `kget queue add <url> --at "HH:MM"` (the next time the clock shows it)
  or `--at "2026-12-20 03:00"` (local time). The daemon keeps the job and starts it at that time, even after the
  terminal is closed. The time survives a daemon restart and the job never starts early. Cancel the job before its time
  and it never starts. `kget queue list` shows scheduled jobs as `scheduled` with their start time.
- A full date in the past is rejected. When a scheduled time passes while the daemon is stopped, the job starts as soon
  as the daemon starts again.
- **Daemon protocol:** `submit` accepts `scheduled_at` (Unix seconds) and every job snapshot has a `scheduled_at`
  field (`null` when not scheduled). A waiting job is still in the `queued` state, so existing clients keep working.
  `submit` rejects a time more than 60 seconds in the past or more than a year ahead. A daemon from an older KGet that
  is still running after an upgrade cannot schedule; `kget queue add --at` then says to restart it.
- **MCP:** the `download` tool accepts `start_at` (`HH:MM`, `YYYY-MM-DD HH:MM` or RFC 3339) and job results include
  `scheduled_at`. Scheduling needs the daemon: without one, `start_at` is refused, because the schedule would be lost
  when the session ends.
- **Bandwidth profiles by time of day:** `bandwidth.profiles` in `config.json` sets a global limit for the whole queue
  per local time range, for example 2 MiB/s from 08:00 to 18:00 and no limit otherwise. A range can cross midnight
  (`23:00` to `06:00`). When ranges overlap, the lowest limit wins. The daemon switches ranges on time, and running
  downloads change speed without restarting. Applies to HTTP(S) (also `-a`, `hf://` and `ollama://`), FTP and SFTP;
  torrents and yt-dlp are not limited.
- **Metered network mode:** `kget queue throttle on` limits the whole queue (256 KiB/s by default, or
  `--limit 500K`), `kget queue throttle on --pause` pauses it, and `kget queue throttle off` resumes the jobs that it
  paused. The mode overrides the profiles and survives a daemon restart.
- `kget queue list` and `kget --doctor` show the profile in force and the metered mode. `--doctor` also reports invalid
  profile times.
- **Daemon protocol:** new methods `throttle.get` and `throttle.set`. A job paused by metered mode has
  `metered_pause: true` in its snapshot. Existing methods and fields are unchanged.
- `kget --via-daemon --at "HH:MM"` hands the schedule to the daemon instead of waiting in the terminal, so closing it
  no longer loses the download. It still follows the job to the end with the same exit codes; the first Ctrl+C stops
  following and leaves the job scheduled (`kget queue list`, `kget queue cancel <id>`).
- `kget --at` without `--via-daemon` still waits in the terminal; when a daemon is running, it prints a hint to add
  `--via-daemon`.
- The terminal UI (`kget tui`) shows a scheduled job as `scheduled`, with its start time in the list and the details.
- **kget-ffi:** `JobSnapshot` has `scheduled_at`, so native apps can show when a queued job starts.
- **Desktop app uses the daemon's queue:** when `kget daemon` is running, the desktop app sends its downloads there,
  so they go on after the window and the app close, and they are back in the list when the app opens again (also
  downloads added with `kget queue add`). Without a daemon the app runs downloads itself, as before. The sidebar says
  which one is in use, and the app warns when the chosen folder is outside the daemon's download folder.
- **Scheduled downloads in the desktop app:** the "Start" field takes `03:00` (the next time the clock shows it) or a
  date and time; the card shows when the download starts. Resume and Retry keep that time. With a daemon the time
  survives a restart.
- **Bandwidth in the desktop app:** the sidebar shows the limit in force, its time-of-day profile and when it changes,
  and a "Metered network" switch (saved by the daemon; without one it lasts while the app runs).
- **History tab in the desktop app:** searches and filters `history.db` with the same filters as `kget --history`
  (text, status, order, type or extensions, domain, protocol, tags, since and until, e.g. `7d`), and each entry can
  be opened, shown in its folder, downloaded again or removed from the history (the file stays).
- **Desktop app, drops and paste:** dropping a `.torrent`, `.meta4` or `.metalink` file on the window, or a link
  file (`.url`, `.desktop`, `.webloc`, or a text file with a link), fills the URL field. Ctrl+V anywhere outside a text
  field does the same with a copied link. Drops work on Windows and on Linux under X11. Links dragged straight from a
  browser are not received on Linux or Windows, and on Wayland no drop reaches the app (a limit of the window library);
  use Ctrl+V or the clipboard monitor there.
- **Clipboard monitor in the desktop app:** "Suggest copied links" in the sidebar offers to download links copied
  while KGet is open. It is off by default and saved as `gui.clipboard_monitor` in the config.
- **Torrent files in the desktop app:** "Choose files..." under the URL field of a magnet link or `.torrent` lists the
  files, numbered as `kget --list-files` shows them, and downloads only the ticked ones (like `--select`). A magnet
  link first asks the swarm for the list, which can take a while; Cancel stops it.
- **Swarm statistics in the desktop app:** the "Swarm" button on a torrent card shows the peers (connected, connecting,
  known), seeders and leechers, download and upload speed, bytes downloaded and uploaded, ratio and seeding limits,
  seeding time, files selected and the trackers, as far as the torrent client reports them.
- **Rules and tags in the desktop app:** a "Rules & Tags" tab turns organizing and the built-in rules on and off, lists
  the smart rules in order, and adds, edits, moves, disables and deletes them, with the same keys and checks as
  `kget --rules add`. It also tests where a URL would go, like `kget --rules test`. Changes are saved in `config.json`,
  and a running daemon uses them for its next downloads. A "Tags" field adds tags to a download, like `--tag`.
- **JSONL for daemon downloads:** `kget --via-daemon --jsonl` (with or without `--at`) now prints the download
  events (`started`, `progress`, `saved`, `completed`, `error`, ...) in the same shape as a local download, plus two
  new events: `queued` (first line, with the daemon `job_id` and `scheduled_at`) and `detached` (last line when Ctrl+C
  stops following, with the job's `state`). Before, it printed nothing. The protocol stays `"v":1`.
- **The daemon picks up config changes without a restart:** `kget daemon reload` makes the running daemon reread
  `config.json` (rules, tags, bandwidth limits and profiles) for the jobs it starts from then on; running jobs go on.
  `kget --rules add/remove/enable/disable` and the desktop app's Rules & Tags tab do it for you when a daemon is
  running. A `config.json` that is empty or cannot be read is refused and the daemon keeps its current settings, and
  `kget --rules` no longer saves over such a file. For clients, the daemon has a new `config.reload` method (protocol
  version 1, additive).
- **Desktop app accepts every link the CLI does:** `hf://`, `ollama://` and video pages can be added from the form.
  A link the engine cannot download now fails on its card with the reason, instead of being refused by the form.
- **Desktop app shows the whole error:** hovering the error on a card shows all of it, and a Copy error button copies
  it.
- **Settings in the desktop app:** a Settings tab sets the proxy (type, host, port, user name), the speed limit,
  the connections per download, the torrent listening port and the downloads folder. They are saved in `config.json`,
  as `kget --save-config` saves them; the proxy password goes to the system keychain, never to the file. A save is
  refused, and the tab reloads, when `config.json` changed outside the app since the tab read it. With the daemon,
  the tab says to restart it to use the new settings.
- The desktop app remembers the downloads folder: the one chosen with Browse or in Settings is saved as
  `gui.download_dir` and used at the next start. Without it, the app starts in `daemon.download_dir`, else the
  system Downloads folder.
- **Unfinished downloads come back in the desktop app:** when downloads run in the app (no daemon), the unfinished
  ones are kept in `gui-downloads.json` in the config folder and listed again at the next start. Resume or Retry
  continues each one from its partial file. The list never holds a password, and the daemon's jobs stay in the
  daemon's own queue.
- **Log in from the desktop app:** when an FTP, SFTP, WebDAV or HTTP server refuses the login, the app asks for a
  user name and password and starts the download again with them. The password can be saved in the system keychain,
  under the same name `kget --credentials add` uses, so passwords saved by the CLI are offered too. A new password
  is saved only once the server accepts it.
- `--jsonl` and the daemon report a login refused by an FTP or SFTP server with the error code `auth_failed` (HTTP
  and WebDAV keep `http_401`).
- **Desktop app, when the queue finishes:** with the daemon, the sidebar shows what happens when the queue finishes,
  and **Change** picks nothing, shut down, sleep or a command, once or every time. A shutdown or sleep counting down
  shows on top of every tab with **Cancel**, and the app asks the system to draw attention to its window.
- `DownloadCommand::SetWhenDone` and `DownloadCommand::CancelWhenDone`, answered with the new
  `WorkerToGuiMessage::WhenDone` (sent only with a daemon that has the setting).
- **When the queue finishes:** `kget queue when-done shutdown|sleep|command "<cmd>"|off` tells the daemon what to do
  once no download is left queued, scheduled, running or paused. Shutdown and sleep wait for a 60-second countdown
  that `kget queue when-done cancel` stops; the command runs without a shell and is stopped after 10 minutes. It fires
  once by default (`--always` keeps it), survives a daemon restart and shows in `kget queue list`, the TUI and
  `kget --doctor`. When the system refuses (no permission), the reason goes to `daemon.log`.
- The daemon protocol has `when_done.get`, `when_done.set` and `when_done.cancel`, and `JobSource` has `when_done`,
  `set_when_done` and `cancel_when_done` for the desktop app. The MCP server and the browser extension do not offer
  them.
- **Desktop app, new version notice:** when a newer KGet is out, the status bar says "KGet X is available" and opens
  its release page in the browser; **×** hides it until the next start. The app asks at most once a day, on its own
  thread, and **Updates** in Settings turns the check off (`gui.check_updates`, on by default).
- **Update notice:** `kget --check-update` says whether a newer KGet is available, with the link to the release; with
  `--jsonl` it prints one `update` event (`current`, `latest`, `newer`, `url`). It asks GitHub through the configured
  proxy and gives up after 3 seconds; offline, it ends at once with a clear message and exit code 1. `kget --doctor`
  shows the same line. The command line never checks on its own.
- For the desktop app, `kget::update::check_daily` asks at most once a day (the last attempt is kept in
  `update-check.json` in the config directory); `gui.check_updates` in `config.json` turns it off.
- **Desktop app, a rule's command:** the Rules & Tags form has **Run** (the program and its arguments on one line,
  with `{path}`, `{name}`, `{url}` and `{size}`, and a preview of the list it reads) and **Run time limit**, checked
  like `kget --rules add`. A download's card says when a rule's command ran, or, in a warning color, why it failed.
- `WorkerToGuiMessage::RuleCommand` carries the `rule_command` event to frontends.
- **A rule can run a command after the download:** the `run` action of a smart rule (`"run": ["program", "arg",
  ...]` in `config.json`, or `kget --rules add ... 'run=program {path}'`) runs a command once the file is saved, with
  `{path}`, `{name}`, `{url}` (credentials removed) and `{size}` replaced in its arguments. It runs with no shell, no
  stdin and a time limit (`run_timeout`, 600 seconds by default), from the command line, the daemon and the desktop
  app. A non-zero exit is a warning, never a failed download; its result is a `rule_command` event in `--jsonl` and a
  line in the daemon's log. Only `config.json` sets the command: the MCP server, the browser extension and the
  daemon's socket cannot. `kget --rules list` and `--doctor` show it.
- **Desktop app guide:** `docs/DESKTOP.md` (also in Portuguese and Spanish) explains how to install and use the
  Linux and Windows app: adding downloads, scheduling and bandwidth, the tray, history, torrents, rules, Settings,
  logging in to servers, unfinished downloads after a restart, the daemon and `kget://` links. The README points to
  it.
- **`kget --doctor --jsonl`:** the diagnostics as one JSON line (`"event":"doctor"`), for scripts and support
  tools. Both forms show a rule's command as its program and number of arguments, and the proxy without its
  password.

### Changed
- The `kget-<version>-linux-x64` CLI is now built on Ubuntu 22.04 (glibc 2.35), like the desktop app, so it also runs
  on Ubuntu 22.04 and Debian 12.
- The daemon's queue database (`jobs.db`) moves to schema version 3, with a `scheduled_at` column and a `settings`
  table. The upgrade happens automatically on the first start and keeps the queued jobs.
- Commands that talk to the daemon (`kget queue ...`, the TUI, MCP and the desktop app) fail after 10 seconds when the
  daemon does not answer (stopped or frozen) instead of waiting forever. The desktop app then runs new downloads
  itself.
- **Commands KGet runs never outlive it:** a rule's `run` command and the when-done command are stopped, with
  everything they started, at their time limit, when the download is cancelled (the first Ctrl+C), and when KGet
  quits (a second Ctrl+C, the daemon stopping or the app closing; a process group on Linux and macOS, a Job Object
  on Windows). A viewer a command leaves
  open after it exits is kept, and holds nothing: the output goes to temporary files, so the daemon keeps no thread
  per open viewer.
- **macOS app, links from other apps:** a `kget://` link, a `magnet:` or WebDAV link, or a `.torrent` file opened with
  KGet now fills in the New Download sheet and brings the app forward; the download starts when you click Download, as
  in the Linux and Windows app. The app also passes the link to `kget-bin` after all of its options, and refuses a
  link that starts with `-`.
- **Rule commands:** `kget --rules add` warns when the command's program is not found (usually a path with spaces
  without quotes), and `rules add`, `--rules list` and `--doctor` say that a rule's command runs only with
  `--organize` while organizing is off.
- **Daemon log:** `daemon.log` records when each job completes, fails (with the error; URLs lose their credentials,
  query and fragment) or is cancelled.
- **Turbo mode (`-a`) text output:** it shows only the progress bar and a final line, like a simple download. The
  `PROGRESS:` lines and the startup details (file size, range support, chunk count) are gone from stdout. Scripts
  that read `PROGRESS:` should use `--jsonl`, whose `progress` and `status` events are unchanged.

### Fixed
- **A second Ctrl+C no longer cuts a save short.** When it quits at once (the macOS app pauses with one signal and
  cancels with a second), KGet first lets a resume-state or config save in progress finish, for at most 2 s, so no
  temporary file is left behind. The `.kget` resume state was already replaced atomically; in turbo mode (`-a`) the
  downloaded data and then the state are now flushed to disk before the swap, so after a crash or power loss the state
  never counts bytes the `.part` file lost.
- Windows: `kget-gui.exe` has the KGet icon built in, so Explorer, the taskbar and shortcuts no longer show the
  generic program icon. The icon's sizes below 256 px are now BMP, as Windows recommends.
- **Pause and cancel stop FTP and SFTP downloads mid-file.** Before, they only took effect when the file ended. Now
  the transfer stops within a second (also when an FTP server stops sending, or on a slow SFTP link), the `.part` file
  is kept, and resuming continues from where it stopped. Ctrl+C in the CLI now cancels an FTP or SFTP download cleanly
  instead of exiting at once.
- The desktop app no longer crashes when a download's error, its link or a copied link is long and has non-ASCII
  characters (for example an accented file name) where the text is shortened.
- `kget --via-daemon` without `--at`: the first Ctrl+C said "Stopping... partial data is kept" but did nothing, and
  only a second Ctrl+C quit. It now stops following at once (exit 130), the download keeps running in the daemon, and
  the message says so and shows `kget queue list` and `kget queue cancel <id>`.
- Desktop app: closing the window (when no tray keeps KGet running) or choosing Quit KGet in the tray now asks first
  if local downloads are running, instead of stopping them at once. With the daemon nothing is asked, since its
  downloads continue.
- Desktop app: a link sent to the open app (a second launch, a `kget://` link) now shows the Downloads tab with the
  link in its URL field; from History, Rules or Settings it used to stay hidden.
- Desktop app: with the daemon, the Settings tab no longer says to restart it: saving already makes it reread
  `config.json`. The quit question now says that unfinished downloads are listed again at the next start.
- **FTP and SFTP check `--sha256`:** the expected SHA-256 was taken on trust for FTP and SFTP downloads (and for
  videos and Ollama models): the download was reported as verified with the typed value, which then went into the
  history, and `--dedupe` could replace the new file with a hard link to a different one that had that hash. The
  file is now hashed and compared, a mismatch fails and removes it as over HTTP, and the history only keeps hashes
  that were computed. This affects the command line, the desktop app, the daemon and the MCP server.
- A checksum mismatch is reported with one `verified` event (`"ok": false`) in `--jsonl`, not two.
- With `--no-clobber`, a file that already exists is kept as it is: it is not checked against `--sha256` (nor
  removed), and neither the event stream nor the history claims a checksum for it.
- **macOS app, Share menu:** the Share Extension was never in the app. Its build failed (an app extension starts in
  `NSExtensionMain`, not `main`) and the error was hidden, so "Share > KGet" was missing since it was added. It now
  builds, it is signed with the App Sandbox (macOS ignores an extension without it) and the app is signed around it,
  and a failure stops the build.
- **Resume hint:** after Ctrl+C, a plain HTTP, WebDAV, FTP or SFTP download that would start over says to run the
  same command with `-c`, instead of promising that the same command resumes it.
- **Closed output:** `kget --doctor`, `--history` and `--rules list` end quietly when their output is closed early
  (`| head`) instead of crashing.
- **Checksums:** a failed SHA-256 check no longer reports "Integrity check finished" before the error.
- **`kget queue list`:** the ID column lines up with its header.
- `kget mcp` without `--root` now lets the agent write where the running daemon saves downloads, also when the daemon
  was started with `kget daemon --download-dir`; before, it took the folder from `config.json` (often `~/Downloads`).
- `kget tui`: a job waiting for its start time no longer counts as active, and with the daemon `q` quits at once (its
  jobs keep going) instead of saying they will be paused.
- The history keeps a local `.torrent` or `.meta4` file as an absolute path, so a retry works from another folder.
- `-a` with a WebDAV link now says that turbo is not used for WebDAV, instead of ignoring it.
- macOS app: a `kget://` link opened while KGet is already open now goes to the open window, instead of opening a
  second one.
- macOS app: Share > KGet from Safari opens KGet with the link in the New Download sheet. Before, the extension read
  only one of the forms a shared link can come in, and closed without opening anything.

### Developer
- CI and the release workflow pull their containers (Ubuntu 22.04, and Arch Linux for the AUR check) from
  `public.ecr.aws/docker/library/`, AWS's mirror of the Docker official images (same digests), instead of Docker
  Hub, whose limit on anonymous pulls per IP made the Linux desktop app and package jobs fail on shared runners.
- CI builds a test DMG of the macOS app for each pull request that changes `macos-app/`, `src/` or the app build,
  and keeps it 7 days as the run's `macos-dmg-test` artifact: download it from the run's Summary page and try the
  change without building on a Mac. Nothing is released or tagged. The build steps are shared with the release DMG
  (`.github/actions/macos-dmg`).
- CI builds `kget-gui` on Linux and Windows and checks that it reports its version.
- CI builds the Windows installer, installs it silently, checks the files, the Start menu shortcut, PATH and the
  `kget://` registration, then uninstalls it and checks that they are gone. The release runs the same check.
- CI builds the `.deb` and the AppImage, installs the `.deb` on a clean Ubuntu 22.04 (files, `desktop-file-validate`,
  the `kget://` handler, both programs' `--version`, removal) and runs the extracted AppImage. The release runs the
  same check before publishing.
- CI runs the desktop app's unit tests on Linux and Windows.
- CI opens the desktop app: on Linux under Xvfb in the Ubuntu 22.04 container, on Windows with Mesa's software
  OpenGL. It checks that the "KGet Downloader" window appears, that the app is still running 5 seconds later and
  that a second launch hands over to it, then closes it. `--version` and `--doctor` run first.
- The release workflow can sign the macOS app with a Developer ID certificate (hardened runtime, secure timestamp)
  and notarize and staple both the app and the DMG, with an App Store Connect API key. It runs only when the five
  `APPLE_*` repository secrets are set and is skipped without an error when none is; packaging/README.md lists them
  and how to get each. No secret is set yet, so the DMG is unchanged.
- New `kget::source` module: the `JobSource` trait with `LocalSource` (a `JobManager` in this process) and
  `DaemonSource` (the daemon's queue), moved from the terminal UI so the desktop app and future frontends share it.
  It adds `submit_at`, `get`, `bandwidth`, `set_metered`, `download_dir`, `is_daemon`, `is_connected` and
  `connect_or_local`.
- **Breaking for library users of `kget::app`:** `DownloadCommand` and `WorkerToGuiMessage` are now
  `#[non_exhaustive]`, so a `match` needs a `_` arm (later additions will not break it again).
  `DownloadCommand::Start` has a `scheduled_at` field. New commands: `Resume`, `Remove`, `SetMetered`. New messages:
  `Queued`, `Started`, `Attached`, `Removed`, `Forgotten`, `Backend`, `Bandwidth`, `Notice`.
  `WorkerToGuiMessage::job_id()` returns `None` for messages about the app; `id()` returns 0 for them. A finished job
  stays in the queue until the frontend sends `Remove`.
- `DaemonClient` gives up on a request after 10 seconds (`with_timeout` changes it; `wait` adds its own timeout) with
  the new client-side error code `codes::TIMEOUT`. The event stream has no timeout.
- `kget::app`: `DownloadCommand::Start` has an `options` field, `StartOptions` (tags and torrent options). It is
  `#[non_exhaustive]`: build it from `StartOptions::default()`, so settings added later go there without breaking
  code that builds `Start`. `StartOptions::of(&job)` reads them back from a job. `DownloadCommand::ConfigChanged`
  hands a changed `config.json` to the worker, through the new `JobSource::set_config`.
- **Changelog fragments:** a pull request adds its entry as `changelog.d/<card>.md`, in English, Portuguese and
  Spanish, instead of editing the three CHANGELOGs, so entries from parallel PRs no longer conflict.
  `scripts/changelog.py assemble X.Y.Z` writes them into the CHANGELOGs when a release is prepared, CI checks their
  format, and `release.sh --dry-run` shows the result and refuses to release while fragments are waiting.
- CI runs `cargo clippy --all-targets --features gui -- -D warnings` in the Linux desktop app job, so the desktop app
  code, including its Linux-only tray and D-Bus parts, is linted too.
- Every release attaches `KGet-<version>-package-manifests.tar.gz` with ready-to-submit manifests for winget (the
  MSI), Scoop (the Windows executables) and the AUR (`kget-bin`, from the .deb), filled with the release's URLs and
  SHA-256 by `scripts/package-manifests.py`. Nothing is submitted automatically; `packaging/README.md` describes each
  step. CI checks the manifests against the winget and Scoop schemas, runs `winget validate`, and builds, checks
  (`namcap`) and installs the AUR package in Arch Linux.
- `./release.sh --rehearse` runs the whole Release workflow on the current branch without publishing: every build,
  package and installer test runs, and a final job checks the files the release would publish (names, `SHA256SUMS`,
  notes, package-manager manifests) against `scripts/release-files.sh`. No tag, GitHub release, crates.io or Homebrew
  step runs; the files stay as workflow artifacts. Only the job that creates the release has write permission.
- Tests no longer open anything with the system: a magnet-link test used to start the system's torrent handler (KGet.app
  on a Mac) on every `cargo test`. Every call that opens a link, file or folder with the system now goes through one
  check. `KGET_OPEN_COMMAND` replaces the system opener (`none`, `record:<file>` to write what would be opened, `fail`,
  or `system`), and when `KGET_TEST` is set, which `.cargo/config.toml` does for everything cargo runs, kget refuses to
  open anything unless `KGET_OPEN_COMMAND` allows it.
- `Config::set_values` writes several settings to `config.json` in one write, all or none, keeping keys it does
  not know; `Config::gui_download_dir` gives the folder the desktop app starts in.
- `kget::app`: `StartOptions::login` (a `Login` with user name and password) and the
  `WorkerToGuiMessage::LoginRequired` message, sent before the `Error` of a download whose server refused the login.

### Upgrade notes
- Library users: `KgetError` has a new variant, `AuthFailed`. `KgetError` is not `#[non_exhaustive]`, so a `match`
  on it without a `_` arm no longer compiles; add an arm for `AuthFailed` (or a `_` arm).

## [1.8.2] - 2026-12-15

### Fixed
- On Windows, opening a file, folder or link (the REPL `open` command, the desktop app, magnet links without a torrent
  backend, the Transmission web page) now uses the Windows shell API directly instead of `cmd.exe`, so file names with
  characters such as `&`, `^` or `%` open correctly.

## [1.8.1] - 2026-12-14

Maintenance release: updated dependencies and a new release process. Download features and behavior are the same as
in 1.8.0.

### Changed
- **Releases are built and published only by GitHub Actions:** the binaries, the macOS DMG, the crates.io package and
  the Homebrew formula all come from the same workflow run.
- **Homebrew:** the formula now lives only in the tap. Install with `brew install davimf721/kget/kget`.

### Security
- Updated four dependencies that had published security advisories (RustSec): `libsqlite3-sys` (through `rusqlite`),
  `libz-sys`, `serde_json` and `url`. We did not determine whether KGet itself was affected by them.

### Developer
- Development builds take less disk space: in a measurement on an Apple Silicon Mac, `target/` after `cargo build` went
  from 1.5 GB to under 1 GB. Backtraces still show file and line for KGet code. To inspect variables in a debugger, set
  `CARGO_PROFILE_DEV_DEBUG=full`.
- `scripts/clean-space.sh` shows how much disk space the builds use and offers to delete them. It deletes nothing
  without confirmation.
- By default, `release.sh` compiles nothing: it checks that `main` is ready and starts the Release workflow.
  `--local-build` builds the macOS files without publishing them. Pushing a tag no longer starts a release, and
  `build-cross.sh` was removed.
- CI checks the crates.io package with `cargo publish --dry-run`.
- Documentation updated for 1.8, including the library examples in Portuguese and Spanish that no longer compiled.

### Upgrade notes
- **Library (possibly breaking):** `rusqlite` went from 0.40 to 0.41. If your project uses the `Kget` crate together
  with another version of `rusqlite`, Cargo may refuse to build because only one version of `libsqlite3-sys` can be
  linked. Move your project to `rusqlite` 0.41.
- **Library:** your project has its own `Cargo.lock`, so run `cargo update` to get the newer `libz-sys`, `serde_json`
  and `url` too.

## [1.8.0] - 2026-10-23

### Added
- **AI model downloads (`hf://`, `ollama://`):** `kget hf://org/repo[@rev][/path]` downloads a Hugging Face
  model, dataset (`hf://datasets/…`) or space (`hf://spaces/…`), and `huggingface.co/…/resolve|blob|tree/…` URLs
  work too. Filter files with `--include`/`--exclude` globs, pick a branch, tag or commit with `--revision`,
  and use `--hf-cache` to write into the standard hub cache so `transformers` reuses the files. LFS files are
  verified against their SHA-256. The token is read from `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, the `hf auth login`
  token file, or the keychain (`hf://token@huggingface.co`).
  `kget ollama://llama3.2:3b` pulls a model into the Ollama models directory (`OLLAMA_MODELS`), so `ollama run`
  finds it, and verifies every blob digest. With `-O <dir>` it saves plain files instead. Both download `-j` files
  at a time with the turbo engine, and an interrupted download skips the files that are already complete.
- **Background daemon and queue:** `kget daemon` (`--foreground`, `status`, `stop`) runs a local download service
  with a persistent queue (`jobs.db`): unfinished jobs resume after a restart. Manage it with
  `kget queue add|list|status|cancel|pause|resume|rm|watch`, or send a single download with `kget <url> --via-daemon`.
  Clients talk newline-delimited JSON-RPC 2.0 over a Unix socket (loopback TCP with a token on Windows).
  Configure it in the new `daemon` section of `config.json`.
- **MCP server for AI agents (`kget mcp`):** Claude Code and other MCP clients can download, check progress, pause,
  resume, cancel, search the history, verify checksums and read the config (9 tools). Register it with
  `claude mcp add kget -- kget mcp`. Writes are confined to `--root` (default: the daemon download directory).
  It uses a running daemon when there is one (`--no-daemon`, `--start-daemon`).
- **Terminal UI (`kget tui`):** full-screen queue, detail and history views. Add URLs, pause/resume, cancel,
  retry, remove, open files and search or filter the history from the keyboard. It uses the daemon when one is
  running (`--daemon` starts one, `--local` runs downloads in-process).
- **Browser extension (`browser-extension/`):** a Manifest V3 extension for Chrome, Chromium, Edge, Brave and
  Firefox. It adds a "Download with KGet" context menu, a popup with live progress, optional interception of
  browser downloads and opt-in cookies. `kget native-host install|uninstall [--browser …] [--extension-id …]`
  registers the native-messaging bridge to the daemon.
- **Smart rules, tags and duplicates:** rules in `config.json` sort downloads into folders (`{category}`, `{domain}`,
  `{ext}`, `{protocol}`, `{date:%Y-%m}`), add tags and set connections, speed limit, extraction or a required checksum.
  Rules can match on domain, regex, glob, extension, category, MIME type, size or protocol, and the first match wins.
  Optional built-in category folders are available. Manage rules with `--rules list|test|add|remove|enable|disable`
  and apply them with `--organize`/`--no-organize`. `--rules suggest` proposes rules from your history; with `--ai`,
  it asks Claude and sends only aggregated counts, after you confirm.
  `--tag` records tags in the history. `--duplicates skip|ask|download|link` decides what happens when a URL was
  already downloaded. `--dedupe` replaces identical content with a hard link.
- **Saved passwords in the system keychain:** macOS Keychain, Windows Credential Manager or Secret Service on
  Linux/BSD (the default-on `keychain` feature, pure Rust). FTP, SFTP (password and key passphrase), WebDAV and
  proxy passwords are looked up when the URL has a user but no password. KGet prompts on a terminal and offers to
  save the password. `--save-credentials` saves it without asking. Manage passwords with
  `--credentials list|status|add|delete` (also a REPL `credentials` command). `KGET_KEYCHAIN=off` disables it.
- **History search:** `--history` filters by `--status`, `--domain`, `--type`, `--protocol`, `--since`/`--until`
  (`7d`, `12h`, `today`, dates), `--search` and `--tag`. It sorts with `--sort newest|oldest|largest|smallest|name|fastest`,
  pages with `--history-limit`/`--history-offset` and prints JSON with `--json` (JSON Lines with `--jsonl`). The REPL
  `history` command takes the same filters. Entries now record protocol, duration, average speed, checksum result and tags.
- **Torrent file selection and seeding:** `--list-files` prints the numbered contents of a magnet link or
  `.torrent` file. `--select 1,3-5` and `--select-glob "*.mkv"` download only part of it. `--seed-ratio 1.5` and
  `--seed-time 2h` keep seeding afterwards (defaults: `torrent.seed_ratio` / `torrent.seed_time_secs`). Swarm stats
  (peers, seeders, speeds, ratio, trackers) arrive as `torrent_stats` events and appear in the TUI, egui GUI and
  macOS app. Selection, file listing and seeding time need the native client (`torrent-native`); Transmission
  supports selection and the seed ratio.
- **HTTP/2, HTTP/3 and parallel mirrors:** `--http-version auto|1.1|2|3` (or `optimization.http_version`) for turbo
  downloads. `auto` negotiates HTTP/2 through ALPN. HTTP/3 is experimental and needs a build with the `http3` feature
  and `RUSTFLAGS="--cfg reqwest_unstable"`. Metalink downloads fetch chunks from every mirror at once and drop
  mirrors that fail.
- **JSONL events** (still `"v":1`): `phase` (`verifying` with `algorithm`, or `extracting`), `rule`, `duplicate` and
  `torrent_stats`. `files` entries carry `selected` when a selection is given.
- **Library:** `jobs::JobManager` (queue with bounded concurrency, pause/resume, per-subscriber `JobEvent`s),
  `runner::{DownloadJob, RunContext, Reporter, run_job}`, `queue::{HistoryQuery, HistoryStore, HistorySort}`,
  `credentials`, `hf`, `ollama`, `fetch`, `rules`, `dedupe`, `daemon::client::DaemonClient`, `http::HttpVersion`,
  `AdvancedDownloader::{set_mirrors, set_http_version}`, builder `.include()`, `.exclude()`, `.revision()`,
  `.hf_cache()` and `.parallel_files()`, and `config::set_config_dir_override`. `JsonEvent`/`JobEvent` also
  implement `Deserialize`.
- **macOS app:** reads the history through `kget --history --json`, shows an "extracting" state and the checksum
  algorithm from `phase` events, and shows a torrent swarm summary.
- **Interactive mode (`kget -i`) now covers the CLI:** every download flag (`--checksum`, `--checksum-url`,
  `--extract`, `-c`, `--no-clobber`, `-H`, `--retries`, `--timeout`, `--at`, `-j`, forced protocols) plus
  per-download `-l`/`-p` that are not saved. New commands: `batch`, `info`, `retry`, `open`, `reveal`,
  `checksum`, `verify`, `extract`, `doctor`, `cd`/`pwd`, `set` (session defaults), `history N|failed|completed|search|clear`,
  `config path|reset`, `version`, `help <topic>`. Tab completion, history saved across sessions,
  several URLs per line, and Ctrl+C stops the running download (keeping the `.part`) instead of being ignored.

### Changed
- **New turbo engine:** range requests now run as tokio tasks with async reqwest instead of a rayon pool of
  blocking clients. An idle connection splits the range that would finish last (work stealing, down to 512 KiB),
  and HTTP/2 multiplexes the ranges over a few connections. The `.kget` resume format is unchanged.
- **History is stored in SQLite** (`history.db`, WAL, multi-process safe) instead of `history.json`, and it keeps
  the last 10,000 entries. `--history` gained a Size column.
- One shared download path (`kget::runner`) for the CLI, batch mode, the REPL, the egui GUI, the daemon and MCP.
  Saved credentials, phase events and history details (duration, speed) work the same in every frontend.
- `--save-config` stores the proxy password in the system keychain. It is still never written to `config.json`.
- On a terminal, KGet asks before downloading a URL again if the earlier file is still there (choose with
  `--duplicates`). Non-interactive runs download again, as before.
- SIGTERM and SIGHUP stop CLI downloads cleanly like Ctrl+C: partial data is kept for resume.
- `tokio` is now a core dependency. The `async` feature only gates the async builder helpers.
- Default features are now `keychain` and `tui`.

### Fixed
- Resuming a simple download after the remote file changed could splice old and new bytes. KGet now saves the
  validators in `<file>.kget`, sends `If-Range` and restarts when the file changed.
- A simple download resuming a turbo `.part` now trusts only the completed prefix.
- Write errors (disk full, quota, file too large) were retried with a desynchronised offset. Downloads now fail
  at once and keep the partial file for `-c`.
- A corrupt or inconsistent `.kget` state (overlapping or out-of-order chunks) is rejected instead of being used.
- When a server answers a chunk's range request with `200` or `416`, KGet now tries another mirror or restarts the
  download as a single stream instead of failing.
- Resuming (`-c`) against a server that ignores `Range` and resends the whole file crashed debug builds
  and broke the speed limit in release builds.
- `sanitize_filename` could leave trailing dots or spaces after truncating (`. . a`).
- The checksum-file parser panicked on lines like `) (` and accepted non-hex hashes.
- A failed or cancelled download saved with `-O file` is recorded under that name, so it can be resumed.

### Security
- Archive extraction now happens in a sibling staging directory and rejects all symbolic links before publishing
  files, preventing an extracted archive from redirecting a later download outside its allowed directory.
- FTP URLs reject CR/LF in decoded credentials and paths before they reach the FTP command layer.
- `ProxyConfig` never serializes the proxy password and redacts it in `Debug` output. Passwords never appear in
  `config.json`, the history, logs or JSONL events.
- Daemon: the Unix socket has mode `0600` in a `0700` directory. TCP mode is loopback-only with a 256-bit token in
  an owner-only file. Requests are capped at 1 MiB, and headers and URLs are validated. Outputs stay inside the
  download directory (no `..`, symlink escapes or nested names) unless `daemon.allow_outside_download_dir` is set.
  Secrets are redacted from responses and `daemon.log`.
- MCP: every write, and every file read by `verify_checksum`, is confined to `--root`.
- Native host: it checks the calling extension against `allowed_origins.json`, forwards file names only, and strips
  `Cookie`/`Authorization`/`Proxy-Authorization` unless cookies are opted in. It accepts only http(s), ftp(s) and
  magnet links, and `open` refuses executables.
- Hugging Face tokens are never logged and are dropped on redirects to another host.

### Developer
- Cargo workspace with `crates/kget-ffi`: UniFFI 0.32 bindings (Swift, Kotlin) over `JobManager` (`KgetEngine`,
  event listener). `scripts/gen-bindings.sh`, `scripts/build-xcframework.sh` and `scripts/swift-smoke-test.sh`
  build and test them. `default-members = ["."]` keeps plain `cargo` commands on the `Kget` package.
- New test suites: `job_manager_tests`, `history_tests`, `robustness_tests`, `fuzz_regressions`, `model_tests`,
  `model_env_tests`, `smart_rules_tests`, `daemon_tests`, `mcp_tests`, `native_host_tests`, `bench_turbo` (ignored
  benchmark), `kget-ffi` engine tests and the extension's `node --test` suite.
- `fuzz/`: a cargo-fuzz crate with 12 targets over `kget::fuzz_api`. CI gained a fuzz smoke job and a macOS FFI job
  (bindings plus a Swift smoke test).
- Test overrides: `KGET_HF_ENDPOINT`, `KGET_OLLAMA_REGISTRY`, `KGET_KEYCHAIN=mock`, `KGET_RUNTIME_DIR`,
  `KGET_DAEMON_TRANSPORT=tcp`, `KGET_NATIVE_HOST_DIR`, `KGET_ANTHROPIC_BASE_URL`.

### Upgrade notes
- **History:** the first run imports `history.json` into `history.db` and keeps the old file as `history.json.bak`.
  An unreadable database is moved to `history.db.corrupt`. Older `kget` binaries keep reading `history.json`, so
  they do not see new entries. The macOS app falls back to `history.json` with an older binary.
- **Config:** new optional fields, all with defaults, so existing files load unchanged: `rules_enabled` (`false`),
  `builtin_rules` (`true`), `organize_dir`, `rules`, `daemon.{download_dir, allow_outside_download_dir, max_concurrent}`,
  `optimization.http_version` and `torrent.{seed_ratio, seed_time_secs}`.
- **Library (possibly breaking):** `http::ClientOptions` has a new public field `http_version`, so add
  `..Default::default()` to struct literals. Exhaustive matches need new arms: `Protocol::{HuggingFace, Ollama}`,
  `JsonEvent::{Phase, Rule, Duplicate, TorrentStats}` and `WorkerToGuiMessage::TorrentStats`. `FileEntry` has a new
  `selected` field. `app::JobId` is now a re-export of `jobs::JobId` (still `u64`).
- **Feature flags:** `keychain` and `tui` are on by default (`--no-default-features` builds without them). `http3`
  is experimental and needs `RUSTFLAGS="--cfg reqwest_unstable"`. `async` now only enables `download_async()` /
  `download_all_async()`.
- **JSONL consumers:** the protocol is still `"v":1`. Ignore event types and fields you do not know.

## [1.7.1] - 2026-10-18

### Fixed
- **Turbo mode could silently produce corrupted files:** resuming an interrupted parallel download
  (including Cancel → Retry in the macOS app and automatic retries in `kget::builder`) treated the
  preallocated file as complete, and chunks cut short by the server were accepted as complete.
  Downloads now use `<file>.part` + a `<file>.kget` resume state validated against the server
  (size, `ETag`, `Last-Modified`), every chunk must be complete, and retries continue from the exact offset.
  Connections are no longer capped by the number of CPU cores.
- **CLI flags were permanently written to `config.json`** (`--proxy`, `--proxy-pass`, `-l`, `--no-cache`, torrent flags).
  They now apply only to the current run; use `--save-config` to persist them (proxy passwords are never saved).
  If you used `-l`/`--proxy` before, run `kget --save-config` without them or delete `config.json`.
- **HTTP proxies did not apply to HTTPS downloads; SOCKS5 proxies did not work;** invalid proxies were silently ignored.
  All HTTP clients now share one builder (`kget::http`).
- **macOS app could not find yt-dlp installed via Homebrew** when launched from the Dock/Finder.
- **macOS app marked finished video downloads as failed** and showed no progress for yt-dlp downloads.
- yt-dlp could hang when it wrote a lot of warnings (stderr pipe was never drained); its error message is now shown.
  Audio-only downloads use `-x --audio-format m4a`.
- `--sha256` was ignored in quiet/library mode and when the server did not support range requests.
  The ISO verification prompt only appears on a terminal.
- Simple downloads no longer leave a truncated file with the final name; bodies shorter than
  `Content-Length` are resumed with `Range`; HTTP 429/5xx honour `Retry-After`; a 404 page is never saved as the file.
- Brotli responses were transparently decompressed, altering the saved file.
- `cargo test`, `examples/lib_usage.rs` and 10 doctests did not compile.
- Running the test suite modified the user's real configuration (`KGET_CONFIG_DIR` is now honoured).
- History could be wiped or lose entries with concurrent downloads; credentials in URLs are no longer stored.
- An old or partial `config.json` no longer prevents KGet from starting (missing fields use defaults,
  a corrupt file is backed up to `config.json.bak`); `config.json` is written atomically with `0600` permissions.
- FTP/SFTP/WebDAV/Metalink/torrent URLs are detected from the scheme without flags; percent-encoded paths and
  credentials are decoded; FTP works without `SIZE`, has timeouts and resumes; SFTP has timeouts, uses
  `sftp.key_path`, supports `/~/` paths and records new host keys in `known_hosts`.
- Metalink 3.x manifests are now parsed; SHA-512/MD5 hashes and `<size>` are verified; `~` is expanded;
  a failed mirror no longer leaves partial data for the next one.
- Batch mode: bounded concurrency (`-j`), unique file names, and every flag/protocol is honoured.
- `kget::builder` no longer retries 404/403 (`retry_on_status` is used), and average speed is computed correctly.
- JSONL output is no longer mixed with plain-text lines and is throttled (~5 progress events per second).
- Native torrent client honours `--torrent-port`, `--no-dht`, can be cancelled, and its ETA is correct.
  Without a native backend, a torrent opened in the system client is reported as `handed_off`, not "completed".
- Transmission: no more 30-minute limit (stall detection instead), the web UI opens only with `KGET_TRANSMISSION_OPEN_WEB=1`.
- egui GUI: simultaneous downloads no longer share progress or cancellation.
- Interactive mode: `~` is expanded, quoted paths with spaces work, a pasted URL starts a download.
- Filenames with `..` inside (e.g. `v1..2.tar.gz`) are accepted; server-provided names are sanitized instead of rejected;
  `%20` in URL file names is decoded.
- `-H "Name:value"` (without a space) works; `--at` uses the system time zone on every OS (including Windows) and DST.
- The Windows CLI release binary has a normal console again.
- macOS: Share Extension no longer truncates URLs containing `&`; `webdav://` is accepted; Apple Silicon
  Homebrew `kget` is found; data races in the download manager fixed; output is parsed line by line;
  a finished URL can be downloaded again.

### Added
- `-c/--continue`, `--no-clobber`, `--retries`, `--timeout`, `-j/--jobs`, `--batch -` (stdin), `--save-config`, `--doctor`.
- `--checksum <alg>:<hex>` and `--checksum-url <url>`; checksum files that contain only the hash.
- `KGET_YTDLP_PATH`, `ytdlp_path` in `config.json`, and a "yt-dlp path" field + Diagnostics panel in the macOS settings.
- Pause/Resume in the macOS app (Ctrl+C semantics: the partial download is kept).
- Versioned JSONL event protocol (`"v":1`: `started`, `progress`, `status`, `files`, `file_progress`, `verified`,
  `saved`, `completed`, `error`) for all protocols; the macOS app now uses it.
- `.torrent` files (local paths and URLs) with the native client; the macOS app opens `.torrent` files.
- Library: `kget::protocol::detect`, `download_to_path`, `OverwritePolicy`, `DownloadOptions::{resume, overwrite,
  retries, timeout_secs, cancel, progress_callback}`, `KgetError::Http`, `JsonEvent`, `Throttle`,
  `utils::{sanitize_filename, expand_tilde}`, `torrent::download_torrent`, per-job IDs in `app::DownloadCommand`.
- GitHub Actions CI (Linux, macOS, Windows) and a release workflow that builds all binaries, publishes to
  crates.io and updates the Homebrew tap.

### Removed / Deprecated
- Unused cache/compression code paths in `Optimizer` (deprecated no-ops); `--no-cache` is hidden.
- Unused dependencies (`ftp`, `console`, `futures`, `flate2`, `lz4`, `brotli`, `opener`); `tokio` is only
  compiled for `async`/torrent features.

## [1.7.0] - 2026-05-24

### Added
- **Batch download (`--batch urls.txt`):** download multiple files in parallel from a plain-text file — one URL per line, lines starting with `#` are skipped as comments. All URLs run concurrently via OS threads. `--output` is treated as the destination directory. Per-URL `[OK]`/`[FAIL]` status printed; summary at the end.
- **History tab in macOS app:** new "History" sidebar item reads the persistent `history.json` produced by the Rust CLI. Shows all-time downloads with date, file size, and status badge. Hover a row to reveal a re-download button that re-queues the URL and switches to the "All Downloads" view.
- **Drag-and-drop URL into the macOS window:** drag any HTTP/HTTPS/FTP/magnet link from Safari, Chrome, or any other app and drop it onto the KGet window. A translucent blue overlay appears while hovering; on drop the URL lands in the input bar ready to start.
- **Clipboard monitor in macOS app:** the app silently watches the clipboard every 1.5 s. When a new HTTP, HTTPS, FTP, SFTP, or magnet URL is detected, a dismissable banner slides in below the URL bar with a one-click "Download" button. The banner is suppressed if the URL is already in the current download list.
- **Custom HTTP headers (`-H "Name: Value"`):** pass one or more `-H` flags to inject arbitrary request headers into both simple and turbo (advanced) downloads. Multiple headers can be stacked. Works in single-URL, batch, and interactive modes.
- **Speed sparkline in macOS app:** each active download row now shows a 44×16 pt miniature real-time speed graph that accumulates the last 30 speed readings. Built with SwiftUI `Path` + gradient fill via the new `SparklineView` component.
- **Auto-extract archives:** `kget --extract` automatically runs `unzip`, `tar`, or `7z` on the downloaded file when the extension is `.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz`, or `.7z`. Controllable via the new "Auto-extract archives" toggle in the macOS Settings → Downloads tab.
- **Download scheduling (`--at "HH:MM"`):** defer a CLI download to a specific local wall-clock time. The process sleeps until the target minute is reached, then starts the download. Works with single-URL, advanced, and batch modes.
- **yt-dlp integration (`--ytdlp`, auto-detected):** if `yt-dlp` (or `youtube-dl`) is installed, URLs from YouTube, Vimeo, Twitch, TikTok, Instagram, Bilibili, and 10+ other platforms are automatically routed through it. Quality preset selectable via `--quality best|1080p|720p|480p|360p|audio`. macOS app detects video URLs and adds a global default quality picker in Settings → Downloads.
- **WebDAV support (`webdav://`, `webdavs://`):** new `WebDavDownloader` adapter in `src/webdav/mod.rs` converts `webdav://` → `http://` and `webdavs://` → `https://`, extracts embedded credentials (`webdav://user:pass@host/path`), and injects an HTTP Basic `Authorization` header. Detected automatically from URL scheme; explicit `--webdav` flag also available. Compatible with Synology, Nextcloud, Nextcloud, Apache WebDAV, and any RFC 4918 server.
- **Share Extension (`Share > KGet`):** the macOS Share Extension (`macos-app/ShareExtension/`) is now complete and functional. `ShareViewController` encodes the shared URL as `kget://download?url=<encoded>` and opens the main app via `NSWorkspace`. `KGetApp.swift` parses the new format and starts the download. The extension is compiled and embedded into `KGet.app/Contents/PlugIns/KGetShareExtension.appex` by `build-native-macos.sh`.
- **Public library API overhaul (`src/builder.rs`, `src/error.rs`, `src/events.rs`, `src/checksum.rs`):**
  - **Builder pattern** — `kget::builder(url)` and `kget::batch([...])` entry points replace positional args. Fluent methods: `.output()`, `.connections()`, `.speed_limit()`, `.proxy()`, `.proxy_auth()`, `.sha256/sha512/sha1/md5/blake3()`, `.verify_from()`, `.header()`, `.retry()`, `.range()`, `.quiet()`.
  - **Typed errors** — `KgetError` enum (`Network`, `Io`, `ChecksumMismatch`, `Protocol`, `Cancelled`, `NotFound`, `SidecarError`, `Other`) with `From` impls for `reqwest::Error`, `std::io::Error`, and `Box<dyn Error>`.
  - **Event channel** — `.spawn()` returns `(JoinHandle, Receiver<DownloadEvent>)` with `Progress { percent, speed_bps, eta_secs }`, `Status`, `Completed`, `Error` variants.
  - **Download metrics** — `DownloadResult` struct returned by `.download()` with `path`, `bytes_downloaded`, `avg_speed_bps`, `duration`, `connections_used`, `checksums`.
  - **In-memory download** — `.download_to_bytes() -> Vec<u8>` and `.download_to_reader() -> impl Read` (no filesystem writes).
  - **HTTP range** — `.range(start, end)` sends `Range: bytes=start-end`; works with in-memory and on-disk paths.
  - **Sidecar checksum verification** — `.verify_from(url)` downloads and parses GNU (`<hash>  <file>`) and BSD (`SHA256 (file) = hash`) sidecar files, auto-selects algorithm by hash length.
  - **Multi-algorithm checksums** — SHA-256, SHA-512, SHA-1 (via `sha1` crate), MD5 (via `md-5` crate), BLAKE3 (via `blake3` crate). `ChecksumAlgorithm` enum + `compute_checksum()` in `src/checksum.rs`.
  - **Configurable retry** — `RetryConfig { max_attempts, backoff: Backoff::Exponential { base_ms, max_ms }, retry_on_status }`. Permanent errors (`Cancelled`, `NotFound`, `ChecksumMismatch`) never retry.
  - **Batch with concurrency control** — `BatchBuilder::concurrency(n)` uses a Rayon thread pool; returns `Vec<BatchResult>` (one per URL).
  - **Async API** — `DownloadBuilder::download_async()` and `BatchBuilder::download_all_async()` behind `--features async`. Both use `tokio::task::spawn_blocking` so they never block the executor.

### Fixed
- **`AdvancedDownloader::new()` panicked on HTTP client build failure** — changed return type from `Self` to `Result<Self, …>` so the error propagates instead of crashing.
- **Parallel throttle was per-thread** — with N connections and a 1 MB/s limit, actual throughput was N×1 MB/s. Replaced per-thread busy-wait with a global `Arc<Mutex<TokenBucket>>` shared across all rayon workers; aggregate rate is now bounded correctly.
- **`file.set_len(total_size)` happened before confirming range support** — if the server returned 200 instead of 206, the file was preallocated and then overwritten by a full-stream download producing a corrupted result. Preallocation now only occurs when `supports_range` is confirmed.
- **ISO integrity prompt read from stdin in library/automation context** — `AdvancedDownloader` now has a `ResumePolicy` field (`Ask` / `AlwaysResume` / `AlwaysRestart`). Library callers set `AlwaysResume` to avoid blocking. `Ask` (default) preserves the existing interactive behavior.
- **Wrong ISO MIME type** — `"application/x-iso9001"` (ISO 9001 quality standard) corrected to `"application/x-iso9660-image"`.
- **`verify_file_sha256` printed to stdout unconditionally** — all `println!` calls removed; messages are now sent only via the optional callback.
- **Simple downloader retried on 404/403/410** — permanent 4xx errors now fail immediately; only transient 5xx responses and connection errors are retried.
- **`validate_filename` was insufficient** — now also rejects: null bytes (`\0`), path traversal sequences (`..`), filenames longer than 255 bytes, and Windows reserved device names (CON, PRN, AUX, NUL, COM1–COM9, LPT1–LPT9) — case-insensitive, with or without extension.
- **`sftp/mod.rs`: `CheckResult::Failure` silently continued** — the libssh2 internal error case now returns a hard error and aborts the connection instead of bypassing host-key verification.

### Added (continued)
- **Homebrew tap (`brew install kget`):** `Formula/kget.rb` added to the repository. Install with `brew tap davimf721/kget && brew install kget`. Optional features selectable at install time: `--with-gui` (egui graphical interface) and `--with-torrent` (native BitTorrent client). `release.sh` automatically patches the formula SHA256 after each tag push.
- **egui GUI — missing features parity with macOS app:**
  - **Speed sparkline** per active download (44×16pt, last 30 speed readings, gradient fill).
  - **Clipboard monitor** — polls every 1.5 s; shows dismissable banner with one-click download when a new downloadable URL is detected.
  - **Drag-and-drop URL** — detects `hovered_files` for visual overlay; reads URL from dropped bytes (browser link drags) or from `.url`/`.webloc` shortcut files.
  - **History tab** in sidebar — loads `history.json` from disk; shows all-time entries with date, size, status, error, re-download and Copy URL buttons.
  - **WebDAV URL validation** — `webdav://` and `webdavs://` now accepted by `validate_input()`.
  - **Updated protocol chips** in empty state — HTTP, FTP, WebDAV, Torrent, yt-dlp.

### Changed
- **macOS SwiftUI app — complete redesign:** `NavigationSplitView` layout with collapsible sidebar for filter navigation (All / Active / Completed / Failed with live count badges); clean URL input bar with inline Turbo toggle; simplified 3px thin progress bar with shimmer animation replacing the busy multi-segment bar; download rows with status dot, type badges (Turbo / ISO / Torrent), and compact action icons; `CleanProgressBar` component used throughout; `TypeBadge` component for download type labels; empty state with protocol chips; material-backed window background.
- **egui GUI (Linux/Windows) — complete redesign:** Apple-inspired system-adaptive color palette (light: `#F2F2F7` background, white cards / dark: pure black, `#1C1C1E` cards); left sidebar (180px) with Library navigation and per-category count badges; light/dark toggle button in sidebar; URL input card with Apple-style `↓` icon, inline Turbo/Verify toggles; 3px thin progress bar with shimmer; download cards with status dot, type badges, clean action buttons; proper card shadows; status bar with live stats.
- **egui theme is now system-adaptive:** reads OS dark/light preference at startup; manual override button in sidebar.

## [1.6.3] - 2026-05-21

### Added
- **Metalink support (`.meta4` / `.metalink`):** `kget --metalink file.meta4` (or any URL/path ending in `.meta4`/`.metalink`) parses the RFC 5854 manifest, tries mirrors in priority order, and verifies SHA-256 after download. Works in both CLI (`--metalink`) and interactive mode (`download --metalink`). Auto-detected by file extension — no flag needed for local files.
- **Persistent download history:** every CLI and interactive download is now recorded to `history.json` in the OS config dir. View with `kget --history`; clear with `kget --history-clear` (or `--history-clear completed`). Interactive mode gains `history`, `history clear`, and `history clear completed` commands.

### Security
- **SFTP: SSH host key verification against `~/.ssh/known_hosts`** — connections now check the server key and hard-error on mismatches (possible MITM), emitting a `ssh-keygen -R` hint. Unknown hosts emit a warning but continue (analogous to OpenSSH `StrictHostKeyChecking=accept-new`).

### Fixed
- **macOS native app now shows the correct version after every build.** `build-native-macos.sh` now updates the source `Info.plist` from `Cargo.toml` before compiling, so `Bundle.main` always reads the right version at runtime. Fallback strings in `ContentView` and `SettingsView` changed from hardcoded `"1.6.3"` to `"unknown"` so they never silently show a stale version.
- **`Optimizer::get_peer_limit()` returned bytes/second as peer count.** When a speed limit (e.g. 1 MB/s = 1048576) was set, the method returned that number as the torrent peer limit. Fixed to always return 50.
- **User-Agent was hardcoded as `KGet/1.0`.** Both the simple and advanced HTTP downloaders now send `KGet/1.6.3` (via `env!("CARGO_PKG_VERSION")`), matching the actual release version.

### Added
- **`Content-Disposition` filename support.** When a server provides a `Content-Disposition: attachment; filename=…` header (plain or RFC 5987 `filename*=` form), KGet uses that name for the saved file instead of the URL path segment. Useful for redirected URLs or APIs that serve files under generic paths.

## [1.6.3] - 2026-05-10

### Added
- **Experimental JSONL CLI events:** `--jsonl` emits machine-readable `started`, `progress`, `status`, `completed`, and `error` events for agents, scripts, and future frontends.
- **GUI filtering:** macOS and the Rust GUI now support status filters for all, active, completed, and failed/cancelled downloads.
- **More download actions:** macOS and the Rust GUI now expose quick actions for Copy URL, Open File, Open Folder, and Copy SHA256 when a checksum is available.
- **Expected SHA256 in the Rust GUI:** the Linux/Windows GUI can pass an expected SHA256 hash into the download worker.

### Changed
- **macOS settings now affect real behavior:** advanced mode by default, completion notifications, and speed limit settings are persisted and applied to new downloads.
- **Version display cleanup:** macOS app and extension metadata now use 1.6.3, and visible version labels read from bundle metadata instead of hardcoded strings.
- **Speed limits now throttle HTTP downloads:** simple and advanced HTTP downloads honor the configured byte-per-second limit.

### Fixed
- **Advanced download metadata fallback:** when `HEAD` fails or omits `Content-Length`, KGet now probes with `Range: bytes=0-0` before giving up.
- **Resume progress accuracy:** advanced downloads now initialize progress from the existing partial file size instead of visually restarting from zero.
- **JSONL mode no longer mixes advanced human progress lines into machine output.**

## [1.6.2] - 2026-04-28

### Fixed
- **SFTP downloads were completely non-functional.** The previous implementation passed the full `sftp://…` URL string directly to `TcpStream::connect` and used it as the remote file path, causing an immediate connection error on every SFTP call. The module is now fully rewritten:
  - URL is parsed to extract `host`, `port`, `username`, and `remote_path` correctly.
  - Authentication tries in priority order: password embedded in the URL → running SSH agent → default key files (`~/.ssh/id_ed25519`, `~/.ssh/id_rsa`, `~/.ssh/id_ecdsa`).
  - File is streamed in 32 KB chunks with a real-time progress bar.
  - Clear, actionable error messages at every failure point.
- **FTP anonymous login failed when the URL contained no username.** `url.username()` from the `url` crate returns an empty string `""` (not `None`) when the URL has no user segment. Passing `""` to `ftp.login()` caused anonymous FTP servers to reject the connection. The downloader now falls back to `"anonymous"` in that case.

### Added
- **Interactive mode is now fully implemented.** Previously `kget --interactive` opened a REPL that only printed `"Would download: …"` without performing any actual download. The mode is now feature-complete:
  - Unicode block-font ASCII art banner on entry.
  - `rustyline` line editor with persistent command history.
  - `download [flags] <url>` — dispatches to the correct downloader based on flags:
    - Default: simple HTTP/HTTPS with retry and progress bar.
    - `-a` / `--advanced` / `--turbo`: `AdvancedDownloader` (parallel byte-range, resumable).
    - `--ftp`: FTP downloader with anonymous fallback.
    - `--sftp`: SFTP downloader with multi-method SSH auth.
    - `--torrent` or auto-detected `magnet:?` prefix: native torrent engine.
    - `-o <path>`, `-q` (quiet), `--sha256 <hash>` flags supported.
  - `config [show | set <key> <value>]`: reads and persists settings (`connections`, `speed-limit`, `compression`, `cache`).
  - `clear`, `version`, `help` / `?` commands; `get`, `dl` as aliases for `download`.
  - Errors are printed and the REPL continues — a failed download never crashes the session.

### Changed
- **Mutex lock error handling in `AdvancedDownloader`:** all `.unwrap()` calls on `Mutex::lock()` replaced with `.expect("…")` and descriptive messages, making panics easier to diagnose if a lock is ever poisoned.
- **`Optimizer` public API cleanup:** removed `#[allow(dead_code)]` from the public methods `compress`, `get_cached_file`, and `cache_file` — these are valid library API surface and the suppression was masking legitimate lint signal.

## [1.6.1] - 2026-04-27

### Added
- macOS app now validates magnet links before creating a download card.
- Completed downloads include Open File and Open Folder actions.
- macOS app context menu on download cards: Copy URL, Open Folder, Restart, and Remove.
- Keyboard shortcuts in the macOS app: `Cmd+V`, `Cmd+L`, `Esc`, and `Delete`.
- Expected SHA256 verification through CLI `--sha256 <hash>` and library `DownloadOptions::expected_sha256`.
- Public `verify_file_sha256` helper for library users.
- Native completion and failure notifications for the Rust GUI on Linux and Windows through `notify-rust`.

### Changed
- Duplicate URL or magnet submissions now focus the existing macOS download card instead of adding another card.
- Advanced downloads respect optimizer connection limits and reject invalid byte-range responses.
- Library documentation was refreshed in English, Portuguese, and Spanish for the current API.

### Fixed
- Invalid magnet links are rejected before starting the torrent backend.
- SHA256 mismatch now fails the download instead of only printing the calculated hash.

## [1.6.0] - 2026-03-02

### Added
- **Native macOS App (SwiftUI):** Completely redesigned native macOS application with deep system integration.
  - URL scheme handlers (`kget://`, `magnet:`)
  - File associations (`.torrent` files)
  - Menu bar integration with quick actions
  - macOS Services menu support
  - Native notifications
  - Drag-and-drop DMG installer with visual guide (boxes, arrow, instruction text)
- **Improved Cross-Platform GUI:** Major visual overhaul for the egui-based GUI (Linux/Windows).
  - Download list with multiple concurrent downloads tracking
  - TURBO badge for parallel downloads mode
  - ISO badge for ISO files with automatic integrity verification
  - Multi-segment progress bar showing parallel connections (C1, C2, C3, C4)
  - Verification progress bar with purple theme and shield animation
  - Connections indicator (4x) for turbo mode
  - Real-time speed and ETA display
  - Empty state with protocol icons
  - One-line URL input with integrated controls
  - Compact layout with truncated filenames and URLs
  - Proper button sizing and alignment
- **Visual Improvements:**
  - Enhanced dark theme with better contrast
  - Animated shimmer effects on progress bars
  - Status-colored badges and icons
  - Improved typography and spacing
  - DMG installer background with dark theme, rounded boxes, chevron arrow, and instruction text
- **Native Torrent Client (librqbit):** Built-in BitTorrent support - no external apps needed!
  - Magnet link downloads work directly in the GUI
  - DHT peer discovery, parallel piece downloading
  - Real-time progress with speed and ETA
  - Expandable file list showing individual file progress (macOS app)
  - Green TORRENT badge in download list
- **Refactored GUI (Linux/Windows):** Complete visual overhaul
  - Clean, modern dark theme with consistent color palette
  - Responsive layout that adapts to window size
  - Smart truncation for long filenames and paths
  - Inline folder selector with visual indicator
  - Turbo mode and SHA256 verification toggles
  - Shimmer animation on progress bars
  - Retry button for failed downloads
  - Status bar with active/completed counts
- **Cross-Platform Build Script:** `build-cross.sh` for compiling Linux and Windows binaries from macOS
- **Automated Test Suite:** 108+ tests covering torrents, CLI, config, and downloads
  - New `tests/torrent_tests.rs` with 42 torrent-specific tests
  - `run-tests.sh` script for full test execution
  
### Changed
- **GUI feature now includes torrent-native:** Building with `--features gui` automatically enables native torrent support
- **Progress calculation:** Fixed weighted progress for multi-file torrents
- **Code quality:** Refactored `gui.rs` from 975 to 780 lines following Clean Code principles
- **Dependencies:** Updated reqwest to 0.13.2 with hickory-dns

### Fixed
- Torrent downloads opening external app instead of downloading in GUI
- Progress bar "spasming" during downloads - now only increases
- DHT persistence lock conflict with `disable_dht_persistence: true`
- Layout overflow issues with long URLs and filenames

### Technical
- Uses `librqbit` 8.1.1 for native BitTorrent protocol
- Session management with `Arc<Session>` for proper cleanup
- JSON output format for torrent file lists and progress

## [1.5.4] - 2026-02-27

### Added
- **macOS App Bundle:** Native `.app` bundle for macOS users with easy drag-and-drop installation.
- **Easier version flag:** Use `kget -v` or `kget --version` to display version (changed from `-V`).
- **Comprehensive test suite:** Added 65+ tests covering unit tests, CLI integration tests, and mock server tests.
  - Unit tests for `utils`, `config`, `download`, `optimizer`, `progress`, and URL parsing.
  - CLI tests verifying all command-line flags and options.
  - Mock server tests using `wiremock` for HTTP download simulation without real network requests.
- **Testing infrastructure:** Added `wiremock`, `assert_cmd`, `predicates`, and `tokio-test` as dev-dependencies.

### Changed
- **Code cleanup:** Resolved all 25 compiler warnings for a cleaner build output.
- **Removed duplicate SFTP stub:** Consolidated SFTP implementation by removing unused `ftp/sftp.rs` file that conflicted with `sftp/mod.rs`.
- **Public API improvements:** Exported `get_filename_from_url_or_default`, `resolve_output_path`, and `print` functions from library root.

### Fixed
- Removed unused imports across multiple modules (`BufWriter`, `Path`, `Read`, `Write`, `Url`, `Session`, `Sftp`, etc.).
- Fixed unnecessary `mut` declarations in `download_whole()`, `download_chunks_parallel()`, and `download_worker()`.
- Prefixed intentionally unused function parameters with `_` (`output_dir`, `quiet`, `proxy`, `optimizer` in torrent module).
- Added `#[allow(dead_code)]` annotations for fields and structs reserved for future use (`TransmissionSettings`, `optimizer` field in downloaders).

## [1.5.3] - 2025-12-23

### Added
- **Torrent backend selection:** magnet links can now be handled by different backends.
- **Default torrent behavior (no extra features):** if the URL is a `magnet:?` link, KGet opens it using the system's default BitTorrent client (automatic detection via OS handler).
- **Optional Transmission RPC backend:** build with `--features torrent-transmission` and set `KGET_TORRENT_BACKEND=transmission` to download via Transmission RPC.
- **Transmission settings helper:** centralized settings for host/port/paths and optional auth (env-compatible).

### Changed
- **GUI footer:** app version is displayed in the bottom-right corner.
- **GUI window sizing:** improved default/min window sizing for a better first launch experience.

### Fixed
- Build fixes and feature-gating improvements for optional components (torrent backends / GUI split).

## [1.5.2] - 2025-12-19

### Added
- **ISO Smart Handling**: Automatic detection of `.iso` files via URL and MIME type.
- **Corruption Prevention**: ISO files now bypass decompression/optimization layers to ensure binary 1:1 integrity.
- **Integrity Verification**: Added optional SHA256 checksum calculation at the end of ISO downloads.
- **Windows Dual Mode**: The application now runs without a console window when launched via Explorer, but automatically attaches to the terminal when run via CLI.

### Fixed
- **Memory & Disk Optimization**: Refactored `AdvancedDownloader` to use streaming writes with `BufWriter`, drastically reducing RAM usage and preventing 100% disk active time issues.
- **Verification Prompt**: Fixed bug where integrity check was running automatically in advanced mode; it now correctly asks the user for confirmation.
- **UI/UX**: Cleaned up terminal output during parallel downloads for a smoother progress bar experience.
- **GUI Icon**: Fixed issue with loading the application window icon.
- Fixed Rust compiler error `E0382` regarding `Mime` type ownership in `download.rs`.
- Improved parallel chunk writing safety for binary-heavy files.

## [1.5.1] - 2025-12-18

### Added
- Optional `gui` Cargo feature to make GUI dependencies opt-in; compile with `--features gui` to enable GUI support.
- Top-level convenience functions: `kget::download(...)` and `kget::advanced_download(...)` for easier library usage.
- `create_progress_bar_factory(...)` exported to let consumers create `indicatif` progress bars.
- `examples/lib_usage.rs` example demonstrating library usage.
- Docker development instructions and `docker-compose` integration to simplify building, testing and contributing.

### Changed
- Updated README and `LIB.md` with library usage instructions and examples.
- `CONTRIBUTING.md` and translations updated with Docker contributor workflow.
- GUI code split: `gui_types` module added so CLI builds without GUI feature.

### Fixed / Misc
- Minor documentation fixes and translation updates (PT-BR/ES).


## [1.5.0] - 2025-05-26

### Added
- New public Rust crate: KGet can now be used as a library in your own Rust projects, click [here](LIB.md) to see more.
- Improved GUI: larger fonts, better layout, and more intuitive controls.
- Clipboard integration for easy pasting of URLs.
- Download button and cancel button now always visible and functional in the GUI.
- **Interactive mode:** Run `kget --interactive` for a REPL-like experience with commands such as `download <url> [output]`, `help`, and `exit`.

### Changed
- Project renamed from "KelpsGet" to "KGet" for simplicity and consistency.
- Versioning scheme updated from 0.1.4 to 1.5.0 to allow for more frequent minor updates and clearer release tracking.
- Features list moved from README to CHANGELOG for easier maintenance and to keep the README concise.

### Removed
- Redundant or overly detailed features section from the README (now see CHANGELOG for all features).

## [0.1.4] - 2025-05-22

### Added
- Graphical User Interface (GUI) for easier downloads.
- FTP download support.
- SFTP download support (password and key-based authentication).
- Torrent download support via magnet links (integrates with Transmission daemon).
- Detailed instructions for Transmission daemon setup in README.

### Changed
- Refined output path determination to align comportamento with `wget`.
- Ensured `final_path` is always absolute to prevent "No such file or directory" errors in CWD.
- Updated README in English, Portuguese, and Spanish to reflect all new features and setup instructions.

### Fixed
- Resolved "No such file or directory" error when downloading without `-O` by ensuring absolute paths.
- Corrected `validate_filename` to only check the base filename, not the full path.
- Addressed potential issues with `map_err` in `main.rs` for torrent and HTTP downloads.

## [0.1.3] - 2025-03-11

### Added
- Advanced download mode with parallel chunks and resume capability
- Automatic compression support (gzip, brotli, lz4)
- Intelligent caching system for faster repeated downloads
- Speed limiting and connection control
- Multi-language documentation support

### Changed
- Improved error handling and user feedback
- Enhanced progress bar with more detailed information
- Optimized memory usage for large file downloads
- Updated proxy configuration system

### Fixed
- Fixed proxy authentication issues
- Resolved cache directory creation problems
- Fixed compression level handling
- Corrected file path handling on Windows

### Security
- Added secure proxy connection handling
- Improved URL validation
- Enhanced file name sanitization
- Added space checking before downloads

## [0.1.2] - 2025-03-10

### Added
- Proxy support (HTTP, HTTPS, SOCKS5)
- Proxy authentication
- Custom output file naming
- MIME type detection

### Changed
- Improved download speed calculation
- Enhanced progress bar display
- Better error messages
- Updated documentation

### Fixed
- Fixed connection timeout issues
- Resolved file permission problems
- Corrected URL parsing
- Fixed progress bar display on Windows

## [0.1.1] - 2025-03-09

### Added
- Silent mode for script integration
- Basic progress bar
- File size display
- Download speed tracking

### Changed
- Improved error handling
- Enhanced command-line interface
- Better file handling
- Updated installation instructions

### Fixed
- Fixed path handling issues
- Resolved permission problems
- Corrected progress display
- Fixed file overwrite behavior

## [0.1.0] - 2025-03-08

### Added
- Initial release
- Basic file download functionality
- Command-line interface
- Basic error handling
- Cross-platform support
