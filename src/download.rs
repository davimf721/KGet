//! Simple HTTP/HTTPS download functionality.
//!
//! This module provides basic download capabilities with automatic retry,
//! progress tracking, and ISO integrity verification.
//!
//! Data is written to `<file>.part` and renamed to the final name only after
//! the whole body was received (and the hash, if any, matched). A body
//! shorter than `Content-Length` is retried with a `Range` request, and
//! `DownloadOptions::resume` continues an existing `.part` file.
//!
//! For advanced features like parallel connections and resume support,
//! see [`AdvancedDownloader`](crate::AdvancedDownloader).
//!
//! # Example
//!
//! ```rust,no_run
//! use kget::{download, DownloadOptions, ProxyConfig, Optimizer};
//!
//! let options = DownloadOptions {
//!     output_path: Some("./file.zip".to_string()),
//!     ..Default::default()
//! };
//!
//! download(
//!     "https://example.com/file.zip",
//!     ProxyConfig::default(),
//!     Optimizer::new(),
//!     options,
//!     None,
//! ).unwrap();
//! ```

use crate::config::ProxyConfig;
use crate::error::KgetError;
use crate::http::{self, ClientOptions};
use crate::optimization::Optimizer;
use crate::privacy::{is_saved_link, saved_link};
use crate::progress::{Throttle, create_progress_bar};
use crate::utils::{self, print};
use crate::{DownloadOptions, OverwritePolicy};
use humansize::{DECIMAL, format_size};
use mime::Mime;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::error::Error;
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const READ_BUF: usize = 256 * 1024;

/// Check if there's enough disk space for the download.
///
/// # Arguments
///
/// * `path` - Target file path
/// * `required_size` - Required space in bytes
///
/// # Errors
///
/// Returns an error if available space is less than required.
pub fn check_disk_space(
    path: &Path,
    required_size: u64,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let available_space = fs2::available_space(dir)?;

    if available_space < required_size {
        return Err(format!(
            "Insufficient disk space. Required: {}, Available: {}",
            format_size(required_size, DECIMAL),
            format_size(available_space, DECIMAL)
        )
        .into());
    }
    Ok(())
}

/// Validate that a filename is safe and valid.
///
/// # Errors
///
/// Returns an error if the filename:
/// - Is empty
/// - Contains directory separators
/// - Contains null bytes
/// - Is exactly `.` or `..`
/// - Exceeds 255 bytes
/// - Matches a Windows reserved name (CON, NUL, COM1–9, LPT1–9, etc.)
pub fn validate_filename(filename: &str) -> Result<(), Box<dyn Error + Send + Sync>> {
    if filename.is_empty() {
        return Err("Filename cannot be empty".into());
    }
    if filename == "." || filename == ".." {
        return Err("Filename cannot be '.' or '..'".into());
    }
    if filename.contains('/') || filename.contains('\\') {
        return Err("Filename cannot contain directory separators".into());
    }
    if filename.contains('\0') {
        return Err("Filename cannot contain null bytes".into());
    }
    if filename.len() > 255 {
        return Err("Filename exceeds maximum length of 255 bytes".into());
    }
    // Windows reserved device names — forbidden even on Unix to stay cross-platform safe.
    let stem = filename.split('.').next().unwrap_or(filename);
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.iter().any(|r| stem.eq_ignore_ascii_case(r)) {
        return Err(format!("'{}' is a reserved filename on Windows", stem).into());
    }
    Ok(())
}

/// Download a file from a URL with automatic retry and progress tracking.
///
/// This is the simple download function for basic use cases. For parallel
/// connections, use [`AdvancedDownloader`](crate::AdvancedDownloader).
/// See [`download_to_path`] to also get the final path of the saved file.
///
/// # Arguments
///
/// * `target` - URL to download
/// * `proxy` - Proxy configuration (use `ProxyConfig::default()` for no proxy)
/// * `optimizer` - Optimizer instance (speed limit)
/// * `options` - Download options (quiet mode, output path, resume, retries…)
/// * `status_callback` - Optional callback for status messages
///
/// # Example
///
/// ```rust,no_run
/// use kget::{download, DownloadOptions, ProxyConfig, Optimizer};
///
/// download(
///     "https://releases.ubuntu.com/22.04/ubuntu-22.04-desktop-amd64.iso",
///     ProxyConfig::default(),
///     Optimizer::new(),
///     DownloadOptions {
///         verify_iso: true, // Verify SHA256 after download
///         ..Default::default()
///     },
///     None,
/// ).unwrap();
/// ```
///
/// # Errors
///
/// Returns an error if:
/// - Network connection fails after `options.retries` attempts
/// - HTTP response indicates an error (a boxed [`KgetError::Http`] / [`KgetError::NotFound`])
/// - The body is shorter than `Content-Length` after all retries
/// - Insufficient disk space, or the file cannot be created
/// - The SHA-256 does not match
pub fn download(
    target: &str,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    options: DownloadOptions,
    status_callback: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    download_to_path(target, proxy, optimizer, options, status_callback).map(|_| ())
}

/// Same as [`download`], returning the absolute path of the saved file
/// (which may come from `Content-Disposition`).
pub fn download_to_path(
    target: &str,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    options: DownloadOptions,
    status_callback: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    download_to_path_with(
        target,
        proxy,
        optimizer,
        options,
        status_callback,
        &mut keep_name,
        None,
    )
}

/// [`download_to_path`] for a download that has the lock of its destination
/// already: the turbo engine, when it goes on with one connection.
pub(crate) fn download_to_path_locked(
    target: &str,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    options: DownloadOptions,
    status_callback: Option<&(dyn Fn(String) + Send + Sync)>,
    lock: crate::dest_lock::DestLock,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    download_to_path_with(
        target,
        proxy,
        optimizer,
        options,
        status_callback,
        &mut keep_name,
        Some(lock),
    )
}

