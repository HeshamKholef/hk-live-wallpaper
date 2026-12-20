//! Add URL: download a direct media file over HTTP(S) into the vault.
//!
//! Plain Rust HTTP download (ureq + rustls) — no browser engine, no web
//! frontend. The file is streamed to a temp file, then handed to the
//! exact same copy-on-add path as a local file, so SHA-256 dedupe
//! applies identically. HTML pages, non-media content types and
//! oversized downloads are rejected with honest errors; a webpage URL
//! is never silently turned into a "wallpaper".

use std::io::Read;
use std::path::{Path, PathBuf};

use hk_core::{AddOutcome, Error, MediaKind, Result, Vault};

/// Refuse absurd downloads (a wallpaper is not a disk image).
pub const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Validate a user-entered URL: must be http(s) with a host. Returns
/// the trimmed URL. Pure helper, unit-tested.
pub fn validate_url(raw: &str) -> Result<String> {
    let url = raw.trim();
    if url.is_empty() {
        return Err(Error::InvalidInput("enter a URL first".to_string()));
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| {
            Error::InvalidInput(format!(
                "'{url}' is not an http(s) URL; paste a direct link to a media file"
            ))
        })?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || !host.contains('.') && host != "localhost" && !host.starts_with("localhost:")
    {
        // `host.contains('.')` check is a typo guard, not DNS validation;
        // localhost (with optional port) is allowed for local testing.
        if !host.starts_with("127.0.0.1") {
            return Err(Error::InvalidInput(format!(
                "'{url}' does not look like it has a valid host"
            )));
        }
    }
    Ok(url.to_string())
}

/// File name suggested by a URL path (`.../Sunset%20Bay.mp4?x=1` ->
/// `Sunset Bay.mp4`). Percent-decoding is deliberately minimal.
pub fn file_name_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let last = path.rsplit('/').next().unwrap_or_default();
    if last.is_empty() {
        return None;
    }
    Some(percent_decode(last))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extension implied by a Content-Type, for URLs whose path has none.
/// HTML and unknown types map to `None` (rejected by the caller).
pub fn extension_for_content_type(content_type: &str) -> Option<&'static str> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        "image/bmp" => Some("bmp"),
        "image/gif" => Some("gif"),
        "video/mp4" => Some("mp4"),
        "video/webm" => Some("webm"),
        "video/x-matroska" => Some("mkv"),
        "video/quicktime" => Some("mov"),
        "video/x-msvideo" => Some("avi"),
        _ => None,
    }
}

/// Decide the temp file name for a download: prefer the URL's own file
/// name when it carries a known media extension, else synthesise one
/// from the Content-Type. `Err` explains why this is not downloadable
/// media (e.g. an HTML page).
pub fn download_file_name(url: &str, content_type: Option<&str>) -> Result<String> {
    if let Some(name) = file_name_from_url(url) {
        if MediaKind::from_path(Path::new(&name)).is_ok() {
            return Ok(sanitize_file_name(&name));
        }
    }
    if let Some(ext) = content_type.and_then(extension_for_content_type) {
        let stem = file_name_from_url(url)
            .map(|name| {
                Path::new(&name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "wallpaper".to_string())
            })
            .filter(|stem| !stem.trim().is_empty())
            .unwrap_or_else(|| "wallpaper".to_string());
        return Ok(format!("{}.{ext}", sanitize_file_name(&stem)));
    }
    Err(Error::Unsupported(format!(
        "'{url}' does not point to a direct media file{}; \
         paste a direct link to an image, GIF or video file",
        match content_type {
            Some(ct) => format!(" (server said Content-Type: {ct})"),
            None => String::new(),
        }
    )))
}

