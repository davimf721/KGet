//! Contract of `kget --jsonl`, the daemon (KGE-135) and the native-messaging
//! host of the browser extension (KGE-154).
//!
//! The JSON files in `tests/contract/` list, field by field, what the apps
//! and the extension rely on. Something removed, renamed or with
//! another type fails here; something added passes. See
//! `tests/contract/README.md` for the rules and the notation.
//!
//! Two kinds of test: every type is read and written back with all of its
//! fields filled in (which also covers events that need a torrent swarm), and
//! the real binary runs downloads and a daemon whose output is checked.

mod common;

use kget::daemon::DaemonPaths;
use kget::daemon::client::DaemonClient;
use kget::daemon::protocol::{self, RpcError, SubscribeParams, codes};
use kget::daemon::service::Backend;
use kget::daemon::transport::Endpoint;
use kget::native_host::install::DEFAULT_CHROME_EXTENSION_ID;
use kget::native_host::{NATIVE_PROTOCOL_VERSION, NativeHost, framing};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::TempDir;

const BODY: &[u8] = b"kget contract test";

// ============================================================================
// The contract files
// ============================================================================

struct Contract(Value);

impl Contract {
    fn jsonl() -> Self {
        Self(serde_json::from_str(include_str!("contract/jsonl-v1.json")).unwrap())
    }

    fn daemon() -> Self {
        Self(serde_json::from_str(include_str!("contract/daemon-v1.json")).unwrap())
    }

    /// With the types of the daemon, whose jobs and events the host passes on.
    fn native_host() -> Self {
        let mut c: Value =
            serde_json::from_str(include_str!("contract/native-host-v1.json")).unwrap();
        let daemon = Self::daemon().0;
        c["types"] = daemon["types"].clone();
        c["types"]["daemon_version"] = daemon["methods"]["version"].clone();
        Self(c)
    }

    /// The shape of a `--jsonl` event, whichever list it is in.
    fn event(&self, name: &str) -> Option<&Value> {
        let lists = self.0.as_object().unwrap().iter();
        lists
            .filter(|(key, _)| key.ends_with("_events") || *key == "events")
            .find_map(|(_, list)| list.get(name))
    }

    /// The object at `key` (`events`, `methods`, ...).
    fn map(&self, key: &str) -> &Map<String, Value> {
        self.0[key].as_object().unwrap_or_else(|| panic!("{key}"))
    }

    /// Follow `"@name"` to the shape in `types`.
    fn resolve<'a>(&'a self, shape: &'a Value) -> &'a Value {
        match shape.as_str().and_then(|s| s.strip_prefix('@')) {
            Some(name) => {
                let found = &self.0["types"][name];
                assert!(!found.is_null(), "no type {name} in the contract");
                self.resolve(found)
            }
            None => shape,
        }
    }

    /// Objects that may be `null` as a whole (`throttle.profile`, ...).
    fn nullable_object(&self, field: &str) -> bool {
        self.0["nullable_objects"]
            .as_array()
            .is_some_and(|l| l.iter().any(|f| f == field))
    }

    /// What is wrong with `value` for `shape`. With `full`, a field that may
    /// be missing or `null` must be there too.
    fn problems(&self, shape: &Value, value: &Value, full: bool) -> Vec<String> {
        let mut out = Vec::new();
        self.check(shape, value, full, "", &mut out);
        out
    }

    fn check(&self, shape: &Value, value: &Value, full: bool, at: &str, out: &mut Vec<String>) {
        match self.resolve(shape) {
            Value::Object(fields) => {
                let Some(object) = value.as_object() else {
                    return out.push(format!("{at}: expected an object, got {value}"));
                };
                for (key, shape) in fields {
                    let (name, optional) = match key.strip_suffix('?') {
                        Some(name) => (name, true),
                        None => (key.as_str(), false),
                    };
                    let at = format!("{at}.{name}");
                    match object.get(name) {
                        None if optional && !full => {}
                        None => out.push(format!("{at}: missing (removed or renamed?)")),
                        Some(Value::Null) if !full && self.nullable_object(name) => {}
                        Some(v) => self.check(shape, v, full, &at, out),
                    }
                }
            }
            Value::Array(item) => match value.as_array() {
                Some(list) => {
                    for (i, v) in list.iter().enumerate() {
                        self.check(&item[0], v, full, &format!("{at}[{i}]"), out);
                    }
                }
                None => out.push(format!("{at}: expected a list, got {value}")),
            },
            Value::String(text) => {
                let (kind, nullable) = match text.strip_suffix("|null") {
                    Some(kind) => (kind, true),
                    None => (text.as_str(), false),
                };
                let ok = match kind {
                    _ if value.is_null() => nullable && (!full || kind == "any"),
                    "any" => true,
                    "string" => value.is_string(),
                    "int" => value.is_i64() || value.is_u64(),
                    "number" => value.is_number(),
                    "bool" => value.is_boolean(),
                    "object" => value.is_object(),
                    _ => match kind.strip_prefix('=') {
                        Some(texts) => value
                            .as_str()
                            .is_some_and(|v| texts.split('|').any(|t| t == v)),
                        None => panic!("{at}: unknown notation {text}"),
                    },
                };
                if !ok {
                    out.push(format!("{at}: expected {text}, got {value}"));
                }
            }
            other => panic!("{at}: unknown notation {other}"),
        }
    }

    /// A value with every field of `shape`; `n` picks among fixed texts. With
    /// `nulls`, whatever may be `null` is.
    fn sample(&self, shape: &Value, n: usize, nulls: bool) -> Value {
        match self.resolve(shape) {
            Value::Object(fields) => fields
                .iter()
                .map(|(key, shape)| {
                    let name = key.trim_end_matches('?');
                    let value = if nulls && self.nullable_object(name) {
                        Value::Null
                    } else {
                        self.sample(shape, n, nulls)
                    };
                    (name.to_string(), value)
                })
                .collect(),
            Value::Array(item) => json!([self.sample(&item[0], n, nulls)]),
            Value::String(text) if nulls && text.ends_with("|null") => Value::Null,
            Value::String(text) => match text.trim_end_matches("|null") {
                "string" => json!("text"),
                "int" => json!(7),
                "number" => json!(1.5),
                "bool" => json!(true),
                "object" => json!({}),
                "any" => Value::Null,
                texts => {
                    let texts: Vec<_> = texts.trim_start_matches('=').split('|').collect();
                    json!(texts[n % texts.len()])
                }
            },
            other => panic!("unknown notation {other}"),
        }
    }
}

/// Everything in `wanted` that `got` does not have with the same value.
fn lost(wanted: &Value, got: &Value, at: &str) -> Vec<String> {
    match (wanted, got) {
        (Value::Object(w), Value::Object(g)) => w
            .iter()
            .flat_map(|(k, v)| {
                let at = format!("{at}.{k}");
                match g.get(k) {
                    Some(g) => lost(v, g, &at),
                    None => vec![format!("{at}: lost (removed or renamed?)")],
                }
            })
            .collect(),
        (Value::Array(w), Value::Array(g)) if w.len() == g.len() => w
            .iter()
            .zip(g)
            .enumerate()
            .flat_map(|(i, (w, g))| lost(w, g, &format!("{at}[{i}]")))
            .collect(),
        _ if wanted == got => Vec::new(),
        _ => vec![format!("{at}: {wanted} became {got}")],
    }
}

