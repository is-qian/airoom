use crate::error::{AiRoomError, Result};
use crate::models::{AppUpdateInfo, ApplyUpdateResult, UpdateCheckResult, UpdateConfig};
use flate2::read::GzDecoder;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use tar::Archive;

const GITHUB_API_BASE: &str = "https://api.github.com";

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    published_at: Option<String>,
    body: Option<String>,
    draft: bool,
    assets: Vec<GithubAsset>,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn target_platform_triple() -> String {
    let os = match std::env::consts::OS {
        "macos" => "macos",
        "windows" => "windows",
        other => other,
    };
    let arch = std::env::consts::ARCH;
    format!("{os}-{arch}")
}

pub fn detect_binary_kind(exe: Option<&Path>) -> &'static str {
    let Some(path) = exe else {
        return "airoom";
    };
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("airoom")
        .to_ascii_lowercase();
    if stem.starts_with("airoom-server") {
        "airoom-server"
    } else {
        "airoom"
    }
}

pub fn normalize_github_repo(raw: &str) -> Result<String> {
    let mut trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("is-qian/airoom".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("git@github.com:") {
        trimmed = rest;
    } else {
        for prefix in ["https://github.com/", "http://github.com/"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                trimmed = rest;
                break;
            }
        }
    }
    let cleaned = trimmed
        .trim_matches('/')
        .trim_end_matches(".git")
        .trim_matches('/');
    let parts: Vec<&str> = cleaned.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() != 2
        || parts[0].contains(char::is_whitespace)
        || parts[1].contains(char::is_whitespace)
        || parts[0].contains("://")
    {
        return Err(AiRoomError::Other(format!(
            "Invalid GitHub repository '{raw}'. Expected 'owner/repo' or 'https://github.com/owner/repo'."
        )));
    }
    Ok(format!("{}/{}", parts[0], parts[1]))
}

pub fn apply_mirror_prefix(mirror_prefix: &str, url: &str) -> String {
    let prefix = mirror_prefix.trim();
    if prefix.is_empty() {
        return url.to_string();
    }
    if prefix.ends_with('/') || prefix.ends_with('=') {
        format!("{prefix}{url}")
    } else {
        format!("{prefix}/{url}")
    }
}

pub fn parse_semver(raw: &str) -> Option<Version> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    Version::parse(cleaned).ok()
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => {
            let c1 = current.trim().trim_start_matches(['v', 'V']);
            let c2 = candidate.trim().trim_start_matches(['v', 'V']);
            !c2.is_empty() && c2 != c1
        }
    }
}

pub fn parse_sha256_sums(raw: &str, asset_name: &str) -> Option<String> {
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file_col) = parts.next() else {
            continue;
        };
        let normalized_name = file_col.trim_start_matches('*').trim_start_matches("./");
        if normalized_name == asset_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn detect_macos_app_bundle(exe_path: &Path) -> Option<PathBuf> {
    let macos_dir = exe_path.parent()?;
    if macos_dir.file_name().and_then(|s| s.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|s| s.to_str()) != Some("Contents") {
        return None;
    }
    let bundle_dir = contents_dir.parent()?;
    let ext = bundle_dir.extension().and_then(|s| s.to_str())?;
    if ext.eq_ignore_ascii_case("app") {
        Some(bundle_dir.to_path_buf())
    } else {
        None
    }
}

