use super::*;
use std::fs::{self, File, Permissions};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt};
use tokio::net::UnixListener;

pub(super) fn server_info() -> Value {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    let tools = ["codex", "claude", "agy", "git"]
        .into_iter()
        .filter(|name| {
            std::env::split_paths(&paths).any(|dir| {
                dir.join(name)
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            })
        })
        .collect::<Vec<_>>();
    json!({ "version": env!("CARGO_PKG_VERSION"), "tools": tools })
}

pub fn run_ssh_server() -> Result<()> {
    let runtime = Arc::new(AppRuntime::new()?.with_binary_kind("airoom-server"));
    let dir = runtime.global_dir().join("ssh");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if dir.symlink_metadata()?.file_type().is_symlink() {
        return Err(AiRoomError::Other("Unsafe SSH service directory".into()));
    }
    fs::set_permissions(&dir, Permissions::from_mode(0o700))?;
    let lock = File::options()
        .create(true)
        .append(true)
        .open(dir.join("service.lock"))?;
    if let Err(err) = lock.try_lock() {
        return match err {
            std::fs::TryLockError::WouldBlock => Ok(()),
            std::fs::TryLockError::Error(e) => Err(e.into()),
        };
    }
    let socket = dir.join("server.sock");
    if socket
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        fs::remove_file(&socket)?;
    }
    tokio::runtime::Runtime::new()?.block_on(async {
        let listener = UnixListener::bind(&socket)?;
        fs::set_permissions(&socket, Permissions::from_mode(0o600))?;
        runtime.start_connectors();
        let cancel = CancellationToken::new();
        let shutdown = wait_for_shutdown_signal();
        tokio::pin!(shutdown);
        loop {
            let (stream, _) = tokio::select! {
                _ = &mut shutdown => break,
                accepted = listener.accept() => accepted?,
            };
            let rt = runtime.clone();
            let stop = cancel.clone();
            tokio::spawn(async move {
                // Only the SSH account can access this socket. Never expose it over TCP.
                let _ = handle_connection(stream, rt, None, None, Arc::new(|_| None), stop).await;
            });
        }
        cancel.cancel();
        fs::remove_file(socket)?;
        Ok(())
    })
}