/// When a [`NameHook`] is called.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameStep<'a> {
    /// The name is known, from the URL or the server, and nothing is written
    Start,
    /// The file is complete, here. The hook moves it to its final name.
    Save(&'a Path),
}

/// The [`NameHook`] without the queue: the file gets the name asked for, over
/// any file that is there.
pub(crate) fn keep_name(
    path: &Path,
    step: NameStep<'_>,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    if let NameStep::Save(part) = step {
        std::fs::rename(part, path).map_err(|e| not_moved(part, path, &e))?;
    }
    Ok(path.to_path_buf())
}

pub(crate) fn not_moved(part: &Path, path: &Path, e: &std::io::Error) -> String {
    format!(
        "Failed to move {} to {}: {e}",
        part.display(),
        path.display()
    )
}

/// Called with the path of the file. Returns the path to use instead.
pub(crate) type NameHook<'a> =
    dyn FnMut(&Path, NameStep<'_>) -> Result<PathBuf, Box<dyn Error + Send + Sync>> + 'a;

/// [`download_to_path`], with `on_name` called when the name is known, as the
/// server may choose it (not when it continues a `.part`), and again to move
/// the complete file to its place. An error stops the download.
pub(crate) fn download_to_path_with(
    target: &str,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    options: DownloadOptions,
    status_callback: Option<&(dyn Fn(String) + Send + Sync)>,
    on_name: &mut NameHook<'_>,
    held: Option<crate::dest_lock::DestLock>,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    let quiet_mode = options.quiet_mode;
    let max_attempts = options.retries.max(1);
    let headers = http::download_headers(target, &options.extra_headers, optimizer.auto_referer());
    let client = http::build_download_client(
        &proxy,
        &ClientOptions::with_timeout_secs(options.timeout_secs),
    )?;
    let cancelled = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    };

    // Destination known before the request (explicit file or URL-derived name).
    let explicit_file = options
        .output_path
        .as_deref()
        .map(utils::expand_tilde)
        .filter(|o| !is_dir_like(o));
    let pre_path = resolve_final_path(target, options.output_path.as_deref(), None)?;
    if explicit_file.is_some() && pre_path.exists() && options.overwrite == OverwritePolicy::Skip {
        print(
            &format!("File already exists, skipping: {}", pre_path.display()),
            quiet_mode,
        );
        return Ok(pre_path);
    }

    // One writer for each destination, from before its `.part` is looked at.
    // Without a name asked for, the server may give another one: only with
    // `resume`, which uses the `.part` of this one now, is it a reason to
    // stop here that another download has it.
    let mut locks = crate::dest_lock::DestLocks::holding(held);
    locks.take_first(&pre_path, explicit_file.is_some() || options.resume)?;

    let mut downloaded: u64 = if options.resume {
        std::fs::metadata(part_path_for(&pre_path))
            .map(|m| m.len())
            .unwrap_or(0)
    } else {
        0
    };
    // Validators of the version the `.part` holds (from `<file>.kget`).
    let mut validators: Option<SingleStreamState> = None;
    if downloaded > 0 {
        let state = SingleStreamState::load(&state_path_for(&pre_path));
        match state {
            // No state: a `.part` from an older version, resumed as is.
            Ok(None) => {}
            Ok(Some(s)) if is_saved_link(&s.url, s.url_mark.as_deref(), target) => {
                if let Some(prefix) = s.trusted_prefix() {
                    // Interrupted turbo download: the preallocated `.part`
                    // has holes, only its completed prefix is usable.
                    downloaded = downloaded.min(prefix);
                    std::fs::OpenOptions::new()
                        .write(true)
                        .open(part_path_for(&pre_path))
                        .and_then(|f| f.set_len(downloaded))?;
                }
                validators = Some(s);
            }
            // State of another URL, or unreadable: never trust the `.part`.
            _ => downloaded = 0,
        }
    }
    if downloaded > 0 {
        print(
            &format!("Resuming {} from byte {}", pre_path.display(), downloaded),
            quiet_mode,
        );
    }

    let mut final_path: Option<PathBuf> = None;
    let mut attempt = 0u32;
    let mut progress_bar: Option<indicatif::ProgressBar> = None;
    let started_at = Instant::now();
    let mut session_start_bytes = downloaded;
    let mut status_throttle = Throttle::new(200);
    let mut byte_throttle = Throttle::new(200);
    let mut is_iso = target.to_lowercase().ends_with(".iso");
    let mut last_reported = u64::MAX;
    // Set when a server caps its answers below the overlap, which would never
    // get past the bytes already on disk.
    let mut skip_overlap = false;
    // Set for one request, after an answer of this run that was appended
    // whole: the next one continues it, and what it follows was just written.
    let mut continuing = false;
    // Starting over from byte 0 is free once; see `start_over`.
    let mut restarted = false;
    // The size of the file when this run wrote all of it from an answer
    // that started at byte 0 and named no size.
    let mut first_piece_len = None;
    // The next request asks for what follows bytes of a file whose size no
    // answer named: its answer is what says whether the file goes on.
    let mut awaiting_end = false;

    loop {
        if cancelled() {
            return Err(Box::new(KgetError::Cancelled));
        }
        // When resuming, ask again for the last bytes already on disk and
        // compare them, so two versions of a file are never spliced.
        let current_part = part_path_for(final_path.as_deref().unwrap_or(&pre_path));
        let overlap = if downloaded >= 512
            && options.resume
            && !skip_overlap
            && !continuing
            && current_part.exists()
        {
            downloaded.min(RESUME_OVERLAP_BYTES as u64) as usize
        } else {
            0
        };
        continuing = false;
        let req_start = downloaded - overlap as u64;

        let mut req = http::apply_headers(client.get(target), &headers);
        if downloaded > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={req_start}-"));
            // If the file changed on the server it answers 200 instead of 206.
            if let Some(v) = validators.as_ref().and_then(SingleStreamState::if_range) {
                req = req.header(reqwest::header::IF_RANGE, v);
            }
        }

        let mut response = match http::send(&client, req) {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt >= max_attempts {
                    return Err(Box::new(KgetError::Network(format!(
                        "Failed after {max_attempts} attempts: {e}"
                    ))));
                }
                let delay = http::backoff_delay(attempt);
                print(
                    &format!(
                        "Attempt {attempt} failed ({e}), retrying in {:.1}s...",
                        delay.as_secs_f64()
                    ),
                    quiet_mode,
                );
                std::thread::sleep(delay);
                continue;
            }
        };

        let status = response.status();
        let changed = downloaded > 0
            && matches!(status.as_u16(), 206 | 416)
            && validators.as_ref().is_some_and(|old| {
                let mut now = SingleStreamState::from_response(target, &response, req_start);
                if status.as_u16() == 416 {
                    // A 416 has no body: its Content-Length is not the size.
                    now.total_size = response
                        .headers()
                        .get(reqwest::header::CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(parse_content_range_total);
                }
                old.conflicts_with(&now)
            });
        if changed {
            // The server ignored If-Range: never splice two versions.
            print(
                "The remote file changed since the partial download; restarting",
                quiet_mode,
            );
            start_over(&mut restarted, &mut attempt, max_attempts)?;
            downloaded = 0;
            session_start_bytes = 0;
            validators = None;
            continue;
        }
        let content_range = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range);
        // Size of the whole file: the one an accepted 206 names, else the one
        // of the state file. The end of a range is not the end of the file,
        // since a server may send less than what was asked for.
        let mut range_total = None;
        let saved_total = validators.as_ref().and_then(|v| v.total_size);
        let named_total = response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total);
        // A 206 to a request for the whole file that starts at byte 0 and
        // names no size: the first piece of the file, not all of it.
        let mut first_piece = false;
        let append = match status.as_u16() {
            206 if downloaded > 0 => match content_range {
                Some((start, _, total))
                    if start == req_start && total.is_none_or(|t| t >= downloaded) =>
                {
                    range_total = total.or(saved_total.filter(|t| *t >= downloaded));
                    true
                }
                // No size is known, and the server has no byte after the
                // ones on disk, which were not asked for again: the end.
                None if overlap == 0
                    && saved_total.is_none()
                    && response.content_length() == Some(0)
                    // `bytes */N` is not a range, but it names a size.
                    && named_total.is_none_or(|t| t == downloaded) =>
                {
                    if final_path.is_none() {
                        final_path = Some(pre_path.clone());
                    }
                    break;
                }
                // Asked for what follows the file it sent, the server sends
                // the same range from byte 0 again: it ignores `Range`, and
                // that body is all it has to give. Nothing shows that the
                // file is whole; a 200 from such a server would show no more.
                Some((0, end, None))
                    if overlap == 0
                        && first_piece_len == Some(downloaded)
                        && end + 1 == downloaded =>
                {
                    break;
                }
                // The server ignored `Range`: from byte 0, and naming no
                // size, it sends fewer bytes than are on disk. To start over
                // would write that smaller piece over the `.part`, and the
                // request after it would get the same piece and end the
                // download with it as the whole file.
                Some((0, end, None)) if req_start > 0 && end + 1 < downloaded => {
                    return Err(Box::new(RangeIgnored {
                        sent: end + 1,
                        have: downloaded,
                    }));
                }
                _ => {
                    // Appending would duplicate or skip bytes. The request
                    // that follows carries no Range, and its answer may be
                    // a first piece that leads here again: see `start_over`.
                    start_over(&mut restarted, &mut attempt, max_attempts)?;
                    print(
                        "Server sent an unusable Content-Range; restarting from the beginning",
                        quiet_mode,
                    );
                    downloaded = 0;
                    session_start_bytes = 0;
                    validators = None;
                    continue;
                }
            },
            206 if !has_range_header(&options.extra_headers) => {
                let named = response
                    .headers()
                    .contains_key(reqwest::header::CONTENT_RANGE);
                match content_range {
                    // The whole file, as a 200 would send it.
                    Some((0, end, Some(total))) if total == end + 1 => {}
                    // From byte 0 and no size: what follows is asked for,
                    // as after any answer that names none.
                    Some((0, _, None)) => first_piece = true,
                    // No `Content-Range`: nothing says that a part is
                    // missing, and nothing could show it. Taken for the
                    // whole file, as a 200 is.
                    None if !named => {}
                    // It says itself that it is not the whole file.
                    _ => {
                        return Err(
                            "Server answered 206 Partial Content to a request for the whole file"
                                .into(),
                        );
                    }
                }
                downloaded = 0;
                session_start_bytes = 0;
                false
            }
            416 if downloaded > 0 => {
                // The .part file already holds the whole resource.
                let total = response
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_range_total)
                    // With an overlap the request started before the end of
                    // the `.part`, so only the server's own size can be used.
                    .or(validators
                        .as_ref()
                        .filter(|_| overlap == 0)
                        .and_then(|v| v.total_size));
                if total.map_or(overlap == 0, |t| t == downloaded) {
                    if final_path.is_none() {
                        final_path = Some(pre_path.clone());
                    }
                    break;
                }
                // Stale .part larger than the remote file: start over.
                start_over(&mut restarted, &mut attempt, max_attempts)?;
                downloaded = 0;
                session_start_bytes = 0;
                continue;
            }
            code if http::is_transient_status(code) => {
                attempt += 1;
                if attempt >= max_attempts {
                    return Err(Box::new(KgetError::from_status(code, target)));
                }
                let delay =
                    http::retry_after(&response).unwrap_or_else(|| http::backoff_delay(attempt));
                print(
                    &format!(
                        "Server error {status} on attempt {attempt}, retrying in {:.1}s...",
                        delay.as_secs_f64()
                    ),
                    quiet_mode,
                );
                std::thread::sleep(delay);
                continue;
            }
            _ if !status.is_success() => {
                if awaiting_end {
                    // An error is not taken for the end: it would give a
                    // file as complete on the word of a failure.
                    return Err(Box::new(EndNotConfirmed {
                        bytes: downloaded,
                        status: status.to_string(),
                    }));
                }
                return Err(Box::new(KgetError::from_status(status.as_u16(), target)));
            }
            _ => {
                // 200 (or 2xx without range): the server sends the whole file.
                downloaded = 0;
                session_start_bytes = 0;
                false
            }
        };

        if append && overlap > 0 {
            let end = content_range.map_or(0, |(_, end, _)| end);
            // A server may cap the range before the end of the `.part`.
            let len = (end - req_start + 1).min(overlap as u64) as usize;
            let mut remote = vec![0u8; len];
            match read_overlap(&mut response, &mut remote, &cancelled) {
                Ok(()) => {}
                Err(CopyError::Cancelled) => return Err(Box::new(KgetError::Cancelled)),
                Err(CopyError::Read(e) | CopyError::Write(e)) => {
                    // Says nothing about the content: keep the `.part`.
                    attempt += 1;
                    if attempt >= max_attempts {
                        return Err(format!(
                            "Download interrupted at {downloaded} bytes: {e}; run again with -c to resume"
                        )
                        .into());
                    }
                    print(
                        &format!("Read error ({e}), resuming from byte {downloaded}..."),
                        quiet_mode,
                    );
                    std::thread::sleep(http::backoff_delay(attempt));
                    continue;
                }
            }
            let local = read_file_tail(&current_part, overlap)?;
            if local.get(..len) != Some(remote.as_slice()) {
                print(
                    "Resume verification mismatch: the remote content changed; restarting",
                    quiet_mode,
                );
                std::fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&current_part)?;
                start_over(&mut restarted, &mut attempt, max_attempts)?;
                downloaded = 0;
                session_start_bytes = 0;
                validators = None;
                continue;
            }
            if end < downloaded && range_total != Some(downloaded) {
                // The bytes match, but this answer holds nothing new, and
                // nothing says that the file ends here: ask for what comes
                // after the `.part`, which a 416 answers at the end.
                skip_overlap = true;
                awaiting_end = range_total.is_none();
                continue;
            }
        }

        // Resolve the destination once, from the first successful response.
        let dest_path = match &final_path {
            Some(p) => p.clone(),
            None => {
                print(&format!("HTTP request sent... {status}"), quiet_mode);
                let content_type = response
                    .headers()
                    .get(CONTENT_TYPE)
                    .and_then(|ct| ct.to_str().ok())
                    .and_then(|s| s.parse::<Mime>().ok());
                let server_filename = response
                    .headers()
                    .get(CONTENT_DISPOSITION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(parse_content_disposition_filename);
                // Of a 206 that names no size, the length is the answer's.
                let whole = !append && !first_piece;
                match range_total.or_else(|| response.content_length().filter(|_| whole)) {
                    Some(len) if !append => print(
                        &format!("Length: {} ({})", len, format_size(len, DECIMAL)),
                        quiet_mode,
                    ),
                    Some(len) => print(
                        &format!(
                            "Length: {} ({}), resuming at {}",
                            len,
                            format_size(len, DECIMAL),
                            downloaded
                        ),
                        quiet_mode,
                    ),
                    None => print("Length: unknown", quiet_mode),
                }
                if let Some(ref ct) = content_type {
                    print(&format!("Type: {ct}"), quiet_mode);
                    is_iso |= ct.essence_str() == "application/x-iso9660-image"
                        || ct.essence_str() == "application/x-cd-image";
                }

                // When resuming, keep the name the .part file was saved under.
                let mut path = if append || explicit_file.is_some() {
                    pre_path.clone()
                } else {
                    resolve_final_path(
                        target,
                        options.output_path.as_deref(),
                        server_filename.as_deref(),
                    )?
                };
                if !append {
                    path = on_name(&path, NameStep::Start)?;
                }
                if !append && path.exists() {
                    match options.overwrite {
                        OverwritePolicy::Skip => {
                            print(
                                &format!("File already exists, skipping: {}", path.display()),
                                quiet_mode,
                            );
                            return Ok(path);
                        }
                        OverwritePolicy::Rename => {
                            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "download".into());
                            path = utils::unique_path(&dir, &name, &mut Default::default());
                        }
                        OverwritePolicy::Overwrite => {}
                    }
                }
                ensure_parent_dir(&path, quiet_mode)?;
                // The name may be another one now, and its folder a new one:
                // the lock follows it, and the one of the first name is let
                // go for another link that starts with the same name.
                locks.take(&path)?;
                print(&format!("Saving to: {}", path.display()), quiet_mode);
                let needed = match range_total {
                    Some(total) => Some(total - downloaded),
                    None => response.content_length(),
                };
                if let Some(len) = needed {
                    check_disk_space(&path, len)?;
                }
                final_path = Some(path.clone());
                path
            }
        };
        let part_path = part_path_for(&dest_path);
        // `Content-Length` of a 206 includes the overlap: use the range.
        let expected_total = if append {
            range_total
        } else if first_piece {
            None
        } else {
            response.content_length()
        };
        let offset = if append { req_start } else { 0 };
        let now = SingleStreamState::from_response(target, &response, offset)
            .merged_with(validators.as_ref().filter(|_| append));
        now.save(&state_path_for(&dest_path));
        validators = Some(now);

        let bar = progress_bar.get_or_insert_with(|| {
            create_progress_bar(
                quiet_mode,
                dest_path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                expected_total,
                false,
            )
        });
        if let Some(t) = expected_total {
            bar.set_length(t);
        }
        bar.set_position(downloaded);

        let mut source = response;
        let before = downloaded;

        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(&part_path)
            .map_err(|e| format!("Failed to create file {}: {}", part_path.display(), e))?;
        let mut dest = BufWriter::with_capacity(READ_BUF, file);
        let mut buffer = vec![0u8; READ_BUF];

        let copy_result: Result<(), CopyError> = (|| {
            loop {
                if cancelled() {
                    return Err(CopyError::Cancelled);
                }
                let n = source.read(&mut buffer).map_err(CopyError::Read)?;
                if n == 0 {
                    return Ok(());
                }
                dest.write_all(&buffer[..n]).map_err(CopyError::Write)?;
                downloaded += n as u64;
                bar.set_position(downloaded);

                let pct = expected_total
                    .map(|t| downloaded as f64 / t.max(1) as f64 * 100.0)
                    .unwrap_or(0.0);
                if let (Some(cb), Some(total)) = (status_callback, expected_total)
                    && status_throttle.ready(pct)
                {
                    cb(format!("PROGRESS: {pct:.1}% ({downloaded}/{total})"));
                }
                if let Some(cb) = &options.progress_callback {
                    let fire = if expected_total.is_some() {
                        byte_throttle.ready(pct)
                    } else {
                        byte_throttle.tick()
                    };
                    if fire {
                        cb(downloaded, expected_total);
                        last_reported = downloaded;
                    }
                }

                throttle_download(
                    downloaded.saturating_sub(session_start_bytes),
                    started_at,
                    optimizer.speed_limit,
                );
                optimizer.pace(n as u64, cancelled);
            }
        })();
        // Flush even after a read error so `downloaded` matches the file.
        let outcome = match dest.flush() {
            Err(e) => Err(CopyError::Write(e)),
            Ok(()) => copy_result,
        };

        match outcome {
            Ok(()) => {
                if let Some(total) = expected_total
                    && downloaded < total
                {
                    if append
                        && downloaded > before
                        && content_range.is_some_and(|(_, end, _)| downloaded == end + 1)
                    {
                        // The server sent all of the range it named, which
                        // is less than what was asked for: a piece of the
                        // file, not a failed attempt. Ask for the next one.
                        continuing = true;
                        continue;
                    }
                    attempt += 1;
                    if attempt >= max_attempts {
                        return Err(format!(
                            "Incomplete download: received {downloaded} of {total} bytes; run again with -c to resume"
                        )
                        .into());
                    }
                    print(
                        &format!(
                            "Connection closed early at {downloaded}/{total} bytes, resuming..."
                        ),
                        quiet_mode,
                    );
                    std::thread::sleep(http::backoff_delay(attempt));
                    continue;
                }
                if (append || first_piece) && expected_total.is_none() {
                    if downloaded > before {
                        // No size is known, so this answer may be one piece
                        // of the file: ask for what follows it. An answer
                        // that brings nothing, or a 416, is the end; the
                        // loop goes on only while the file grows.
                        first_piece_len = first_piece.then_some(downloaded);
                        awaiting_end = true;
                        continuing = true;
                        continue;
                    }
                    if content_range.is_some_and(|(_, end, _)| end + 1 > downloaded) {
                        // The server named bytes and sent none of them:
                        // that is a failed attempt, not the end.
                        attempt += 1;
                        if attempt >= max_attempts {
                            return Err(format!(
                                "Incomplete download: the server sent none of the bytes it named \
                                 after {downloaded}; run again with -c to resume"
                            )
                            .into());
                        }
                        print(
                            &format!("Connection closed early at {downloaded} bytes, resuming..."),
                            quiet_mode,
                        );
                        std::thread::sleep(http::backoff_delay(attempt));
                        continue;
                    }
                }
                break;
            }
            Err(CopyError::Cancelled) => {
                return Err(Box::new(KgetError::Cancelled));
            }
            Err(CopyError::Write(e)) => {
                // Disk full, quota, permissions: retrying cannot help, and
                // the buffered bytes that never reached the disk would make
                // `downloaded` run ahead of the file (a hole on resume). What
                // is on disk is a valid prefix, so `.part` stays resumable.
                return Err(Box::new(KgetError::Io(std::io::Error::new(
                    e.kind(),
                    format!(
                        "failed to write {}: {e}; partial data kept, run again with -c to resume",
                        part_path.display()
                    ),
                ))));
            }
            Err(CopyError::Read(e)) => {
                attempt += 1;
                if attempt >= max_attempts {
                    return Err(format!(
                        "Download interrupted at {downloaded} bytes: {e}; run again with -c to resume"
                    )
                    .into());
                }
                print(
                    &format!("Read error ({e}), resuming from byte {downloaded}..."),
                    quiet_mode,
                );
                std::thread::sleep(http::backoff_delay(attempt));
            }
        }
    }

    let final_path = final_path.unwrap_or(pre_path);
    let part_path = part_path_for(&final_path);
    if let Some(bar) = &progress_bar {
        bar.finish_with_message("Download completed\n");
    }
    if let Some(cb) = &options.progress_callback
        && last_reported != downloaded
    {
        cb(downloaded, Some(downloaded));
    }
    if let Some(cb) = status_callback {
        cb(format!("PROGRESS: 100.0% ({downloaded}/{downloaded})"));
    }

    // Verify before exposing the file under its final name.
    if (options.expected_sha256.is_some() || (is_iso && options.verify_iso))
        && let Err(e) = verify_file_sha256(
            &part_path,
            options.expected_sha256.as_deref(),
            status_callback,
        )
    {
        let _ = std::fs::remove_file(&part_path);
        let _ = std::fs::remove_file(state_path_for(&final_path));
        return Err(e);
    }

    let state_path = state_path_for(&final_path);
    let final_path = on_name(&final_path, NameStep::Save(&part_path))?;
    let _ = std::fs::remove_file(state_path);
    Ok(final_path)
}