fn check_unix_dir_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let Ok(c_dir) = CString::new(dir.to_string_lossy().as_bytes()) else {
            return false;
        };
        unsafe { libc::access(c_dir.as_ptr(), libc::W_OK | libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn is_path_self_replaceable(exe_path: &Path) -> bool {
    if let Some(bundle_dir) = detect_macos_app_bundle(exe_path) {
        if let Some(bundle_parent) = bundle_dir.parent() {
            return check_unix_dir_writable(bundle_parent);
        }
        return false;
    }
    let Some(parent) = exe_path.parent() else {
        return false;
    };
    check_unix_dir_writable(parent)
}

pub fn build_app_update_info(binary_kind: &str, cfg: &UpdateConfig) -> AppUpdateInfo {
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(binary_kind));
    let can_replace = is_path_self_replaceable(&exe_path);
    let repo = normalize_github_repo(&cfg.repository).unwrap_or_else(|_| "is-qian/airoom".to_string());
    AppUpdateInfo {
        current_version: current_version().to_string(),
        binary_kind: binary_kind.to_string(),
        target_platform: target_platform_triple(),
        repository: repo,
        mirror_prefix: cfg.mirror_prefix.trim().to_string(),
        include_prereleases: cfg.include_prereleases,
        executable_path: exe_path.to_string_lossy().to_string(),
        can_self_replace: can_replace,
    }
}

fn select_matching_asset<'a>(
    assets: &'a [GithubAsset],
    binary_kind: &str,
    platform: &str,
) -> Option<&'a GithubAsset> {
    let prefix = format!("{binary_kind}-");
    let tar_suffix = format!("-{platform}.tar.gz");
    let app_tar_suffix = format!("-{platform}.app.tar.gz");
    assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        if binary_kind == "airoom" && lower.starts_with("airoom-server-") {
            return false;
        }
        lower.starts_with(&prefix)
            && (lower.ends_with(&tar_suffix) || lower.ends_with(&app_tar_suffix))
    })
}

fn build_http_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(format!("airoom/{}", current_version()))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| AiRoomError::Other(format!("Failed to initialize HTTP client: {e}")))
}

async fn fetch_target_release(
    client: &reqwest::Client,
    repo: &str,
    include_prereleases: bool,
) -> Result<Option<GithubRelease>> {
    if include_prereleases {
        let url = format!("{GITHUB_API_BASE}/repos/{repo}/releases?per_page=10");
        let resp = client.get(&url).send().await.map_err(|e| {
            AiRoomError::Other(format!("Failed to contact GitHub releases API: {e}"))
        })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AiRoomError::Other(format!(
                "GitHub releases API returned {status}: {text}"
            )));
        }
        let releases: Vec<GithubRelease> = resp.json().await.map_err(|e| {
            AiRoomError::Other(format!("Failed to parse GitHub releases response: {e}"))
        })?;
        Ok(releases.into_iter().find(|r| !r.draft))
    } else {
        let url = format!("{GITHUB_API_BASE}/repos/{repo}/releases/latest");
        let resp = client.get(&url).send().await.map_err(|e| {
            AiRoomError::Other(format!("Failed to contact GitHub releases API: {e}"))
        })?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AiRoomError::Other(format!(
                "GitHub releases API returned {status}: {text}"
            )));
        }
        let release: GithubRelease = resp.json().await.map_err(|e| {
            AiRoomError::Other(format!("Failed to parse GitHub release response: {e}"))
        })?;
        Ok(if release.draft { None } else { Some(release) })
    }
}

