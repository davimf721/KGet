# Contract of `--jsonl` and the daemon

`jsonl-v1.json` and `daemon-v1.json` list what the apps rely on: the events of
`kget --jsonl` and the JSON-RPC methods of `kget daemon`, field by field.
`tests/contract_tests.rs` checks KGet against them.

- **Adding** an event, a method, a field or an error code passes without touching
  these files. Add it here too, so that it is protected from then on.
- **Removing, renaming or changing the type** of something listed here breaks the
  apps. It needs a new protocol version (`JSONL_VERSION` in `src/events.rs`,
  `PROTOCOL_VERSION` in `src/daemon/protocol.rs`), not an edit of these files.
- A new field of a type that is read back (`JsonEvent`, `JobInfo`, ...) must be an
  `Option` or have `#[serde(default)]`: a new `kget` talks to an older daemon and
  reads jobs saved by an older version.
- A **new value** of a field with a fixed list (`"=a|b"`) is an addition too: first check what
  the apps do with a value they do not know, then add it to the list. The tests only
  notice it when a run produces it. Removing or renaming a value breaks the apps.
- `meta` is in the list because the apps read it, but KGet does not send it today.
- The protocol between the browser extension and `kget native-host` is not here;
  `tests/native_host_tests.rs` covers part of it.
- Not in the contract: the text of messages, the order of the fields, how often
  `progress` comes, and the settings inside `config`, except the ones listed.

## Notation

| Written | Meaning |
|---------|---------|
| `"string"`, `"int"`, `"number"`, `"bool"`, `"object"` | A value of this type |
| `"int\|null"` | The field is always there; its value may be `null` |
| `"=a\|b"` | One of these texts |
| `"name?"` (key) | The field may be missing |
| `[x]` | A list of `x` |
| `"@job"` | The shape with this name in `types` |