/// Fields of `value` that `shape` does not list.
fn unlisted(c: &Contract, shape: &Value, value: &Value, at: &str) -> Vec<String> {
    match (c.resolve(shape), value) {
        (Value::Object(fields), Value::Object(object)) => object
            .iter()
            .flat_map(|(name, v)| {
                let at = format!("{at}.{name}");
                match fields.get(name).or_else(|| fields.get(&format!("{name}?"))) {
                    Some(shape) => unlisted(c, shape, v, &at),
                    None => vec![at],
                }
            })
            .collect(),
        (Value::Array(item), Value::Array(list)) => list
            .iter()
            .flat_map(|v| unlisted(c, &item[0], v, &format!("{at}[]")))
            .collect(),
        _ => Vec::new(),
    }
}

/// Rust types that become JSON, read from a source file as rustfmt lays it
/// out: type -> (its serde tag, variant -> fields). A struct has one variant,
/// `""`. Unlike a sample, the source also shows a field that is left out
/// when it is empty.
#[derive(Debug, Default, PartialEq)]
struct SourceType {
    tag: Option<String>,
    variants: BTreeMap<String, BTreeSet<String>>,
}

/// Panics at a serializable type or a field written in a way it does not
/// know: skipping it would leave it without protection.
fn source_types(source: &str) -> BTreeMap<String, SourceType> {
    /// `pub(crate) r#type: String,` -> `type`
    fn field(text: &str) -> Option<String> {
        let name = text.split_once(':')?.0;
        let name = match name.strip_prefix("pub") {
            Some(rest) if rest.starts_with(['(', ' ']) => rest.rsplit(' ').next()?,
            _ => name,
        };
        let name = name.strip_prefix("r#").unwrap_or(name);
        let ident = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        (!name.is_empty() && name.chars().all(ident)).then(|| name.to_string())
    }
    fn snake(name: &str) -> String {
        let mut out = String::new();
        for c in name.chars() {
            if c.is_uppercase() && !out.is_empty() {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        }
        out
    }
    /// The attribute that starts at `line`, up to its closing bracket.
    fn attribute<'a>(line: &str, lines: &mut impl Iterator<Item = &'a str>) -> String {
        let mut text = line.trim().to_string();
        while text.matches('[').count() > text.matches(']').count() {
            text.push_str(lines.next().expect("the end of an attribute").trim());
        }
        text
    }
    let mut types = BTreeMap::new();
    let mut attributes = String::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("#[") {
            attributes.push_str(&attribute(line, &mut lines));
            continue;
        }
        if line.starts_with("//") {
            continue;
        }
        let attributes = std::mem::take(&mut attributes);
        if !attributes.contains("Serialize") {
            continue;
        }
        let name = ["pub struct ", "pub enum "]
            .iter()
            .find_map(|k| line.strip_prefix(k)?.strip_suffix(" {"))
            .unwrap_or_else(|| panic!("source_types cannot read this type: {line}"));
        let mut ty = SourceType {
            tag: attributes
                .split_once("tag = \"")
                .map(|(_, t)| t[..t.find('"').unwrap()].to_string()),
            ..Default::default()
        };
        let is_enum = line.starts_with("pub enum");
        let mut variant = String::new();
        if !is_enum {
            ty.variants.insert(String::new(), BTreeSet::new());
        }
        while let Some(line) = lines.next().filter(|l| *l != "}") {
            let text = line.trim_start();
            let indent = line.len() - text.len();
            let field = |text: &str| {
                field(text).unwrap_or_else(|| panic!("source_types cannot read {name}: {text}"))
            };
            if text.starts_with("#[") {
                let text = attribute(text, &mut lines);
                assert!(
                    !text.contains("rename") && !text.contains("flatten"),
                    "source_types does not know the JSON name in {name}: {text}"
                );
            } else if text.is_empty() || text.starts_with("//") || text == "}," {
                // Between fields.
            } else if is_enum && indent == 4 {
                assert!(
                    text.starts_with(|c: char| c.is_ascii_uppercase()),
                    "source_types cannot read {name}: {text}"
                );
                variant = snake(text.split(|c: char| !c.is_alphanumeric()).next().unwrap());
                let inline = text
                    .split_once("{ ")
                    .and_then(|(_, f)| f.strip_suffix(" },"));
                let fields = inline.into_iter().flat_map(|f| f.split(", ")).map(field);
                ty.variants.insert(variant.clone(), fields.collect());
            } else if indent == if is_enum { 8 } else { 4 } {
                ty.variants.get_mut(&variant).unwrap().insert(field(text));
            }
        }
        types.insert(name.to_string(), ty);
    }
    types
}

#[test]
fn the_source_reader_sees_every_layout_or_stops() {
    let types = source_types(
        r#"
#[derive(
    Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default, serde::Serialize,
)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    One { a: u8, b: Vec<String> },
    /// Two
    TwoWords {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none"
        )]
        long_name:
            Option<BTreeMap<String, String>>,
    },
    Boxed(Box<Thing>),
}

#[derive(Serialize)]
pub struct Thing {
    pub r#type: String,
    pub(crate) inner: u8,
    pub public:
        u8,
}
"#,
    );
    let read = |ty: &str, variant: &str| -> Vec<_> {
        types[ty].variants[variant]
            .iter()
            .map(|f| f.as_str())
            .collect()
    };
    assert_eq!(types["Event"].tag.as_deref(), Some("event"));
    assert_eq!(read("Event", "one"), ["a", "b"]);
    assert_eq!(read("Event", "two_words"), ["long_name"]);
    assert!(read("Event", "boxed").is_empty());
    assert_eq!(read("Thing", ""), ["inner", "public", "type"]);

    for unknown in [
        "pub struct A(u8);",
        "struct A {\n    a: u8,\n}",
        "pub struct A {\n    #[serde(rename = \"b\")]\n    a: u8,\n}",
        "pub struct A {\n    #[serde(flatten)]\n    a: B,\n}",
        "pub struct A {\n    ?\n}",
        "pub enum A {\n    B(\n        Box<C>,\n    ),\n}",
    ] {
        let source = format!("#[derive(Serialize)]\n{unknown}\n");
        let read = std::panic::catch_unwind(|| source_types(&source));
        assert!(read.is_err(), "{unknown}: {read:?}");
    }
}