pub async fn check_for_updates(
    binary_kind: &str,
    cfg: &UpdateConfig,
) -> Result<UpdateCheckResult> {
    let repo = normalize_github_repo(&cfg.repository)?;
    let platform = target_platform_triple();
    let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(binary_kind));
    let can_replace = is_path_self_replaceable(&exe_path);
    let client = build_http_client()?;

    let Some(release) = fetch_target_release(&client, &repo, cfg.include_prereleases).await? else {
        return Ok(UpdateCheckResult {
            current_version: current_version().to_string(),
            binary_kind: binary_kind.to_string(),
            target_platform: platform,
            repository: repo,
            latest_version: None,
            latest_tag: None,
            has_update: false,
            release_url: None,
            published_at: None,
            release_notes: None,
            asset_name: None,
            download_url: None,
            asset_size: None,
            sha256: None,
            executable_path: exe_path.to_string_lossy().to_string(),
            can_self_replace: can_replace,
        });
    };

    let normalized_latest = release.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(current_version(), &release.tag_name);
    let matched_asset = select_matching_asset(&release.assets, binary_kind, &platform);

    let sha256 = if let (Some(asset), Some(sums_asset)) = (
        matched_asset,
        release
            .assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("SHA256SUMS.txt")),
    ) {
        let sums_url = apply_mirror_prefix(&cfg.mirror_prefix, &sums_asset.browser_download_url);
        if let Ok(resp) = client.get(&sums_url).send().await {
            if resp.status().is_success() {
                let text = resp.text().await.unwrap_or_default();
                parse_sha256_sums(&text, &asset.name)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    Ok(UpdateCheckResult {
        current_version: current_version().to_string(),
        binary_kind: binary_kind.to_string(),
        target_platform: platform,
        repository: repo,
        latest_version: Some(normalized_latest),
        latest_tag: Some(release.tag_name),
        has_update,
        release_url: Some(release.html_url),
        published_at: release.published_at,
        release_notes: release.body,
        asset_name: matched_asset.map(|a| a.name.clone()),
        download_url: matched_asset
            .map(|a| apply_mirror_prefix(&cfg.mirror_prefix, &a.browser_download_url)),
        asset_size: matched_asset.map(|a| a.size),
        sha256,
        executable_path: exe_path.to_string_lossy().to_string(),
        can_self_replace: can_replace,
    })
}

pub fn extract_binary_from_tar_gz(tar_gz_bytes: &[u8], binary_kind: &str) -> Result<Vec<u8>> {
    let gz = GzDecoder::new(Cursor::new(tar_gz_bytes));
    let mut archive = Archive::new(gz);
    let expected_name = if cfg!(windows) {
        format!("{binary_kind}.exe")
    } else {
        binary_kind.to_string()
    };

    let entries = archive
        .entries()
        .map_err(|e| AiRoomError::Other(format!("Failed to read update archive: {e}")))?;

    for entry in entries {
        let mut entry =
            entry.map_err(|e| AiRoomError::Other(format!("Corrupted update archive entry: {e}")))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry
            .path()
            .map_err(|e| AiRoomError::Other(format!("Invalid archive entry path: {e}")))?;
        let fname = path.file_name().and_then(|s| s.to_str());
        if fname == Some(expected_name.as_str()) {
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| AiRoomError::Other(format!("Failed to extract binary: {e}")))?;
            if buf.is_empty() {
                return Err(AiRoomError::Other("Extracted binary is empty".to_string()));
            }
            return Ok(buf);
        }
    }

    Err(AiRoomError::Other(format!(
        "Executable '{expected_name}' was not found inside downloaded archive"
    )))
}

pub fn replace_executable_safely(
    target_exe: &Path,
    new_binary_bytes: &[u8],
) -> Result<Option<PathBuf>> {
    let parent = target_exe.parent().ok_or_else(|| {
        AiRoomError::Other("Cannot determine parent directory of current executable".to_string())
    })?;
    let file_name = target_exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("airoom");

    let staging_path = parent.join(format!(".{file_name}.new.{}", std::process::id()));
    let backup_path = parent.join(format!("{file_name}.old"));

    fs::write(&staging_path, new_binary_bytes).map_err(|e| {
        AiRoomError::Other(format!(
            "Failed to write update file '{}': {e}",
            staging_path.display()
        ))
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        fs::set_permissions(&staging_path, perms).map_err(|e| {
            let _ = fs::remove_file(&staging_path);
            AiRoomError::Other(format!("Failed to mark downloaded binary executable: {e}"))
        })?;
    }

    if backup_path.exists() {
        let _ = fs::remove_file(&backup_path);
    }

    let moved_old = if target_exe.exists() {
        fs::rename(target_exe, &backup_path).map_err(|e| {
            let _ = fs::remove_file(&staging_path);
            AiRoomError::Other(format!(
                "Failed to move existing executable aside ('{}'): {e}",
                target_exe.display()
            ))
        })?;
        true
    } else {
        false
    };

    if let Err(err) = fs::rename(&staging_path, target_exe) {
        if moved_old {
            let _ = fs::rename(&backup_path, target_exe);
        }
        let _ = fs::remove_file(&staging_path);
        return Err(AiRoomError::Other(format!(
            "Failed to install new executable '{}': {err}",
            target_exe.display()
        )));
    }

    Ok(if moved_old { Some(backup_path) } else { None })
}

pub fn tar_has_app_bundle(tar_gz_bytes: &[u8]) -> bool {
    let gz = GzDecoder::new(Cursor::new(tar_gz_bytes));
    let mut archive = Archive::new(gz);
    let Ok(entries) = archive.entries() else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(path) = entry.path() else {
            continue;
        };
        let normalized = path.to_string_lossy().replace('\\', "/");
        if normalized.contains(".app/Contents/") || normalized.ends_with(".app") {
            return true;
        }
    }
    false
}

pub fn replace_macos_app_bundle_safely(
    app_bundle: &Path,
    tar_gz_bytes: &[u8],
) -> Result<Option<PathBuf>> {
    use std::path::Component;

    let parent = app_bundle.parent().ok_or_else(|| {
        AiRoomError::Other("Cannot determine parent directory of .app bundle".to_string())
    })?;
    let bundle_name = app_bundle
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("airoom.app");

    let staging_dir = parent.join(format!(".{bundle_name}.new.{}", std::process::id()));
    let backup_dir = parent.join(format!("{bundle_name}.old"));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir)?;

    let gz = GzDecoder::new(Cursor::new(tar_gz_bytes));
    let mut archive = Archive::new(gz);
    let entries = archive
        .entries()
        .map_err(|e| AiRoomError::Other(format!("Failed to read .app archive: {e}")))?;

    let mut extracted_files = 0usize;
    for entry in entries {
        let mut entry =
            entry.map_err(|e| AiRoomError::Other(format!("Corrupted .app archive entry: {e}")))?;
        let raw_path = entry
            .path()
            .map_err(|e| AiRoomError::Other(format!("Invalid archive entry path: {e}")))?
            .to_path_buf();

        let comps: Vec<String> = raw_path
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        let Some(app_idx) = comps.iter().position(|c| c.to_ascii_lowercase().ends_with(".app")) else {
            continue;
        };
        let rel_parts = &comps[app_idx + 1..];
        if rel_parts.is_empty() {
            continue;
        }
        let mut dest_path = staging_dir.clone();
        for seg in rel_parts {
            dest_path.push(seg);
        }

        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() {
            fs::create_dir_all(&dest_path)?;
            continue;
        }
        if entry_type.is_symlink() {
            #[cfg(unix)]
            if let Ok(Some(target)) = entry.link_name() {
                if let Some(p) = dest_path.parent() {
                    fs::create_dir_all(p)?;
                }
                let _ = std::os::unix::fs::symlink(target, &dest_path);
            }
            continue;
        }
        if !entry_type.is_file() {
            continue;
        }

        if let Some(p) = dest_path.parent() {
            fs::create_dir_all(p)?;
        }
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf)?;
        fs::write(&dest_path, &buf)?;
        extracted_files += 1;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut mode = entry.header().mode().unwrap_or(0o644);
            if rel_parts.len() >= 2 && rel_parts[0] == "Contents" && rel_parts[1] == "MacOS" {
                mode |= 0o755;
            }
            let _ = fs::set_permissions(&dest_path, fs::Permissions::from_mode(mode));
        }
    }

    if extracted_files == 0 || !staging_dir.join("Contents/MacOS").is_dir() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(AiRoomError::Other(
            "Valid .app bundle contents were not found in downloaded archive".to_string(),
        ));
    }

    if backup_dir.exists() {
        let _ = fs::remove_dir_all(&backup_dir);
    }

    let moved_old = if app_bundle.exists() {
        fs::rename(app_bundle, &backup_dir).map_err(|e| {
            let _ = fs::remove_dir_all(&staging_dir);
            AiRoomError::Other(format!(
                "Failed to move existing .app bundle aside ('{}'): {e}",
                app_bundle.display()
            ))
        })?;
        true
    } else {
        false
    };

    if let Err(err) = fs::rename(&staging_dir, app_bundle) {
        if moved_old {
            let _ = fs::rename(&backup_dir, app_bundle);
        }
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(AiRoomError::Other(format!(
            "Failed to install updated .app bundle '{}': {err}",
            app_bundle.display()
        )));
    }

    Ok(if moved_old { Some(backup_dir) } else { None })
}

