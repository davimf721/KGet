//! Secrets in the query of a link (`?token=...`, `?X-Amz-Signature=...`).
//!
//! A download uses the whole link. What KGet shows or records has `***` in
//! place of the value of such a parameter: messages, `--jsonl` events, logs,
//! the history, and the daemon's queue once a download is complete. The user
//! name and password of a URL are always left out, this part can be turned
//! off with [`PrivacyConfig::hide_link_secrets`](crate::config::PrivacyConfig).
//!
//! A link saved like this no longer works. [`link_secret_removed`] tells, and
//! [`run_job`](crate::run_job) refuses it with
//! [`KgetError::LinkSecretRemoved`](crate::KgetError::LinkSecretRemoved)
//! instead of asking the server for something else.
//!
//! Only the names of parameters are looked at (and values that are a JSON Web
//! Token): a secret in the path of a link, or in a parameter with a name of
//! its own, is not recognized. Hiding by the look of a value would also take
//! the ids and checksums that tell one file from another.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Stands for a hidden value.
pub const HIDDEN: &str = "***";

/// Stands for a hidden JSON Web Token, in a parameter whose name says nothing.
const HIDDEN_JWT: &str = "eyJ***";

/// Links inside the parameters of links that are looked into.
const MAX_DEPTH: usize = 4;

/// Raised with every change to what is hidden ([`NAME_ENDINGS`], [`NAMES`],
/// [`FILE_EXTENSIONS`], [`is_secret`]...), so that the links already saved are looked at again.
pub(crate) const RULES_VERSION: i64 = 1;

/// Endings of the names that hold a secret, in lower case and without
/// punctuation: `X-Amz-Security-Token`, `access_token`, `apiKey`...
const NAME_ENDINGS: &[&str] = &[
    "token",
    "signature",
    "password",
    "passwd",
    "passphrase",
    "secret",
    "credential",
    "credentials",
    "apikey",
    "accesskey",
    "authkey",
    "secretkey",
    "privatekey",
    "passkey",
    "sessionid",
    "sessid",
    // SharePoint and OneDrive, Google Drive, Dropbox.
    "tempauth",
    "resourcekey",
    "rlkey",
];

/// Whole names, too short or too common to be endings.
const NAMES: &[&str] = &[
    "key",
    "sig",
    "lsig",
    "hmac",
    "pass",
    "pwd",
    "pw",
    "auth",
    "authorization",
    "jwt",
    "sas",
    "session",
    "hdnea",
    "hdnts",
    "hdntl",
    // Akamai's `__gda__`, Discord, and several CDNs.
    "gda",
    "hm",
    "sign",
];