/// Keep a downloaded name safe as a single path component.
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "wallpaper".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Download `url` and add it to `vault` through copy-on-add.
/// `progress` is called with bytes downloaded so far (throttled by the
/// caller's channel). Runs on a background thread.
pub fn download_into_vault(vault: &Vault, url: &str, progress: &dyn Fn(u64)) -> Result<AddOutcome> {
    let url = validate_url(url)?;
    let response = ureq::get(&url)
        .set(
            "User-Agent",
            "HKLiveWallpaper/0.1 (+https://www.hotshells.net)",
        )
        .call()
        .map_err(|e| Error::Unsupported(format!("download failed: {e}")))?;
    let content_type = response.header("Content-Type").map(str::to_string);
    if let Some(length) = response
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
    {
        if length > MAX_DOWNLOAD_BYTES {
            return Err(Error::Unsupported(format!(
                "file is {length} bytes, over the {MAX_DOWNLOAD_BYTES}-byte limit"
            )));
        }
    }
    let file_name = download_file_name(&url, content_type.as_deref())?;
    let tmp_dir = vault.root().join("tmp-downloads");
    std::fs::create_dir_all(&tmp_dir)?;
    let tmp_path: PathBuf = tmp_dir.join(format!("{}-{}", std::process::id(), file_name));

    let result = (|| -> Result<AddOutcome> {
        let mut reader = response.into_reader();
        let mut file = std::fs::File::create(&tmp_path)?;
        let mut downloaded: u64 = 0;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            downloaded += n as u64;
            if downloaded > MAX_DOWNLOAD_BYTES {
                return Err(Error::Unsupported(format!(
                    "download exceeded the {MAX_DOWNLOAD_BYTES}-byte limit and was aborted"
                )));
            }
            std::io::Write::write_all(&mut file, &buf[..n])?;
            progress(downloaded);
        }
        drop(file);
        if downloaded == 0 {
            return Err(Error::Unsupported(
                "server returned an empty file".to_string(),
            ));
        }
        // Rename to the clean name so original_name in the vault is the
        // real file name, not our pid-prefixed temp name.
        let clean_path = tmp_dir.join(&file_name);
        std::fs::rename(&tmp_path, &clean_path)?;
        let outcome = vault.add_file(&clean_path);
        let _ = std::fs::remove_file(&clean_path);
        outcome
    })();
    let _ = std::fs::remove_file(&tmp_path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    #[test]
    fn url_validation() {
        assert!(validate_url("https://example.com/a.mp4").is_ok());
        assert!(validate_url("  http://cdn.example.co.uk/x.png ").is_ok());
        assert!(validate_url("").is_err());
        assert!(validate_url("example.com/a.mp4").is_err());
        assert!(validate_url("ftp://example.com/a.mp4").is_err());
        assert!(validate_url("https:///a.mp4").is_err());
        assert!(validate_url("http://localhost:8080/a.png").is_ok());
        assert!(validate_url("http://127.0.0.1:9/a.png").is_ok());
    }

    #[test]
    fn file_name_and_content_type_logic() {
        assert_eq!(
            file_name_from_url("https://x.example/Sunset%20Bay.mp4?dl=1"),
            Some("Sunset Bay.mp4".to_string())
        );
        assert_eq!(file_name_from_url("https://x.example/"), None);
        assert_eq!(extension_for_content_type("image/png"), Some("png"));
        assert_eq!(
            extension_for_content_type("video/webm; codecs=vp9"),
            Some("webm")
        );
        assert_eq!(extension_for_content_type("text/html"), None);

        // URL name with media extension wins.
        assert_eq!(
            download_file_name("https://x.example/loop.gif", Some("image/gif")).unwrap(),
            "loop.gif"
        );
        // Extensionless URL + media content type synthesises a name.
        assert_eq!(
            download_file_name("https://x.example/media/12345", Some("video/mp4")).unwrap(),
            "12345.mp4"
        );
        // HTML page is rejected honestly.
        let err = download_file_name("https://x.example/watch", Some("text/html")).unwrap_err();
        assert!(err.to_string().contains("direct media file"), "{err}");
        assert_eq!(sanitize_file_name("../evil:name?.png"), "_evil_name_.png");
    }

    /// Serve one HTTP response from a local socket and download it into
    /// a real vault: the full Add URL path, no external network.
    fn serve_once(content_type: &str, body: &[u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let content_type = content_type.to_string();
        let body = body.to_vec();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    #[test]
    fn download_into_vault_end_to_end_and_dedupe() {
        let dir = std::env::temp_dir().join(format!("hk-url-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let vault = Vault::open(&dir.join("vault")).unwrap();

        let base = serve_once("image/png", b"fake-png-from-url");
        let outcome =
            download_into_vault(&vault, &format!("{base}/from-url.png"), &|_| {}).unwrap();
        assert!(!outcome.duplicate);
        assert_eq!(outcome.wallpaper.original_name, "from-url.png");
        assert_eq!(outcome.wallpaper.kind, MediaKind::Image);

        // Same bytes again -> dedupe by hash, exactly like a local add.
        let base = serve_once("image/png", b"fake-png-from-url");
        let again = download_into_vault(&vault, &format!("{base}/copy.png"), &|_| {}).unwrap();
        assert!(again.duplicate);
        assert_eq!(vault.list_wallpapers().unwrap().len(), 1);

        // An HTML page is refused, not vaulted.
        let base = serve_once("text/html", b"<html>hi</html>");
        let err = download_into_vault(&vault, &format!("{base}/watch"), &|_| {}).unwrap_err();
        assert!(err.to_string().contains("direct media file"), "{err}");
        assert_eq!(vault.list_wallpapers().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
