//! Remote and local ZIP central directory previewer (`kget --preview-zip`).
//!
//! Lists an archive's contents without downloading it: the End of Central
//! Directory record (and the ZIP64 records) is read from the end of the file,
//! then only the central directory it points to, with HTTP `Range` requests
//! for remote files and seeks for local ones.
//!
//! Everything read here is untrusted: offsets and sizes are checked, reads are
//! bounded, and names are escaped before they are printed.

use crate::config::{Config, ProxyConfig};
use crate::error::KgetError;
use humansize::{DECIMAL, format_size};
use reqwest::header;
use std::error::Error;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CDFH_SIGNATURE: u32 = 0x0201_4b50;
const ZIP64_EOCD_SIGNATURE: u32 = 0x0606_4b50;
const ZIP64_LOCATOR_SIGNATURE: u32 = 0x0706_4b50;
const EOCD_SIZE: usize = 22;
const ZIP64_LOCATOR_SIZE: u64 = 20;
const ZIP64_EOCD_SIZE: u64 = 56;
const CDFH_SIZE: usize = 46;

/// The EOCD with the longest possible comment, and the ZIP64 locator before it.
const TAIL_SIZE: u64 = ZIP64_LOCATOR_SIZE + EOCD_SIZE as u64 + 0xFFFF;
/// Largest central directory that is fetched (its size comes from the server).
const MAX_DIRECTORY_SIZE: u64 = 64 * 1024 * 1024;
/// Largest file accepted from a server that ignores `Range`.
const MAX_FULL_RESPONSE: u64 = 8 * 1024 * 1024;
/// Body bytes read between two looks at the cancel flag.
const READ_BLOCK: usize = 64 * 1024;
/// How often [`preview_zip`] looks at the cancel flag while it waits.
const CANCEL_POLL: Duration = Duration::from_millis(50);

type BoxError = Box<dyn Error + Send + Sync>;

/// Metadata for an individual entry in a ZIP archive.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ZipEntryInfo {
    /// File or directory path within the archive, exactly as stored: escape
    /// it ([`escape_name`]) before printing it on a terminal.
    pub name: String,
    /// Uncompressed size in bytes.
    pub uncompressed_size: u64,
    /// Compressed size in bytes.
    pub compressed_size: u64,
    /// True if the entry represents a directory.
    pub is_directory: bool,
    /// CRC-32 checksum.
    pub crc32: u32,
    /// Compression method ID (0 = stored, 8 = deflate).
    pub compression_method: u16,
}

impl ZipEntryInfo {
    /// Format compression method name.
    pub fn method_name(&self) -> &'static str {
        match self.compression_method {
            0 => "Stored",
            8 => "Deflate",
            12 => "BZIP2",
            14 => "LZMA",
            93 => "ZSTD",
            _ => "Other",
        }
    }
}

/// Little-endian integer of `N` bytes at `at`, or `None` past the end.
fn le<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    le(bytes, at).map(u16::from_le_bytes)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    le(bytes, at).map(u32::from_le_bytes)
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    le(bytes, at).map(u64::from_le_bytes)
}

/// Random access to an archive.
trait Archive {
    /// Exactly `len` bytes starting at `offset`.
    fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, BoxError>;
}

impl Archive for File {
    fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, BoxError> {
        self.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0; usize::try_from(len)?];
        self.read_exact(&mut buf)?;
        Ok(buf)
    }
}

impl Archive for &[u8] {
    fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, BoxError> {
        let start = usize::try_from(offset)?;
        let end = start.checked_add(usize::try_from(len)?);
        end.and_then(|end| self.get(start..end))
            .map(<[u8]>::to_vec)
            .ok_or_else(|| "ZIP record points outside the file".into())
    }
}

/// Where the central directory is and how many entries it holds.
struct Directory {
    entries: u64,
    size: u64,
    /// Position of the record that follows the directory
    end: u64,
    /// Offset the archive declares, relative to its own start
    declared_offset: u64,
}

