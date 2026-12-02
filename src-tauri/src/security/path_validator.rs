use anyhow::{anyhow, Result};
use std::path::{Component, Path, PathBuf};

/// Validates a file path is within an allowed root directory.
/// Prevents path traversal attacks.
pub fn validate_path(path: &str, allowed_root: &str) -> Result<PathBuf> {
    let path = Path::new(path);
    let root = Path::new(allowed_root);

    // Canonicalize to resolve any .. components
    let canonical_path = path
        .canonicalize()
        .map_err(|e| anyhow!("Cannot resolve path: {}", e))?;
    let canonical_root = root
        .canonicalize()
        .map_err(|e| anyhow!("Cannot resolve root: {}", e))?;

    if !canonical_path.starts_with(&canonical_root) {
        return Err(anyhow!("Path traversal detected: access denied"));
    }

    Ok(canonical_path)
}

/// Validates a yt-dlp output filename template cannot escape the output directory.
///
/// The template is concatenated after `{output_dir}/` into a single `-o` argument,
/// so shell/flag injection is not possible (no shell, single argv element). The real
/// risk is path traversal: a template like `..\..\Windows\System32\x.%(ext)s` makes
/// yt-dlp resolve the relative components and write outside the validated output dir.
///
/// Allows literal text, `%(field)s` fields, and `/` or `\` subdirectory separators.
/// Rejects `..` components and absolute paths (leading separator or `X:` drive prefix).
pub fn validate_filename_template(template: &str) -> Result<()> {
    if template.trim().is_empty() {
        return Err(anyhow!("Filename template cannot be empty"));
    }

    // Reject absolute paths: leading separator, or Windows drive prefix like `C:`.
    let bytes = template.as_bytes();
    if matches!(bytes.first(), Some(b'/') | Some(b'\\')) {
        return Err(anyhow!("Filename template must be relative"));
    }
    if template.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(anyhow!("Filename template must not contain a drive prefix"));
    }

    // Reject any `..` path component (escapes the output directory).
    for component in template.split(['/', '\\']) {
        if component == ".." {
            return Err(anyhow!("Filename template must not contain '..'"));
        }
    }

    Ok(())
}

/// Validates a download job ID is a valid UUID v4.
/// Prevents injection via job ID.
pub fn validate_job_id(job_id: &str) -> Result<()> {
    if job_id.is_empty() || job_id.len() > 36 {
        return Err(anyhow!("Invalid job ID length"));
    }
    // UUID v4 format: xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx
    if !job_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return Err(anyhow!("Job ID contains invalid characters"));
    }
    Ok(())
}

/// Returns true if a path string contains null bytes or a UNC/network prefix (`\\` or `//`).
/// Checked lexically BEFORE any filesystem call so Windows never initiates outbound SMB lookups.
pub fn has_unsafe_path_prefix(path: &str) -> bool {
    path.contains('\0') || path.starts_with("\\\\") || path.starts_with("//")
}

/// Strips Windows' `\\?\` verbatim prefix from a canonicalized drive path (never `\\?\UNC\`).
pub fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            if !stripped.to_ascii_uppercase().starts_with("UNC\\") {
                return PathBuf::from(stripped);
            }
        }
    }
    path
}

fn canonicalize_local_file(path: &str, label: &str) -> Result<PathBuf> {
    if has_unsafe_path_prefix(path) {
        return Err(anyhow!(
            "Invalid {} path: network or null-byte paths are not allowed",
            label
        ));
    }
    let canonical = Path::new(path)
        .canonicalize()
        .map_err(|e| anyhow!("Cannot resolve {} path: {}", label, e))?;
    if canonical
        .to_string_lossy()
        .to_ascii_uppercase()
        .starts_with(r"\\?\UNC\")
    {
        return Err(anyhow!(
            "Invalid {} path: network UNC paths are not allowed",
            label
        ));
    }
    if !canonical.is_file() {
        return Err(anyhow!("{} path must point to an existing file", label));
    }
    Ok(canonical)
}

/// Validates a user-configured binary override path (`ytdlpPath` or `ffmpegPath`).
/// Empty/whitespace strings return `Ok(None)` (auto-detect).
/// Non-empty paths must resolve to an existing local `.exe` (on Windows) whose filename stem
/// matches `expected_stem` (e.g. `yt-dlp`, `yt-dlp_x86`, `ffmpeg`).
pub fn validate_binary_override(path: &str, expected_stem: &str) -> Result<Option<PathBuf>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let canonical = canonicalize_local_file(trimmed, expected_stem)?;

    let stem = canonical
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .ok_or_else(|| anyhow!("Invalid {} filename", expected_stem))?;

    let expected = expected_stem.to_ascii_lowercase();
    let stem_matches = stem == expected
        || stem.starts_with(&format!("{expected}_"))
        || stem.starts_with(&format!("{expected}-"));
    if !stem_matches {
        return Err(anyhow!(
            "Invalid {} binary name '{}': filename must start with '{}'",
            expected_stem,
            stem,
            expected_stem
        ));
    }

    #[cfg(windows)]
    {
        let ext = canonical
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext != "exe" {
            return Err(anyhow!(
                "{} override on Windows must be an .exe file",
                expected_stem
            ));
        }
    }

    Ok(Some(strip_verbatim_prefix(canonical)))
}

