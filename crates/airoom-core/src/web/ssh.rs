use super::*;
use crate::api::RemoteAccess;
use crate::config::ConfigStore;
use crate::web::daemon::{
    format_holder, ssh_socket_path, try_acquire_daemon_lock, try_acquire_ssh_lock, DaemonHost,
    LockAttempt,
};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::sync::Notify;

/// Start or attach to the single host daemon and ensure `~/.airoom/ssh/server.sock`
/// is serving `Origin::Ssh`.
///
/// If another airoom backend (`airoom-server`, desktop `airoom`, or an earlier
/// `ssh-serve`) is already running for this user, this verifies that the SSH
/// socket is reachable and exits cleanly without spawning a duplicate runtime.
pub fn run_ssh_server(assets: AssetLookup) -> Result<()> {
    let global_dir = ConfigStore::default_global_dir()?;
    let ssh_sock = ssh_socket_path(&global_dir);

    let daemon_lock = loop {
        match try_acquire_daemon_lock(&global_dir, "airoom-server", "ssh")? {
            LockAttempt::Acquired(lock) => break lock,
            LockAttempt::Held(info) => {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    if UnixStream::connect(&ssh_sock).is_ok() {
                        return Ok(());
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                    if let LockAttempt::Acquired(lock) =
                        try_acquire_daemon_lock(&global_dir, "airoom-server", "ssh")?
                    {
                        // Owner exited while we waited; take over cleanly.
                        return run_ssh_daemon(lock, assets);
                    }
                }
                if UnixStream::connect(&ssh_sock).is_ok() {
                    return Ok(());
                }
                return Err(AiRoomError::Other(format!(
                    "Another airoom backend is running ({}), but SSH socket '{}' is unavailable",
                    format_holder(info.as_ref(), &global_dir),
                    ssh_sock.display()
                )));
            }
        }
    };

    run_ssh_daemon(daemon_lock, assets)
}

fn run_ssh_daemon(daemon_lock: daemon::DaemonLock, assets: AssetLookup) -> Result<()> {
    let Some(ssh_lock) = try_acquire_ssh_lock(daemon_lock.global_dir())? else {
        // A legacy ssh-serve process holds ssh/service.lock; leave it in place.
        return Ok(());
    };

    let runtime = Arc::new(AppRuntime::new()?.with_binary_kind("airoom-server"));
    let restart_flag = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    {
        let flag = Arc::clone(&restart_flag);
        let notify = Arc::clone(&shutdown_notify);
        runtime.set_restart_handler(Arc::new(move || {
            flag.store(true, Ordering::SeqCst);
            notify.notify_one();
        }));
    }
    {
        let notify = Arc::clone(&shutdown_notify);
        runtime.set_shutdown_handler(Arc::new(move || {
            notify.notify_one();
        }));
    }

    // Do not auto-open TCP in SSH-only mode, but allow an attached local
    // desktop window to inspect or enable remote access on this same daemon.
    let remote = RemoteAccess::new(Arc::clone(&runtime), None, assets);

    let rt = tokio::runtime::Runtime::new()?;
    rt.block_on(async {
        runtime.start_connectors();
        let daemon_host = DaemonHost::start(
            daemon_lock,
            Arc::clone(&runtime),
            None,
            Some(Arc::clone(&remote)),
            Some(ssh_lock),
        )?;
        daemon::notify_systemd("READY=1");

        tokio::select! {
            _ = wait_for_shutdown_signal() => {}
            _ = shutdown_notify.notified() => {}
        }

        daemon::notify_systemd("STOPPING=1");
        remote.stop().await;
        daemon_host.stop_accepting().await;
        runtime.shutdown_graceful().await;
        daemon_host.stop_and_release().await;
        Ok::<(), AiRoomError>(())
    })?;
    drop(rt);

    if restart_flag.load(Ordering::SeqCst) {
        reexec_current_binary()?;
    }
    Ok(())
}
