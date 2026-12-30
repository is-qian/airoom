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
    Err(invalid(
        "Atomic extension upgrades are unsupported on this platform",
    ))
}

pub(super) fn valid_file(name: &str) -> bool {
    name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "source.json" | "generation" | "disabled"
        )
}

pub(super) fn extract(id: &str, bytes: &[u8], stage: &Path) -> Result<()> {
    if bytes.len() > catalog::MAX_PACKAGE {
        return Err(invalid("Package exceeds 24 MiB"));
    }
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(bytes).take(128 * 1024 * 1024));
    if !valid_id(id) {
        return Err(invalid("Invalid extension ID"));
    }
    let mut extracted = BTreeSet::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let kind = entry.header().entry_type();
        let path = entry.path()?;
        if kind.is_dir() && path == Path::new(id) {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|name| valid_file(name) && path == Path::new(id).join(name))
            .ok_or_else(|| invalid("Invalid extension archive"))?
            .to_owned();
        if !kind.is_file()
            || entry.size() >= 64 * 1024 * 1024
            || (name == "plugin.json" && entry.size() > 65536)
            || extracted.len() >= 35
            || !extracted.insert(name.clone())
        {
            return Err(invalid("Invalid extension archive"));
        }
        let mut file = fs::File::create_new(stage.join(&name))?;
        std::io::copy(&mut entry, &mut file)?;
        #[cfg(unix)]
        if name.starts_with("airoom-") {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
    }
    // Only compare the staged inventory here. Source and signature checks precede activation.
    let raw = fs::read(stage.join("plugin.json"))?;
    let envelope: Value = serde_json::from_slice(&raw)?;
    let meta = match envelope["payload"].as_str() {
        Some(text) => serde_json::from_str(text)?,
        None => envelope,
    };
    extracted.remove("plugin.json");
    if extracted != files(id, &meta)?.into_iter().collect() {
        return Err(invalid("Extension file list mismatch"));
    }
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
    fn declared_assets_must_be_flat_unique_and_pinned() {
        let meta = json!({"packageAssets":["terms.txt"],
            "sha256":{"panel.js":"a","airoom-plugin-demo":"b","terms.txt":"c"}});
        assert_eq!(files("demo", &meta).unwrap().len(), 3);
        for name in [
            "../x",
            "a/b",
            "a\\b",
            ".hidden",
            "source.json",
            "Disabled",
            "generation",
        ] {
            assert!(!valid_file(name));
        }
        for assets in [
            json!(["terms.txt", "terms.txt"]),
            json!(["panel.js"]),
            json!(["plugin.json"]),
            json!(["other"]),
            json!([]),
        ] {
            let mut changed = meta.clone();
            changed["packageAssets"] = assets;
            assert!(files("demo", &changed).is_err());
        }
    }

    #[test]
    fn swap_complete_directories_or_leave_installed_extension_intact() {
        let base = tempfile::tempdir().unwrap();
        let current = base.path().join("active");
        let staged = base.path().join("next");
        fs::create_dir(&current).unwrap();
        fs::write(current.join("old"), "unchanged").unwrap();
        assert!(exchange(&staged, &current).is_err());
        assert_eq!(
            fs::read_to_string(current.join("old")).unwrap(),
            "unchanged"
        );
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("new"), "ready").unwrap();
        exchange(&staged, &current).unwrap();
        assert!(staged.join("old").is_file());
        assert!(!current.join("old").exists());
        assert_eq!(fs::read_to_string(current.join("new")).unwrap(), "ready");
    }
}