/// Endings of file names, for [`is_file_name`].
#[rustfmt::skip]
const FILE_EXTENSIONS: &[&str] = &[
    // Archives and packages
    "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "lz4", "br", "cab",
    "cpio", "deb", "rpm", "apk", "aab", "xapk", "ipa", "exe", "msi", "msix", "pkg", "appimage",
    "flatpak", "snap", "jar", "war", "whl", "gem", "crate", "nupkg", "vsix", "crx", "xpi",
    // Disks and firmware
    "iso", "img", "dmg", "vhd", "vhdx", "vmdk", "vdi", "ova", "ovf", "qcow2", "bin", "rom", "uf2",
    // Video, audio and subtitles
    "mp4", "mkv", "webm", "avi", "mov", "m4v", "flv", "wmv", "mpg", "mpeg", "ts", "m2ts", "3gp",
    "ogv", "m3u8", "mpd", "m4s", "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "m4b", "aac",
    "wma", "aiff", "alac", "mid", "srt", "vtt", "ass",
    // Images and design
    "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "bmp", "tif", "tiff", "svg", "ico", "raw",
    "dng", "psd", "ai", "eps", "blend", "stl", "obj", "fbx", "glb", "gltf", "ttf", "otf", "woff",
    "woff2",
    // Documents and books
    "pdf", "epub", "mobi", "azw3", "djvu", "cbz", "cbr", "doc", "docx", "xls", "xlsx", "ppt",
    "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "tex", "html", "htm",
    // Data, models and code
    "csv", "tsv", "json", "jsonl", "ndjson", "xml", "yaml", "yml", "toml", "ini", "conf", "log",
    "sql", "db", "sqlite", "parquet", "arrow", "avro", "h5", "hdf5", "nc", "npy", "npz", "pkl",
    "pt", "pth", "onnx", "gguf", "ggml", "safetensors", "ckpt", "tflite", "shp", "kml", "gpx",
    "geojson", "pbf", "bak", "dump", "js", "css", "wasm", "py", "sh", "rs", "cpp", "java",
    // Beside a download
    "torrent", "metalink", "meta4", "nzb", "par2", "sfv", "sha1", "sha256", "sha512", "md5", "asc",
    "sig", "part",
    // Less common archives, packages, disks and firmware
    "lzma", "lz", "lzh", "lha", "arj", "ace", "tlz", "tzst", "wim", "esd", "swm", "xar", "sit",
    "sitx", "cbt", "cb7", "msu", "msp", "mpkg", "aar", "ear", "egg", "phar", "appx", "obb", "apks",
    "apkm", "dsc", "udeb", "box", "sqsh", "squashfs", "raucb", "swu", "ipsw", "hex", "elf", "efi",
    "cap", "fd", "vfd", "nrg", "mdf", "mds", "cue", "ccd", "toast", "cdr", "sparseimage", "qcow",
    "qed", "hdd", "vma", "vbox", "e01", "aff4", "chd", "cso", "gba", "nds", "nes", "sfc", "xci",
    "nsp", "wbfs", "rvz",
    // Less common media, raw photos and design
    "mxf", "mts", "vob", "rm", "rmvb", "divx", "f4v", "ivf", "y4m", "hevc", "h264", "h265", "av1",
    "ape", "wv", "tta", "dsf", "dff", "amr", "caf", "ac3", "dts", "mka", "mod", "sf2", "sub", "idx",
    "ssa", "nef", "nrw", "cr2", "cr3", "crw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef",
    "srw", "x3f", "3fr", "iiq", "erf", "kdc", "dcr", "mrw", "rwl", "gpr", "jxl", "jp2", "j2k",
    "jpf", "jpx", "heif", "hdr", "exr", "dpx", "tga", "dds", "pbm", "pgm", "ppm", "pnm", "xcf",
    "psb", "kra", "indd", "sketch", "fig", "dwg", "dxf", "step", "stp", "igs", "iges", "3mf", "ply",
    "usdz", "usd", "abc", "vdb", "dae", "ttc", "eot",
    // Science, maps and data sets
    "vcf", "bcf", "bam", "bai", "sam", "cram", "crai", "fastq", "fq", "fasta", "fa", "fai", "fna",
    "faa", "gff", "gff3", "gtf", "bed", "bw", "bigwig", "bigbed", "tbi", "csi", "h5ad", "loom",
    "mtx", "pdb", "cif", "mol", "sdf", "mzml", "nii", "dcm", "edf", "fits", "fit", "grib", "grib2",
    "grb", "grb2", "nc4", "cdf", "bufr", "las", "laz", "copc", "e57", "pcd", "geotiff", "vrt",
    "cog", "hgt", "dem", "gpkg", "shx", "dbf", "prj", "mbtiles", "pmtiles", "osm", "kmz",
    "topojson", "zarr", "orc", "feather", "lance", "duckdb", "sqlite3", "db3", "mdb", "accdb",
    "sas7bdat", "sav", "dta", "rds", "rdata", "mat", "dat", "data", "lst", "arff", "libsvm",
    "tfrecord", "tfrecords", "record", "mcap", "bag", "root", "warc", "wacz", "zim", "ipynb",
    "pickle", "joblib", "pb", "mlmodel", "keras", "caffemodel", "llamafile", "engine", "bz3", "wat",
    "trec", "conllu", "arpa", "bson", "avsc", "proto",
    // Backups, logs and text
    "backup", "old", "bkp", "tib", "gho", "vbk", "vib", "dmp", "ldf", "bacpac", "dacpac", "trn",
    "cfg", "properties", "rst", "adoc", "org", "xhtml", "mht", "mhtml", "rss", "atom", "xsd", "xsl",
    "ps", "djv", "azw", "fb2", "lit", "chm", "xps", "oxps", "pages", "numbers", "key", "xlsm",
    "xlsb", "docm", "ppsx", "odg", "msg", "eml", "mbox", "pst", "ost", "ics", "vcard", "jsx", "tsx",
    "mjs", "map", "go", "rb", "php", "kt", "swift", "cs", "lua", "pl", "ps1", "bat", "cmd", "patch",
    "diff", "srpm", "drpm", "bundle", "pack",
];

