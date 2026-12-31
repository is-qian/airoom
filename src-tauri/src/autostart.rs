//! Cross-platform launch-at-startup / auto-start management for the tray menu.
//!
//! - **Linux with `airoom-server.service` installed**: manages `systemd --user`
//!   enablement for `airoom-server.service` (and `airoom-tray.service` when
//!   installed) so headless boot (`default.target`) and desktop tray startup
//!   (`graphical-session.target`) stay unified, while cleaning up any legacy
//!   XDG autostart `.desktop` file to avoid duplicates.
//! - **Linux without `airoom-server.service`** (desktop-only install or
//!   non-systemd systems): manages `$XDG_CONFIG_HOME/autostart/dev.airoom.desktop.desktop`
//!   launching `airoom --tray`.
//! - **macOS**: manages `~/Library/LaunchAgents/dev.airoom.desktop.plist`
//!   launching `airoom --tray`.
//! - **Windows**: manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//!   value `airoom` launching `airoom --tray`.

use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub(crate) const SERVER_UNIT: &str = "airoom-server.service";
#[cfg(target_os = "linux")]
const TRAY_UNIT: &str = "airoom-tray.service";
#[cfg(target_os = "linux")]
const DESKTOP_ENTRY_FILENAME: &str = "dev.airoom.desktop.desktop";

#[cfg(target_os = "macos")]
const LAUNCH_AGENT_LABEL: &str = "dev.airoom.desktop";

#[cfg(target_os = "windows")]
const WINDOWS_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_VALUE: &str = "airoom";

