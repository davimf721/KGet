# Security Policy

## Supported Versions

Only the latest minor version receives security fixes; to get them, update to
its newest release.

| Version         | Supported |
| --------------- | --------- |
| 1.9.x           | Yes       |
| 1.8.x and older | No        |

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
same user, and never the system bus. The `kget` command, macOS and Windows are
not affected.

The fix is only in `zbus` 6.9.0, and there is no fixed 5.x. The newest
`tray-icon` (0.29.0) and `egui` (0.38.1, through `accesskit_unix` 0.24.2) still
need `zbus` 5. Building `egui` without accessibility would not remove it, because
of the tray icon, and would shut out people who use a screen reader.

This exception was added on 2026-12-27 and is reviewed by 2027-01-31, or sooner
when `tray-icon` and `accesskit_unix` move to `zbus` 6. It must be removed when
`cargo tree -i zbus@5 --target all --all-features` finds nothing.