const ALLOWED_COOKIE_BROWSERS: &[&str] = &[
    "none", "chrome", "edge", "firefox", "brave", "opera", "safari",
];

/// Validates `cookieBrowser` against the strict browser allowlist (no profile/keyring specifiers).
pub fn validate_cookie_browser(browser: &str) -> Result<String> {
    let normalized = browser.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Ok("none".to_string());
    }
    if ALLOWED_COOKIE_BROWSERS.contains(&normalized.as_str()) {
        Ok(normalized)
    } else {
        Err(anyhow!("Unsupported cookie browser: '{}'", browser.trim()))
    }
}

/// Validates a `cookies.txt` file path.
/// Empty/whitespace strings return `Ok(None)`.
/// Non-empty paths must be non-UNC existing `.txt` regular files.
pub fn validate_cookie_file(path: &str) -> Result<Option<PathBuf>> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let canonical = canonicalize_local_file(trimmed, "cookie file")?;
    let ext = canonical
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if ext != "txt" {
        return Err(anyhow!("Cookie file must be a .txt file"));
    }

    Ok(Some(strip_verbatim_prefix(canonical)))
}

/// Canonicalizes `path` by resolving its longest existing ancestor and appending any
/// not-yet-created `Normal` tail components. Rejects `..`, UNC prefixes, and non-dir ancestors.
fn canonicalize_with_nonexistent_tail(path: &Path, label: &str) -> Result<PathBuf> {
    let mut tail_parts: Vec<std::ffi::OsString> = Vec::new();
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(anyhow!("{} must not contain '..'", label));
        }
    }

    let mut cur = path;
    while !cur.exists() {
        let name = cur
            .file_name()
            .ok_or_else(|| anyhow!("Invalid {} path", label))?;
        tail_parts.push(name.to_os_string());
        cur = cur
            .parent()
            .ok_or_else(|| anyhow!("{} has no existing ancestor directory", label))?;
    }

    let canonical_ancestor = cur
        .canonicalize()
        .map_err(|e| anyhow!("Cannot resolve {} ancestor: {}", label, e))?;
    if canonical_ancestor
        .to_string_lossy()
        .to_ascii_uppercase()
        .starts_with(r"\\?\UNC\")
    {
        return Err(anyhow!(
            "Invalid {} path: network UNC paths are not allowed",
            label
        ));
    }
    if !canonical_ancestor.is_dir() {
        return Err(anyhow!("{} ancestor is not a directory", label));
    }

    let mut resolved = strip_verbatim_prefix(canonical_ancestor);
    for part in tail_parts.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn is_protected_os_dir(path: &Path) -> bool {
    #[cfg(windows)]
    {
        let norm = path
            .to_string_lossy()
            .to_ascii_lowercase()
            .replace('/', "\\");
        let win_dir = std::env::var("SystemRoot")
            .unwrap_or_else(|_| r"C:\Windows".to_string())
            .to_ascii_lowercase();
        let protected_prefixes = [
            win_dir,
            r"c:\program files".to_string(),
            r"c:\program files (x86)".to_string(),
        ];
        protected_prefixes
            .iter()
            .any(|p| norm == *p || norm.starts_with(&format!("{p}\\")))
    }
    #[cfg(not(windows))]
    {
        let norm = path.to_string_lossy();
        if norm == "/" {
            return true;
        }
        const PROTECTED: &[&str] = &[
            "/bin",
            "/sbin",
            "/usr",
            "/etc",
            "/private/etc",
            "/boot",
            "/dev",
            "/proc",
            "/sys",
            "/System",
            "/Library",
        ];
        PROTECTED
            .iter()
            .any(|p| norm == *p || norm.starts_with(&format!("{p}/")))
    }
}

/// Validates a user-configured `downloadDir` setting BEFORE writing to SQLite or creating directories.
/// Empty strings return `Ok(None)` (use OS default Downloads folder).
pub fn validate_download_dir(dir: &str) -> Result<Option<PathBuf>> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if has_unsafe_path_prefix(trimmed) {
        return Err(anyhow!(
            "Invalid download directory: network or null-byte paths are not allowed"
        ));
    }

    let raw = Path::new(trimmed);
    if !raw.is_absolute() {
        return Err(anyhow!("Download directory must be an absolute path"));
    }

    let normalized = canonicalize_with_nonexistent_tail(raw, "download directory")?;
    if is_protected_os_dir(&normalized) {
        return Err(anyhow!(
            "Download directory cannot point to a protected system folder"
        ));
    }

    Ok(Some(normalized))
}