static HIDE: AtomicBool = AtomicBool::new(true);

/// Whether this process hides the secrets in links. On until
/// [`set_hide_link_secrets`]; reading or saving `config.json` with
/// [`Config`](crate::Config) sets it to `privacy.hide_link_secrets`.
pub fn hide_link_secrets() -> bool {
    HIDE.load(Ordering::Relaxed)
}

/// Turn the hiding of secrets in links on or off for this process.
pub fn set_hide_link_secrets(on: bool) {
    HIDE.store(on, Ordering::Relaxed);
}

/// Set [`hide_link_secrets`] from `config.json`, for a process that shows links
/// without otherwise reading it. A file that cannot be read changes nothing.
pub fn follow_config() {
    if let Some(on) = crate::Config::saved_hide_link_secrets() {
        set_hide_link_secrets(on);
    }
}

/// Whether the secrets of links saved whole may be removed now: `true` only if
/// the user surely wants them hidden, `false` when in doubt. There is no way
/// back, so the default is not enough: `config.json` is read again. One that
/// cannot be read, or that [has the setting written wrong](setting_in_doubt),
/// may be from someone who wants it off.
///
/// It is about links that are already on disk. New ones follow
/// [`hide_link_secrets`].
pub fn may_clean_links() -> bool {
    hide_link_secrets() && crate::Config::saved_hide_link_secrets() == Some(true) && setting_sure()
}

/// Whether what `config.json` says about hiding the secrets of links is
/// surely what the user wants: the file is not there, or it was read whole
/// and no name in it [looks like the setting written wrong](setting_in_doubt).
/// Not sure: a file that cannot be read, or a value that is not `true` or
/// `false`.
pub(crate) fn setting_sure() -> bool {
    crate::Config::saved_hide_link_secrets().is_some() && setting_in_doubt().is_none()
}

/// The name in `config.json` that looks like `privacy.hide_link_secrets`
/// misspelled or in the wrong place, if there is one. The links saved before
/// are not cleaned until it is corrected or removed.
pub fn setting_in_doubt() -> Option<String> {
    let path = crate::Config::path().ok()?;
    let config = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    name_in_doubt(&config, "")
}

fn name_in_doubt(value: &serde_json::Value, parent: &str) -> Option<String> {
    if let Some(list) = value.as_array() {
        return list
            .iter()
            .find_map(|v| name_in_doubt(v, &format!("{}[].", parent.trim_end_matches('.'))));
    }
    value.as_object()?.iter().find_map(|(name, value)| {
        let path = format!("{parent}{name}");
        match (parent, name.as_str()) {
            ("", "privacy") if value.is_object() => return name_in_doubt(value, "privacy."),
            ("privacy.", "hide_link_secrets") => return None,
            _ => {}
        }
        let plain = plain_name(name);
        let similar = ["privac", "hidelink", "linksecret"];
        if parent == "privacy." || similar.iter().any(|s| plain.contains(s)) {
            return Some(path);
        }
        name_in_doubt(value, &format!("{path}."))
    })
}

/// Rewrite a text file of KGet (a log, the commands typed in the interactive
/// mode) without what [`redact_urls_in_text`](crate::queue::redact_urls_in_text)
/// leaves out, if it has any. Best effort: a file that cannot be read or
/// written stays as it is.
pub fn clean_text_file(path: &Path) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut clean = crate::queue::strip_userinfo_in_text(&text);
    if may_clean_links() {
        clean = mask_text(&clean);
    }
    if clean != text {
        let _ = crate::config::write_atomic(path, clean.as_bytes(), true);
    }
}

/// Whether `url` is a link KGet saved or showed without a secret of its
/// query, so that it cannot be downloaded. A fragment (`#...`) is not sent to
/// the server and does not count; the one of a link inside a parameter is
/// part of that parameter, and does.
///
/// ```rust
/// use kget::privacy::link_secret_removed;
///
/// assert!(link_secret_removed("https://example.com/a.zip?token=***&v=2"));
/// assert!(!link_secret_removed("https://example.com/a.zip?token=abc"));
/// assert!(!link_secret_removed("https://example.com/find?q=***"));
/// assert!(!link_secret_removed("https://example.com/a.zip#token=***"));
/// assert!(link_secret_removed("https://example.com/go?to=https%3A%2F%2Fh%2Fa%23token%3D***"));
/// ```
pub fn link_secret_removed(url: &str) -> bool {
    lost(url, 0)
}

