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

use std::sync::atomic::{AtomicBool, Ordering};

/// Stands for a hidden value.
pub const HIDDEN: &str = "***";

/// Stands for a hidden JSON Web Token, in a parameter whose name says nothing.
const HIDDEN_JWT: &str = "eyJ***";

/// Links inside the parameters of links that are looked into.
const MAX_DEPTH: usize = 4;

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

/// Whether the secrets of links saved whole may be removed now. There is no way
/// back, so the default is not enough: `config.json` is read again, and one
/// that cannot be read may have the setting off.
pub(crate) fn may_clean_links() -> bool {
    hide_link_secrets() && crate::Config::saved_hide_link_secrets() == Some(true)
}

/// Rewrite a text file of KGet (a log, the commands typed in the interactive
/// mode) without what [`redact_urls_in_text`](crate::queue::redact_urls_in_text)
/// leaves out, if it has any. Best effort: a file that cannot be read or
/// written stays as it is.
pub fn clean_text_file(path: &std::path::Path) {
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
/// the server and does not count.
///
/// ```rust
/// use kget::privacy::link_secret_removed;
///
/// assert!(link_secret_removed("https://example.com/a.zip?token=***&v=2"));
/// assert!(!link_secret_removed("https://example.com/a.zip?token=abc"));
/// assert!(!link_secret_removed("https://example.com/find?q=***"));
/// ```
pub fn link_secret_removed(url: &str) -> bool {
    lost(url, 0)
}

fn lost(url: &str, depth: usize) -> bool {
    let link = url.split('#').next().unwrap_or(url);
    let Some((_, query)) = link.split_once('?') else {
        return false;
    };
    query.split(['&', ';']).any(|pair| {
        let Some((name, value)) = pair.split_once('=') else {
            return false;
        };
        value == HIDDEN && is_secret_name(name)
            || value == HIDDEN_JWT
            || nested(value, depth).is_some_and(|link| lost(&link, depth + 1))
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
            if is_secret_name(name) && !rest[name.len() + 1..].is_empty() {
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
    (link.contains("://") && link.contains(['?', '#'])).then(|| link.into_owned())
}

fn is_secret_name(name: &str) -> bool {
    let name = urlencoding::decode(name).unwrap_or(name.into());
    let name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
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
/// their secrets are hidden. Only 32 bits: enough for a mix-up, too few to
/// confirm a guess of the secret.
fn link_mark(url: &str) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(url.as_bytes());
    hash[..4].iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
            // `;` between parameters, and inside a secret.
            ("https://h/a?v=1;token=s;t", "https://h/a?v=1;token=***"),
            ("https://h/a?token=a=b?c", "https://h/a?token=***"),
            ("h/a?token=s", "h/a?token=***"),
            // A link in a parameter.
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
}