/// Position of the EOCD record in `tail`: the last signature whose comment
/// reaches exactly the end, so one inside the comment is not taken for it.
fn find_eocd(tail: &[u8]) -> Option<usize> {
    let last = tail.len().checked_sub(EOCD_SIZE)?;
    (0..=last).rev().find(|&i| {
        u32_at(tail, i) == Some(EOCD_SIGNATURE)
            && u16_at(tail, i + 20).map(usize::from) == Some(last - i)
    })
}

/// Read the end records. `tail` holds the last bytes of a `len`-byte file.
fn read_end_records(
    archive: &mut dyn Archive,
    len: u64,
    tail: &[u8],
) -> Result<Directory, BoxError> {
    let at = find_eocd(tail).ok_or("Not a ZIP archive: no End of Central Directory record")?;
    let eocd = &tail[at..];
    let field16 = |i| u16_at(eocd, i).ok_or("Truncated End of Central Directory");
    let field32 = |i| u32_at(eocd, i).ok_or("Truncated End of Central Directory");
    let eocd_pos = len - (tail.len() - at) as u64;

    let zip64_locator = at
        .checked_sub(ZIP64_LOCATOR_SIZE as usize)
        .map(|start| &tail[start..at])
        .filter(|l| u32_at(l, 0) == Some(ZIP64_LOCATOR_SIGNATURE));

    let (disk, cd_disk, on_disk, entries, size, declared_offset, end) = match zip64_locator {
        Some(locator) => {
            let declared = u64_at(locator, 8).ok_or("Truncated ZIP64 locator")?;
            // With data before the archive the declared offset is short: the
            // record then sits right before its locator.
            let adjacent = (eocd_pos - ZIP64_LOCATOR_SIZE).checked_sub(ZIP64_EOCD_SIZE);
            let mut found = None;
            for pos in [Some(declared), adjacent].into_iter().flatten() {
                if pos
                    .checked_add(ZIP64_EOCD_SIZE)
                    .is_none_or(|e| e > eocd_pos)
                {
                    continue;
                }
                let record = archive.read_at(pos, ZIP64_EOCD_SIZE)?;
                if u32_at(&record, 0) == Some(ZIP64_EOCD_SIGNATURE) {
                    found = Some((pos, record));
                    break;
                }
            }
            let (pos, record) = found.ok_or("ZIP64 End of Central Directory record not found")?;
            let get32 = |i| u32_at(&record, i).ok_or("Truncated ZIP64 record");
            let get64 = |i| u64_at(&record, i).ok_or("Truncated ZIP64 record");
            (
                get32(16)?,
                get32(20)?,
                get64(24)?,
                get64(32)?,
                get64(40)?,
                get64(48)?,
                pos,
            )
        }
        None => (
            u32::from(field16(4)?),
            u32::from(field16(6)?),
            u64::from(field16(8)?),
            u64::from(field16(10)?),
            u64::from(field32(12)?),
            u64::from(field32(16)?),
            eocd_pos,
        ),
    };
    if disk != 0 || cd_disk != 0 || on_disk != entries {
        return Err("Multi-disk ZIP archives are not supported".into());
    }
    Ok(Directory {
        entries,
        size,
        end,
        declared_offset,
    })
}

/// The 64-bit values of the ZIP64 extra field (id 1), if present.
fn zip64_extra(mut extra: &[u8]) -> Option<&[u8]> {
    while extra.len() >= 4 {
        let id = u16_at(extra, 0)?;
        let size = usize::from(u16_at(extra, 2)?);
        let data = extra.get(4..4 + size)?;
        if id == 1 {
            return Some(data);
        }
        extra = &extra[4 + size..];
    }
    None
}

