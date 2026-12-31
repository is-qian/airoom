use crate::error::Result;
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

pub async fn run_command(workspace_root: &Path, command: &str, timeout_secs: u64) -> Result<String> {
    let mut cmd = if cfg!(target_os = "windows") {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    cmd.current_dir(workspace_root);
    for var in crate::web::SYSTEMD_SERVICE_ENV_VARS {
        cmd.env_remove(var);
    }

    let output = tokio::time::timeout(Duration::from_secs(timeout_secs.max(1)), cmd.output())
        .await
        .map_err(|_| {
            crate::error::AiRoomError::Other(format!(
                "Command timed out after {}s: {}",
                timeout_secs, command
            ))
        })??;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let code = output.status.code().unwrap_or(-1);

    let mut result = format!("exit_code: {code}\n");
    if !stdout.trim().is_empty() {
        result.push_str("stdout:\n");
        result.push_str(&truncate_chars(&stdout, 6000));
        result.push('\n');
    }
    if !stderr.trim().is_empty() {
        result.push_str("stderr:\n");
        result.push_str(&truncate_chars(&stderr, 3000));
        result.push('\n');
    }
    Ok(result)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars).collect();
        format!("{head}\n...[truncated, total {count} chars]")
    }
}
