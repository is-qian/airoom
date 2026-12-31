//! Single-instance local backend daemon lock and Unix socket listeners.
//!
//! At most one `AppRuntime` owns a given `~/.airoom` directory at a time. The
//! owner acquires `~/.airoom/run/daemon.lock` and serves:
//! - `~/.airoom/run/daemon.sock` (`Origin::Local`, mode `0600` inside `0700`
//!   dir) for the desktop shell to attach without spawning a second runtime;
//! - `~/.airoom/ssh/server.sock` (`Origin::Ssh`, mode `0600` inside `0700`
//!   dir, guarded by `ssh/service.lock`) for remote SSH clients.

use super::{handle_connection, ConnectionAuth};
use crate::api::RemoteAccess;
use crate::error::{AiRoomError, Result};
use crate::runtime::AppRuntime;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, Permissions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::net::{UnixListener, UnixStream};
use tokio_util::sync::CancellationToken;

/// Metadata written to `run/daemon.lock` by the active backend owner.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonInfo {
    pub pid: u32,
    pub binary: String,
    pub version: String,
    pub mode: String,
}

/// Result of attempting to become the single backend owner for a `global_dir`.
pub enum LockAttempt {
    /// This process now exclusively owns `run/daemon.lock`.
    Acquired(DaemonLock),
    /// Another live process currently owns `run/daemon.lock`.
    Held(Option<DaemonInfo>),
}

/// Exclusive advisory lock on `<global_dir>/run/daemon.lock`.
pub struct DaemonLock {
    _file: File,
    global_dir: PathBuf,
}

impl DaemonLock {
    pub fn global_dir(&self) -> &Path {
        &self.global_dir
    }
}

pub fn daemon_dir(global_dir: &Path) -> PathBuf {
    global_dir.join("run")
}

pub fn daemon_lock_path(global_dir: &Path) -> PathBuf {
    daemon_dir(global_dir).join("daemon.lock")
}

pub fn daemon_socket_path(global_dir: &Path) -> PathBuf {
    daemon_dir(global_dir).join("daemon.sock")
}

pub fn ssh_dir(global_dir: &Path) -> PathBuf {
    global_dir.join("ssh")
}

pub fn ssh_lock_path(global_dir: &Path) -> PathBuf {
    ssh_dir(global_dir).join("service.lock")
}

pub fn ssh_socket_path(global_dir: &Path) -> PathBuf {
    ssh_dir(global_dir).join("server.sock")
}

pub fn ensure_private_dir(dir: &Path, label: &str) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    if dir.symlink_metadata()?.file_type().is_symlink() {
        return Err(AiRoomError::Other(format!(
            "Unsafe {label} directory (symlink): {}",
            dir.display()
        )));
    }
    fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    Ok(())
}

