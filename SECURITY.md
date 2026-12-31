# Security Policy

## Supported Versions

Only the latest minor version receives security fixes; to get them, update to
its newest release.

| Version         | Supported |
| --------------- | --------- |
| 1.10.x          | Yes       |
| 1.9.x and older | No        |

## Secrets in links

Some links carry a secret after the `?`: `?token=...`, `?key=...`, `?password=...`, `?X-Amz-Signature=...`. Whoever has
such a link can download the file, so KGet shows and records `***` in place of the secret: in messages, `--jsonl`
events, logs, titles, the history, and the commands typed in the interactive mode. The download itself uses the
whole link.

**A link saved without its secret cannot be downloaded again from the history.** KGet says so (error code
`link_secret_removed`) instead of trying a link that does not work: copy the link from the site again. A download that
has not finished, or a job the daemon still has in memory, keeps the whole link and resumes as usual. The daemon's
queue (`jobs.db`) and the desktop app's list of unfinished downloads (`gui-downloads.json`) hold it on disk until the
download completes; only your user can read these files.

**Updating from KGet 1.9 or older cleans the links that are already saved.** The first time KGet 1.10 opens the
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

With KGet 1.10 installed:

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

## Dependency review

The release lockfile uses `librqbit` 9.0.1 for the optional native torrent
client. Its uTP dependency currently pulls `ringbuf` 0.4.8, for which
RUSTSEC-2026-0293 is listed. The vulnerable operation requires an element's
`Drop` implementation to panic. `librqbit-utp` uses that ring buffer only as
`SharedRb<Heap<u8>>`; `u8` has no `Drop` implementation, so this condition is
not reachable in KGet's dependency graph. The narrowly scoped `audit.toml`
exception is intentional, and must be removed when librqbit updates its uTP
dependency.

On Linux, the tray icon and the support for screen readers of the desktop app talk
to D-Bus through `zbus` 5.19.0, for which
[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724) (medium,
5.5) is listed: a message with an unknown header field or flag makes the
program stop reading from the bus. Current versions of both common buses,
`dbus-daemon` and `dbus-broker`, let such messages through. The tray icon and the
support for screen readers of that running KGet then stop working until it is
started again. It gives no access to files, passwords or downloads. KGet uses
only the buses of the user's own session, where the sender is a program of the
same user, and never the system bus. The `kget` command without the `gui`
feature, macOS and Windows are not affected.

The fix is only in `zbus` 6.9.0, and there is no fixed 5.x. The newest
`tray-icon` (0.29.0) and `egui` (0.38.1, through `accesskit_unix` 0.24.2) still
need `zbus` 5. Building `egui` without accessibility would not remove it, because
of the tray icon, and would shut out people who use a screen reader.

This exception was added on 2026-12-27 and is reviewed by 2027-01-31, or sooner
when `tray-icon` and `accesskit_unix` move to `zbus` 6. It must be removed when
`cargo tree -i zbus@5 --target all --all-features` finds nothing.
