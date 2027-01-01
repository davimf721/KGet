# Privacy policy

Last updated: January 1, 2027

This policy covers KGet: the `kget` command line tool, the desktop apps for Windows, Linux and macOS, and the browser
extension. It applies to KGet 1.9.0 and later, and says where versions differ. KGet is free, open source software by
[davimf721](https://github.com/davimf721).

## In short

- KGet has no account, no ads, no telemetry, no analytics and no crash reports.
- KGet has no server of its own. The author does not receive your links, files, history, passwords or settings.
- KGet keeps what it needs on your computer, and connects to the sites you download from and to the services listed
  below.

## What KGet keeps on your computer

These files are in KGet's folder: `%APPDATA%\kget` on Windows, `~/.config/kget` on Linux and
`~/Library/Application Support/kget` on macOS.

- **Download history** (`history.db`): the link, file name, folder, size, dates, checksum, tags, result and any error
  of each download, for the last 10,000 downloads. User names and passwords in a link are left out (in version 1.9, an
  error message could still contain them).
- **Download queue** (`jobs.db`, and `gui-downloads.json` for the desktop app): what KGet needs to start or resume a
  download. In `jobs.db` this includes the whole link and the HTTP headers sent with it, such as cookies. Headers stay
  there until you remove the download from the queue, also after it finishes. Only the last 500 finished, failed or
  cancelled downloads are kept.
- **Settings** (`config.json`), **commands typed in the interactive mode** (`repl_history.txt`), a **log** of the
  background service (`daemon.log`) and the date and answer of the last update check (`update-check.json`).

Next to an unfinished download, KGet keeps a `.part` file, and sometimes a `.kget` file with the link and the progress.
They are removed when the download completes. The first time you connect to an SFTP server, KGet adds its key to
`~/.ssh/known_hosts`, as SSH does. The macOS app also keeps its options in the system's preferences.

**Secrets in links.** Some links carry a secret, such as `?token=...`. From version 1.10.0, KGet hides the ones it
recognizes in the history, the log and the finished downloads of the queue, unless you turn that off. Version 1.9 keeps
the whole link there, and also passwords typed in the interactive mode. [SECURITY.md](SECURITY.md#secrets-in-links) has
the details.

## Passwords

KGet saves a password only when you ask it to: with `--save-credentials`, `--credentials add` or `--save-config`, or by
choosing to save it in the app. This covers FTP, SFTP, WebDAV and proxy passwords, SSH key passphrases and Hugging Face
tokens. They go to your system's own password store: Windows Credential Manager, the macOS Keychain, or Secret Service
on Linux. They are not written to `config.json`, the history or the log. The exception is a password typed inside the
proxy's address (`http://user:password@proxy`): with `--save-config`, it is saved in `config.json` with the address, so
use `--proxy-user` and `--proxy-pass` instead.

KGet uses a saved password only to sign in to the server, proxy or key it was saved for.

## What KGet sends, and to whom

Any server you connect to can see your IP address. KGet also tells web servers its name and version (`KGet/1.9.0`).

- **The site or server you download from**, and any it redirects to: the address of the file, and the user name,
  password, headers or cookies you gave for it. From version 1.10.0, KGet also sends the site's own address as
  `Referer`; you can turn that off.
- **Your proxy**, if you set one. It is used for HTTP and HTTPS. FTP, SFTP, torrents and yt-dlp do not use it.
- **Torrents:** trackers, the public DHT network and other people sharing the same torrent can see your IP address and
  which torrent you are downloading. While it runs, KGet also uploads parts of it to them, and may look for others on
  your local network. If your copy of KGet has no torrent client, it opens the link in your torrent app.
- **Video sites:** KGet runs [yt-dlp](https://github.com/yt-dlp/yt-dlp), a separate program that you install. It
  connects to the video site and follows your own yt-dlp settings.
- **AI models:** `hf://` links connect to Hugging Face, with your token if you have one set up on your computer.
  `ollama://` links connect to the Ollama registry.
- **GitHub, for updates:** the desktop apps ask GitHub at most once a day whether there is a new version. You can turn
  this off in Settings. (The macOS app does this from version 1.10.0.) On the command line, only `--check-update`,
  `--doctor` and `kget update` ask. Updates are downloaded from GitHub or by the package manager you used.
- **Anthropic, only if you ask for it:** `kget --rules suggest --ai` sends your own API key and counts of the sites,
  file extensions and file types in your history. It sends no links, file names or folders. KGet shows you the counts
  and asks before it sends them.

If you connect an AI assistant to KGet with `kget mcp`, that assistant can read your downloads and history through it,
and its own privacy policy applies to what it does with them.

**Clipboard.** To offer to download a link you copied, the macOS app looks at the clipboard while it is open. The
Windows and Linux app does this only if you turn it on. The text is used only to look for a link, and nothing is sent
unless you start the download.

## Browser extension

The extension talks only to the KGet installed on your computer. When you send it a download, it passes on the link and
the address of the page it came from, which goes to the site you download from as `Referer`.

These are off until you turn them on, and the browser asks for your permission: taking over browser downloads, sending
the site's cookies with a download, and, from version 1.10.0, listing the video and audio files of the page you are on.
That list is kept in memory only.

## Sharing

The author does not sell or share your data, because the author does not have it. GitHub, crates.io and similar sites
publish how many times KGet was downloaded, as totals only. Those sites, and every service named above, have their own
privacy policies.

## Deleting your data

- History: `kget --history-clear` removes all of it. The history screen of the Windows and Linux app removes one item
  at a time.
- One download in the queue: `kget queue rm <id>`.
- Saved passwords: `kget --credentials list`, then `kget --credentials delete <target>`.
- Everything else: quit KGet, run `kget daemon stop`, and delete KGet's folder.

Uninstalling KGet does not delete its folder, your saved passwords or the files you downloaded.

## Changes and contact

Changes to this policy are made in this file, and its
[history](https://github.com/davimf721/KGet/commits/main/PRIVACY.md) shows each one. For questions,
[open an issue](https://github.com/davimf721/KGet/issues). Issues are public, so do not put passwords or private links
in them.