fn lost(url: &str, depth: usize) -> bool {
    let (link, fragment) = match url.split_once('#') {
        Some((link, fragment)) => (link, Some(fragment)),
        None => (url, None),
    };
    let query = link.split_once('?').map(|(_, query)| query);
    // What [`mask`] hides, less the fragment of the link itself.
    let sent = [query, fragment.filter(|_| depth > 0)];
    sent.into_iter().flatten().any(|pairs| {
        pairs.split(['&', ';']).any(|pair| {
            let Some((name, value)) = pair.split_once('=') else {
                return false;
            };
            value == HIDDEN && is_secret_name(name)
                || value == HIDDEN_JWT
                || nested(value, depth).is_some_and(|link| lost(&link, depth + 1))
        })
    })
}

/// `url` with the secrets of its query and fragment hidden, whatever the
/// setting says.
pub(crate) fn mask_link(url: &str) -> String {
    mask(url, 0)
}

fn mask(url: &str, depth: usize) -> String {
    let Some(start) = url.find(['?', '#']) else {
        return url.to_string();
    };
    let mut out = String::with_capacity(url.len());
    out.push_str(&url[..start]);
    let (query, fragment) = match url[start..].split_once('#') {
        Some((query, fragment)) => (query, Some(fragment)),
        None => (&url[start..], None),
    };
    if let Some(query) = query.strip_prefix('?') {
        out.push('?');
        mask_pairs(query, depth, &mut out);
    }
    if let Some(fragment) = fragment {
        out.push('#');
        mask_pairs(fragment, depth, &mut out);
    }
    out
}

fn mask_pairs(pairs: &str, depth: usize, out: &mut String) {
    for (n, part) in pairs.split('&').enumerate() {
        if n > 0 {
            out.push('&');
        }
        let mut rest = part;
        loop {
            // Some servers also split at `;`, which others allow in a value:
            // a secret goes on until the `&`.
            let end = rest.find(';').unwrap_or(rest.len());
            let Some((name, value)) = rest[..end].split_once('=') else {
                out.push_str(&rest[..end]);
                if end == rest.len() {
                    break;
                }
                out.push(';');
                rest = &rest[end + 1..];
                continue;
            };
            out.push_str(name);
            out.push('=');
            if is_secret(name, &rest[name.len() + 1..]) {
                out.push_str(HIDDEN);
                break;
            }
            if is_jwt(value) {
                out.push_str(HIDDEN_JWT);
                break;
            }
            match nested(value, depth) {
                Some(link) => {
                    let clean = mask(&link, depth + 1);
                    if clean == link {
                        out.push_str(value);
                    } else if link == value {
                        out.push_str(&clean);
                    } else {
                        out.extend(url::form_urlencoded::byte_serialize(clean.as_bytes()));
                    }
                }
                None => out.push_str(value),
            }
            if end == rest.len() {
                break;
            }
            out.push(';');
            rest = &rest[end + 1..];
        }
    }
}

/// The link that a parameter holds, such as a tracker of a magnet link.
fn nested(value: &str, depth: usize) -> Option<String> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let link = urlencoding::decode(value).ok()?;
    // With a host or without: `next=/d?token=...`.
    let start = link.find(['?', '#'])?;
    link[..start].contains('/').then(|| link.into_owned())
}

/// Whether `value` is hidden in a parameter called `name`.
fn is_secret(name: &str, value: &str) -> bool {
    // `key=pub/linux/a.iso` is the file in a bucket, not a secret.
    !value.is_empty() && is_secret_name(name) && !(plain_name(name) == "key" && is_file_name(value))
}

/// Whether `value` ends like the name of a file. A `/` is not enough, base64
/// has it too, and neither is any ending: `id.k3y` may be a secret.
fn is_file_name(value: &str) -> bool {
    let value = urlencoding::decode(value).unwrap_or(value.into());
    let name = value.rsplit('/').next().unwrap_or_default();
    // A part of a split file, `a.7z.001`.
    let name = match name.rsplit_once('.') {
        Some((whole, part)) if part.len() == 3 && part.bytes().all(|b| b.is_ascii_digit()) => whole,
        _ => name,
    };
    name.rsplit_once('.').is_some_and(|(stem, extension)| {
        let extension = extension.to_ascii_lowercase();
        // Parts of a split RAR or ZIP: `a.r00`, `a.z01`.
        let part = matches!(
            extension.as_bytes(),
            [b'r' | b'z', b'0'..=b'9', b'0'..=b'9']
        );
        !stem.is_empty() && (part || FILE_EXTENSIONS.contains(&extension.as_str()))
    })
}

