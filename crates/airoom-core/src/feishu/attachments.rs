use super::{normalize_domain, FeishuManager};
use crate::error::{AiRoomError, Result};
use crate::media::{encode_base64, MAX_IMAGE_BYTES};
use crate::models::{Attachment, Room};
use crate::runtime::AppRuntime;
use chrono::Local;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use serde_json::Value;
use std::path::Path;
use tempfile::TempDir;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

const MAX_FILE_BYTES: usize = 100 * 1024 * 1024;
const MAX_IMAGES: usize = 6;

pub(super) struct Resource {
    key: String,
    image: bool,
    name: String,
}

impl Resource {
    pub(super) fn parse(value: &Value, image: bool) -> Self {
        let key = if image { "image_key" } else { "file_key" };
        Self {
            key: value[key].as_str().unwrap_or_default().into(),
            image,
            name: value["file_name"].as_str().unwrap_or_default().into(),
        }
    }

    fn kind(&self) -> &'static str {
        if self.image {
            "image"
        } else {
            "file"
        }
    }

    async fn save(
        &self,
        mut response: reqwest::Response,
        root: &Path,
        dir: &Path,
        index: usize,
    ) -> Result<Attachment> {
        let mut mime = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.split(';').next())
            .unwrap_or("application/octet-stream")
            .to_ascii_lowercase();
        if mime == "application/json" && !response.headers().contains_key(CONTENT_DISPOSITION) {
            return Err(AiRoomError::InvalidInput(
                "下载失败，请检查机器人读取消息资源的权限。".into(),
            ));
        }
        let limit = if self.image {
            MAX_IMAGE_BYTES
        } else {
            MAX_FILE_BYTES
        };
        let too_large = || {
            AiRoomError::InvalidInput(format!("单个附件超过 {} MiB 限制。", limit / 1024 / 1024))
        };
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return Err(too_large());
        }
        let mut bytes = Vec::new();
        let mut name = file_name(&self.name);
        let path = |name: &str| dir.join(format!("{:02}-{name}", index + 1));
        let mut file = if self.image {
            None
        } else {
            Some(tokio::fs::File::create_new(path(&name)).await?)
        };
        let mut size = 0;
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len();
            if size > limit {
                return Err(too_large());
            }
            if let Some(file) = &mut file {
                file.write_all(&chunk).await?;
            } else {
                bytes.extend_from_slice(&chunk);
            }
        }
        let data_url = if let Some(mut file) = file {
            file.flush().await?;
            None
        } else {
            let (image_mime, ext) = image_format(&bytes)?;
            mime = image_mime.into();
            name = format!("image.{ext}");
            let mut output = tokio::fs::File::create_new(path(&name)).await?;
            output.write_all(&bytes).await?;
            output.flush().await?;
            Some(format!("data:{mime};base64,{}", encode_base64(&bytes)))
        };
        let rel_path = path(&name)
            .strip_prefix(root)
            .map_err(|_| AiRoomError::Permission("Invalid attachment directory".into()))?
            .to_string_lossy()
            .replace('\\', "/");
        Ok(Attachment {
            id: Uuid::new_v4().to_string(),
            kind: self.kind().into(),
            name,
            mime_type: mime,
            rel_path,
            size_bytes: size as u64,
            data_url,
        })
    }
}

fn file_name(raw: &str) -> String {
    let name = raw.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if name.trim_matches('.').is_empty() || name.len() > 200 {
        return "attachment.bin".into();
    }
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || " ._-()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn image_format(bytes: &[u8]) -> Result<(&'static str, &'static str)> {
    match bytes {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Ok(("image/png", "png")),
        [0xff, 0xd8, 0xff, ..] => Ok(("image/jpeg", "jpg")),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Ok(("image/gif", "gif")),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => {
            Ok(("image/webp", "webp"))
        }
        _ => Err(AiRoomError::InvalidInput(
            "图片格式无法预览，请改用文件方式发送。".into(),
        )),
    }
}