/// Without this, a new event or field passes every test and stays without
/// protection.
#[test]
fn every_event_and_field_of_the_source_is_in_the_contract() {
    let (c, d) = (Contract::jsonl(), Contract::daemon());
    let mut missing = Vec::new();
    let mut compare = |what: String, fields: &BTreeSet<String>, shape: Option<&Value>| {
        let Some(shape) = shape else {
            missing.push(what);
            return;
        };
        let Some(listed) = shape.as_object() else {
            // `"@type"`: a struct, compared on its own below.
            assert!(fields.is_empty(), "{what}: {shape} hides {fields:?}");
            return;
        };
        for f in fields {
            if !listed.contains_key(f) && !listed.contains_key(&format!("{f}?")) {
                missing.push(format!("{what}.{f}"));
            }
        }
    };
    for (name, ty) in source_types(include_str!("../src/events.rs")) {
        let shape = match name.as_str() {
            "FileEntry" => Some("file"),
            "FileProgressEntry" => Some("file_progress"),
            "TrackerStatus" => Some("tracker"),
            "TorrentStats" => Some("torrent_stats"),
            // Text values, listed where they are used.
            "Phase" | "DaemonApply" | "TorrentStall" => continue,
            _ => None,
        };
        for (variant, fields) in &ty.variants {
            if ty.tag.as_deref() == Some("event") {
                // The fields of a boxed struct are checked on the struct.
                compare(format!("event {variant}"), fields, c.event(variant));
            } else {
                compare(name.clone(), fields, shape.map(|s| &c.0["types"][s]));
            }
        }
    }
    let jobs = source_types(include_str!("../src/jobs.rs"));
    for (variant, fields) in &jobs["JobEvent"].variants {
        compare(
            format!("job event {variant}"),
            fields,
            d.map("notifications").get(variant),
        );
    }
    for (ty, shape) in [("JobInfo", "job"), ("JobProgress", "progress")] {
        compare(
            ty.into(),
            &jobs[ty].variants[""],
            Some(&d.0["types"][shape]),
        );
    }
    assert!(
        missing.is_empty(),
        "add to tests/contract/ (see its README.md): {missing:#?}"
    );
}

/// The reader must not go blind when the source changes its looks.
#[test]
fn the_source_is_read_as_serde_sees_it() {
    let types = source_types(include_str!("../src/events.rs"));
    for name in [
        "ConfigEvent",
        "DaemonJobEvent",
        "FileEntry",
        "FileProgressEntry",
        "PrivacyEvent",
        "TorrentStats",
        "TrackerStatus",
        "UpdateEvent",
        "UrlListEvent",
    ] {
        assert!(types.contains_key(name), "{name} was not read");
    }
    let read: BTreeSet<_> = types["JsonEvent"].variants.keys().cloned().collect();
    let error = serde_json::from_value::<kget::JsonEvent>(json!({"event": "?"})).unwrap_err();
    let error = error.to_string();
    let known = error
        .split_once("expected")
        .unwrap()
        .1
        .split('`')
        .skip(1)
        .step_by(2);
    assert_eq!(read, known.map(String::from).collect());
    let c = Contract::jsonl();
    for (name, shape) in c.map("events") {
        if name == "torrent_stats" {
            continue; // a boxed struct
        }
        let fields: BTreeSet<_> = shape
            .as_object()
            .unwrap()
            .keys()
            .map(|k| k.trim_end_matches('?').to_string())
            .collect();
        assert!(
            fields.is_subset(&types["JsonEvent"].variants[name]),
            "{name}: read {:?}, the contract has {fields:?}",
            types["JsonEvent"].variants[name]
        );
    }
}

/// Read `sample` as a `T` and write it back: nothing may get lost.
fn round_trip<T: Serialize + DeserializeOwned>(what: &str, sample: &Value) -> Value {
    let read: T = serde_json::from_value(sample.clone()).unwrap_or_else(|e| {
        panic!(
            "{what}: {e}\nIf you added a field, make it an Option or give it #[serde(default)]: \
             older daemons and saved jobs do not have it. Otherwise this breaks the contract; \
             see tests/contract/README.md.\n{sample}"
        )
    });
    let back = serde_json::to_value(read).unwrap();
    let lost = lost(sample, &back, "");
    assert!(lost.is_empty(), "{what}: {lost:#?}");
    back
}

/// Round trips of `T` with every field of `shape` and every fixed text, and
/// with `null` in every field that may have it: it has to be written too.
fn whole_type<T: Serialize + DeserializeOwned>(c: &Contract, what: &str, shape: &Value) {
    for n in 0..10 {
        let back = round_trip::<T>(what, &c.sample(shape, n, false));
        let problems = c.problems(shape, &back, true);
        assert!(problems.is_empty(), "{what}: {problems:#?}\n{back}");
        let new = unlisted(c, shape, &back, "");
        assert!(
            new.is_empty(),
            "{what}: not in tests/contract/ yet: {new:?}"
        );
        round_trip::<T>(what, &c.sample(shape, n, true));
    }
}

fn assert_shape(c: &Contract, what: &str, shape: &Value, value: &Value) {
    let problems = c.problems(shape, value, false);
    assert!(
        problems.is_empty(),
        "{what} breaks the contract (see tests/contract/README.md): {problems:#?}\n{value:#}"
    );
}

// ============================================================================
// The checker itself
// ============================================================================

#[test]
fn additions_pass_and_removals_renames_and_type_changes_fail() {
    let c = Contract::jsonl();
    let shape = &c.0["events"]["meta"];
    let good = json!({"total": null, "filename": "a", "resumable": true});
    let ok = |v: Value| c.problems(shape, &v, false).is_empty();
    assert!(ok(good.clone()));
    let with = |k: &str, v: Value| {
        let mut e = good.clone();
        e[k] = v;
        e
    };
    assert!(ok(with("etag", json!("new field"))));
    assert!(ok(with("total", json!(5))));
    assert!(!ok(with("total", json!("5"))), "type change");
    assert!(!ok(with("filename", Value::Null)), "null where never null");
    let mut removed = good.clone();
    removed.as_object_mut().unwrap().remove("total");
    assert!(!ok(removed.clone()), "removed");
    removed["size"] = json!(5);
    assert!(!ok(removed), "renamed");

    let phase = &c.0["events"]["phase"];
    let phase = |v: Value, full| c.problems(phase, &v, full).is_empty();
    assert!(phase(json!({"phase": "extracting"}), false));
    assert!(!phase(json!({"phase": "extracting"}), true));
    assert!(!phase(json!({"phase": "unpacking"}), false), "fixed text");
    assert!(!lost(&json!({"a": 1}), &json!({"b": 1}), "").is_empty());
}

// ============================================================================
// Types
// ============================================================================

/// `types` as the fields of an event: the tag and the event's own fields.
fn tagged(c: &Contract, tag: &str, name: &str, shape: &Value) -> Value {
    let mut fields = c.resolve(shape).clone();
    fields[tag] = json!(format!("={name}"));
    fields
}

#[test]
fn every_jsonl_event_keeps_its_fields() {
    use kget::events::{
        ConfigEvent, DaemonJobEvent, JSONL_VERSION, PrivacyEvent, UpdateEvent, UrlListEvent,
    };
    let c = Contract::jsonl();
    assert_eq!(c.0["version"], JSONL_VERSION);
    for (name, shape) in c.map("events") {
        whole_type::<kget::JsonEvent>(&c, name, &tagged(&c, "event", name, shape));
    }
    for (name, shape) in c.map("daemon_job_events") {
        whole_type::<DaemonJobEvent>(&c, name, &tagged(&c, "event", name, shape));
    }
    for (name, shape) in c.map("update_events") {
        whole_type::<UpdateEvent>(&c, name, &tagged(&c, "event", name, shape));
    }
    for (name, shape) in c.map("url_list_events") {
        whole_type::<UrlListEvent>(&c, name, &tagged(&c, "event", name, shape));
    }
    for (name, shape) in c.map("config_events") {
        whole_type::<ConfigEvent>(&c, name, &tagged(&c, "event", name, shape));
    }
    for (name, shape) in c.map("privacy_events") {
        // `setting_sure` is added by `kget config privacy --json`, which
        // prints the line: the event of the library does not have it.
        let mut shape = shape.clone();
        shape.as_object_mut().unwrap().remove("setting_sure");
        whole_type::<PrivacyEvent>(&c, name, &tagged(&c, "event", name, &shape));
    }
}

