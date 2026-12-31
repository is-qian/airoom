use crate::DesktopState;
use std::path::Path;
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tokio::io::AsyncReadExt;

const EXTENSIONS: &[&str] = &["kicad_sch", "kicad_pcb"];
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(serde::Serialize)]
pub(crate) struct HardwareFile {
    name: String,
    source: String,
}

async fn read_selection(path: &Path, extensions: &[&str]) -> Result<HardwareFile, &'static str> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if !extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)) || !path.is_file() {
        return Err("invalid_file");
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| "read_failed")?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "read_failed")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("too_large");
    }
    Ok(HardwareFile {
        name: path
            .file_name()
            .ok_or("invalid_file")?
            .to_string_lossy()
            .into_owned(),
        source: String::from_utf8(bytes).map_err(|_| "invalid_file")?,
    })
}

#[tauri::command]
pub(crate) async fn pick_hardware_file(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    workspace_id: String,
    room_id: Option<String>,
) -> Result<Option<HardwareFile>, &'static str> {
    select_file(&window, &state, workspace_id, room_id, EXTENSIONS).await
}

#[tauri::command]
pub(crate) async fn pick_plugin_file(
    window: WebviewWindow,
    state: State<'_, DesktopState>,
    id: String,
    generation: String,
    workspace_id: String,
    room_id: Option<String>,
) -> Result<Option<HardwareFile>, &'static str> {
    let filters = state
        .plugin_picker_types(&id, &generation)
        .await
        .map_err(|_| "unavailable")?;
    let extensions = filters.iter().map(String::as_str).collect::<Vec<_>>();
    let selected = select_file(&window, &state, workspace_id, room_id, &extensions).await?;
    state
        .plugin_picker_types(&id, &generation)
        .await
        .map_err(|_| "unavailable")?;
    Ok(selected)
}

async fn select_file(
    window: &WebviewWindow,
    state: &DesktopState,
    workspace_id: String,
    room_id: Option<String>,
    extensions: &[&str],
) -> Result<Option<HardwareFile>, &'static str> {
    if window.label() != "main" {
        return Err("local_only");
    }
    let mut dialog = window
        .dialog()
        .file()
        .set_parent(window)
        .add_filter("Project", extensions);
    if let Ok(root) = state
        .resolve_project_entry_path(&workspace_id, room_id.as_deref(), "")
        .await
    {
        dialog = dialog.set_directory(root);
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    dialog.pick_file(move |selection| {
        let _ = sender.send(selection);
    });
    let Some(selected) = receiver.await.map_err(|_| "dialog_failed")? else {
        return Ok(None);
    };
    let path = selected.into_path().map_err(|_| "invalid_file")?;
    read_selection(&path, extensions).await.map(Some)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_only_kicad_files_without_exposing_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["板卡.KICAD_PCB", "design.kicad_sch", "other.txt"] {
            let path = dir.path().join(name);
            std::fs::write(&path, "design").unwrap();
            let result = read_selection(&path, EXTENSIONS).await;
            if name == "other.txt" {
                assert_eq!(result.err(), Some("invalid_file"));
            } else {
                let file = result.unwrap();
                assert_eq!(file.name, name);
                assert_eq!(file.source, "design");
            }
        }
    }

    #[tokio::test]
    async fn enforces_the_local_preview_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.kicad_pcb");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_BYTES).unwrap();
        assert_eq!(
            read_selection(&path, EXTENSIONS)
                .await
                .unwrap()
                .source
                .len() as u64,
            MAX_BYTES
        );
        file.set_len(MAX_BYTES + 1).unwrap();
        assert_eq!(
            read_selection(&path, EXTENSIONS).await.err(),
            Some("too_large")
        );
    }
}