/// The request for what follows the bytes of a file whose size no answer
/// named was answered with an error: nothing says whether the file ends
/// there (code `end_not_confirmed`). The `.part` is kept.
#[derive(Debug)]
pub(crate) struct EndNotConfirmed {
    bytes: u64,
    /// As the server gave it: `403 Forbidden`
    status: String,
}

impl std::fmt::Display for EndNotConfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The server did not confirm the end of the file after {} bytes ({}); the partial \
             download is kept, run again with -c to resume. If the link worked only once, the \
             `.part` file may be the whole file: compare its size or checksum with the ones \
             the source gives before renaming it",
            self.bytes, self.status
        )
    }
}

impl Error for EndNotConfirmed {}

/// Asked for the rest of a file, the server sent its first bytes again,
/// fewer than the `.part` has, and named no size. The `.part` is kept; the
/// same request gets the same answer, so trying again is of no use.
#[derive(Debug)]
pub(crate) struct RangeIgnored {
    sent: u64,
    have: u64,
}

impl std::fmt::Display for RangeIgnored {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The server ignored the range request and sent only the first {} bytes again, \
             fewer than the {} already downloaded. The partial download is kept; this server \
             cannot continue it (run again without -c to start over)",
            self.sent, self.have
        )
    }
}

impl Error for RangeIgnored {}