/// Parse exactly `count` central directory headers.
fn parse_entries(mut bytes: &[u8], count: u64) -> Result<Vec<ZipEntryInfo>, BoxError> {
    // Each header takes at least 46 bytes: reject absurd counts up front.
    if count > (bytes.len() / CDFH_SIZE) as u64 {
        return Err(format!(
            "Truncated ZIP central directory: {count} entries declared in {} bytes",
            bytes.len()
        )
        .into());
    }
    let mut entries = Vec::new();
    for n in 0..count {
        let truncated =
            || format!("Truncated ZIP central directory: only {n} of {count} entries are readable");
        if u32_at(bytes, 0) != Some(CDFH_SIGNATURE) {
            return Err(truncated().into());
        }
        let method = u16_at(bytes, 10).ok_or_else(truncated)?;
        let crc32 = u32_at(bytes, 16).ok_or_else(truncated)?;
        let compressed = u32_at(bytes, 20).ok_or_else(truncated)?;
        let uncompressed = u32_at(bytes, 24).ok_or_else(truncated)?;
        let name_len = usize::from(u16_at(bytes, 28).ok_or_else(truncated)?);
        let extra_len = usize::from(u16_at(bytes, 30).ok_or_else(truncated)?);
        let comment_len = usize::from(u16_at(bytes, 32).ok_or_else(truncated)?);
        // Three u16 lengths: the sum cannot overflow.
        let total = CDFH_SIZE + name_len + extra_len + comment_len;
        if bytes.len() < total {
            return Err(truncated().into());
        }
        let name_end = CDFH_SIZE + name_len;
        let name = String::from_utf8_lossy(&bytes[CDFH_SIZE..name_end]).into_owned();

        // The ZIP64 field holds, in this order, only the sizes that do not
        // fit in the header.
        let mut wide = zip64_extra(&bytes[name_end..name_end + extra_len]).unwrap_or_default();
        let mut size = |narrow: u32| -> Result<u64, BoxError> {
            if narrow != u32::MAX {
                return Ok(u64::from(narrow));
            }
            let value = u64_at(wide, 0).ok_or("ZIP64 entry without its size")?;
            wide = &wide[8..];
            Ok(value)
        };
        let uncompressed_size = size(uncompressed)?;
        let compressed_size = size(compressed)?;

        entries.push(ZipEntryInfo {
            is_directory: name.ends_with('/') || name.ends_with('\\'),
            name,
            uncompressed_size,
            compressed_size,
            crc32,
            compression_method: method,
        });
        bytes = &bytes[total..];
    }
    if u32_at(bytes, 0) == Some(CDFH_SIGNATURE) {
        return Err(
            format!("ZIP central directory has more than the {count} declared entries").into(),
        );
    }
    Ok(entries)
}

/// List the entries of a `len`-byte archive whose last bytes are `tail`.
fn list_entries(
    archive: &mut dyn Archive,
    len: u64,
    tail: &[u8],
) -> Result<Vec<ZipEntryInfo>, BoxError> {
    let dir = read_end_records(archive, len, tail)?;
    if dir.size > MAX_DIRECTORY_SIZE {
        return Err(format!(
            "ZIP central directory is too large to preview ({} bytes, limit {MAX_DIRECTORY_SIZE})",
            dir.size
        )
        .into());
    }
    // Computed from the end, so data before the archive (self-extracting
    // files) does not matter; a declared offset past it is inconsistent.
    let start = dir
        .end
        .checked_sub(dir.size)
        .filter(|start| *start >= dir.declared_offset)
        .ok_or("Invalid ZIP central directory offset or size")?;
    let tail_start = len - tail.len() as u64;
    let bytes = if start >= tail_start {
        let from = (start - tail_start) as usize;
        tail[from..from + dir.size as usize].to_vec()
    } else {
        archive.read_at(start, dir.size)?
    };
    parse_entries(&bytes, dir.entries)
}

/// Parse the central directory of a whole archive held in memory.
///
/// # Errors
///
/// The buffer is not a ZIP archive, or its records are inconsistent.
pub fn parse_central_directory(bytes: &[u8]) -> Result<Vec<ZipEntryInfo>, String> {
    let len = bytes.len() as u64;
    let tail = &bytes[bytes.len() - len.min(TAIL_SIZE) as usize..];
    let mut archive = bytes;
    list_entries(&mut archive, len, tail).map_err(|e| e.to_string())
}

