//! Protocol detection from a URL or path.
//!
//! Every frontend (CLI, interactive mode, GUI worker) uses [`detect`] so a
//! `ftp://`, `sftp://`, `webdav://`, `hf://`, `ollama://`, magnet, `.torrent`,
//! Metalink or video URL
//! is routed to the right downloader without extra flags.
//!
//! ```rust
//! use kget::protocol::{detect, Protocol};
//!
//! assert_eq!(detect("ftp://ftp.gnu.org/gnu/hello.tar.gz"), Protocol::Ftp);
//! assert_eq!(detect("magnet:?xt=urn:btih:abc"), Protocol::Torrent);
//! assert_eq!(detect("hf://org/repo"), Protocol::HuggingFace);
//! assert_eq!(detect("ollama://llama3.2:3b"), Protocol::Ollama);
//! assert_eq!(detect("https://example.com/file.zip"), Protocol::Http);
//! ```

use std::fmt;

/// Download protocol / backend for a URL.
///
/// Serialized as the lowercase name used in JSONL events (`"http"`, `"ftp"`, …).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// Plain HTTP/HTTPS download
    Http,
    /// FTP / FTPS
    Ftp,
    /// SFTP over SSH
    Sftp,
    /// WebDAV (`webdav://`, `webdavs://`)
    WebDav,
    /// Magnet link or `.torrent` file/URL
    Torrent,
    /// Metalink manifest (`.meta4`, `.metalink`)
    Metalink,
    /// Video platform handled by yt-dlp
    Video,
    /// Hugging Face Hub (`hf://`, `https://huggingface.co/…/resolve/…`)
    #[serde(rename = "hf")]
    HuggingFace,
    /// Ollama registry (`ollama://`)
    Ollama,
}

impl Protocol {
    /// Lowercase name used in JSONL events (`"http"`, `"ftp"`, …).
    pub fn as_str(&self) -> &'static str {
        match self {
            Protocol::Http => "http",
            Protocol::Ftp => "ftp",
            Protocol::Sftp => "sftp",
            Protocol::WebDav => "webdav",
            Protocol::Torrent => "torrent",
            Protocol::Metalink => "metalink",
            Protocol::Video => "video",
            Protocol::HuggingFace => "hf",
            Protocol::Ollama => "ollama",
        }
    }
}

impl fmt::Display for Protocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Detect the protocol for `url` from its scheme and shape.
pub fn detect(url: &str) -> Protocol {
    let lower = url.trim().to_ascii_lowercase();
    let path_part = lower.split(['?', '#']).next().unwrap_or(&lower);
    if crate::hf::is_hf_url(url) {
        return Protocol::HuggingFace;
    }
    if crate::ollama::is_ollama_url(&lower) {
        return Protocol::Ollama;
    }
    if lower.starts_with("magnet:?") || path_part.ends_with(".torrent") {
        return Protocol::Torrent;
    }
    if lower.starts_with("ftp://") || lower.starts_with("ftps://") {
        return Protocol::Ftp;
    }
    if lower.starts_with("sftp://") {
        return Protocol::Sftp;
    }
    if crate::webdav::is_webdav_url(&lower) {
        return Protocol::WebDav;
    }
    if crate::metalink::is_metalink(&lower) {
        return Protocol::Metalink;
    }
    if crate::ytdlp::is_video_url(&lower) {
        return Protocol::Video;
    }
    Protocol::Http
}

/// Turns a `kget://` link into the URL it asks KGet to download.
///
/// The desktop apps register the `kget` scheme (macOS app, Windows installer),
/// so the system hands them links in the same two forms the macOS app reads:
///
/// - `kget://download?url=<percent-encoded URL>`: that URL (Share Extension,
///   links on web pages);
/// - `kget://host/path?query`: the legacy form, `https://host/path?query`.
///
/// Anything that is not a `kget://` link is returned unchanged. A link is only
/// ever a suggestion: callers show it to the user, they do not start it.
pub fn resolve_kget_link(input: &str) -> Result<String, String> {
    const SCHEME: &str = "kget://";
    let is_kget = input
        .get(..SCHEME.len())
        .is_some_and(|s| s.eq_ignore_ascii_case(SCHEME));
    if !is_kget {
        return Ok(input.to_string());
    }
    let parsed = url::Url::parse(input).map_err(|e| format!("Invalid kget:// link: {e}"))?;
    if parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("download"))
    {
        return match parsed.query_pairs().find(|(k, _)| k == "url") {
            Some((_, v)) if !v.trim().is_empty() => Ok(v.trim().to_string()),
            _ => Err("This kget://download link has no url parameter".to_string()),
        };
    }
    let rest = &input[SCHEME.len()..];
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err(format!(
            "Invalid kget:// link: {}",
            crate::queue::redact_url(input)
        ));
    }
    Ok(format!("https://{rest}"))
}

#[cfg(test)]
mod tests {
    use super::resolve_kget_link;

    #[test]
    fn kget_links_resolve_like_the_macos_app() {
        assert_eq!(
            resolve_kget_link(
                "kget://download?url=https%3A%2F%2Fexample.com%2Fa%20b.iso%3Fx%3D1%26y%3D2"
            ),
            Ok("https://example.com/a b.iso?x=1&y=2".to_string())
        );
        assert_eq!(
            resolve_kget_link("KGET://download?url=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc"),
            Ok("magnet:?xt=urn:btih:abc".to_string())
        );
        assert_eq!(
            resolve_kget_link("kget://DOWNLOAD?url=https%3A%2F%2Fexample.com%2Fa.iso"),
            Ok("https://example.com/a.iso".to_string())
        );
        assert_eq!(
            resolve_kget_link("kget://example.com/file.zip?x=1"),
            Ok("https://example.com/file.zip?x=1".to_string())
        );
        // Not a kget link: passed through, including local paths.
        assert_eq!(
            resolve_kget_link(r"C:\Downloads\a.torrent"),
            Ok(r"C:\Downloads\a.torrent".to_string())
        );
        assert_eq!(
            resolve_kget_link("https://example.com/kget://x"),
            Ok("https://example.com/kget://x".to_string())
        );
        assert!(resolve_kget_link("kget://download").is_err());
        assert!(resolve_kget_link("kget://download?url=").is_err());
        assert!(resolve_kget_link("kget://").is_err());
    }
}