/// `<file>.kget`, the resume state saved next to `<file>.part`.
pub(crate) fn state_path_for(final_path: &Path) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "download".into());
    name.push(".kget");
    final_path.with_file_name(name)
}

/// Validators of the remote file, saved as `<file>.kget` next to a
/// simple-mode `.part` so a later resume can tell whether the file changed
/// on the server. A turbo-mode state (with `chunks`) is understood too.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct SingleStreamState {
    #[serde(default)]
    pub(crate) url: String,
    /// See [`saved_link`]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) url_mark: Option<String>,
    #[serde(default)]
    pub(crate) total_size: Option<u64>,
    #[serde(default)]
    pub(crate) etag: Option<String>,
    #[serde(default)]
    pub(crate) last_modified: Option<String>,
    /// Only in turbo-mode states, whose `.part` is preallocated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) chunks: Option<Vec<StateChunk>>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct StateChunk {
    start: u64,
    end: u64,
    done: u64,
}

impl SingleStreamState {
    /// `Ok(None)` when there is no state file, `Err` when it is unreadable.
    fn load(path: &Path) -> Result<Option<Self>, ()> {
        match std::fs::read(path) {
            Ok(bytes) => Self::parse(&bytes).map(Some).ok_or(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(()),
        }
    }

    pub(crate) fn parse(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }

    fn save(&self, path: &Path) {
        // Best effort: without it a resume is merely unvalidated.
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = crate::config::write_atomic(path, &json, false);
        }
    }

