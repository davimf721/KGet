# Contract of `--jsonl`, the daemon and the native host

The JSON files list what the apps rely on, field by field: the events of `kget --jsonl`,
the JSON-RPC methods of `kget daemon` and the messages of `kget native-host`.
`tests/contract_tests.rs` checks KGet against them.

- **Adding** an event or a field to `src/events.rs`, or a field to a job, is allowed, but the
  tests fail until it is listed here, so that it is protected from then on. Add a new
  method or error code here too: the tests do not notice those.
- **Removing, renaming or changing the type** of something listed here breaks the
  apps. It needs a new protocol version (`JSONL_VERSION` in `src/events.rs`,
  `PROTOCOL_VERSION` in `src/daemon/protocol.rs`, `NATIVE_PROTOCOL_VERSION` in
  `src/native_host/mod.rs`), not an edit of these files.
- A new field of a type that is read back (`JsonEvent`, `JobInfo`, ...) must be an
  `Option` or have `#[serde(default)]`: a new `kget` talks to an older daemon and
  reads jobs saved by an older version.
- A **new value** of a field with a fixed list (`"=a|b"`) is an addition too: first check what
  the apps do with a value they do not know, then add it to the list. The tests only
  notice it when a run produces it. Removing or renaming a value breaks the apps.
- `meta` is in the list because the apps read it, but KGet does not send it today.
- `native-host-v1.json` has the messages between the browser extension and
  `kget native-host`: `requests` (a message without an optional field must work too),
  `results`, `messages` (the envelope and what the host pushes) and `examples`. Its
  shapes also use the `types` of `daemon-v1.json`. The extension updates apart from KGet,
  so an old one must keep working with a new host; its own tests
  (`browser-extension/tests/contract.test.js`) read the same file.
- `error_codes` has the codes of `error` events written out in the source, which the tests look
  for there. The ones of `KgetError::code` and the numbers of the daemon are in
  `tests/contract_tests.rs`.
- Each line about one of several downloads also has its `url` (`--batch`, `--glob`) and,
  with `--glob --via-daemon`, its `job_id`.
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