/// Validates `output_dir` is lexically and canonically confined inside `base_dir`
/// BEFORE `std::fs::create_dir_all` runs, preventing arbitrary directory creation.
pub fn validate_path_before_create(output_dir: &str, base_dir: &Path) -> Result<PathBuf> {
    let trimmed = output_dir.trim();
    if trimmed.is_empty() {
        return Ok(base_dir.to_path_buf());
    }
    if has_unsafe_path_prefix(trimmed) {
        return Err(anyhow!(
            "Invalid output directory: network or null-byte paths are not allowed"
        ));
    }

    let raw = Path::new(trimmed);
    for component in raw.components() {
        if matches!(component, Component::ParentDir) {
            return Err(anyhow!("Output directory must not contain '..'"));
        }
    }

    let normalized_base = canonicalize_with_nonexistent_tail(base_dir, "base directory")?;
    let candidate = if raw.is_relative() {
        let mut combined = normalized_base.clone();
        for component in raw.components() {
            match component {
                Component::Normal(seg) => combined.push(seg),
                Component::CurDir => {}
                _ => {
                    return Err(anyhow!("Invalid relative output directory"));
                }
            }
        }
        combined
    } else {
        canonicalize_with_nonexistent_tail(raw, "output directory")?
    };

    if !candidate.starts_with(&normalized_base) {
        return Err(anyhow!("Path traversal detected: access denied"));
    }

    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("ytdl_test_{}_{}", name, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn binary_override_allows_empty() {
        assert_eq!(validate_binary_override("", "yt-dlp").unwrap(), None);
        assert_eq!(validate_binary_override("   ", "ffmpeg").unwrap(), None);
    }

    #[test]
    fn binary_override_rejects_unc_and_null_bytes() {
        assert!(validate_binary_override(r"\\attacker\share\yt-dlp.exe", "yt-dlp").is_err());
        assert!(validate_binary_override("//attacker/share/yt-dlp.exe", "yt-dlp").is_err());
        assert!(validate_binary_override("yt-dlp.exe\0evil", "yt-dlp").is_err());
    }

    #[test]
    fn binary_override_rejects_arbitrary_executables_and_dirs() {
        let dir = make_temp_dir("bin_reject");
        let calc = dir.join("calc.exe");
        fs::write(&calc, b"stub").unwrap();
        let script = dir.join("yt-dlp.bat");
        fs::write(&script, b"@echo off").unwrap();

        assert!(validate_binary_override(calc.to_str().unwrap(), "yt-dlp").is_err());
        assert!(validate_binary_override(dir.to_str().unwrap(), "yt-dlp").is_err());
        if cfg!(windows) {
            assert!(validate_binary_override(script.to_str().unwrap(), "yt-dlp").is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_override_accepts_matching_binary() {
        let dir = make_temp_dir("bin_ok");
        let bin_name = if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        let variant_name = if cfg!(windows) {
            "yt-dlp_x86.exe"
        } else {
            "yt-dlp_linux"
        };
        let bin = dir.join(bin_name);
        let variant = dir.join(variant_name);
        fs::write(&bin, b"stub").unwrap();
        fs::write(&variant, b"stub").unwrap();

        assert!(validate_binary_override(bin.to_str().unwrap(), "yt-dlp")
            .unwrap()
            .is_some());
        assert!(
            validate_binary_override(variant.to_str().unwrap(), "yt-dlp")
                .unwrap()
                .is_some()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cookie_browser_enforces_allowlist() {
        assert_eq!(validate_cookie_browser("").unwrap(), "none");
        assert_eq!(validate_cookie_browser(" Chrome ").unwrap(), "chrome");
        assert_eq!(validate_cookie_browser("firefox").unwrap(), "firefox");
        assert!(validate_cookie_browser("chrome:C:\\evil\\profile").is_err());
        assert!(validate_cookie_browser("firefox+gnomekeyring").is_err());
        assert!(validate_cookie_browser("unknown").is_err());
    }

    #[test]
    fn cookie_file_validates_txt_and_blocks_unc() {
        assert_eq!(validate_cookie_file("").unwrap(), None);
        assert!(validate_cookie_file(r"\\attacker\share\cookies.txt").is_err());

        let dir = make_temp_dir("cookies");
        let txt = dir.join("cookies.txt");
        let exe = dir.join("cookies.exe");
        fs::write(&txt, b"# Netscape HTTP Cookie File\n").unwrap();
        fs::write(&exe, b"stub").unwrap();

        assert!(validate_cookie_file(txt.to_str().unwrap())
            .unwrap()
            .is_some());
        assert!(validate_cookie_file(exe.to_str().unwrap()).is_err());
        assert!(validate_cookie_file(dir.to_str().unwrap()).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_dir_rejects_relative_unc_traversal_and_system_dirs() {
        assert_eq!(validate_download_dir("").unwrap(), None);
        assert!(validate_download_dir("Default: ~/Downloads").is_err());
        assert!(validate_download_dir("relative/folder").is_err());
        assert!(validate_download_dir(r"\\attacker\share\dl").is_err());

        let dir = make_temp_dir("dl_dir");
        let traversal = format!("{}/../escape", dir.display());
        assert!(validate_download_dir(&traversal).is_err());
        #[cfg(windows)]
        {
            let win_traversal = format!("{}\\..\\escape", dir.display());
            assert!(validate_download_dir(&win_traversal).is_err());
        }

        let valid_new = dir.join("nested").join("videos");
        assert!(validate_download_dir(valid_new.to_str().unwrap())
            .unwrap()
            .is_some());
        // Pre-validation must not have created the non-existent nested folders.
        assert!(!valid_new.exists());

        if cfg!(windows) {
            assert!(validate_download_dir(r"C:\Windows\System32").is_err());
        } else {
            assert!(validate_download_dir("/etc").is_err());
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn path_before_create_blocks_escape_without_creating_dirs() {
        let base = make_temp_dir("base_dl");
        let outside = make_temp_dir("outside_dl");
        let escaped_nonexistent = outside.join("should_not_exist");

        assert!(validate_path_before_create("../../evil", &base).is_err());
        assert!(validate_path_before_create(escaped_nonexistent.to_str().unwrap(), &base).is_err());
        assert!(!escaped_nonexistent.exists());

        let inside = base.join("Creator");
        assert!(validate_path_before_create(inside.to_str().unwrap(), &base).is_ok());
        assert!(validate_path_before_create("Creator/Season1", &base).is_ok());
        assert!(!inside.exists());

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn job_id_and_filename_template_validation() {
        assert!(validate_job_id("550e8400-e29b-41d4-a716-446655440000").is_ok());
        assert!(validate_job_id("").is_err());
        assert!(validate_job_id(&"a".repeat(37)).is_err());
        assert!(validate_job_id("../job-1").is_err());
        assert!(validate_job_id("job;rm").is_err());

        assert!(validate_filename_template("%(title)s.%(ext)s").is_ok());
        assert!(validate_filename_template("%(uploader)s/%(title)s.%(ext)s").is_ok());
        assert!(validate_filename_template("").is_err());
        assert!(validate_filename_template("   ").is_err());
        assert!(validate_filename_template("/etc/passwd").is_err());
        assert!(validate_filename_template(r"\Windows\evil").is_err());
        assert!(validate_filename_template(r"C:\Temp\evil.%(ext)s").is_err());
        assert!(validate_filename_template("../../evil.%(ext)s").is_err());
        assert!(validate_filename_template(r"sub\..\evil.%(ext)s").is_err());
    }
}