    fn from_response(url: &str, resp: &reqwest::blocking::Response, offset: u64) -> Self {
        let header = |name| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        // The length of a 206 is the length of that answer: a server may send
        // less than what was asked for, so only `Content-Range` names a size.
        let total_size = header(reqwest::header::CONTENT_RANGE)
            .as_deref()
            .and_then(parse_content_range_total)
            .or_else(|| {
                let whole = resp.status() != reqwest::StatusCode::PARTIAL_CONTENT;
                resp.content_length().filter(|_| whole).map(|l| l + offset)
            });
        let (url, url_mark) = saved_link(url);
        Self {
            url,
            url_mark,
            total_size,
            etag: header(reqwest::header::ETAG),
            last_modified: header(reqwest::header::LAST_MODIFIED),
            chunks: None,
        }
    }

    /// Validator for `If-Range` (weak ETags are not allowed there).
    fn if_range(&self) -> Option<&str> {
        self.etag
            .as_deref()
            .filter(|e| !e.starts_with("W/"))
            .or(self.last_modified.as_deref())
    }

    /// `true` when `other` describes a different version of the file.
    pub(crate) fn conflicts_with(&self, other: &Self) -> bool {
        fn differ<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            matches!((a, b), (Some(a), Some(b)) if a != b)
        }
        differ(&self.etag, &other.etag)
            || differ(&self.last_modified, &other.last_modified)
            || differ(&self.total_size, &other.total_size)
    }

    /// Bytes of a turbo `.part` that are known to be written from offset 0
    /// (`None` for a simple-mode state, where the file length is the truth).
    pub(crate) fn trusted_prefix(&self) -> Option<u64> {
        let chunks = self.chunks.as_ref()?;
        let mut prefix = 0u64;
        for c in chunks {
            if c.start != prefix || c.end < c.start {
                break;
            }
            let len = c.end - c.start;
            let done = c.done.min(len);
            prefix += done;
            if done < len {
                break;
            }
        }
        Some(prefix)
    }

    /// Keep validators the new response did not repeat.
    fn merged_with(mut self, old: Option<&Self>) -> Self {
        if let Some(old) = old {
            self.etag = self.etag.or_else(|| old.etag.clone());
            self.last_modified = self.last_modified.or_else(|| old.last_modified.clone());
            self.total_size = self.total_size.or(old.total_size);
        }
        self
    }
}

