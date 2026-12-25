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