/// Terminal-safe form of an entry name: control characters (C0, DEL, C1) and
/// bidirectional formatting characters are shown as `\u{…}`.
pub fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let hidden = c.is_control()
            || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        if hidden {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// Files, uncompressed and compressed bytes (saturating: the sizes are
/// whatever the archive says).
pub(crate) fn totals(entries: &[ZipEntryInfo]) -> (usize, u64, u64) {
    entries
        .iter()
        .fold((0, 0u64, 0u64), |(files, size, packed), e| {
            (
                files + usize::from(!e.is_directory),
                size.saturating_add(e.uncompressed_size),
                packed.saturating_add(e.compressed_size),
            )
        })
}

/// Print formatted preview table of ZIP archive entries.
pub fn print_zip_preview(entries: &[ZipEntryInfo]) {
    println!(
        "{:<45} {:>12} {:>12} {:>10} {:>10}",
        "Name", "Size", "Compressed", "Method", "CRC-32"
    );
    println!("{:-<95}", "");
    for entry in entries {
        println!(
            "{:<45} {:>12} {:>12} {:>10} {:>10}",
            escape_name(&entry.name),
            format_size(entry.uncompressed_size, DECIMAL),
            format_size(entry.compressed_size, DECIMAL),
            entry.method_name(),
            format!("{:08X}", entry.crc32)
        );
    }
    let (files, size, packed) = totals(entries);
    println!("{:-<95}", "");
    println!(
        "Total: {} files ({} uncompressed, {} compressed)",
        files,
        format_size(size, DECIMAL),
        format_size(packed, DECIMAL)
    );
}

/// The `--jsonl` form of a preview: one `zip_preview` line.
pub fn zip_preview_json_line(entries: &[ZipEntryInfo]) -> String {
    let (files, size, packed) = totals(entries);
    serde_json::json!({
        "v": 1,
        "event": "zip_preview",
        "files": files,
        "size": size,
        "compressed_size": packed,
        "entries": entries,
    })
    .to_string()
}

/// `(start, end, total)` of `Content-Range: bytes 0-9/10`.
fn content_range(headers: &header::HeaderMap) -> Option<(u64, u64, u64)> {
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, total) = (
        start.trim().parse().ok()?,
        end.trim().parse().ok()?,
        total.trim().parse().ok()?,
    );
    (start <= end && end < total).then_some((start, end, total))
}

/// A remote archive, read with `Range` requests.
struct Remote<'a> {
    url: &'a str,
    client: &'a reqwest::blocking::Client,
    headers: &'a [(String, String)],
    cancel: &'a AtomicBool,
    len: u64,
    /// Validators of the first response: the file must not change in between
    etag: Option<header::HeaderValue>,
    last_modified: Option<header::HeaderValue>,
}