#[test]
fn every_line_has_the_version() {
    let line = kget::JsonEvent::Completed.to_line();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v, json!({"v": 1, "event": "completed"}));
}

#[test]
fn error_codes_keep_their_names() {
    use kget::KgetError as E;
    let s = || String::from("x");
    let io = std::io::Error::other("x");
    let mismatch = E::ChecksumMismatch {
        algorithm: s(),
        expected: s(),
        got: s(),
    };
    for (error, code) in [
        (E::Network(s()), "network"),
        (E::Io(io), "io"),
        (mismatch, "checksum_mismatch"),
        (E::Protocol(s()), "protocol"),
        (E::Cancelled, "cancelled"),
        (E::from_status(404, s()), "http_404"),
        (E::from_status(401, s()), "http_401"),
        (E::from_status(503, s()), "http_503"),
        (E::SidecarError(s()), "sidecar"),
        (E::AuthFailed(s()), "auth_failed"),
        (E::LinkSecretRemoved, "link_secret_removed"),
        (E::Other(s()), "error"),
    ] {
        assert_eq!(error.code(), code, "{error}");
    }

    for (code, number) in [
        (codes::PARSE_ERROR, -32700),
        (codes::INVALID_REQUEST, -32600),
        (codes::METHOD_NOT_FOUND, -32601),
        (codes::INVALID_PARAMS, -32602),
        (codes::INTERNAL_ERROR, -32603),
        (codes::JOB_NOT_FOUND, -32001),
        (codes::INVALID_STATE, -32002),
        (codes::PATH_NOT_ALLOWED, -32003),
        (codes::UNAUTHORIZED, -32004),
        (codes::REQUEST_TOO_LARGE, -32005),
        (codes::SHUTTING_DOWN, -32006),
        (codes::VERSION_MISMATCH, -32007),
        (codes::LINK_SECRET_REMOVED, -32009),
    ] {
        assert_eq!(code, number);
    }
}

/// The codes that are not of a `KgetError`. Some need a macOS app or a folder
/// without write permission, so this looks for all of them in the source.
/// `paused` and `removed` are there for other reasons too: see
/// `via_daemon_says_that_a_job_was_paused`.
#[test]
fn error_codes_of_single_commands_keep_their_names() {
    fn read(dir: &Path, source: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                read(&path, source);
            } else if path.extension().is_some_and(|e| e == "rs") {
                source.push_str(&std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut source = String::new();
    read(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut source,
    );
    let c = Contract::jsonl();
    let codes = c.0["error_codes"].as_array().unwrap();
    assert!(!codes.is_empty());
    for code in codes {
        assert!(source.contains(&code.to_string()), "{code} is gone");
    }
}

#[test]
fn every_daemon_type_keeps_its_fields() {
    let c = Contract::daemon();
    assert_eq!(c.0["version"], protocol::PROTOCOL_VERSION);
    let shape = |name: &str| c.0["types"][name].clone();

    for n in 0..10 {
        for nulls in [false, true] {
            let mut job = c.sample(&shape("job"), n, nulls);
            // A tuple and a list of pairs, which the notation does not describe.
            if !nulls {
                job["job"]["checksum"] = json!(["sha256", "ab"]);
            }
            job["job"]["headers"] = json!([["Referer", "https://example.com/"]]);
            job["progress"]["torrent"] = c.sample(&Contract::jsonl_torrent_stats(), n, nulls);
            let back = round_trip::<kget::JobInfo>("job", &job);
            let problems = c.problems(&shape("job"), &back, !nulls);
            assert!(problems.is_empty(), "{problems:#?}\n{back}");
        }
    }
    whole_type::<kget::queue::HistoryEntry>(&c, "history entry", &shape("history_entry"));
    whole_type::<kget::jobs::BandwidthStatus>(&c, "throttle", &shape("throttle"));
    whole_type::<kget::when_done::WhenDoneStatus>(&c, "when_done", &shape("when_done"));

    for (name, shape) in c.map("notifications") {
        for n in 0..10 {
            for nulls in [false, true] {
                let mut sample = c.sample(&tagged(&c, "type", name, shape), n, nulls);
                if name == "download" {
                    sample["event"] = json!({"event": "saved", "path": "/a", "bytes": 7});
                }
                round_trip::<kget::JobEvent>(name, &sample);
            }
        }
    }
}

impl Contract {
    /// `torrent_stats` with its trackers written out, to use elsewhere.
    fn jsonl_torrent_stats() -> Value {
        let c = Self::jsonl();
        let mut stats = c.0["types"]["torrent_stats"].clone();
        stats["trackers"] = json!([c.0["types"]["tracker"]]);
        stats
    }
}

#[test]
fn every_daemon_method_keeps_its_parameters() {
    use protocol::*;
    let c = Contract::daemon();
    fn params<T: Serialize + DeserializeOwned>(method: &str, spec: &Value) {
        round_trip::<T>(method, &spec["accepts"]);
        if let Some(defaults) = spec.get("defaults") {
            // `id` has no default.
            let mut least = json!({});
            if matches!(method, "wait" | "repeat") {
                least["id"] = json!(7);
            }
            let read: T = serde_json::from_value(least).unwrap();
            let lost = lost(defaults, &serde_json::to_value(read).unwrap(), "");
            assert!(lost.is_empty(), "defaults of {method}: {lost:#?}");
        }
    }
    for (method, spec) in c.map("params") {
        match method.as_str() {
            "submit" => params::<SubmitParams>(method, spec),
            "list" => params::<ListParams>(method, spec),
            "get" => params::<IdParams>(method, spec),
            "wait" => params::<WaitParams>(method, spec),
            "repeat" => params::<RepeatParams>(method, spec),
            "subscribe" => params::<SubscribeParams>(method, spec),
            "history.query" => params::<HistoryParams>(method, spec),
            "throttle.set" => params::<ThrottleParams>(method, spec),
            "when_done.set" => params::<kget::when_done::WhenDone>(method, spec),
            "auth" => params::<AuthParams>(method, spec),
            other => panic!("{other} has no parameters type in this test"),
        }
    }

    // Other accepted forms.
    let submit = |v: Value| serde_json::from_value::<SubmitParams>(v).unwrap();
    let short = submit(json!({
        "url": "u", "turbo": true, "headers": {"A": "1"}, "tags": "work", "select_glob": "*.mkv"
    }));
    assert!(short.advanced);
    assert_eq!(short.headers, [("A".to_string(), "1".to_string())]);
    assert_eq!(short.tags, ["work"]);
    assert_eq!(short.select_glob, ["*.mkv"]);
}

// ============================================================================
// The real binary
// ============================================================================

/// Answers `GET /missing*` with 404 and everything else with [`BODY`].
fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(n) if n > 0 && line != "\r\n" => request.push_str(&line),
                        _ => break,
                    }
                }
                let missing = request.contains(" /missing");
                let (status, body) = if missing {
                    ("404 Not Found", &b""[..])
                } else {
                    ("200 OK", BODY)
                };
                let mut out = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                if !request.starts_with("HEAD") {
                    out.extend_from_slice(body);
                }
                let _ = (&stream).write_all(&out);
            });
        }
    });
    base
}