/// Returns whether airoom is currently configured to launch automatically on
/// boot / login.
pub(crate) async fn is_enabled() -> bool {
    #[cfg(target_os = "linux")]
    {
        linux::is_enabled().await
    }
    #[cfg(target_os = "macos")]
    {
        macos::is_enabled()
    }
    #[cfg(target_os = "windows")]
    {
        windows::is_enabled().await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

/// Enables or disables automatic launch on boot / login.
pub(crate) async fn set_enabled(enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        linux::set_enabled(enabled).await
    }
    #[cfg(target_os = "macos")]
    {
        macos::set_enabled(enabled)
    }
    #[cfg(target_os = "windows")]
    {
        windows::set_enabled(enabled).await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = enabled;
        Err("Auto-start is not supported on this platform".into())
    }
}

#[cfg(target_os = "linux")]
pub(crate) use linux::{
    is_systemd_unit_installed, is_unit_state_runnable, query_systemd_unit_state, xdg_config_home,
};

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("Invalid destination path '{}'", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create '{}': {e}", parent.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("autostart");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}", std::process::id()));
    std::fs::write(&tmp_path, content)
        .map_err(|e| format!("Failed to write '{}': {e}", tmp_path.display()))?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to install '{}': {e}", path.display()));
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Failed to remove '{}': {e}", path.display())),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::time::Duration;

    const SYSTEM_USER_UNIT_DIRS: &[&str] = &[
        "/etc/systemd/user",
        "/usr/lib/systemd/user",
        "/lib/systemd/user",
    ];

    pub(crate) fn xdg_config_home(home: &Path) -> PathBuf {
        let is_real_home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .is_some_and(|env_home| env_home == home);
        if is_real_home {
            if let Some(raw) = std::env::var_os("XDG_CONFIG_HOME") {
                let p = PathBuf::from(raw);
                if p.is_absolute() {
                    return p;
                }
            }
        }
        home.join(".config")
    }

    pub(crate) fn xdg_autostart_file(config_home: &Path) -> PathBuf {
        config_home.join("autostart").join(DESKTOP_ENTRY_FILENAME)
    }

    pub(crate) fn is_systemd_unit_installed(
        config_home: &Path,
        unit: &str,
        check_system_dirs: bool,
    ) -> bool {
        if config_home.join("systemd/user").join(unit).is_file() {
            return true;
        }
        if check_system_dirs {
            for dir in SYSTEM_USER_UNIT_DIRS {
                if Path::new(dir).join(unit).is_file() {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn is_unit_state_enabled(state: &str) -> bool {
        matches!(state.trim(), "enabled" | "enabled-runtime")
    }

    pub(crate) fn is_unit_state_runnable(state: &str) -> bool {
        matches!(
            state.trim(),
            "enabled"
                | "enabled-runtime"
                | "disabled"
                | "static"
                | "indirect"
                | "linked"
                | "linked-runtime"
                | "alias"
        )
    }

    pub(crate) fn is_unit_state_masked(state: &str) -> bool {
        matches!(state.trim(), "masked" | "masked-runtime")
    }

    pub(crate) async fn query_systemd_unit_state(unit: &str) -> Option<String> {
        let mut cmd = tokio::process::Command::new("systemctl");
        cmd.args(["--user", "is-enabled", "--", unit]);
        let output = tokio::time::timeout(Duration::from_secs(3), cmd.output())
            .await
            .ok()?
            .ok()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let first_line = stdout.lines().next().map(str::trim).unwrap_or("");
        if first_line.is_empty() {
            return None;
        }
        Some(first_line.to_string())
    }

    async fn run_systemctl(args: &[&str]) -> Result<(), String> {
        let mut cmd = tokio::process::Command::new("systemctl");
        cmd.arg("--user").args(args);
        let output = tokio::time::timeout(Duration::from_secs(10), cmd.output())
            .await
            .map_err(|_| format!("systemctl --user {} timed out", args.join(" ")))?
            .map_err(|e| format!("Failed to invoke systemctl: {e}"))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            format!("exit status {}", output.status)
        };
        Err(detail)
    }

    pub(crate) fn parse_xdg_autostart_enabled(content: &str) -> bool {
        let mut in_desktop_entry = false;
        let mut saw_desktop_entry = false;
        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                in_desktop_entry = line == "[Desktop Entry]";
                if in_desktop_entry {
                    saw_desktop_entry = true;
                }
                continue;
            }
            if !in_desktop_entry {
                continue;
            }
            if let Some((key, val)) = line.split_once('=') {
                let key = key.trim();
                let val = val.trim();
                if key == "Hidden" && val.eq_ignore_ascii_case("true") {
                    return false;
                }
                if key == "X-GNOME-Autostart-enabled" && val.eq_ignore_ascii_case("false") {
                    return false;
                }
            }
        }
        saw_desktop_entry
    }

    pub(crate) fn is_xdg_autostart_enabled(path: &Path) -> bool {
        match std::fs::read_to_string(path) {
            Ok(content) => parse_xdg_autostart_enabled(&content),
            Err(_) => false,
        }
    }

    /// Escape an executable path for placement inside double quotes in a
    /// Freedesktop `.desktop` `Exec=` key.
    pub(crate) fn escape_desktop_exec_arg(arg: &str) -> String {
        let mut out = String::with_capacity(arg.len());
        for ch in arg.chars() {
            match ch {
                '\\' | '"' | '`' | '$' => {
                    out.push('\\');
                    out.push(ch);
                }
                '%' => out.push_str("%%"),
                _ => out.push(ch),
            }
        }
        out
    }

    pub(crate) fn render_xdg_autostart_entry(exe: &Path, icon: &str) -> String {
        let escaped_exe = escape_desktop_exec_arg(&exe.to_string_lossy());
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=airoom\n\
             Comment=Local Multi-AI Collaboration & Serial Workbench\n\
             Exec=\"{escaped_exe}\" --tray\n\
             Icon={icon}\n\
             Terminal=false\n\
             Categories=Development;\n\
             StartupWMClass=dev.airoom.desktop\n\
             X-GNOME-Autostart-enabled=true\n"
        )
    }

    fn resolve_autostart_exe() -> Result<PathBuf, String> {
        if let Some(appimage) = std::env::var_os("APPIMAGE") {
            let p = PathBuf::from(appimage);
            if p.is_absolute() && p.is_file() {
                return Ok(p);
            }
        }
        std::env::current_exe().map_err(|e| format!("Cannot resolve current executable path: {e}"))
    }

    fn resolve_icon_value(home: &Path) -> String {
        let installed_png = home.join(".local/share/icons/hicolor/256x256/apps/dev.airoom.desktop.png");
        if installed_png.is_file() {
            installed_png.to_string_lossy().into_owned()
        } else {
            "dev.airoom.desktop".to_string()
        }
    }

    pub(crate) fn set_xdg_autostart_in(
        config_home: &Path,
        home: &Path,
        exe: &Path,
        enabled: bool,
    ) -> Result<(), String> {
        let path = xdg_autostart_file(config_home);
        if enabled {
            let icon = resolve_icon_value(home);
            let content = render_xdg_autostart_entry(exe, &icon);
            write_file_atomic(&path, &content)
        } else {
            remove_file_if_exists(&path)
        }
    }

    pub(crate) async fn is_enabled() -> bool {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return false;
        };
        let config_home = xdg_config_home(&home);
        let xdg_enabled = is_xdg_autostart_enabled(&xdg_autostart_file(&config_home));
        if is_systemd_unit_installed(&config_home, SERVER_UNIT, true) {
            if let Some(state) = query_systemd_unit_state(SERVER_UNIT).await {
                if state != "not-found" {
                    return is_unit_state_enabled(&state) || xdg_enabled;
                }
            }
        }
        xdg_enabled
    }

    pub(crate) async fn set_enabled(enabled: bool) -> Result<(), String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "HOME environment variable is not set".to_string())?;
        let config_home = xdg_config_home(&home);
        let xdg_path = xdg_autostart_file(&config_home);

        if is_systemd_unit_installed(&config_home, SERVER_UNIT, true) {
            if let Some(server_state) = query_systemd_unit_state(SERVER_UNIT).await {
                if server_state != "not-found" {
                    if enabled && is_unit_state_masked(&server_state) {
                        return Err(format!(
                            "{SERVER_UNIT} is masked; unmask it first with: systemctl --user unmask {SERVER_UNIT}"
                        ));
                    }
                    let mut units = vec![SERVER_UNIT];
                    if is_systemd_unit_installed(&config_home, TRAY_UNIT, true) {
                        if let Some(tray_state) = query_systemd_unit_state(TRAY_UNIT).await {
                            let include_tray = if enabled {
                                is_unit_state_runnable(&tray_state)
                            } else {
                                tray_state != "not-found"
                            };
                            if include_tray {
                                units.push(TRAY_UNIT);
                            }
                        }
                    }

                    let mut args = Vec::with_capacity(units.len() + 2);
                    args.push(if enabled { "enable" } else { "disable" });
                    args.push("--");
                    args.extend(units);
                    run_systemctl(&args).await?;

                    // Always clear any legacy XDG autostart entry when systemd
                    // manages auto-start so desktop login never spawns a duplicate
                    // instance or keeps auto-starting after disabling.
                    let _ = remove_file_if_exists(&xdg_path);
                    return Ok(());
                }
            }
        }

        let exe = resolve_autostart_exe()?;
        set_xdg_autostart_in(&config_home, &home, &exe, enabled)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    fn plist_path(home: &Path) -> PathBuf {
        home.join("Library/LaunchAgents")
            .join(format!("{LAUNCH_AGENT_LABEL}.plist"))
    }

    fn escape_xml(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for ch in s.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                '\'' => out.push_str("&apos;"),
                _ => out.push(ch),
            }
        }
        out
    }

    fn render_plist(exe: &Path) -> String {
        let escaped_exe = escape_xml(&exe.to_string_lossy());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
               <key>Label</key>\n\
               <string>{LAUNCH_AGENT_LABEL}</string>\n\
               <key>ProgramArguments</key>\n\
               <array>\n\
                 <string>{escaped_exe}</string>\n\
                 <string>--tray</string>\n\
               </array>\n\
               <key>RunAtLoad</key>\n\
               <true/>\n\
               <key>KeepAlive</key>\n\
               <false/>\n\
             </dict>\n\
             </plist>\n"
        )
    }

    pub(crate) fn is_enabled() -> bool {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return false;
        };
        plist_path(&home).is_file()
    }

    pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "HOME environment variable is not set".to_string())?;
        let path = plist_path(&home);
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Cannot resolve current executable path: {e}"))?;
            write_file_atomic(&path, &render_plist(&exe))
        } else {
            remove_file_if_exists(&path)
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;
    use std::time::Duration;

    pub(crate) async fn is_enabled() -> bool {
        let mut cmd = tokio::process::Command::new("reg");
        cmd.args(["query", WINDOWS_RUN_KEY, "/v", WINDOWS_RUN_VALUE]);
        matches!(
            tokio::time::timeout(Duration::from_secs(3), cmd.output()).await,
            Ok(Ok(out)) if out.status.success()
        )
    }

    pub(crate) async fn set_enabled(enabled: bool) -> Result<(), String> {
        let mut cmd = tokio::process::Command::new("reg");
        if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Cannot resolve current executable path: {e}"))?;
            let data = format!("\"{}\" --tray", exe.to_string_lossy());
            cmd.args([
                "add",
                WINDOWS_RUN_KEY,
                "/v",
                WINDOWS_RUN_VALUE,
                "/t",
                "REG_SZ",
                "/d",
                &data,
                "/f",
            ]);
        } else {
            if !is_enabled().await {
                return Ok(());
            }
            cmd.args(["delete", WINDOWS_RUN_KEY, "/v", WINDOWS_RUN_VALUE, "/f"]);
        }
        let output = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .map_err(|_| "reg.exe timed out".to_string())?
            .map_err(|e| format!("Failed to invoke reg.exe: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if stderr.is_empty() {
                format!("reg.exe failed with {}", output.status)
            } else {
                stderr
            })
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::linux::*;
    use super::*;

    #[test]
    fn unit_state_classification_handles_all_systemd_states() {
        assert!(is_unit_state_enabled("enabled"));
        assert!(is_unit_state_enabled("enabled-runtime"));
        assert!(!is_unit_state_enabled("disabled"));
        assert!(!is_unit_state_enabled("masked"));
        assert!(!is_unit_state_enabled("not-found"));

        assert!(is_unit_state_runnable("enabled"));
        assert!(is_unit_state_runnable("disabled"));
        assert!(is_unit_state_runnable("static"));
        assert!(!is_unit_state_runnable("masked"));
        assert!(!is_unit_state_runnable("masked-runtime"));
        assert!(!is_unit_state_runnable("not-found"));
        assert!(!is_unit_state_runnable(""));

        assert!(is_unit_state_masked("masked"));
        assert!(is_unit_state_masked("masked-runtime"));
        assert!(!is_unit_state_masked("disabled"));
    }

    #[test]
    fn xdg_autostart_parsing_respects_hidden_and_gnome_flag() {
        let active = "[Desktop Entry]\nType=Application\nExec=\"/usr/bin/airoom\" --tray\nX-GNOME-Autostart-enabled=true\n";
        assert!(parse_xdg_autostart_enabled(active));

        let minimal = "[Desktop Entry]\nType=Application\nExec=/usr/bin/airoom --tray\n";
        assert!(parse_xdg_autostart_enabled(minimal));

        let hidden = "[Desktop Entry]\nType=Application\nHidden=true\n";
        assert!(!parse_xdg_autostart_enabled(hidden));

        let gnome_off = "[Desktop Entry]\nType=Application\nX-GNOME-Autostart-enabled=false\n";
        assert!(!parse_xdg_autostart_enabled(gnome_off));

        let other_section = "[Desktop Entry]\nType=Application\n[Desktop Action Quit]\nHidden=true\n";
        assert!(parse_xdg_autostart_enabled(other_section));

        assert!(!parse_xdg_autostart_enabled("# empty file\n"));
    }

    #[test]
    fn xdg_autostart_roundtrip_writes_escaped_tray_entry_and_removes_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let config_home = home.join(".config");
        let exe = Path::new("/opt/ai$room \"v1\"/airoom%2");

        let file = xdg_autostart_file(&config_home);
        assert!(!is_xdg_autostart_enabled(&file));

        set_xdg_autostart_in(&config_home, home, exe, true).unwrap();
        assert!(file.is_file());
        assert!(is_xdg_autostart_enabled(&file));
        let content = std::fs::read_to_string(&file).unwrap();
        assert!(
            content.contains(r#"Exec="/opt/ai\$room \"v1\"/airoom%%2" --tray"#),
            "unexpected desktop entry:\n{content}"
        );
        assert!(content.contains("X-GNOME-Autostart-enabled=true"));

        set_xdg_autostart_in(&config_home, home, exe, false).unwrap();
        assert!(!file.exists());
        assert!(!is_xdg_autostart_enabled(&file));

        // Disabling a second time is idempotent.
        set_xdg_autostart_in(&config_home, home, exe, false).unwrap();
    }

    #[test]
    fn systemd_unit_detection_checks_user_config_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let config_home = tmp.path().join(".config");
        assert!(!is_systemd_unit_installed(&config_home, SERVER_UNIT, false));

        let unit_dir = config_home.join("systemd/user");
        std::fs::create_dir_all(&unit_dir).unwrap();
        std::fs::write(unit_dir.join(SERVER_UNIT), "[Unit]\nDescription=test\n").unwrap();

        assert!(is_systemd_unit_installed(&config_home, SERVER_UNIT, false));
        assert!(!is_systemd_unit_installed(&config_home, TRAY_UNIT, false));
    }
}