/// Try to become the single backend owner for `global_dir`. Never blocks.
pub fn try_acquire_daemon_lock(
    global_dir: &Path,
    binary: &str,
    mode: &str,
) -> Result<LockAttempt> {
    let dir = daemon_dir(global_dir);
    ensure_private_dir(&dir, "daemon runtime")?;
    let lock_path = daemon_lock_path(global_dir);
    let mut file = File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    match file.try_lock() {
        Ok(()) => {
            let info = DaemonInfo {
                pid: std::process::id(),
                binary: binary.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                mode: mode.to_string(),
            };
            let _ = file.set_len(0);
            let _ = file.seek(SeekFrom::Start(0));
            if let Ok(bytes) = serde_json::to_vec(&info) {
                let _ = file.write_all(&bytes);
                let _ = file.flush();
            }
            Ok(LockAttempt::Acquired(DaemonLock {
                _file: file,
                global_dir: global_dir.to_path_buf(),
            }))
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            let info = read_daemon_info(&mut file);
            Ok(LockAttempt::Held(info))
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Try to acquire `<global_dir>/ssh/service.lock` without blocking.
/// Returns `Ok(None)` when held by another process (such as a legacy `ssh-serve`).
pub fn try_acquire_ssh_lock(global_dir: &Path) -> Result<Option<File>> {
    let dir = ssh_dir(global_dir);
    ensure_private_dir(&dir, "SSH service")?;
    let lock = File::options()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(ssh_lock_path(global_dir))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

fn read_daemon_info(file: &mut File) -> Option<DaemonInfo> {
    let _ = file.seek(SeekFrom::Start(0));
    let mut raw = String::new();
    file.read_to_string(&mut raw).ok()?;
    serde_json::from_str(raw.trim()).ok()
}

pub fn format_holder(info: Option<&DaemonInfo>, global_dir: &Path) -> String {
    let sock = daemon_socket_path(global_dir);
    match info {
        Some(info) => format!(
            "pid {}, {} {} mode, version {}, socket {}",
            info.pid,
            info.binary,
            info.mode,
            info.version,
            sock.display()
        ),
        None => format!("socket {}", sock.display()),
    }
}

fn verify_peer_uid(stream: &UnixStream) -> bool {
    let my_uid = unsafe { libc::geteuid() as u32 };
    stream.peer_cred().is_ok_and(|cred| cred.uid() == my_uid)
}

fn bind_private_socket(socket: &Path) -> Result<UnixListener> {
    if socket
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        fs::remove_file(socket)?;
    }
    let listener = UnixListener::bind(socket).map_err(|e| {
        AiRoomError::Other(format!(
            "Failed to bind Unix socket '{}': {e}",
            socket.display()
        ))
    })?;
    fs::set_permissions(socket, Permissions::from_mode(0o600))?;
    Ok(listener)
}

struct OwnedLocks {
    _daemon: DaemonLock,
    _ssh: Option<File>,
}

/// Active local + SSH Unix socket servers tied to a single `AppRuntime`.
pub struct DaemonHost {
    cancel: CancellationToken,
    tasks: tokio::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    local_socket: PathBuf,
    ssh_socket: Option<PathBuf>,
    locks: Mutex<Option<OwnedLocks>>,
}

impl DaemonHost {
    /// Start serving `<global_dir>/run/daemon.sock` (`Origin::Local`) and,
    /// when `ssh/service.lock` is available, `<global_dir>/ssh/server.sock`
    /// (`Origin::Ssh`). Must be called within a Tokio runtime context.
    pub fn start(
        lock: DaemonLock,
        runtime: Arc<AppRuntime>,
        startup_workspace_id: Option<String>,
        remote_access: Option<Arc<RemoteAccess>>,
        ssh_lock: Option<File>,
    ) -> Result<Self> {
        let global_dir = lock.global_dir().to_path_buf();
        ensure_private_dir(&daemon_dir(&global_dir), "daemon runtime")?;
        let local_socket = daemon_socket_path(&global_dir);
        let local_listener = bind_private_socket(&local_socket)?;

        let acquired_ssh_lock = match ssh_lock {
            Some(file) => Some(file),
            None => try_acquire_ssh_lock(&global_dir)?,
        };
        let (ssh_listener, ssh_socket) = if acquired_ssh_lock.is_some() {
            let sock = ssh_socket_path(&global_dir);
            let listener = bind_private_socket(&sock)?;
            (Some(listener), Some(sock))
        } else {
            eprintln!(
                "airoom: {} is held by another ssh-serve process; continuing without SSH socket",
                ssh_lock_path(&global_dir).display()
            );
            (None, None)
        };

        let cancel = CancellationToken::new();
        let mut tasks = Vec::new();

        {
            let rt = Arc::clone(&runtime);
            let startup_ws = startup_workspace_id;
            let remote = remote_access;
            let loop_cancel = cancel.clone();
            tasks.push(tokio::spawn(async move {
                loop {
                    let accepted = tokio::select! {
                        _ = loop_cancel.cancelled() => break,
                        res = local_listener.accept() => res,
                    };
                    let Ok((stream, _)) = accepted else {
                        continue;
                    };
                    if !verify_peer_uid(&stream) {
                        continue;
                    }
                    let rt = Arc::clone(&rt);
                    let startup_ws = startup_ws.clone();
                    let remote = remote.clone();
                    let conn_cancel = loop_cancel.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(
                            stream,
                            rt,
                            ConnectionAuth::LocalSocket,
                            startup_ws,
                            remote,
                            Arc::new(|_| None),
                            conn_cancel,
                        )
                        .await;
                    });
                }
            }));
        }

        if let Some(ssh_listener) = ssh_listener {
            let rt = Arc::clone(&runtime);
            let loop_cancel = cancel.clone();
            tasks.push(tokio::spawn(async move {
                loop {
                    let accepted = tokio::select! {
                        _ = loop_cancel.cancelled() => break,
                        res = ssh_listener.accept() => res,
                    };
                    let Ok((stream, _)) = accepted else {
                        continue;
                    };
                    if !verify_peer_uid(&stream) {
                        continue;
                    }
                    let rt = Arc::clone(&rt);
                    let conn_cancel = loop_cancel.clone();
                    tokio::spawn(async move {
                        // Only the SSH account can access this socket. Never expose it over TCP.
                        let _ = handle_connection(
                            stream,
                            rt,
                            ConnectionAuth::SshSocket,
                            None,
                            None,
                            Arc::new(|_| None),
                            conn_cancel,
                        )
                        .await;
                    });
                }
            }));
        }

        Ok(Self {
            cancel,
            tasks: tokio::sync::Mutex::new(tasks),
            local_socket,
            ssh_socket,
            locks: Mutex::new(Some(OwnedLocks {
                _daemon: lock,
                _ssh: acquired_ssh_lock,
            })),
        })
    }

    pub fn local_socket_path(&self) -> &Path {
        &self.local_socket
    }

    pub fn ssh_socket_path(&self) -> Option<&Path> {
        self.ssh_socket.as_deref()
    }

    /// Stop accept loops, unlink owned sockets, and release locks before
    /// shutdown or exec-based restart.
    pub async fn stop_and_release(&self) {
        self.cancel.cancel();
        let handles: Vec<_> = {
            let mut guard = self.tasks.lock().await;
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.await;
        }
        self.unlink_and_unlock();
    }

    /// Synchronous best-effort cleanup (used on process exit / `Drop`).
    pub fn release_sync(&self) {
        self.cancel.cancel();
        self.unlink_and_unlock();
    }

    fn unlink_and_unlock(&self) {
        let owned = self.locks.lock().ok().and_then(|mut g| g.take());
        if let Some(_locks) = owned {
            let _ = fs::remove_file(&self.local_socket);
            if let Some(ssh) = &self.ssh_socket {
                let _ = fs::remove_file(ssh);
            }
            // `_locks` is dropped here, strictly after sockets are removed.
        }
    }
}

impl Drop for DaemonHost {
    fn drop(&mut self) {
        self.release_sync();
    }
}
