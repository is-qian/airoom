use super::*;
use std::io::Read;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn exchange(staged: &Path, current: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = |p: &Path| {
        CString::new(p.as_os_str().as_bytes()).map_err(|_| invalid("Invalid plugin directory"))
    };
    let (a, b) = (path(staged)?, path(current)?);
    // Both directories stay intact until the kernel commits the swap.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
    if result != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn exchange(_: &Path, _: &Path) -> Result<()> {
    Err(invalid("Atomic extension upgrades are unsupported on this platform"))
}

pub(super) fn extract(id: &str, bytes: &[u8], stage: &Path) -> Result<()> {
    if bytes.len() > catalog::MAX_PACKAGE {
        return Err(invalid("Package exceeds 24 MiB"));
    }
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(128 * 1024 * 1024));
    let mut allowed = files(id)?;
    allowed.push("plugin.json".into());
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let path = entry.path()?;
        if kind.is_dir() && path == Path::new(id) {
            continue;
        }
        let index = allowed
            .iter()
            .position(|file| path == Path::new(id).join(file))
            .filter(|_| kind.is_file() && entry.size() < 64 * 1024 * 1024)
            .ok_or_else(|| invalid("Invalid extension archive"))?;
        let name = allowed.swap_remove(index);
        let mut file = fs::File::create_new(stage.join(&name))?;
        std::io::copy(&mut entry, &mut file)?;
        #[cfg(unix)]
        if name.starts_with("airoom-") {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
    }
    if !allowed.is_empty() {
        return Err(invalid("Incomplete extension package"));
    }
    let raw = fs::read(stage.join("plugin.json"))?;
    if IDS.contains(&id)
        && catalog::TRUST[id] == format!("{:x}", Sha256::digest(&raw))
        && catalog::TRUST["archives"][id] != format!("{:x}", Sha256::digest(bytes))
    {
        return Err(invalid("Unrecognized legacy archive"));
    }
    Ok(())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn swap_complete_directories_or_leave_installed_extension_intact() {
        let base = tempfile::tempdir().unwrap();
        let current = base.path().join("active");
        let staged = base.path().join("next");
        fs::create_dir(&current).unwrap();
        fs::write(current.join("old"), "unchanged").unwrap();
        assert!(exchange(&staged, &current).is_err());
        assert_eq!(fs::read_to_string(current.join("old")).unwrap(), "unchanged");
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("new"), "ready").unwrap();
        exchange(&staged, &current).unwrap();
        assert!(staged.join("old").is_file());
        assert!(!current.join("old").exists());
        assert_eq!(fs::read_to_string(current.join("new")).unwrap(), "ready");
    }
}
