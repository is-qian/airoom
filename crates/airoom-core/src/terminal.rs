use crate::error::{AiRoomError, Result};
use crate::models::{RuntimeEvent, TerminalStatus};
use dashmap::DashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

const MAX_RECENT_OUTPUT_BYTES: usize = 64 * 1024;

struct TerminalSession {
    workspace_id: String,
    shell: String,
    cwd: String,
    running: AtomicBool,
    recent_output: Mutex<String>,
    writer: Mutex<Option<std::fs::File>>,
    #[cfg(unix)]
    master_fd: Mutex<Option<std::os::fd::RawFd>>,
    child: Mutex<Option<std::process::Child>>,
}

impl TerminalSession {
    fn snapshot(&self) -> TerminalStatus {
        TerminalStatus {
            workspace_id: self.workspace_id.clone(),
            running: self.running.load(Ordering::Relaxed),
            shell: self.shell.clone(),
            cwd: self.cwd.clone(),
            recent_output: self.recent_output.lock().unwrap().clone(),
        }
    }

    fn append_output(&self, chunk: &str) {
        let mut buf = self.recent_output.lock().unwrap();
        buf.push_str(chunk);
        if buf.len() > MAX_RECENT_OUTPUT_BYTES {
            let mut cut = buf.len() - MAX_RECENT_OUTPUT_BYTES;
            while cut < buf.len() && !buf.is_char_boundary(cut) {
                cut += 1;
            }
            buf.drain(..cut);
        }
    }

    fn terminate(&self) {
        self.running.store(false, Ordering::Relaxed);
        if let Ok(mut w) = self.writer.lock() {
            *w = None;
        }
        #[cfg(unix)]
        if let Ok(mut fd_guard) = self.master_fd.lock() {
            *fd_guard = None;
        }
        if let Ok(mut c_guard) = self.child.lock() {
            if let Some(mut child) = c_guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        self.terminate();
    }
}

pub struct TerminalManager {
    sessions: DashMap<String, Arc<TerminalSession>>,
    event_tx: broadcast::Sender<RuntimeEvent>,
}

impl TerminalManager {
    pub fn new(event_tx: broadcast::Sender<RuntimeEvent>) -> Self {
        Self {
            sessions: DashMap::new(),
            event_tx,
        }
    }

    pub fn status_for_workspace(&self, workspace_id: &str, cwd: &Path) -> TerminalStatus {
        if let Some(sess) = self.sessions.get(workspace_id) {
            return sess.snapshot();
        }
        TerminalStatus {
            workspace_id: workspace_id.to_string(),
            running: false,
            shell: resolve_shell_name(),
            cwd: cwd.to_string_lossy().to_string(),
            recent_output: String::new(),
        }
    }

