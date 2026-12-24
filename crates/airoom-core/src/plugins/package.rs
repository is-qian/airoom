use super::*;
use std::io::Read;

#[cfg(target_os = "linux")]
pub(super) fn exchange(staged: &Path, current: &Path) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let path = |p: &Path| {
        CString::new(p.as_os_str().as_bytes()).map_err(|_| invalid("Invalid plugin directory"))
    };
    let (a, b) = (path(staged)?, path(current)?);
    // Both directories stay intact until the kernel commits the swap.
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(super) fn exchange(_: &Path, _: &Path) -> Result<()> {
    Err(invalid("Plugin upgrades require Linux"))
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