impl Remote<'_> {
    fn request(&self, range: String) -> reqwest::blocking::RequestBuilder {
        self.whole().header(header::RANGE, range)
    }

    fn whole(&self) -> reqwest::blocking::RequestBuilder {
        crate::http::apply_headers(self.client.get(self.url), self.headers)
    }

    fn send(
        &self,
        request: reqwest::blocking::RequestBuilder,
    ) -> Result<reqwest::blocking::Response, BoxError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Box::new(KgetError::Cancelled));
        }
        Ok(crate::http::send(self.client, request)?)
    }

    /// At most `limit` bytes of a body.
    fn read(
        &self,
        mut response: reqwest::blocking::Response,
        limit: u64,
    ) -> Result<Vec<u8>, BoxError> {
        let mut body = Vec::new();
        let mut block = vec![0; READ_BLOCK];
        while (body.len() as u64) < limit {
            // Before every read: a slow server may send a few bytes at a time.
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Box::new(KgetError::Cancelled));
            }
            let left = usize::try_from(limit - body.len() as u64).unwrap_or(READ_BLOCK);
            match response.read(&mut block[..left.min(READ_BLOCK)]) {
                Ok(0) => break,
                Ok(n) => body.extend_from_slice(&block[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(body)
    }

    /// Exactly `len` body bytes, never reading more than one past that.
    fn read_exactly(
        &self,
        response: reqwest::blocking::Response,
        len: u64,
    ) -> Result<Vec<u8>, BoxError> {
        let body = self.read(response, len.saturating_add(1))?;
        if body.len() as u64 != len {
            return Err("Server sent a body that does not match the requested range".into());
        }
        Ok(body)
    }
}

impl Archive for Remote<'_> {
    fn read_at(&mut self, offset: u64, len: u64) -> Result<Vec<u8>, BoxError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let end = offset
            .checked_add(len - 1)
            .filter(|end| *end < self.len)
            .ok_or("ZIP record points outside the file")?;
        let mut req = self.request(format!("bytes={offset}-{end}"));
        let strong = self
            .etag
            .as_ref()
            .filter(|e| !e.as_bytes().starts_with(b"W/"));
        if let Some(validator) = strong.or(self.last_modified.as_ref()) {
            req = req.header(header::IF_RANGE, validator);
        }
        let mut response = self.send(req)?;
        if response.status() == reqwest::StatusCode::NOT_MODIFIED {
            // WEBrick answers a matching If-Range with 304 instead of the
            // range. Without If-Range, only the same validator in the answer
            // shows that this is still the same file.
            let again = self.request(format!("bytes={offset}-{end}"));
            response = self.send(again)?;
            let same = if strong.is_some() {
                response.headers().get(header::ETAG) == strong
            } else {
                response.headers().get(header::LAST_MODIFIED) == self.last_modified.as_ref()
            };
            if response.status() == reqwest::StatusCode::PARTIAL_CONTENT && !same {
                return Err("The archive changed on the server during the preview".into());
            }
        }
        let status = response.status();
        let headers = response.headers();
        let differs = |old: &Option<header::HeaderValue>, name| matches!((old, headers.get(name)), (Some(a), Some(b)) if a != b);
        if status == reqwest::StatusCode::OK
            || differs(&self.etag, header::ETAG)
            || differs(&self.last_modified, header::LAST_MODIFIED)
        {
            return Err("The archive changed on the server during the preview".into());
        }
        if status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(Box::new(KgetError::from_status(status.as_u16(), self.url)));
        }
        if content_range(headers) != Some((offset, end, self.len)) {
            return Err("Server answered with a different range than requested".into());
        }
        self.read_exactly(response, len)
    }
}

/// Fetch the end of a remote file, then whatever the directory needs.
fn inspect_remote(
    url: &str,
    client: &reqwest::blocking::Client,
    headers: &[(String, String)],
    cancel: &AtomicBool,
) -> Result<Vec<ZipEntryInfo>, BoxError> {
    let mut remote = Remote {
        url,
        client,
        headers,
        cancel,
        len: 0,
        etag: None,
        last_modified: None,
    };
    let mut response = remote.send(remote.request(format!("bytes=-{TAIL_SIZE}")))?;
    if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // Some servers (WEBrick) refuse a suffix longer than the file instead
        // of sending all of it: ask for the file, read only if it is small.
        response = remote.send(remote.whole())?;
    }
    match response.status() {
        reqwest::StatusCode::PARTIAL_CONTENT => {
            let (start, end, total) = content_range(response.headers())
                .filter(|(start, end, total)| {
                    *end == total - 1 && *start == total.saturating_sub(TAIL_SIZE)
                })
                .ok_or("Server answered with a different range than requested")?;
            remote.len = total;
            remote.etag = response.headers().get(header::ETAG).cloned();
            remote.last_modified = response.headers().get(header::LAST_MODIFIED).cloned();
            let tail = remote.read_exactly(response, end - start + 1)?;
            list_entries(&mut remote, total, &tail)
        }
        // No Range support: only a file known or found to be small is read.
        reqwest::StatusCode::OK => {
            let refused = || {
                format!(
                    "Server does not support Range requests and the file is larger than {MAX_FULL_RESPONSE} bytes"
                )
            };
            if response
                .content_length()
                .is_some_and(|l| l > MAX_FULL_RESPONSE)
            {
                return Err(refused().into());
            }
            let body = remote.read(response, MAX_FULL_RESPONSE + 1)?;
            if body.len() as u64 > MAX_FULL_RESPONSE {
                return Err(refused().into());
            }
            parse_central_directory(&body).map_err(Into::into)
        }
        status => Err(Box::new(KgetError::from_status(status.as_u16(), url))),
    }
}