pub async fn download_and_apply_update(
    binary_kind: &str,
    cfg: &UpdateConfig,
) -> Result<ApplyUpdateResult> {
    let check = check_for_updates(binary_kind, cfg).await?;
    let Some(latest_ver) = check.latest_version.clone() else {
        return Err(AiRoomError::Other(
            "No published GitHub release found for this repository".to_string(),
        ));
    };
    if !check.has_update {
        return Ok(ApplyUpdateResult {
            updated: false,
            installed_version: check.current_version,
            executable_path: check.executable_path,
            backup_path: None,
            needs_restart: false,
            sha256_verified: false,
        });
    }
    let Some(download_url) = check.download_url.clone() else {
        return Err(AiRoomError::Other(format!(
            "Release {} has no prebuilt archive for {} ({})",
            check.latest_tag.as_deref().unwrap_or(&latest_ver),
            check.binary_kind,
            check.target_platform
        )));
    };
    let current_exe = std::env::current_exe().map_err(|e| {
        AiRoomError::Other(format!("Cannot resolve current executable path: {e}"))
    })?;
    if !is_path_self_replaceable(&current_exe) {
        return Err(AiRoomError::Other(format!(
            "Current executable directory '{}' is not writable; download manually from {}",
            current_exe.display(),
            download_url
        )));
    }

    let client = reqwest::Client::builder()
        .user_agent(format!("airoom/{}", current_version()))
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| AiRoomError::Other(format!("Failed to initialize download client: {e}")))?;

    let resp = client.get(&download_url).send().await.map_err(|e| {
        AiRoomError::Other(format!("Failed to download update archive: {e}"))
    })?;
    if !resp.status().is_success() {
        return Err(AiRoomError::Other(format!(
            "Download failed with HTTP {} from {}",
            resp.status(),
            download_url
        )));
    }
    let bytes = resp.bytes().await.map_err(|e| {
        AiRoomError::Other(format!("Failed reading update download stream: {e}"))
    })?;

    let sha256_verified = if let Some(expected_hash) = check.sha256.as_deref() {
        let actual_hash = sha256_hex(&bytes);
        if actual_hash != expected_hash {
            return Err(AiRoomError::Other(format!(
                "SHA256 verification failed (expected {expected_hash}, got {actual_hash})"
            )));
        }
        true
    } else {
        false
    };

    let backup = if let Some(app_bundle) = detect_macos_app_bundle(&current_exe) {
        if tar_has_app_bundle(&bytes) {
            replace_macos_app_bundle_safely(&app_bundle, &bytes)?
        } else {
            let new_bin = extract_binary_from_tar_gz(&bytes, binary_kind)?;
            replace_executable_safely(&current_exe, &new_bin)?
        }
    } else {
        let new_bin = extract_binary_from_tar_gz(&bytes, binary_kind)?;
        replace_executable_safely(&current_exe, &new_bin)?
    };

    Ok(ApplyUpdateResult {
        updated: true,
        installed_version: latest_ver,
        executable_path: current_exe.to_string_lossy().to_string(),
        backup_path: backup.map(|p| p.to_string_lossy().to_string()),
        needs_restart: true,
        sha256_verified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use tar::{Builder, Header};
    use tempfile::TempDir;

    #[test]
    fn normalize_repo_accepts_owner_repo_and_urls() {
        assert_eq!(normalize_github_repo("").unwrap(), "is-qian/airoom");
        assert_eq!(
            normalize_github_repo("is-qian/airoom").unwrap(),
            "is-qian/airoom"
        );
        assert_eq!(
            normalize_github_repo("https://github.com/is-qian/airoom/").unwrap(),
            "is-qian/airoom"
        );
        assert_eq!(
            normalize_github_repo("https://github.com/acme/fork.git").unwrap(),
            "acme/fork"
        );
        assert!(normalize_github_repo("invalid-repo-name").is_err());
    }

    #[test]
    fn sha256_sums_and_mirror_prefix_work() {
        let content = b"hello airoom v1.0.0";
        let digest = sha256_hex(content);
        let sums = format!("{digest}  airoom-v1.0.0-linux-x86_64.tar.gz\n");
        assert_eq!(
            parse_sha256_sums(&sums, "airoom-v1.0.0-linux-x86_64.tar.gz").as_deref(),
            Some(digest.as_str())
        );
        assert_eq!(
            parse_sha256_sums(&sums, "other.tar.gz"),
            None
        );
        assert_eq!(
            apply_mirror_prefix("https://ghfast.top/", "https://github.com/a/b"),
            "https://ghfast.top/https://github.com/a/b"
        );
        assert_eq!(
            apply_mirror_prefix("https://ghfast.top", "https://github.com/a/b"),
            "https://ghfast.top/https://github.com/a/b"
        );
    }

    #[test]
    fn tar_extract_and_atomic_replace_roundtrip() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("airoom-server");
        fs::write(&target, b"old-binary-v1.0.0").unwrap();

        let new_payload = b"#!/bin/sh\necho new-v1.1.0\n";
        let mut tar_gz = Vec::new();
        {
            let encoder = GzEncoder::new(&mut tar_gz, Compression::default());
            let mut builder = Builder::new(encoder);
            let mut header = Header::new_gnu();
            header.set_size(new_payload.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "airoom-server", &new_payload[..])
                .unwrap();
            builder.finish().unwrap();
        }

        let extracted = extract_binary_from_tar_gz(&tar_gz, "airoom-server").unwrap();
        assert_eq!(extracted, new_payload);

        let backup = replace_executable_safely(&target, &extracted).unwrap();
        assert!(backup.is_some());
        assert_eq!(fs::read(&target).unwrap(), new_payload);
        assert_eq!(fs::read(backup.unwrap()).unwrap(), b"old-binary-v1.0.0");
    }

    #[test]
    fn select_asset_distinguishes_desktop_and_server() {
        let assets = vec![
            GithubAsset {
                name: "airoom-server-v1.0.0-linux-x86_64.tar.gz".to_string(),
                browser_download_url: "https://example.com/server".to_string(),
                size: 100,
            },
            GithubAsset {
                name: "airoom-v1.0.0-linux-x86_64.tar.gz".to_string(),
                browser_download_url: "https://example.com/desktop".to_string(),
                size: 200,
            },
        ];
        assert_eq!(
            select_matching_asset(&assets, "airoom", "linux-x86_64")
                .map(|a| a.name.as_str()),
            Some("airoom-v1.0.0-linux-x86_64.tar.gz")
        );
        assert_eq!(
            select_matching_asset(&assets, "airoom-server", "linux-x86_64")
                .map(|a| a.name.as_str()),
            Some("airoom-server-v1.0.0-linux-x86_64.tar.gz")
        );
    }

    #[test]
    fn apple_silicon_updates_use_matching_archives() {
        let assets = [
            "airoom-v1.0.0-linux-x86_64.tar.gz",
            "airoom-v1.0.0-macos-aarch64.dmg",
            "airoom-server-v1.0.0-macos-aarch64.tar.gz",
            "airoom-v1.0.0-macos-aarch64.tar.gz",
        ]
        .map(|name| GithubAsset {
            name: name.to_owned(),
            browser_download_url: String::new(),
            size: 100,
        });
        for (kind, index) in [("airoom", 3), ("airoom-server", 2)] {
            assert!(select_matching_asset(&assets[..2], kind, "macos-aarch64").is_none());
            let selected = select_matching_asset(&assets, kind, "macos-aarch64").unwrap();
            assert_eq!(selected.name, assets[index].name);
        }
    }

    #[test]
    fn macos_app_bundle_detection_and_atomic_swap_work() {
        let dir = TempDir::new().unwrap();
        let app_dir = dir.path().join("airoom.app");
        let exe_path = app_dir.join("Contents/MacOS/airoom");
        fs::create_dir_all(exe_path.parent().unwrap()).unwrap();
        fs::write(&exe_path, b"old-mac-exe").unwrap();

        assert_eq!(detect_macos_app_bundle(&exe_path).as_deref(), Some(app_dir.as_path()));
        assert_eq!(detect_macos_app_bundle(Path::new("/usr/local/bin/airoom-server")), None);

        let mut tar_gz = Vec::new();
        {
            let encoder = GzEncoder::new(&mut tar_gz, Compression::default());
            let mut builder = Builder::new(encoder);
            for (rel, content) in [
                ("airoom.app/Contents/Info.plist", b"<plist>v1.0.2</plist>".as_slice()),
                ("airoom.app/Contents/MacOS/airoom", b"new-mac-exe-v1.0.2".as_slice()),
            ] {
                let mut header = Header::new_gnu();
                header.set_size(content.len() as u64);
                header.set_mode(0o755);
                header.set_cksum();
                builder.append_data(&mut header, rel, content).unwrap();
            }
            builder.finish().unwrap();
        }

        assert!(tar_has_app_bundle(&tar_gz));
        let backup = replace_macos_app_bundle_safely(&app_dir, &tar_gz).unwrap();
        assert!(backup.is_some());
        assert_eq!(fs::read(&exe_path).unwrap(), b"new-mac-exe-v1.0.2");
        assert_eq!(
            fs::read(app_dir.join("Contents/Info.plist")).unwrap(),
            b"<plist>v1.0.2</plist>"
        );
    }
}