/// `name` in lower case and without punctuation.
fn plain_name(name: &str) -> String {
    let name = urlencoding::decode(name).unwrap_or(name.into());
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn is_secret_name(name: &str) -> bool {
    let name = plain_name(name);
    NAMES.contains(&name.as_str()) || NAME_ENDINGS.iter().any(|end| name.ends_with(end))
}

/// `header.payload.signature`; the header is a JSON object (`{"` is `eyJ`).
fn is_jwt(value: &str) -> bool {
    value.starts_with("eyJ")
        && value.split('.').count() == 3
        && value.split('.').take(2).all(|part| part.len() > 4)
        && (value.bytes()).all(|b| b.is_ascii_alphanumeric() || b"-_.=".contains(&b))
}

/// Every word of `text` with a query, through [`mask_link`].
pub(crate) fn mask_text(text: &str) -> String {
    text.split_inclusive(|c: char| c.is_whitespace() || "\"<>".contains(c))
        .map(|word| {
            // The punctuation of the text around a link is not part of it.
            let link = word.trim_end_matches(|c: char| {
                c.is_whitespace() || c.is_control() || "\"<>()[]{}.,;:!'`\\".contains(c)
            });
            format!("{}{}", mask_link(link), &word[link.len()..])
        })
        .collect()
}

/// `url` as a `.kget` file keeps it, with its [`link_mark`] if something in it
/// was hidden.
pub(crate) fn saved_link(url: &str) -> (String, Option<String>) {
    let whole = crate::queue::strip_userinfo(url);
    let saved = crate::queue::redact_url(url);
    let mark = (saved != whole).then(|| link_mark(&whole));
    (saved, mark)
}

/// Whether [`saved_link`] saved `url`. KGet 1.9 and older saved whole links.
pub(crate) fn is_saved_link(saved: &str, mark: Option<&str>, url: &str) -> bool {
    let whole = crate::queue::strip_userinfo(url);
    match mark {
        Some(mark) => mark == link_mark(&whole),
        None => crate::queue::strip_userinfo(saved) == whole,
    }
}

/// Short mark of a whole link, to tell apart two that look the same once
/// their secrets are hidden. The `.kget` file may be in a shared folder, so the
/// mark is an HMAC-SHA256 with a [key](mark_key) of this computer: without it,
/// nobody can check a guess of the secret.
fn link_mark(url: &str) -> String {
    use sha2::{Digest, Sha256};
    let key = mark_key();
    let pad = |with: u8| {
        let mut block = [with; 64];
        block.iter_mut().zip(key).for_each(|(b, k)| *b ^= k);
        Sha256::new().chain_update(block)
    };
    let inner = pad(0x36).chain_update(url).finalize();
    let hash = pad(0x5c).chain_update(inner).finalize();
    hash[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// File of the config directory with the key of [`link_mark`].
const MARK_KEY_FILE: &str = "link-marks.key";

type MarkKey = [u8; 32];

/// The key in [`MARK_KEY_FILE`], made on first use. If it cannot be saved, it
/// lasts as long as the process, and a partial download of a link with a secret
/// starts over in the next one.
fn mark_key() -> MarkKey {
    static KEY: Mutex<Option<(PathBuf, MarkKey)>> = Mutex::new(None);
    let dir = crate::config::config_dir().unwrap_or_default();
    let mut known = KEY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((of, key)) = known.as_ref()
        && *of == dir
    {
        return *key;
    }
    let key = saved_mark_key(&dir.join(MARK_KEY_FILE)).unwrap_or_else(|_| random_key());
    *known = Some((dir, key));
    key
}

fn random_key() -> MarkKey {
    let mut key = MarkKey::default();
    // Without a source of randomness no mark may be guessed either: a mark
    // that never matches only makes a download start over.
    if getrandom::fill(&mut key).is_err() {
        let state = std::hash::RandomState::new();
        for (n, part) in key.chunks_mut(8).enumerate() {
            part.copy_from_slice(&std::hash::BuildHasher::hash_one(&state, n).to_le_bytes());
        }
    }
    key
}

fn saved_mark_key(path: &Path) -> std::io::Result<MarkKey> {
    let read = || std::fs::read(path).map(|bytes| MarkKey::try_from(bytes).ok());
    match read() {
        Ok(Some(key)) => return Ok(key),
        Ok(None) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    // Under a lock: processes that start together must end up with one key.
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let lock = std::fs::File::create(path.with_extension("lock"))?;
    fs2::FileExt::lock_exclusive(&lock)?;
    if let Some(key) = read().ok().flatten() {
        return Ok(key);
    }
    let key = random_key();
    crate::config::write_atomic(path, &key, true)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is hidden and what is counted as removed are the same thing:
    /// a link is told to be without a secret exactly when something that is
    /// sent to the server was hidden in it.
    #[test]
    fn a_link_is_counted_as_without_its_secret_when_one_was_hidden() {
        // Short, as the other tests have it: scanners take a whole one for a
        // real secret.
        let jwt = "eyJhbGci.eyJzdWIi.c2ln";
        let links = [
            "https://h/a.zip".to_string(),
            "https://h/a?page=2&id=5f3e".to_string(),
            "https://h/a?token=s&file=a.zip".to_string(),
            "https://me:pw@h/a?v=1".to_string(),
            "https://me:pw@h/a?sig=s".to_string(),
            format!("https://h/a?t={jwt}&n=1"),
            // The fragment of the link itself is not sent.
            "https://h/a#access_token=s&x=1".to_string(),
            "https://h/a?v=1#token=s".to_string(),
            "https://h/a?token=s#token=t".to_string(),
            format!("https://h/a#t={jwt}"),
            // A link in a parameter: its query and its fragment are sent.
            "https://h/a?next=%2Fd%3Ftoken%3Ds&v=1".to_string(),
            "https://h/go?to=https%3A%2F%2Fi%2Fb%23token%3Ds".to_string(),
            "https://h/go?to=https%3A%2F%2Fi%2Fb%3Fv%3D1%23sig%3Ds&n=1".to_string(),
            "https://h/go?to=%2Fd%23access_token%3Ds".to_string(),
            format!("https://h/go?to=https%3A%2F%2Fi%2Fb%23t%3D{jwt}"),
            "https://h/go?to=https%3A%2F%2Fi%2Fb%23top".to_string(),
            "https://h/go?to=https%3A%2F%2Fi%2Fb%23page%3D2".to_string(),
            // Written without the escapes, `#` ends the link itself.
            "https://h/go?to=https://i/b#token=s".to_string(),
            // A link in a link in a link.
            "https://h/go?a=https%3A%2F%2Fi%2Fb%3Fc%3Dhttps%253A%252F%252Fj%252Fd%2523key%253Ds"
                .to_string(),
            "magnet:?xt=urn:btih:abc&tr=https%3A%2F%2Ft%2Fa%23passkey%3Ds&dn=x".to_string(),
            "magnet:?xt=urn:btih:abc&tr=https%3A%2F%2Ft%2Fa%3Fpasskey%3Ds&dn=x".to_string(),
        ];
        let sent = |link: &str| link.split('#').next().unwrap_or_default().to_string();
        let mut removed = 0;
        for link in &links {
            let whole = crate::queue::strip_userinfo(link);
            let saved = crate::queue::redact_url(link);
            assert_eq!(saved, mask_link(&whole), "{link}");
            let hidden = sent(&saved) != sent(&whole);
            assert_eq!(link_secret_removed(&saved), hidden, "{link} -> {saved}");
            assert!(!link_secret_removed(link), "{link}");
            assert_eq!(mask_link(&saved), saved, "twice: {link}");
            removed += usize::from(hidden);
        }
        assert_eq!(removed, 12, "of {}", links.len());
        // The case that was not counted: the secret after the `#` of a link
        // in a parameter.
        let saved = mask_link("https://h/go?to=https%3A%2F%2Fi%2Fb%23token%3Ds");
        assert_eq!(saved, "https://h/go?to=https%3A%2F%2Fi%2Fb%23token%3D***");
        assert!(link_secret_removed(&saved));
    }

    #[test]
    fn the_secrets_of_a_query_are_hidden_and_the_rest_stays() {
        for (link, clean) in [
            (
                "https://h/a?token=s&file=a.zip",
                "https://h/a?token=***&file=a.zip",
            ),
            ("https://h/a?v=1&TOKEN=s", "https://h/a?v=1&TOKEN=***"),
            (
                "https://h/a?X-Amz-Expires=60&X-Amz-Signature=s&X-Amz-Security-Token=t",
                "https://h/a?X-Amz-Expires=60&X-Amz-Signature=***&X-Amz-Security-Token=***",
            ),
            ("https://h/a?sv=1&sig=a%2Fb%3D", "https://h/a?sv=1&sig=***"),
            ("https://h/a?key=s", "https://h/a?key=***"),
            (
                "https://h/a?api_key=s&apiKey=s",
                "https://h/a?api_key=***&apiKey=***",
            ),
            (
                "https://h/a?access%5Ftoken=s",
                "https://h/a?access%5Ftoken=***",
            ),
            (
                "https://h/a#access_token=s&x=1",
                "https://h/a#access_token=***&x=1",
            ),
            ("https://h/a?rlkey=s&dl=1", "https://h/a?rlkey=***&dl=1"),
            (
                "https://h/a?id=1&resourcekey=0-s",
                "https://h/a?id=1&resourcekey=***",
            ),
            ("https://h/a?tempauth=s", "https://h/a?tempauth=***"),
            (
                "https://h/a?ex=6&is=5&hm=s&",
                "https://h/a?ex=6&is=5&hm=***&",
            ),
            ("https://h/a?sign=s&t=1", "https://h/a?sign=***&t=1"),
            ("https://h/a?__gda__=s", "https://h/a?__gda__=***"),
            // A key that is no file, also in base64.
            ("https://h/a?key=ab/cd+e==", "https://h/a?key=***"),
            ("https://h/a?key=AIza.x", "https://h/a?key=***"),
            ("https://h/a?key=abc123.Zx9Q", "https://h/a?key=***"),
            ("https://h/a?key=user.k3y", "https://h/a?key=***"),
            (
                "https://h/a?key=.zip&key=x.001",
                "https://h/a?key=***&key=***",
            ),
            // `;` between parameters, and inside a secret.
            ("https://h/a?v=1;token=s;t", "https://h/a?v=1;token=***"),
            ("https://h/a?token=a=b?c", "https://h/a?token=***"),
            ("h/a?token=s", "h/a?token=***"),
            // A link in a parameter, also of the same site.
            (
                "https://h/a?next=%2Fd%3Ftoken%3Ds&v=1",
                "https://h/a?next=%2Fd%3Ftoken%3D***&v=1",
            ),
            (
                "https://h/a?next=/d?token=s",
                "https://h/a?next=/d?token=***",
            ),
            (
                "magnet:?xt=urn:btih:abc&tr=https%3A%2F%2Ft%2Fa%3Fpasskey%3Ds&dn=x",
                "magnet:?xt=urn:btih:abc&tr=https%3A%2F%2Ft%2Fa%3Fpasskey%3D***&dn=x",
            ),
            (
                "https://h/a?u=https://i/b?sig=s",
                "https://h/a?u=https://i/b?sig=***",
            ),
            (
                "https://h/a?t=eyJhbGci.eyJzdWIi.c2ln&v=1",
                "https://h/a?t=eyJ***&v=1",
            ),
        ] {
            assert_eq!(mask_link(link), clean);
            assert_eq!(mask_link(clean), clean, "twice");
            let only_fragment = !clean.split('#').next().unwrap().contains("***");
            assert_eq!(link_secret_removed(clean), !only_fragment, "{clean}");
            assert!(!link_secret_removed(link), "{link}");
        }
        // Joined here: scanners take the whole text for a real secret.
        let name = ["pass", "word"].concat();
        assert_eq!(
            mask_link(&format!("https://h/a?{name}=s#top")),
            format!("https://h/a?{name}=***#top")
        );
        for same in [
            "https://h/a.iso",
            "https://h/a?file=a.zip&page=2&id=5f3e&hash=9f86d081884c7d65",
            "https://h/a?token=&v=1",
            "https://h/a?monkey=1&tokens=2&keyword=x&design=y&author=z&passenger=2",
            "https://h/a?AWSAccessKeyId=x&Expires=1",
            "https://h/token/abc",
            "https://h/a?key=pub/linux/a.iso",
            "https://h/a?key=pub%2Fa.7z&v=1",
            "https://h/a?key=A.ISO&v=1",
            "https://h/a?key=a.tar.gz",
            "https://h/a?key=a.7z.001",
            "https://h/a?key=a.r00",
            "https://h/a?key=a.z01&v=1",
            "https://h/a?key=run/1.fastq.gz",
            "https://h/a?key=run/1.bam",
            "https://h/a?key=DSC_1.NEF",
            "https://h/a?code=1&ticket=2&md5=3&design=4&rhythm=5&agenda=6",
            "https://h/a?q=what?token",
            "https://h/a?u=https%3A%2F%2Fi%2Fb%3Fv%3D1",
            "magnet:?xt=urn:btih:abc&dn=x",
            "/a/b?c",
            "",
        ] {
            assert_eq!(mask_link(same), same);
            assert!(!link_secret_removed(same));
        }
    }

    #[test]
    fn a_text_keeps_the_punctuation_around_its_links() {
        for (text, clean) in [
            (
                "error sending request for url (https://h/f?token=s): timed out",
                "error sending request for url (https://h/f?token=***): timed out",
            ),
            (
                "see https://h/f?sig=s, then",
                "see https://h/f?sig=***, then",
            ),
            (
                "{\"url\":\"https://h/f?key=s\"}",
                "{\"url\":\"https://h/f?key=***\"}",
            ),
            ("a 'https://h/f?key=s'\nb", "a 'https://h/f?key=***'\nb"),
            ("what? token=s and key=1", "what? token=s and key=1"),
        ] {
            assert_eq!(mask_text(text), clean);
        }
    }

    #[test]
    fn links_inside_links_end_somewhere() {
        let mut link = "https://h/?token=s".to_string();
        for _ in 0..12 {
            link = format!("https://h/?u={}", urlencoding::encode(&link));
        }
        mask_link(&link);
        mask_link(&"?a=".repeat(100_000));
        link_secret_removed(&"?u=https://".repeat(100_000));
    }

    /// A change to the rules without a new version would leave the links that
    /// were already looked at as they are.
    #[test]
    fn a_new_rule_needs_a_new_version() {
        assert_eq!(
            [NAME_ENDINGS.len(), NAMES.len(), FILE_EXTENSIONS.len()],
            [19, 18, 520],
            "raise RULES_VERSION once 1.10.0 is out, then this line"
        );
    }

    #[test]
    fn a_setting_that_is_written_wrong_is_noticed() {
        let doubt = |text: &str| name_in_doubt(&serde_json::from_str(text).unwrap(), "");
        for right in [
            "{}",
            r#"{"privacy": {}}"#,
            r#"{"privacy": {"hide_link_secrets": false}, "ytdlp_path": null}"#,
        ] {
            assert_eq!(doubt(right), None, "{right}");
        }
        for (wrong, name) in [
            (r#"{"hide_link_secrets": false}"#, "hide_link_secrets"),
            (
                r#"{"privacy": {"hide_link_secret": false}}"#,
                "privacy.hide_link_secret",
            ),
            (r#"{"privacy": {"hide": false}}"#, "privacy.hide"),
            (r#"{"Privacy": {"hide_link_secrets": false}}"#, "Privacy"),
            (
                r#"{"proxy": {"privacy": {"hide_link_secrets": false}}}"#,
                "proxy.privacy",
            ),
            (
                r#"{"privacy.hide_link_secrets": false}"#,
                "privacy.hide_link_secrets",
            ),
            (
                r#"{"rules": [{"hide-link-secrets": 0}]}"#,
                "rules[].hide-link-secrets",
            ),
        ] {
            assert_eq!(doubt(wrong).as_deref(), Some(name), "{wrong}");
        }
        // KGet's own file, with every setting.
        let own = serde_json::to_string(&crate::Config::default()).unwrap();
        assert_eq!(doubt(&own), None);
    }

    /// Two processes that start together must agree on the key.
    #[test]
    fn the_key_of_the_marks_is_made_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join(MARK_KEY_FILE);
        let keys: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = (0..8)
                .map(|_| s.spawn(|| saved_mark_key(&path).unwrap()))
                .collect();
            all.into_iter().map(|k| k.join().unwrap()).collect()
        });
        assert!(keys.iter().all(|k| *k == keys[0]) && keys[0] != MarkKey::default());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A damaged file is replaced.
        std::fs::write(&path, "short").unwrap();
        let new = saved_mark_key(&path).unwrap();
        assert_eq!(saved_mark_key(&path).unwrap(), new);
        assert_ne!(new, keys[0]);
    }
}