fn is_remote(target: &str) -> bool {
    target.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

/// How [`preview_zip`] reaches a remote archive.
///
/// Build it with [`ZipPreviewOptions::from_config`] or
/// `..Default::default()`, so new fields do not break your code.
#[derive(Clone)]
pub struct ZipPreviewOptions {
    /// Proxy, with its password
    pub proxy: ProxyConfig,
    /// Extra HTTP headers
    pub headers: Vec<(String, String)>,
    /// Send the archive's origin as `Referer`, as downloads do, unless
    /// `headers` has one
    pub auto_referer: bool,
    /// Connect and response timeout in seconds (0 = no response timeout)
    pub timeout_secs: u64,
    /// Set to `true` from another thread to give up
    pub cancel: Option<Arc<AtomicBool>>,
}

impl Default for ZipPreviewOptions {
    fn default() -> Self {
        ZipPreviewOptions {
            proxy: ProxyConfig::default(),
            headers: Vec::new(),
            auto_referer: true,
            timeout_secs: crate::http::DEFAULT_TIMEOUT_SECS,
            cancel: None,
        }
    }
}

impl ZipPreviewOptions {
    /// The proxy and `optimization.auto_referer` of `config`. A proxy
    /// password that is not in `config` is looked up in the keychain.
    pub fn from_config(config: &Config) -> Self {
        let mut proxy = config.proxy.clone();
        crate::credentials::fill_proxy_password(&mut proxy);
        ZipPreviewOptions {
            proxy,
            auto_referer: config.optimization.auto_referer,
            ..Default::default()
        }
    }
}

/// List the entries of the ZIP at `target` (an `http`/`https` URL or a local
/// path) without downloading it.
///
/// Blocks until the list is ready. When `options.cancel` becomes true it
/// returns at once, even if the server is not answering; the request left
/// behind ends in the background with the next bytes from the server, or
/// `options.timeout_secs` after the last ones (with 0, not before the server
/// answers or closes the connection).
///
/// ```rust,no_run
/// use kget::{Config, ZipPreviewOptions, preview_zip};
///
/// let options = ZipPreviewOptions::from_config(&Config::default());
/// for entry in preview_zip("https://example.com/a.zip", &options)? {
///     println!("{} {}", entry.uncompressed_size, entry.name);
/// }
/// # Ok::<(), kget::KgetError>(())
/// ```
///
/// # Errors
///
/// [`KgetError::Cancelled`], or the errors of [`inspect_zip_target`].
pub fn preview_zip(
    target: &str,
    options: &ZipPreviewOptions,
) -> Result<Vec<ZipEntryInfo>, KgetError> {
    let cancel = options.cancel.clone().unwrap_or_default();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (target, options, stop) = (target.to_string(), options.clone(), cancel.clone());
    // A blocking request cannot be interrupted, so it runs on its own thread.
    std::thread::Builder::new()
        .name("kget-zip-preview".into())
        .spawn(move || {
            let result = crate::guard::catch(|| preview_on_this_thread(&target, &options, &stop))
                .unwrap_or_else(|panic| Err(format!("ZIP preview failed: {panic}").into()));
            let _ = tx.send(result);
        })?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(KgetError::Cancelled);
        }
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(result) => return result.map_err(KgetError::from),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(KgetError::Other("ZIP preview ended early".into()));
            }
        }
    }
}

