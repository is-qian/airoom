use std::path::Path;
use tokio::process::Command;

#[cfg(target_os = "linux")]
async fn show_in_file_manager(path: &Path, is_dir: bool) -> anyhow::Result<()> {
    let uri = tauri::Url::from_file_path(path).map_err(|_| anyhow::anyhow!("Invalid file path"))?;
    let connection = zbus::Connection::session().await?;
    connection
        .call_method(
            Some("org.freedesktop.FileManager1"),
            "/org/freedesktop/FileManager1",
            Some("org.freedesktop.FileManager1"),
            if is_dir { "ShowFolders" } else { "ShowItems" },
            &(vec![uri.as_str()], ""),
        )
        .await?;
    Ok(())
}

pub async fn open(path: &Path) -> anyhow::Result<()> {
    let is_dir = path.metadata()?.is_dir();

    #[cfg(target_os = "linux")]
    if show_in_file_manager(path, is_dir).await.is_ok() {
        return Ok(());
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    let status = {
        // Only pass directories to the default opener so it never runs a selected file.
        let folder = if is_dir {
            path
        } else {
            path.parent()
                .ok_or_else(|| anyhow::anyhow!("Missing parent directory"))?
        };
        Command::new("xdg-open").arg(folder).status().await?
    };

    #[cfg(target_os = "macos")]
    let status = {
        let mut command = Command::new("open");
        if is_dir {
            command.args(["-a", "Finder"]);
        } else {
            command.arg("-R");
        }
        command.arg(path).status().await?
    };

    #[cfg(windows)]
    {
        let mut command = Command::new("explorer.exe");
        if !is_dir {
            command.arg("/select,");
        }
        command.arg(path).spawn()?;
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        anyhow::ensure!(status.success(), "File manager exited with {status}");
        Ok(())
    }
}