/// Config, runtime and download folders of one test.
struct Dirs {
    _root: TempDir,
    config: PathBuf,
    runtime: PathBuf,
    downloads: PathBuf,
}

impl Dirs {
    fn new() -> Self {
        // A short path: a Unix socket goes in there.
        let root = tempfile::Builder::new().prefix("kc").tempdir().unwrap();
        let base = root.path().to_path_buf();
        let dirs = Self {
            config: base.join("c"),
            runtime: base.join("r"),
            downloads: base.join("dl"),
            _root: root,
        };
        std::fs::create_dir_all(&dirs.config).unwrap();
        std::fs::create_dir_all(&dirs.downloads).unwrap();
        // A rule with a command and a bandwidth profile, so that nothing is
        // empty in the answers. The command is kget itself.
        let config = json!({
            "rules_enabled": true,
            "rules": [{
                "name": "Bins",
                "match": {"extensions": ["bin"]},
                "action": {"tags": ["contract"], "run": [common::kget().path(), "--version"]}
            }],
            "bandwidth": {"profiles": [
                {"name": "day", "start": "00:00", "end": "12:00", "limit": 1_000_000_000},
                {"name": "night", "start": "12:00", "end": "00:00", "limit": 1_000_000_000}
            ]}
        });
        std::fs::write(dirs.config.join("config.json"), config.to_string()).unwrap();
        dirs
    }

    fn command(&self) -> Command {
        let mut cmd = common::command();
        cmd.env("KGET_CONFIG_DIR", &self.config)
            .env("KGET_RUNTIME_DIR", &self.runtime)
            .env("KGET_KEYCHAIN", "off")
            .env("KGET_TEST", "1")
            .env_remove("KGET_DAEMON_TRANSPORT")
            .env_remove("KGET_UPDATE_URL")
            .current_dir(&self.downloads)
            .stdin(Stdio::null());
        cmd
    }

    /// Run `kget --jsonl` and check every line against the contract.
    fn jsonl(&self, c: &Contract, args: &[&str], seen: &mut BTreeSet<String>) -> Vec<Value> {
        self.lines(c, &[&["--jsonl"], args].concat(), seen)
    }

    /// The same for a command that has its own flag for JSON.
    fn lines(&self, c: &Contract, args: &[&str], seen: &mut BTreeSet<String>) -> Vec<Value> {
        let out = self.command().args(args).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(!text.is_empty(), "{args:?}: {:?}", out.stderr);
        text.lines()
            .map(|line| {
                let v: Value =
                    serde_json::from_str(line).unwrap_or_else(|e| panic!("{args:?}: {e}: {line}"));
                assert_eq!(v["v"], 1, "{line}");
                let name = v["event"].as_str().expect("event").to_string();
                let shape = c.event(&name).or_else(|| c.0.get(&name));
                // An event that is not listed is an addition.
                if let Some(shape) = shape {
                    assert_shape(c, &name, shape, &v);
                }
                seen.insert(name);
                v
            })
            .collect()
    }
}

/// A stored ZIP with one empty file, `a.txt`.
fn small_zip() -> Vec<u8> {
    let name = b"a.txt";
    let mut zip = Vec::new();
    zip.extend(b"PK\x03\x04");
    zip.extend([10, 0]);
    zip.extend([0; 20]); // flags to sizes
    zip.extend([name.len() as u8, 0, 0, 0]);
    zip.extend(name);
    let directory = zip.len() as u32;
    zip.extend(b"PK\x01\x02");
    zip.extend([10, 0, 10, 0]);
    zip.extend([0; 20]);
    zip.extend([name.len() as u8, 0]);
    zip.extend([0; 16]); // extra field to local header offset
    zip.extend(name);
    let size = zip.len() as u32 - directory;
    zip.extend(b"PK\x05\x06");
    zip.extend([0; 4]);
    zip.extend([1, 0, 1, 0]);
    zip.extend(size.to_le_bytes());
    zip.extend(directory.to_le_bytes());
    zip.extend([0; 2]);
    zip
}

#[test]
fn the_command_line_prints_events_of_the_contract() {
    let c = Contract::jsonl();
    let dirs = Dirs::new();
    let base = serve();
    let url = format!("{base}/file.bin");
    let hash = hex::encode(Sha256::digest(BODY));
    let mut seen = BTreeSet::new();

    let events = dirs.jsonl(&c, &["--sha256", &hash, &url], &mut seen);
    assert_eq!(events.last().unwrap()["event"], "completed", "{events:#?}");
    let command = events.iter().find(|e| e["event"] == "rule_command");
    assert_eq!(command.unwrap()["ok"], true, "{events:#?}");
    dirs.jsonl(&c, &["--duplicates", "skip", &url], &mut seen);

    let missing = format!("{base}/missing.bin");
    let events = dirs.jsonl(&c, &[&missing], &mut seen);
    let last = events.last().unwrap();
    assert_eq!(last["code"], "http_404", "{last}");
    assert_eq!(last["retryable"], false, "{last}");

    // Every line of a batch names its download.
    let list = dirs.downloads.join("list.txt");
    std::fs::write(&list, format!("{base}/a.dat\n{base}/b.dat\n")).unwrap();
    let events = dirs.jsonl(&c, &["--batch", list.to_str().unwrap()], &mut seen);
    let saved: BTreeSet<_> = events
        .iter()
        .filter(|e| e["event"] == "saved")
        .map(|e| e["url"].as_str().expect("url in a batch").to_string())
        .collect();
    assert_eq!(saved.len(), 2, "{events:#?}");

    let zip = dirs.downloads.join("small.zip");
    std::fs::write(&zip, small_zip()).unwrap();
    let events = dirs.jsonl(&c, &["--preview-zip", zip.to_str().unwrap()], &mut seen);
    assert_eq!(events[0]["entries"][0]["name"], "a.txt", "{events:#?}");

    let events = dirs.jsonl(&c, &["--doctor"], &mut seen);
    assert_eq!(events.len(), 1);
    for list in [
        &events[0]["rules"]["commands"],
        &events[0]["bandwidth"]["profiles"],
    ] {
        assert!(!list.as_array().unwrap().is_empty(), "{:#}", events[0]);
    }

    let list = format!("{base}/f[1-2].dat");
    let events = dirs.jsonl(&c, &["--expand-url", &list], &mut seen);
    assert_eq!(events[0]["count"], 2, "{events:#?}");
    let set = ["config", "set", "bandwidth.limit", "1GB", "--json"];
    let events = dirs.lines(&c, &set, &mut seen);
    assert_eq!(events[0]["daemon"], "not_running", "{events:#?}");
    let events = dirs.lines(&c, &["config", "privacy", "--json"], &mut seen);
    assert_eq!(events[0]["hide_link_secrets"], true, "{events:#?}");
    assert_eq!(events[0]["setting_sure"], true, "{events:#?}");

    let zip = zip.to_str().unwrap();
    let not_zip = dirs.downloads.join("list.txt");
    for (code, args) in [
        (
            "zip_preview_failed",
            &["--preview-zip", not_zip.to_str().unwrap(), "--jsonl"][..],
        ),
        (
            "invalid_url_pattern",
            &["--jsonl", "--expand-url", "http://a.test/[1-5:0]"],
        ),
        (
            "too_many_urls",
            &["--jsonl", "--expand-url", "http://a.test/[1-99999999]"],
        ),
        (
            "output_is_a_file",
            &["--jsonl", "--expand-url", "-O", zip, &list],
        ),
        (
            "config_unknown_key",
            &["config", "set", "nope", "1", "--json"],
        ),
        (
            "config_invalid_value",
            &["config", "set", "bandwidth.limit", "fast", "--json"],
        ),
    ] {
        let events = dirs.lines(&c, args, &mut seen);
        assert_eq!(events[0]["code"], code, "{args:?}: {events:#?}");
    }
    std::fs::write(dirs.config.join("config.json"), "{").unwrap();
    let events = dirs.lines(&c, &set, &mut seen);
    assert_eq!(events[0]["code"], "config_unreadable", "{events:#?}");

    for name in [
        "started",
        "progress",
        "phase",
        "verified",
        "rule",
        "duplicate",
        "saved",
        "rule_command",
        "completed",
        "error",
        "zip_preview",
        "doctor",
        "url_list",
        "config",
        "privacy",
    ] {
        assert!(seen.contains(name), "no {name} event; got {seen:?}");
    }
}