fn preview_on_this_thread(
    target: &str,
    options: &ZipPreviewOptions,
    cancel: &AtomicBool,
) -> Result<Vec<ZipEntryInfo>, BoxError> {
    if !is_remote(target) {
        return inspect_local(target);
    }
    let client = crate::http::build_download_client(
        &options.proxy,
        &crate::http::ClientOptions::with_timeout_secs(options.timeout_secs),
    )?;
    let headers = crate::http::download_headers(target, &options.headers, options.auto_referer);
    inspect_remote(target, &client, &headers, cancel)
}

/// Inspect remote or local ZIP contents without downloading the whole file.
///
/// Sends `extra_headers` only; [`preview_zip`] also adds the automatic
/// `Referer` and can be cancelled.
///
/// # Errors
///
/// The file or server cannot be read, the server ignores `Range` for a large
/// file, the file changes during the preview, or the archive is invalid.
pub fn inspect_zip_target(
    target: &str,
    client: &reqwest::blocking::Client,
    extra_headers: &[(String, String)],
) -> Result<Vec<ZipEntryInfo>, BoxError> {
    if is_remote(target) {
        return inspect_remote(target, client, extra_headers, &AtomicBool::new(false));
    }
    inspect_local(target)
}

fn inspect_local(target: &str) -> Result<Vec<ZipEntryInfo>, BoxError> {
    let mut file = File::open(target).map_err(|e| format!("Cannot open '{target}': {e}"))?;
    let len = file.metadata()?.len();
    let tail_len = len.min(TAIL_SIZE);
    let tail = file.read_at(len - tail_len, tail_len)?;
    list_entries(&mut file, len, &tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal archive: `names` as empty stored entries.
    fn archive(names: &[&str], comment: &[u8]) -> Vec<u8> {
        let mut dir = Vec::new();
        for name in names {
            let mut h = [0u8; CDFH_SIZE];
            h[..4].copy_from_slice(&CDFH_SIGNATURE.to_le_bytes());
            h[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            dir.extend_from_slice(&h);
            dir.extend_from_slice(name.as_bytes());
        }
        let mut eocd = [0u8; EOCD_SIZE];
        eocd[..4].copy_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        eocd[8..10].copy_from_slice(&(names.len() as u16).to_le_bytes());
        eocd[10..12].copy_from_slice(&(names.len() as u16).to_le_bytes());
        eocd[12..16].copy_from_slice(&(dir.len() as u32).to_le_bytes());
        eocd[20..22].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        [dir, eocd.to_vec(), comment.to_vec()].concat()
    }

    #[test]
    fn escapes_terminal_control_and_bidi_characters() {
        assert_eq!(
            escape_name("a\x1b[2J\r\n\u{9b}\u{202e}b\u{2066}\u{7f}é"),
            "a\\u{1b}[2J\\u{d}\\u{a}\\u{9b}\\u{202e}b\\u{2066}\\u{7f}é"
        );
    }

    #[test]
    fn a_signature_inside_the_comment_is_not_the_eocd() {
        let mut comment = EOCD_SIGNATURE.to_le_bytes().to_vec();
        comment.extend_from_slice(&[0xAB; 30]);
        let entries = parse_central_directory(&archive(&["a.txt"], &comment)).unwrap();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn corrupted_bytes_never_panic() {
        let good = archive(&["a", "dir/", "b"], b"note");
        for i in 0..good.len() {
            for value in [0x00, 0x01, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[i] = value;
                let _ = parse_central_directory(&bad);
                bad[i..].fill(value);
                let _ = parse_central_directory(&bad);
            }
            let _ = parse_central_directory(&good[i..]);
            let _ = parse_central_directory(&good[..i]);
        }
    }
}