    pub fn start_session(
        &self,
        workspace_id: &str,
        cwd: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<TerminalStatus> {
        if let Some(existing) = self.sessions.get(workspace_id) {
            if existing.running.load(Ordering::Relaxed) {
                let _ = self.resize_session(workspace_id, cols, rows);
                return Ok(existing.snapshot());
            }
        }

        if let Some((_, prev)) = self.sessions.remove(workspace_id) {
            prev.terminate();
        }

        let shell = resolve_shell_name();
        let cwd_str = cwd.to_string_lossy().to_string();

        #[cfg(unix)]
        let sess = spawn_unix_pty_session(
            workspace_id,
            &shell,
            cwd,
            &cwd_str,
            cols,
            rows,
            self.event_tx.clone(),
        )?;

        #[cfg(not(unix))]
        let sess = spawn_fallback_pipe_session(
            workspace_id,
            &shell,
            cwd,
            &cwd_str,
            self.event_tx.clone(),
        )?;

        let status = sess.snapshot();
        self.sessions.insert(workspace_id.to_string(), sess);
        let _ = self.event_tx.send(RuntimeEvent::TerminalStatusChanged {
            status: status.clone(),
        });
        Ok(status)
    }

    pub fn write_input(&self, workspace_id: &str, data: &str) -> Result<()> {
        let sess = self
            .sessions
            .get(workspace_id)
            .ok_or_else(|| AiRoomError::InvalidInput("Project terminal is not running".into()))?;
        if !sess.running.load(Ordering::Relaxed) {
            return Err(AiRoomError::InvalidInput(
                "Project terminal is not running".into(),
            ));
        }
        let mut guard = sess.writer.lock().unwrap();
        let writer = guard
            .as_mut()
            .ok_or_else(|| AiRoomError::InvalidInput("Terminal input closed".into()))?;
        writer.write_all(data.as_bytes())?;
        writer.flush()?;
        Ok(())
    }

    pub fn resize_session(&self, workspace_id: &str, cols: u16, rows: u16) -> Result<()> {
        #[cfg(unix)]
        if let Some(sess) = self.sessions.get(workspace_id) {
            if let Some(raw_fd) = *sess.master_fd.lock().unwrap() {
                let ws = libc::winsize {
                    ws_row: rows.max(4),
                    ws_col: cols.max(10),
                    ws_xpixel: 0,
                    ws_ypixel: 0,
                };
                unsafe {
                    libc::ioctl(raw_fd, libc::TIOCSWINSZ, &ws);
                }
            }
        }
        #[cfg(not(unix))]
        let _ = (workspace_id, cols, rows);
        Ok(())
    }

    pub fn close_session(&self, workspace_id: &str, cwd: &Path) -> TerminalStatus {
        if let Some((_, sess)) = self.sessions.remove(workspace_id) {
            sess.terminate();
            let status = sess.snapshot();
            let _ = self.event_tx.send(RuntimeEvent::TerminalStatusChanged {
                status: status.clone(),
            });
            return status;
        }
        self.status_for_workspace(workspace_id, cwd)
    }
}

fn resolve_shell_name() -> String {
    #[cfg(unix)]
    {
        if let Ok(sh) = std::env::var("SHELL") {
            let trimmed = sh.trim();
            if !trimmed.is_empty() && Path::new(trimmed).exists() {
                return trimmed.to_string();
            }
        }
        if Path::new("/bin/bash").exists() {
            return "/bin/bash".to_string();
        }
        "/bin/sh".to_string()
    }
    #[cfg(not(unix))]
    {
        "cmd.exe".to_string()
    }
}

fn decode_utf8_stream(pending: &mut Vec<u8>, incoming: &[u8]) -> String {
    pending.extend_from_slice(incoming);
    match std::str::from_utf8(pending) {
        Ok(s) => {
            let out = s.to_string();
            pending.clear();
            out
        }
        Err(err) => {
            let valid_up_to = err.valid_up_to();
            let mut out = String::from_utf8_lossy(&pending[..valid_up_to]).to_string();
            if err.error_len().is_none() {
                let rest = pending[valid_up_to..].to_vec();
                *pending = rest;
            } else {
                // Replace malformed byte and continue decoding remaining bytes
                out.push('\u{FFFD}');
                let advance = valid_up_to + err.error_len().unwrap_or(1);
                let rest = pending.split_off(advance);
                *pending = rest;
                if !pending.is_empty() {
                    let tail = std::mem::take(pending);
                    out.push_str(&decode_utf8_stream(pending, &tail));
                }
            }
            out
        }
    }
}

#[cfg(unix)]
fn spawn_unix_pty_session(
    workspace_id: &str,
    shell: &str,
    cwd: &Path,
    cwd_str: &str,
    cols: u16,
    rows: u16,
    event_tx: broadcast::Sender<RuntimeEvent>,
) -> Result<Arc<TerminalSession>> {
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut master_fd: RawFd = -1;
    let mut slave_fd: RawFd = -1;
    let mut ws = libc::winsize {
        ws_row: rows.max(4),
        ws_col: cols.max(10),
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let ws_ptr: *mut libc::winsize = &mut ws;

    let rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            ws_ptr as _,
        )
    };
    if rc != 0 || master_fd < 0 || slave_fd < 0 {
        return Err(AiRoomError::Other("Failed to allocate PTY device".into()));
    }

    unsafe {
        libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave_fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }

