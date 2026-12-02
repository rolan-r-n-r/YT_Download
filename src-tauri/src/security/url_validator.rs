use anyhow::{anyhow, Result};
use url::Url;

/// Allowed hostnames that yt-dlp supports and we expose through the app.
///
/// NOTE: Keep this list in sync with SUPPORTED_DOMAINS in
/// src/utils/validators.ts — this backend list is the authority; the
/// frontend copy only provides fast client-side UX feedback.
const ALLOWED_DOMAINS: &[&str] = &[
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
    "vimeo.com",
    "www.vimeo.com",
    "soundcloud.com",
    "www.soundcloud.com",
    "twitter.com",
    "x.com",
    "www.twitter.com",
    "instagram.com",
    "www.instagram.com",
    "dailymotion.com",
    "www.dailymotion.com",
    "twitch.tv",
    "www.twitch.tv",
    "tiktok.com",
    "www.tiktok.com",
    "reddit.com",
    "www.reddit.com",
    "v.redd.it",
    "bilibili.com",
    "www.bilibili.com",
    "nicovideo.jp",
    "www.nicovideo.jp",
    "odysee.com",
    "rumble.com",
];

/// Validates a URL and returns the canonical string form.
/// Rejects non-HTTPS, non-allowed domains, and shell-injection characters.
pub fn validate_url(url: &str) -> Result<String> {
    let trimmed = url.trim();

    // Prevent shell injection characters.
    // NOTE: '&' is intentionally NOT blocked — it is a standard URL query parameter separator
    // (e.g. ?list=PL...&si=...) and is safe because we use Command::new() with explicit arg
    // lists, not shell interpolation.
    if trimmed.contains(';')
        || trimmed.contains('|')
        || trimmed.contains('`')
        || trimmed.contains('$')
        || trimmed.contains('(')
        || trimmed.contains(')')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
        return Err(anyhow!("URL contains invalid characters"));
    }

    // Require https scheme
    if !trimmed.starts_with("https://") {
        return Err(anyhow!("URL must start with https://"));
    }

    // Parse and validate
    let parsed = Url::parse(trimmed).map_err(|_| anyhow!("Invalid URL format"))?;

    // Require https in production
    if parsed.scheme() != "https" {
        return Err(anyhow!("Only HTTPS URLs are supported"));
    }

    // Validate hostname
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("URL has no hostname"))?;

    let is_allowed = ALLOWED_DOMAINS
        .iter()
        .any(|&domain| host == domain || host.ends_with(&format!(".{}", domain)));

    if !is_allowed {
        return Err(anyhow!(
            "Unsupported URL. Supported platforms: YouTube, Vimeo, SoundCloud, and others."
        ));
    }

    Ok(parsed.to_string())
}

/// Sanitizes a URL string for safe logging (truncates, removes credentials).
pub fn sanitize_for_logging(url: &str) -> String {
    if let Ok(mut parsed) = url::Url::parse(url) {
        let _ = parsed.set_password(None);
        let _ = parsed.set_username("");
        let s = parsed.to_string();
        if s.len() > 80 {
            format!("{}…", &s[..77])
        } else {
            s
        }
    } else {
        "[invalid url]".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_supported_urls_and_preserves_ampersand() {
        let u = validate_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123").unwrap();
        assert_eq!(u, "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123");
        assert!(validate_url("https://youtu.be/dQw4w9WgXcQ").is_ok());
        assert!(validate_url("https://x.com/user/status/123").is_ok());
    }

    #[test]
    fn rejects_http_and_non_https_schemes() {
        assert!(validate_url("http://www.youtube.com/watch?v=dQw4w9WgXcQ").is_err());
        assert!(validate_url("ftp://youtube.com/video").is_err());
        assert!(validate_url("file:///C:/video.mp4").is_err());
    }

    #[test]
    fn rejects_disallowed_domains_and_shell_metachars() {
        assert!(validate_url("https://evil.example.com/watch?v=1").is_err());
        assert!(validate_url("https://youtube.com.evil.com/watch?v=1").is_err());
        assert!(validate_url("https://youtube.com/watch?v=1;rm -rf").is_err());
        assert!(validate_url("https://youtube.com/watch?v=1|cat").is_err());
    }

    #[test]
    fn sanitize_for_logging_strips_credentials() {
        let s = sanitize_for_logging("https://user:secret@youtube.com/watch?v=1");
        assert!(!s.contains("secret"));
        assert!(!s.contains("user"));
    }

    #[test]
    fn subdomain_and_logging_edge_cases() {
        // Subdomains of allowed hosts are accepted
        assert!(validate_url("https://clips.twitch.tv/FunClip").is_ok());
        // Lookalike domains must be rejected
        assert!(validate_url("https://notyoutube.com/watch?v=123").is_err());
        assert!(validate_url("https://youtube.com.evil.example/watch?v=123").is_err());
        assert!(validate_url("https://").is_err());

        // Very long URLs are truncated safely for logging
        let long_url = format!("https://www.youtube.com/watch?v={}", "a".repeat(120));
        let truncated = sanitize_for_logging(&long_url);
        assert!(truncated.ends_with('…'));
        assert!(truncated.chars().count() <= 80);
    }
}