fn message_dir(root: &Path) -> Result<TempDir> {
    let date = Local::now().format("%Y-%m-%d").to_string();
    let mut dir = root.to_owned();
    for component in [".airoom", "attachments", "feishu", &date] {
        dir.push(component);
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        if !dir.symlink_metadata()?.is_dir() {
            return Err(AiRoomError::Permission(
                "Unsafe attachment directory".into(),
            ));
        }
        if component == "feishu" {
            use std::io::Write;
            match std::fs::File::create_new(dir.join(".gitignore")) {
                Ok(mut file) => file.write_all(b"*\n")?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(tempfile::Builder::new()
        .prefix("")
        .rand_bytes(12)
        .tempdir_in(dir)?)
}

impl FeishuManager {
    async fn download_attachments(
        &self,
        root: &Path,
        message_id: &str,
        resources: &[Resource],
    ) -> Result<(TempDir, Vec<Attachment>)> {
        let valid_id = |id: &str| {
            !id.is_empty()
                && id.len() <= 512
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        if !valid_id(message_id) || resources.iter().any(|r| !valid_id(&r.key)) {
            return Err(AiRoomError::InvalidInput(
                "附件标识无效，请重新发送。".into(),
            ));
        }
        if resources.len() > MAX_IMAGES {
            return Err(AiRoomError::InvalidInput(
                "每条消息最多接收 6 张图片，请分批发送。".into(),
            ));
        }
        let domain = normalize_domain(&self.config.read().unwrap().domain);
        let token = self.get_tenant_token().await?;
        // Keep the directory only once the room message has been persisted.
        let dir = message_dir(root)?;
        let mut attachments = Vec::with_capacity(resources.len());
        for (index, resource) in resources.iter().enumerate() {
            let kind = resource.kind();
            let url = format!(
                "{domain}/open-apis/im/v1/messages/{message_id}/resources/{}?type={kind}",
                resource.key
            );
            let response = self
                .http
                .get(url)
                .bearer_auth(&token)
                .timeout(std::time::Duration::from_secs(120))
                .send()
                .await?
                .error_for_status()?;
            attachments.push(resource.save(response, root, dir.path(), index).await?);
        }
        Ok((dir, attachments))
    }

    fn attachment_target(
        &self,
        rt: &AppRuntime,
        chat_id: &str,
        remember: bool,
    ) -> Result<(String, String)> {
        // Avoid falling back to the first project in the sidebar.
        let configured = {
            let cfg = self.config.read().unwrap();
            cfg.bindings.iter().any(|b| b.chat_id == chat_id)
                || cfg
                    .default_workspace_id
                    .as_deref()
                    .is_some_and(|id| !id.is_empty())
        };
        if configured {
            if let Some(target) = self.resolve_target_room(rt, chat_id, remember) {
                return Ok(target);
            }
        }
        Err(AiRoomError::InvalidInput(
            "请发送 /rooms 选择项目并绑定对话后重发。".into(),
        ))
    }

    pub(super) async fn receive_attachments(
        &self,
        rt: &AppRuntime,
        chat_id: &str,
        message_id: &str,
        text: &str,
        resources: &[Resource],
    ) -> Result<Room> {
        let target = self.attachment_target(rt, chat_id, false)?;
        let ws = rt.get_or_load_workspace(&target.0)?;
        let (dir, attachments) = self
            .download_attachments(Path::new(&ws.info.path), message_id, resources)
            .await?;
        if !self.refresh_routes(rt) || self.attachment_target(rt, chat_id, true)? != target {
            return Err(AiRoomError::InvalidInput(
                "对话绑定已变化，请确认项目后重发。".into(),
            ));
        }
        let room = ws
            .db
            .get_room(&target.1)?
            .ok_or_else(|| AiRoomError::NotFound("Feishu room".into()))?;
        let forwarded = if text.is_empty() {
            "[飞书] 已发送附件".to_owned()
        } else {
            format!("[飞书] {text}")
        };
        ws.orchestrator.create_user_message(
            &room,
            &forwarded,
            attachments,
            None,
            Some("feishu".into()),
        )?;
        let _ = dir.keep();
        Ok(room)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn attachment_directories_and_saved_images_cannot_redirect_to_another_project() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let base = root.path().join(".airoom/attachments");
        std::fs::create_dir_all(&base).unwrap();
        symlink(other.path(), base.join("feishu")).unwrap();
        assert!(message_dir(root.path()).is_err());
        assert_eq!(other.path().read_dir().unwrap().count(), 0);
        std::fs::write(other.path().join("image.png"), b"other").unwrap();
        assert!(crate::media::resolve_attachment_abs_path(
            root.path(),
            ".airoom/attachments/feishu/image.png"
        )
        .is_none());
    }
}