/// Failure while copying the body to `.part`.
enum CopyError {
    Cancelled,
    Read(std::io::Error),
    Write(std::io::Error),
}

/// `<file>.part`, the temporary name used while a download is in progress.
pub fn part_path_for(final_path: &Path) -> PathBuf {
    let mut name = final_path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_else(|| "download".into());
    name.push(".part");
    final_path.with_file_name(name)
}

pub(crate) fn is_dir_like(output: &str) -> bool {
    let p = Path::new(output);
    p.is_dir() || output.ends_with('/') || output.ends_with(std::path::MAIN_SEPARATOR)
}

/// Resolve the absolute destination from the user's `-O` value, the server's
/// suggested name and the URL.
fn resolve_final_path(
    target: &str,
    output: Option<&str>,
    server_filename: Option<&str>,
) -> Result<PathBuf, Box<dyn Error + Send + Sync>> {
    let from_remote = || {
        server_filename
            .map(utils::sanitize_filename)
            .unwrap_or_else(|| utils::get_filename_from_url_or_default(target, "downloaded_file"))
    };

    let tentative = match output.map(utils::expand_tilde) {
        Some(out) if is_dir_like(&out) => PathBuf::from(out).join(from_remote()),
        Some(out) => {
            let user_path = PathBuf::from(&out);
            let name = user_path
                .file_name()
                .ok_or_else(|| {
                    format!(
                        "Invalid output path, does not specify a file name: {}",
                        user_path.display()
                    )
                })?
                .to_str()
                .ok_or("Output filename contains invalid characters (non-UTF-8)")?;
            validate_filename(name)?;
            user_path
        }
        None => PathBuf::from(from_remote()),
    };

    if tentative.is_absolute() {
        Ok(tentative)
    } else {
        let cwd = std::env::current_dir()
            .map_err(|e| format!("Failed to get current directory: {}", e))?;
        Ok(cwd.join(tentative))
    }
}

