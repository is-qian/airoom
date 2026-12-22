use crate::error::{AiRoomError, Result};
use crate::models::{Attachment, Message, SendImageInput};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const MAX_IMAGE_BYTES: usize = 15 * 1024 * 1024;
const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(B64_TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64_TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return Err(AiRoomError::InvalidInput("Invalid base64 image length".into()));
    }

    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let mut vals = [0u32; 4];
        let mut pad = 0usize;
        for (i, &b) in chunk.iter().enumerate() {
            if b == b'=' {
                pad += 1;
                vals[i] = 0;
            } else {
                vals[i] = match b {
                    b'A'..=b'Z' => (b - b'A') as u32,
                    b'a'..=b'z' => (b - b'a' + 26) as u32,
                    b'0'..=b'9' => (b - b'0' + 52) as u32,
                    b'+' => 62,
                    b'/' => 63,
                    _ => {
                        return Err(AiRoomError::InvalidInput(
                            "Invalid base64 character in image".into(),
                        ))
                    }
                };
            }
        }
        let triple = (vals[0] << 18) | (vals[1] << 12) | (vals[2] << 6) | vals[3];
        out.push(((triple >> 16) & 0xff) as u8);
        if pad < 2 {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if pad < 1 {
            out.push((triple & 0xff) as u8);
        }
    }
    Ok(out)
}

pub fn strip_data_url_prefix(raw: &str) -> (Option<String>, &str) {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        if let Some((meta, b64)) = rest.split_once(',') {
            let mime = meta.split(';').next().map(|m| m.trim().to_string());
            return (mime, b64.trim());
        }
    }
    (None, trimmed)
}

fn resolve_image_mime(mime: &str, name: &str) -> Result<(&'static str, &'static str)> {
    let lower_mime = mime.trim().to_ascii_lowercase();
    let lower_name = name.trim().to_ascii_lowercase();
    match lower_mime.as_str() {
        "image/png" => Ok(("image/png", "png")),
        "image/jpeg" | "image/jpg" => Ok(("image/jpeg", "jpg")),
        "image/webp" => Ok(("image/webp", "webp")),
        "image/gif" => Ok(("image/gif", "gif")),
        "" => {
            if lower_name.ends_with(".jpg") || lower_name.ends_with(".jpeg") {
                Ok(("image/jpeg", "jpg"))
            } else if lower_name.ends_with(".webp") {
                Ok(("image/webp", "webp"))
            } else if lower_name.ends_with(".gif") {
                Ok(("image/gif", "gif"))
            } else if lower_name.ends_with(".png") {
                Ok(("image/png", "png"))
            } else {
                Err(AiRoomError::InvalidInput(
                    "Unsupported image MIME type".into(),
                ))
            }
        }
        other => Err(AiRoomError::InvalidInput(format!(
            "Unsupported image type: {other}"
        ))),
    }
}

pub fn save_image_attachment(workspace_root: &Path, input: &SendImageInput) -> Result<Attachment> {
    let (data_url_mime, b64_slice) = strip_data_url_prefix(&input.data_base64);
    let raw_mime = if !input.mime_type.trim().is_empty() {
        input.mime_type.as_str()
    } else {
        data_url_mime.as_deref().unwrap_or("")
    };
    let (mime_type, ext) = resolve_image_mime(raw_mime, &input.name)?;

    let bytes = decode_base64(b64_slice)?;
    if bytes.is_empty() {
        return Err(AiRoomError::InvalidInput("Image attachment is empty".into()));
    }
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(AiRoomError::InvalidInput(format!(
            "Image exceeds {} MB limit",
            MAX_IMAGE_BYTES / (1024 * 1024)
        )));
    }

    let id = Uuid::new_v4().to_string();
    let rel_path = format!(".airoom/attachments/{id}.{ext}");
    let abs_path = workspace_root.join(&rel_path);
    if let Some(parent) = abs_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&abs_path, &bytes)?;

    let clean_b64 = encode_base64(&bytes);
    let display_name = if input.name.trim().is_empty() {
        format!("image.{ext}")
    } else {
        input.name.trim().to_string()
    };

    Ok(Attachment {
        id,
        kind: "image".to_string(),
        name: display_name,
        mime_type: mime_type.to_string(),
        rel_path,
        size_bytes: bytes.len() as u64,
        data_url: Some(format!("data:{mime_type};base64,{clean_b64}")),
    })
}

pub fn resolve_attachment_abs_path(workspace_root: &Path, rel_path: &str) -> Option<PathBuf> {
    let rel = Path::new(rel_path);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir))
    {
        return None;
    }
    let attach_dir = workspace_root.join(".airoom").join("attachments");
    let candidate = workspace_root.join(rel);
    if !candidate.starts_with(&attach_dir) || !candidate.is_file() {
        return None;
    }
    // A stored path may have been replaced with a link since the download.
    if candidate.canonicalize().ok()? != workspace_root.canonicalize().ok()?.join(rel) {
        return None;
    }
    Some(candidate)
}

pub fn load_attachment_base64(workspace_root: &Path, att: &Attachment) -> Option<(PathBuf, String)> {
    let abs = resolve_attachment_abs_path(workspace_root, &att.rel_path)?;
    let bytes = std::fs::read(&abs).ok()?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return None;
    }
    Some((abs, encode_base64(&bytes)))
}

pub fn hydrate_message_attachments(workspace_root: &Path, msg: &mut Message) {
    for att in &mut msg.attachments {
        if att.kind == "image" && att.data_url.is_none() {
            if let Some((_, b64)) = load_attachment_base64(workspace_root, att) {
                att.data_url = Some(format!("data:{};base64,{b64}", att.mime_type));
            }
        }
    }
}