    let master_file = unsafe { std::fs::File::from_raw_fd(master_fd) };
    let master_reader = master_file.try_clone()?;

    let slave_in_fd = unsafe { libc::dup(slave_fd) };
    let slave_out_fd = unsafe { libc::dup(slave_fd) };
    let slave_err_fd = unsafe { libc::dup(slave_fd) };
    if slave_in_fd < 0 || slave_out_fd < 0 || slave_err_fd < 0 {
        unsafe {
            if slave_in_fd >= 0 {
                libc::close(slave_in_fd);
            }
            if slave_out_fd >= 0 {
                libc::close(slave_out_fd);
            }
            if slave_err_fd >= 0 {
                libc::close(slave_err_fd);
            }
            libc::close(slave_fd);
        }
        return Err(AiRoomError::Other("Failed to duplicate PTY slave FD".into()));
    }

    let mut cmd = Command::new(shell);
    cmd.arg("-i")
        .current_dir(cwd)
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .stdin(unsafe { Stdio::from_raw_fd(slave_in_fd) })
        .stdout(unsafe { Stdio::from_raw_fd(slave_out_fd) })
        .stderr(unsafe { Stdio::from_raw_fd(slave_err_fd) });

    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }

    let child_res = cmd.spawn();
    // Parent closes original slave_fd regardless of spawn outcome
    unsafe {
        libc::close(slave_fd);
    }
    let child = child_res?;

    let raw_master_fd = master_file.as_raw_fd();
    let sess = Arc::new(TerminalSession {
        workspace_id: workspace_id.to_string(),
        shell: shell.to_string(),
        cwd: cwd_str.to_string(),
        running: AtomicBool::new(true),
        recent_output: Mutex::new(String::new()),
        writer: Mutex::new(Some(master_file)),
        master_fd: Mutex::new(Some(raw_master_fd)),
        child: Mutex::new(Some(child)),
    });

    spawn_reader_thread(Arc::clone(&sess), master_reader, event_tx);
    Ok(sess)
}

#[cfg(not(unix))]
fn spawn_fallback_pipe_session(
    workspace_id: &str,
    shell: &str,
    cwd: &Path,
    cwd_str: &str,
    event_tx: broadcast::Sender<RuntimeEvent>,
) -> Result<Arc<TerminalSession>> {
    use std::process::{Command, Stdio};

    let mut child = Command::new(shell)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take();
    let sess = Arc::new(TerminalSession {
        workspace_id: workspace_id.to_string(),
        shell: shell.to_string(),
        cwd: cwd_str.to_string(),
        running: AtomicBool::new(true),
        recent_output: Mutex::new(String::new()),
        writer: Mutex::new(None),
        child: Mutex::new(Some(child)),
    });
    if let Some(out) = stdout {
        spawn_reader_thread(Arc::clone(&sess), out, event_tx);
    }
    Ok(sess)
}

fn spawn_reader_thread<R: Read + Send + 'static>(
    sess: Arc<TerminalSession>,
    mut reader: R,
    event_tx: broadcast::Sender<RuntimeEvent>,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut pending_utf8 = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = decode_utf8_stream(&mut pending_utf8, &buf[..n]);
                    if !chunk.is_empty() {
                        sess.append_output(&chunk);
                        let _ = event_tx.send(RuntimeEvent::TerminalOutput {
                            workspace_id: sess.workspace_id.clone(),
                            data: chunk,
                        });
                    }
                }
                Err(err) => {
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
            }
        }
        sess.running.store(false, Ordering::Relaxed);
        if let Ok(mut w) = sess.writer.lock() {
            *w = None;
        }
        #[cfg(unix)]
        if let Ok(mut fd_guard) = sess.master_fd.lock() {
            *fd_guard = None;
        }
        if let Ok(mut c_guard) = sess.child.lock() {
            if let Some(mut child) = c_guard.take() {
                let _ = child.wait();
            }
        }
        let _ = event_tx.send(RuntimeEvent::TerminalStatusChanged {
            status: sess.snapshot(),
        });
    });
}