fn ensure_parent_dir(path: &Path, quiet_mode: bool) -> Result<(), Box<dyn Error + Send + Sync>> {
    if let Some(parent_dir) = path.parent()
        && !parent_dir.as_os_str().is_empty()
        && !parent_dir.exists()
    {
        std::fs::create_dir_all(parent_dir)
            .map_err(|e| format!("Failed to create directory {}: {}", parent_dir.display(), e))?;
        print(
            &format!("Created directory: {}", parent_dir.display()),
            quiet_mode,
        );
    }
    Ok(())
}

/// Starting over from byte 0 because of what the server answered (another
/// version of the file, a range that cannot be appended, a size smaller than
/// the `.part`). It is free once per download: the request that follows has
/// no `Range`, and a server answers that one with the whole file. A server
/// that leads back here is counted as any other failed attempt, so that the
/// download ends.
fn start_over(
    restarted: &mut bool,
    attempt: &mut u32,
    max_attempts: u32,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    if std::mem::replace(restarted, true) {
        *attempt += 1;
        if *attempt >= max_attempts {
            return Err(format!(
                "The server keeps answering in a way that makes the download start over; \
                 gave up after {max_attempts} attempts"
            )
            .into());
        }
    }
    Ok(())
}

fn parse_content_range_total(value: &str) -> Option<u64> {
    let (_, total) = value.rsplit_once('/')?;
    total.trim().parse::<u64>().ok()
}

/// `(start, end, total)` of a `Content-Range: bytes 1024-2047/4096` value;
/// `total` is `None` for `*`. Inconsistent values are rejected.
fn parse_content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start = start.trim().parse::<u64>().ok()?;
    let end = end.trim().parse::<u64>().ok()?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse::<u64>().ok()?),
    };
    (start <= end && end < u64::MAX && total.is_none_or(|t| end < t)).then_some((start, end, total))
}

/// Maximum number of bytes to verify at the resume seam.
const RESUME_OVERLAP_BYTES: usize = 4096;