/// `kget daemon`, killed on drop.
struct Daemon(Child);

impl Daemon {
    fn start(dirs: &Dirs) -> (Self, DaemonClient) {
        let child = dirs
            .command()
            .args(["daemon", "--foreground", "--download-dir"])
            .arg(&dirs.downloads)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let daemon = Self(child);
        let paths = DaemonPaths::in_dirs(&dirs.config, &dirs.runtime);
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match DaemonClient::connect(&paths) {
                Ok(client) => return (daemon, client),
                Err(e) => assert!(Instant::now() < deadline, "daemon did not start: {e}"),
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Notifications until the job `id` is removed.
fn until_removed(events: &Receiver<Value>, id: &Value) -> Vec<Value> {
    let mut all = Vec::new();
    loop {
        let event = events
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|e| panic!("{e}: {all:#?}"));
        let end = event["type"] == "removed" && event["id"] == *id;
        all.push(event);
        if end {
            return all;
        }
    }
}

#[test]
fn the_daemon_answers_as_in_the_contract() {
    let c = Contract::daemon();
    let jsonl = Contract::jsonl();
    let dirs = Dirs::new();
    let url = format!("{}/file.bin", serve());
    let (daemon, client) = Daemon::start(&dirs);
    let mut called = BTreeSet::new();
    let mut call = |method: &str, params: Value| -> Value {
        let result = client
            .call(method, params)
            .unwrap_or_else(|e| panic!("{method}: {e}"));
        assert_shape(&c, method, &c.0["methods"][method], &result);
        called.insert(method.to_string());
        result
    };
    let events = client.events(&SubscribeParams::default()).unwrap();

    let version = call("version", Value::Null);
    assert_eq!(version["protocol"], 1);
    let served: BTreeSet<_> = version["methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect();
    for method in c.map("methods").keys() {
        assert!(served.contains(method), "{method} is gone from {served:?}");
    }

    let hash = hex::encode(Sha256::digest(BODY));
    let job = call(
        "submit",
        json!({"url": url, "checksum": format!("sha256:{hash}"), "headers": {"X-Test": "1"}, "organize": true}),
    );
    let id = job["id"].clone();
    assert_eq!(job["job"]["checksum"], json!(["sha256", hash]));
    assert_eq!(job["job"]["headers"], json!([["X-Test", "<redacted>"]]));
    assert_eq!(job["job"]["overwrite"], "rename", "documented default");
    let done = call("wait", json!({"id": id, "timeout_secs": 30}));
    assert_eq!(done["finished"], true, "{done:#}");
    assert_eq!(done["job"]["state"], "completed", "{done:#}");
    assert!(Path::new(done["job"]["path"].as_str().unwrap()).is_file());
    call("get", json!({ "id": id }));
    let list = call("list", json!({"states": ["completed"]}));
    assert_eq!(list["jobs"].as_array().unwrap().len(), 1, "{list:#}");
    let again = call("repeat", json!({ "id": id }))["id"].clone();
    let done = call("wait", json!({"id": again, "timeout_secs": 30}));
    assert_eq!(done["job"]["state"], "completed", "{done:#}");
    call("remove", json!({ "id": id }));
    let history = call("history.query", json!({"limit": 5}));
    assert_eq!(history["total"], 2, "{history:#}");
    assert_eq!(history["entries"].as_array().unwrap().len(), 2);

    // The notifications of that job, and the events inside them.
    let mut kinds = BTreeSet::new();
    for event in until_removed(&events, &id) {
        let kind = event["type"].as_str().unwrap().to_string();
        if let Some(shape) = c.map("notifications").get(&kind) {
            assert_shape(&c, &kind, shape, &event);
        }
        if kind == "download" {
            let name = event["event"]["event"].as_str().unwrap();
            if let Some(shape) = jsonl.map("events").get(name) {
                assert_shape(&jsonl, name, shape, &event["event"]);
            }
        }
        kinds.insert(kind);
    }
    for kind in c.map("notifications").keys() {
        assert!(kinds.contains(kind), "no {kind} notification");
    }

    // A job that waits for its time can be paused, resumed and cancelled.
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let later = call("submit", json!({"url": url, "scheduled_at": at}));
    assert_eq!(later["scheduled_at"], at);
    let id = later["id"].clone();
    for (method, state) in [
        ("pause", "paused"),
        ("resume", "queued"),
        ("cancel", "cancelled"),
    ] {
        assert_eq!(call(method, json!({ "id": id }))["state"], state);
    }

    call("subscribe", Value::Null);
    call("unsubscribe", Value::Null);
    let config = call("config.get", Value::Null);
    assert_eq!(config["config"]["rules"][0]["name"], "Bins");
    call("config.reload", Value::Null);
    let throttle = call("throttle.get", Value::Null);
    assert!(throttle["profile"].is_object(), "{throttle:#}");
    let on = call("throttle.set", json!({"on": true, "limit": 1000}));
    assert_eq!(on["metered"]["on"], true);
    call("throttle.set", json!({"on": false}));
    call("when_done.get", Value::Null);
    call(
        "when_done.set",
        json!({"action": "command", "command": [common::kget().path(), "--version"]}),
    );
    let cancelled = call("when_done.cancel", Value::Null);
    assert_eq!(cancelled["cancelled"], false, "no countdown was running");

    for (method, params, code) in [
        ("no.such.method", Value::Null, -32601),
        ("get", json!({"id": 999}), -32001),
        ("get", json!({}), -32602),
        ("submit", json!({"url": url, "bogus": 1}), -32602),
        ("submit", json!({"url": url, "dir": "../.."}), -32003),
    ] {
        let error = client.call(method, params.clone()).unwrap_err();
        assert_eq!(error.code, code, "{method} {params}: {error}");
    }

    // On TCP (Windows) every connection has already sent its token.
    let unix = version["transport"] == "unix";
    if unix {
        call("auth", json!({"token": ""}));
    }
    assert_eq!(call("shutdown", Value::Null)["ok"], true);
    if !unix {
        called.insert("auth".into());
    }
    let listed: BTreeSet<_> = c.map("methods").keys().cloned().collect();
    assert_eq!(called, listed, "every method of the contract is called");
    drop(daemon);
}

/// The messages themselves, without KGet's own client: it shares its names
/// with the daemon and would not notice a change.
#[test]
fn the_daemon_speaks_json_rpc_as_in_the_contract() {
    let c = Contract::daemon();
    let dirs = Dirs::new();
    let url = format!("{}/file.dat", serve());
    let (_daemon, _client) = Daemon::start(&dirs);
    let paths = DaemonPaths::in_dirs(&dirs.config, &dirs.runtime);
    let endpoint = Endpoint::discover(&paths).unwrap();
    let mut stream = endpoint.connect().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut next = || -> Value {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
    };
    let mut send = |line: &str| stream.write_all(format!("{line}\n").as_bytes()).unwrap();
    let message = |name: &str, v: &Value| assert_shape(&c, name, &c.0["messages"][name], v);

    if let Some(token) = endpoint.token() {
        let params = json!({ "token": token });
        send(&json!({"jsonrpc": "2.0", "id": 1, "method": "auth", "params": params}).to_string());
        message("response", &next());
    }
    send(r#"{"jsonrpc":"2.0","id":2,"method":"version"}"#);
    let answer = next();
    message("response", &answer);
    assert_eq!(answer["id"], 2);
    assert_eq!(answer["result"]["protocol"], 1);

    send(r#"{"jsonrpc":"2.0","id":3,"method":"get","params":{"id":999}}"#);
    let answer = next();
    message("error", &answer);
    assert_eq!(answer["id"], 3);
    assert_eq!(answer["error"]["code"], -32001);
    send("not json");
    let answer = next();
    message("error", &answer);
    assert!(answer["id"].is_null(), "{answer}");
    assert_eq!(answer["error"]["code"], -32700);

    send(r#"{"jsonrpc":"2.0","id":4,"method":"subscribe"}"#);
    message("response", &next());
    let submit = json!({"jsonrpc": "2.0", "id": 5, "method": "submit", "params": {"url": url}});
    send(&submit.to_string());
    // The answer and the notifications come in any order.
    let (mut answered, mut notified) = (false, false);
    while !(answered && notified) {
        let v = next();
        if v.get("id").is_some() {
            message("response", &v);
            assert_eq!(v["id"], 5);
            answered = true;
        } else {
            message("notification", &v);
            assert!(v["params"]["type"].is_string(), "{v}");
            notified = true;
        }
    }
}

#[test]
fn via_daemon_starts_with_a_queued_event() {
    let c = Contract::jsonl();
    let dirs = Dirs::new();
    let base = serve();
    let url = format!("{base}/file.dat");
    let (_daemon, _client) = Daemon::start(&dirs);
    let mut seen = BTreeSet::new();
    let events = dirs.jsonl(&c, &["--via-daemon", &url], &mut seen);
    assert_eq!(events[0]["event"], "queued", "{events:#?}");
    assert_eq!(events.last().unwrap()["event"], "completed", "{events:#?}");

    // With several URLs, every line names its URL and its job.
    let urls = format!("{base}/g[1-2].dat");
    let events = dirs.jsonl(&c, &["--glob", "--via-daemon", &urls], &mut seen);
    let mut jobs = BTreeSet::new();
    for e in &events {
        let url = e["url"].as_str().unwrap_or_else(|| panic!("no url: {e}"));
        let job = e["job_id"].as_u64();
        jobs.insert((url, job.unwrap_or_else(|| panic!("no job_id: {e}"))));
    }
    assert_eq!(jobs.len(), 2, "{events:#?}");

    let set = ["config", "set", "bandwidth.limit", "1GB", "--json"];
    let events = dirs.lines(&c, &set, &mut seen);
    assert_eq!(events[0]["daemon"], "reloaded", "{events:#?}");
}

/// A job paused by another client ends the command with a code of its own.
/// `removed` needs a lost connection: `end_event` has a unit test for it.
#[test]
fn via_daemon_says_that_a_job_was_paused() {
    let c = Contract::jsonl();
    let dirs = Dirs::new();
    let url = format!("{}/later.dat", serve());
    let (_daemon, client) = Daemon::start(&dirs);
    // Tomorrow: it must not start before it is paused.
    let at = chrono::Local::now() - chrono::Duration::minutes(2);
    let at = at.format("%H:%M").to_string();
    let child = dirs
        .command()
        .args(["--jsonl", "--via-daemon", "--at", &at, &url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child = Daemon(child); // killed on drop
    let out = child.0.stdout.take().unwrap();
    let (tx, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(serde_json::from_str::<Value>(&line).unwrap());
        }
    });
    let next = || lines.recv_timeout(Duration::from_secs(30)).unwrap();
    let queued = next();
    assert_eq!(queued["event"], "queued", "{queued}");
    client
        .call("pause", json!({"id": queued["job_id"]}))
        .unwrap();
    let last = next();
    assert_shape(&c, "error", &c.0["events"]["error"], &last);
    assert_eq!(last["code"], "paused", "{last}");
}

// ============================================================================
// The native-messaging host
// ============================================================================

/// Notes down what the host asks the daemon and answers `null`.
struct Recorder(Mutex<Vec<Value>>);

impl Backend for Recorder {
    fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.0.lock().unwrap().push(json!([method, params]));
        Ok(Value::Null)
    }

    fn subscribe(&self, params: SubscribeParams) -> Result<Receiver<Value>, RpcError> {
        self.0.lock().unwrap().push(json!(["subscribe", params]));
        Ok(mpsc::channel().1)
    }

    fn mode(&self) -> &'static str {
        "recorder"
    }
}

/// The reply of a new host to `msg` and what it asked the daemon.
fn ask_host(msg: &Value) -> (Value, Vec<Value>) {
    let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
    let backend = recorder.clone();
    let host = NativeHost::new(
        Box::new(move || Ok(backend.clone() as Arc<dyn Backend>)),
        Box::new(std::io::sink()),
    );
    let reply = host.handle(msg);
    let calls = recorder.0.lock().unwrap().clone();
    (reply, calls)
}

/// The host ignores a field it does not know, so a renamed one would go
/// unnoticed: each field of the examples must make a difference.
#[test]
fn the_native_host_reads_every_field_of_the_contract() {
    let c = Contract::native_host();
    assert_eq!(c.0["version"], NATIVE_PROTOCOL_VERSION);
    for (ty, request) in c.map("requests") {
        let example = &request["example"];
        assert_eq!(example["type"], *ty);
        assert_shape(&c, ty, &request["fields"], example);
        let with_all = ask_host(example);
        assert_eq!(with_all.0["id"], example["id"], "{ty}");
        assert_eq!(with_all.0["type"], *ty);
        assert_ne!(with_all.0["error"]["code"], codes::METHOD_NOT_FOUND, "{ty}");
        for field in request["fields"].as_object().unwrap().keys() {
            let name = field.trim_end_matches('?');
            let mut without = example.clone();
            without.as_object_mut().unwrap().remove(name).unwrap();
            let without = ask_host(&without);
            assert_ne!(without, with_all, "{ty}: the host does not read {name}");
            let refused = without.0["error"]["code"] == codes::INVALID_PARAMS;
            assert_eq!(
                refused,
                !field.ends_with('?'),
                "{ty} without {name}: {without:?}"
            );
        }
        let mut more = example.clone();
        more["not_in_the_contract"] = json!(true);
        assert_eq!(
            ask_host(&more),
            with_all,
            "{ty}: unknown fields are ignored"
        );
    }
}

#[test]
fn the_examples_for_the_extension_are_real_messages() {
    let c = Contract::native_host();
    let (daemon, jsonl) = (Contract::daemon(), Contract::jsonl());
    let job = &c.0["examples"]["job"];
    assert_shape(&c, "job", &json!("@job"), job);
    round_trip::<kget::JobInfo>("job", job);
    for push in c.0["examples"]["events"].as_array().unwrap() {
        assert_shape(&c, "event", &c.0["messages"]["event"], push);
        let event = &push["event"];
        let kind = event["type"].as_str().unwrap();
        assert_shape(&daemon, kind, &daemon.0["notifications"][kind], event);
        if kind == "download" {
            let name = event["event"]["event"].as_str().unwrap();
            assert_shape(&jsonl, name, &jsonl.0["events"][name], &event["event"]);
        }
        round_trip::<kget::JobEvent>(kind, event);
    }
}

/// `kget native-host` as the browser starts it, killed on drop.
struct Host {
    child: Child,
    messages: Receiver<Value>,
}

impl Host {
    fn start(dirs: &Dirs) -> Self {
        let mut child = dirs
            .command()
            .env("KGET_NATIVE_HOST_DIR", dirs.config.join("nm"))
            .env("KGET_NATIVE_HOST_NO_LAUNCH", "1")
            .arg("native-host")
            .arg(format!("chrome-extension://{DEFAULT_CHROME_EXTENSION_ID}/"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, messages) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(Some(msg)) = framing::read_message(&mut stdout, framing::MAX_OUTGOING) {
                if tx.send(msg).is_err() {
                    break;
                }
            }
        });
        Self { child, messages }
    }

    fn write(&mut self, frame: &[u8]) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(frame).unwrap();
        stdin.flush().unwrap();
    }

    /// Messages up to the first one that `last` accepts, included.
    fn read_until(&self, last: impl Fn(&Value) -> bool) -> Vec<Value> {
        let mut all = Vec::new();
        loop {
            let msg = self
                .messages
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|e| panic!("{e}: {all:#?}"));
            let end = last(&msg);
            all.push(msg);
            if end {
                return all;
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_native_host_answers_as_in_the_contract() {
    let c = Contract::native_host();
    let daemon_contract = Contract::daemon();
    let dirs = Dirs::new();
    let url = format!("{}/file.bin", serve());
    let (_daemon, client) = Daemon::start(&dirs);
    let mut host = Host::start(&dirs);
    let mut next_id = 0;
    let mut pushed = Vec::new();
    let mut asked = BTreeSet::new();
    // Send `msg`; the reply is checked against `messages`.
    let mut ask = |host: &mut Host, pushed: &mut Vec<Value>, mut msg: Value| -> Value {
        next_id += 1;
        let id = json!(format!("request {next_id}"));
        msg["id"] = id.clone();
        host.write(&framing::encode_message(&msg, framing::MAX_INCOMING).unwrap());
        let mut all = host.read_until(|m| m["id"] == id);
        let reply = all.pop().unwrap();
        pushed.extend(all);
        let ty = msg["type"].as_str().unwrap();
        assert_eq!(reply["type"], ty, "{reply}");
        if reply["ok"] == true {
            assert_shape(&c, ty, &c.0["messages"]["reply"], &reply);
            assert_shape(&c, ty, &c.0["results"][ty], &reply["result"]);
            asked.insert(ty.to_string());
            reply["result"].clone()
        } else {
            assert_shape(&c, ty, &c.0["messages"]["error"], &reply);
            reply["error"].clone()
        }
    };

    let ping = ask(&mut host, &mut pushed, json!({"type": "ping"}));
    assert_eq!(ping["pong"], true);
    assert_eq!(ping["protocol"], NATIVE_PROTOCOL_VERSION);
    ask(&mut host, &mut pushed, json!({"type": "version"}));
    ask(&mut host, &mut pushed, json!({"type": "subscribe"}));

    let job = ask(
        &mut host,
        &mut pushed,
        json!({"type": "download", "url": url}),
    );
    let id = job["id"].clone();
    let done = |m: &Value| m["event"]["id"] == id && m["event"]["state"] == "completed";
    if !pushed.iter().any(done) {
        pushed.extend(host.read_until(done));
    }
    ask(&mut host, &mut pushed, json!({"type": "get", "job": id}));
    let list = ask(&mut host, &mut pushed, json!({"type": "list"}));
    assert_eq!(list["jobs"].as_array().unwrap().len(), 1, "{list:#}");
    for ty in ["open", "reveal"] {
        let shown = ask(&mut host, &mut pushed, json!({"type": ty, "job": id}));
        assert_eq!(shown["launched"], false, "a test must not open anything");
        assert!(Path::new(shown["path"].as_str().unwrap()).is_file());
    }
    ask(&mut host, &mut pushed, json!({"type": "remove", "job": id}));

    // A job that waits for its time; the extension cannot ask for one.
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600;
    let later = client
        .call("submit", json!({"url": url, "scheduled_at": at}))
        .unwrap();
    for (ty, state) in [
        ("pause", "paused"),
        ("resume", "queued"),
        ("cancel", "cancelled"),
    ] {
        let job = ask(
            &mut host,
            &mut pushed,
            json!({"type": ty, "job": later["id"]}),
        );
        assert_eq!(job["state"], state);
    }

    for (msg, code) in [
        (json!({"type": "get", "job": 999}), -32001),
        (json!({"type": "get"}), -32602),
        (json!({"type": "download", "url": "file:///x"}), -32602),
        (json!({"type": "no_such_type"}), -32601),
    ] {
        let error = ask(&mut host, &mut pushed, msg);
        assert_eq!(error["code"], code, "{error}");
    }
    let listed: BTreeSet<_> = c.map("requests").keys().cloned().collect();
    assert_eq!(asked, listed, "every message of the contract is sent");
    assert_eq!(c.map("results").len(), listed.len());

    // Not JSON: an error without an id, and the session goes on.
    let mut frame = 3u32.to_ne_bytes().to_vec();
    frame.extend(b"abc");
    host.write(&frame);
    let mut all = host.read_until(|m| m["ok"] == false);
    let error = all.pop().unwrap();
    pushed.extend(all);
    assert_shape(&c, "error", &c.0["messages"]["error"], &error);
    assert!(error["id"].is_null(), "{error}");
    assert_eq!(error["error"]["code"], -32700);

    client.shutdown().unwrap();
    pushed.extend(host.read_until(|m| m["type"] == "event_stream_closed"));
    let mut kinds = BTreeSet::new();
    for push in &pushed {
        let ty = push["type"].as_str().unwrap();
        // A message with another type is an addition.
        if let Some(shape) = c.map("messages").get(ty) {
            assert_shape(&c, ty, shape, push);
        }
        if ty == "event" {
            let kind = push["event"]["type"].as_str().unwrap();
            if let Some(shape) = daemon_contract.map("notifications").get(kind) {
                assert_shape(&daemon_contract, kind, shape, &push["event"]);
            }
            kinds.insert(kind.to_string());
        }
    }
    for kind in daemon_contract.map("notifications").keys() {
        assert!(kinds.contains(kind), "no {kind} event; got {kinds:?}");
    }
}
