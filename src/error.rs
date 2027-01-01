//! Strongly-typed error enum for the KGet public API.
//!
//! [`KgetError`] replaces `Box<dyn Error>` at every public boundary so callers
//! can `match` on failure cases rather than downcasting opaque trait objects.

use crate::queue::{redact_url, redact_urls_in_text};
use std::fmt;

/// All errors that can arise from a KGet download operation.
#[derive(Debug)]
pub enum KgetError {
    /// An HTTP/network transport error (wraps the reqwest message).
    Network(String),

    /// A local filesystem I/O error.
    Io(std::io::Error),

    /// The downloaded file's checksum does not match the expectation.
    ChecksumMismatch {
        /// Algorithm that was used (e.g. "sha256", "blake3").
        algorithm: String,
        /// The expected (user-supplied) hash.
        expected: String,
        /// The hash computed from the file on disk.
        got: String,
    },

    /// A protocol-level error (e.g. bad URL scheme, FTP failure).
    Protocol(String),

    /// The download was explicitly cancelled.
    Cancelled,

    /// The remote resource returned HTTP 404 / was not found.
    NotFound(String),

    /// The server answered with an HTTP error status (other than 404).
    Http {
        /// HTTP status code (e.g. 403, 503).
        status: u16,
        /// URL that produced the error.
        url: String,
    },

    /// A checksum sidecar file could not be fetched or parsed.
    SidecarError(String),

    /// The server refused the login (FTP reply 530, no SFTP authentication
    /// method accepted). Asking the user for a user name and password may
    /// help; trying again with the same ones does not. HTTP and WebDAV
    /// report a refused login as [`KgetError::Http`] with status 401.
    AuthFailed(String),

    /// The link was saved (in the history, or in the queue once complete)
    /// without the secret it needs, such as `?token=`; see
    /// [`crate::privacy`]. Only the site can give the whole link again.
    LinkSecretRemoved,

    /// Catch-all for errors that don't fit a more specific variant.
    Other(String),
}

/// Messages end up in logs, in the history and in the output of other
/// programs, so the credentials of a URL in them are left out.
impl fmt::Display for KgetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let clean = redact_urls_in_text;
        match self {
            KgetError::Network(e) => write!(f, "Network error: {}", clean(e)),
            KgetError::Io(e) => write!(f, "IO error: {e}"),
            KgetError::ChecksumMismatch {
                algorithm,
                expected,
                got,
            } => write!(f, "{algorithm} mismatch — expected {expected}, got {got}"),
            KgetError::Protocol(e) => write!(f, "Protocol error: {}", clean(e)),
            KgetError::Cancelled => write!(f, "Download cancelled"),
            KgetError::NotFound(url) => write!(f, "HTTP 404 Not Found: {}", redact_url(url)),
            KgetError::Http { status, url } => {
                write!(f, "HTTP error {status} for {}", redact_url(url))
            }
            KgetError::SidecarError(e) => write!(f, "Checksum sidecar error: {}", clean(e)),
            KgetError::AuthFailed(e) => write!(f, "Login refused: {}", clean(e)),
            KgetError::LinkSecretRemoved => write!(
                f,
                "This link was saved without its secret (a token, signature or password in the \
                 link), for your safety, so it cannot be downloaded again. Copy the link from \
                 the site again. To keep whole links from now on: \
                 kget config set privacy.hide_link_secrets false"
            ),
            KgetError::Other(e) => write!(f, "{}", clean(e)),
        }
    }
}

impl std::error::Error for KgetError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            KgetError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl KgetError {
    /// Build the error for an HTTP status code (404 becomes [`KgetError::NotFound`]).
    /// The credentials in `url` are not kept.
    pub fn from_status(status: u16, url: impl Into<String>) -> Self {
        let url = redact_url(&url.into());
        if status == 404 {
            KgetError::NotFound(url)
        } else {
            KgetError::Http { status, url }
        }
    }

    /// Whether a retry may succeed, according to `retry_on_status`.
    ///
    /// HTTP errors are retried only when their status is listed; network and
    /// generic I/O-free failures are retried; everything else is permanent.
    pub fn is_retryable(&self, retry_on_status: &[u16]) -> bool {
        match self {
            KgetError::Http { status, .. } => retry_on_status.contains(status),
            KgetError::Network(_) | KgetError::Other(_) => true,
            _ => false,
        }
    }

    /// Stable machine-readable code (used by the JSONL `error` event).
    pub fn code(&self) -> String {
        match self {
            KgetError::Network(_) => "network".into(),
            KgetError::Io(_) => "io".into(),
            KgetError::ChecksumMismatch { .. } => "checksum_mismatch".into(),
            KgetError::Protocol(_) => "protocol".into(),
            KgetError::Cancelled => "cancelled".into(),
            KgetError::NotFound(_) => "http_404".into(),
            KgetError::Http { status, .. } => format!("http_{status}"),
            KgetError::SidecarError(_) => "sidecar".into(),
            KgetError::AuthFailed(_) => "auth_failed".into(),
            KgetError::LinkSecretRemoved => "link_secret_removed".into(),
            KgetError::Other(_) => "error".into(),
        }
    }
}

// ── From impls ────────────────────────────────────────────────────────────────

impl From<std::io::Error> for KgetError {
    fn from(e: std::io::Error) -> Self {
        KgetError::Io(e)
    }
}

impl From<reqwest::Error> for KgetError {
    fn from(e: reqwest::Error) -> Self {
        if e.is_status()
            && let Some(s) = e.status()
        {
            let url = e.url().map(|u| u.to_string()).unwrap_or_default();
            return KgetError::from_status(s.as_u16(), url);
        }
        KgetError::Network(e.to_string())
    }
}

impl From<Box<dyn std::error::Error + Send + Sync>> for KgetError {
    fn from(e: Box<dyn std::error::Error + Send + Sync>) -> Self {
        let e = match e.downcast::<KgetError>() {
            Ok(k) => return *k,
            Err(e) => e,
        };
        let e = match e.downcast::<std::io::Error>() {
            Ok(io) => return KgetError::Io(*io),
            Err(e) => e,
        };
        let e = match e.downcast::<reqwest::Error>() {
            Ok(r) => return KgetError::from(*r),
            Err(e) => e,
        };
        // What the server did will not change by asking again: neither is an
        // error to retry, and whoever called gets the whole explanation.
        if e.is::<crate::download::EndNotConfirmed>()
            || e.is::<crate::download::RangeIgnored>()
            || e.is::<crate::dest_lock::DestinationInUse>()
        {
            return KgetError::Protocol(e.to_string());
        }
        let msg = e.to_string();
        if msg == "Download cancelled" {
            KgetError::Cancelled
        } else {
            KgetError::Other(msg)
        }
    }
}

impl From<String> for KgetError {
    fn from(s: String) -> Self {
        KgetError::Other(s)
    }
}

impl From<&str> for KgetError {
    fn from(s: &str) -> Self {
        KgetError::Other(s.to_string())
    }
}