/// Fill `buf` with the overlap bytes, staying cancellable between reads.
fn read_overlap(
    source: &mut impl Read,
    buf: &mut [u8],
    cancelled: &dyn Fn() -> bool,
) -> Result<(), CopyError> {
    let mut filled = 0;
    while filled < buf.len() {
        if cancelled() {
            return Err(CopyError::Cancelled);
        }
        match source.read(&mut buf[filled..]) {
            Ok(0) => {
                return Err(CopyError::Read(std::io::ErrorKind::UnexpectedEof.into()));
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(CopyError::Read(e)),
        }
    }
    Ok(())
}

/// Read up to `len` bytes from the tail of a file.
fn read_file_tail(path: &Path, len: usize) -> std::io::Result<Vec<u8>> {
    use std::io::Seek;
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let to_read = (len as u64).min(file_len);
    file.seek(std::io::SeekFrom::Start(file_len - to_read))?;
    let mut buf = vec![0u8; to_read as usize];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn has_range_header(headers: &[(String, String)]) -> bool {
    headers
        .iter()
        .any(|(name, _)| name.trim().eq_ignore_ascii_case("range"))
}

/// Parse the `filename` or `filename*` from a `Content-Disposition` header value.
///
/// Prefers the RFC 5987 `filename*` form (percent-encoded, with charset) over
/// the plain `filename` form.  Returns `None` if neither is present or valid.
pub fn parse_content_disposition_filename(header_value: &str) -> Option<String> {
    let mut plain: Option<String> = None;

    for part in header_value.split(';') {
        let part = part.trim();

        // filename*= (RFC 5987) takes priority
        if let Some(val) = part.strip_prefix("filename*=") {
            let val = val.trim().trim_matches('"');
            // Format: charset'language'encoded-value
            let mut parts = val.splitn(3, '\'');
            let _charset = parts.next();
            let _language = parts.next();
            if let Some(encoded) = parts.next()
                && let Ok(decoded) = urlencoding::decode(encoded)
            {
                let name = decoded.into_owned();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }

        // Plain filename= (fallback)
        if plain.is_none()
            && let Some(val) = part.strip_prefix("filename=")
        {
            let name = val.trim().trim_matches('"').to_string();
            if !name.is_empty() {
                plain = Some(name);
            }
        }
    }

    plain
}

fn throttle_download(downloaded: u64, started_at: Instant, speed_limit: Option<u64>) {
    let Some(limit) = speed_limit else { return };
    if limit == 0 {
        return;
    }

    let expected_elapsed = Duration::from_secs_f64(downloaded as f64 / limit as f64);
    let actual_elapsed = started_at.elapsed();
    if expected_elapsed > actual_elapsed {
        std::thread::sleep(expected_elapsed - actual_elapsed);
    }
}

/// Verify the integrity of an ISO file by calculating its SHA-256 hash.
///
/// After download, this function calculates the SHA-256 checksum of the file
/// and displays it for manual comparison with the source.
///
/// # Arguments
///
/// * `path` - Path to the ISO file
/// * `callback` - Optional callback for status messages
///
/// # Example
///
/// ```rust,no_run
/// use kget::verify_iso_integrity;
/// use std::path::Path;
///
/// verify_iso_integrity(
///     Path::new("ubuntu-22.04-desktop-amd64.iso"),
///     Some(&|msg| println!("Status: {}", msg)),
/// ).unwrap();
/// ```
///
/// # Output
///
/// Sends the SHA256 hash (and progress messages) to the callback, if provided.
pub fn verify_iso_integrity(
    path: &Path,
    callback: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<(), Box<dyn Error + Send + Sync>> {
    verify_file_sha256(path, None, callback).map(|_| ())
}

/// Calculate a file SHA-256 hash and optionally compare it with an expected value.
pub fn verify_file_sha256(
    path: &Path,
    expected_hash: Option<&str>,
    callback: Option<&(dyn Fn(String) + Send + Sync)>,
) -> Result<String, Box<dyn Error + Send + Sync>> {
    let send = |msg: &str| {
        if let Some(cb) = callback {
            cb(msg.to_string());
        }
    };

    send(&format!(
        "{} (this may take a while for large ISOs)",
        crate::events::verifying_status("sha256")
    ));

    let mut file = File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let hash = hex::encode(hasher.finalize());

    send(&format!("SHA256: {}", hash));

    if let Some(expected_hash) = expected_hash {
        let expected_hash = expected_hash.trim().to_ascii_lowercase();
        if hash != expected_hash {
            // No "finished" first: the check failed.
            return Err(Box::new(KgetError::ChecksumMismatch {
                algorithm: "sha256".into(),
                expected: expected_hash,
                got: hash,
            }));
        }
        send("SHA256 matches expected hash.");
    }
    send("Integrity check finished.");

    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn content_range_is_parsed_strictly() {
        assert_eq!(
            parse_content_range("bytes 1024-2047/4096"),
            Some((1024, 2047, Some(4096)))
        );
        assert_eq!(parse_content_range("bytes 0-5/*"), Some((0, 5, None)));
        for bad in [
            "invalid",
            "bytes */10",
            "bytes 5-4/10",
            "bytes 0-10/10",
            "bytes 0-18446744073709551615/*",
        ] {
            assert_eq!(parse_content_range(bad), None, "{bad}");
        }
    }

    #[test]
    fn file_tail_is_bounded_by_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tail.bin");
        std::fs::write(&path, b"HELLO_WORLD").unwrap();
        assert_eq!(read_file_tail(&path, 5).unwrap(), b"WORLD");
        assert_eq!(read_file_tail(&path, 100).unwrap(), b"HELLO_WORLD");
    }

    fn messages(expected: Option<&str>) -> (bool, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.bin");
        std::fs::write(&path, b"abc").unwrap();
        let seen = Mutex::new(Vec::new());
        let cb = |m: String| seen.lock().unwrap().push(m);
        let ok = verify_file_sha256(&path, expected, Some(&cb)).is_ok();
        (ok, seen.into_inner().unwrap())
    }

    #[test]
    fn a_failed_check_never_says_it_finished() {
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let (ok, seen) = messages(Some(abc));
        assert!(ok);
        assert_eq!(
            seen.last().map(String::as_str),
            Some("Integrity check finished.")
        );
        assert!(seen.iter().any(|m| m == "SHA256 matches expected hash."));

        let (ok, seen) = messages(Some(&"0".repeat(64)));
        assert!(!ok);
        assert!(!seen.iter().any(|m| m.contains("finished")), "{seen:?}");
        assert!(seen.iter().any(|m| m == &format!("SHA256: {abc}")));
    }
}
