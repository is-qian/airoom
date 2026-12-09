use crate::error::{AiRoomError, Result};
use std::fs;
use std::path::{Component, Path, PathBuf};

fn resolve_inside_workspace(workspace_root: &Path, rel_path: &str) -> Result<PathBuf> {
    let clean_rel = rel_path.trim();
    let candidate = Path::new(clean_rel);
    if candidate.is_absolute() {
        let canonical_root = fs::canonicalize(workspace_root)?;
        if candidate.starts_with(&canonical_root) {
            return Ok(candidate.to_path_buf());
        }
        return Err(AiRoomError::Permission(format!(
            "Path escapes workspace root: {}",
            rel_path
        )));
    }

    let mut normalized = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => normalized.push(part),
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(AiRoomError::Permission(format!(
                        "Path escapes workspace root: {}",
                        rel_path
                    )));
                }
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(AiRoomError::Permission(format!(
                    "Invalid path inside workspace: {}",
                    rel_path
                )));
            }
        }
    }
    Ok(workspace_root.join(normalized))
}

pub fn list_dir(workspace_root: &Path, rel_path: &str) -> Result<String> {
    let target = if rel_path.trim().is_empty() {
        workspace_root.to_path_buf()
    } else {
        resolve_inside_workspace(workspace_root, rel_path)?
    };
    if !target.exists() {
        return Err(AiRoomError::NotFound(format!(
            "Directory does not exist: {}",
            target.display()
        )));
    }
    if !target.is_dir() {
        return Err(AiRoomError::InvalidInput(format!(
            "Not a directory: {}",
            target.display()
        )));
    }

    let mut entries = Vec::new();
    for entry in fs::read_dir(&target)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        let meta = entry.metadata()?;
        let kind = if meta.is_dir() { "dir" } else { "file" };
        entries.push(format!("[{kind}] {name} ({} bytes)", meta.len()));
    }
    entries.sort();
    if entries.is_empty() {
        Ok("(empty directory)".to_string())
    } else {
        Ok(entries.join("\n"))
    }
}

pub fn read_file(workspace_root: &Path, rel_path: &str, max_bytes: usize) -> Result<String> {
    let target = resolve_inside_workspace(workspace_root, rel_path)?;
    if !target.exists() {
        return Err(AiRoomError::NotFound(format!(
            "File does not exist: {}",
            rel_path
        )));
    }
    let bytes = fs::read(&target)?;
    let truncated = bytes.len() > max_bytes;
    let slice = if truncated {
        &bytes[..max_bytes]
    } else {
        &bytes[..]
    };
    let mut text = String::from_utf8_lossy(slice).to_string();
    if truncated {
        text.push_str(&format!("\n\n...[truncated at {max_bytes} bytes, total {} bytes]", bytes.len()));
    }
    Ok(text)
}

pub fn write_file(workspace_root: &Path, rel_path: &str, content: &str) -> Result<String> {
    let target = resolve_inside_workspace(workspace_root, rel_path)?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&target, content.as_bytes())?;
    Ok(format!(
        "Successfully wrote {} bytes to {}",
        content.len(),
        rel_path
    ))
}
