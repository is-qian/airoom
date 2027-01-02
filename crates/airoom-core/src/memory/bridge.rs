//! Stdio <-> Unix socket bridge so CLI agents can reach the in-process memory
//! MCP server. Binaries opt in by calling [`run_mcp_bridge_if_requested`]
//! first thing in `main`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

pub const MCP_BRIDGE_FLAG: &str = "--airoom-mcp-bridge";
static BRIDGE_SUPPORTED: AtomicBool = AtomicBool::new(false);

/// Runs the bridge and exits when `argv[1]` is the bridge flag; otherwise
/// records that this executable can serve as the bridge and returns.
pub fn run_mcp_bridge_if_requested() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new(MCP_BRIDGE_FLAG)) {
        let code = match args.next() {
            Some(socket) => run(PathBuf::from(socket)),
            None => 2,
        };
        std::process::exit(code);
    }
    BRIDGE_SUPPORTED.store(true, Ordering::SeqCst);
}

/// The executable to launch as the bridge, if this process supports it.
/// `AIROOM_MCP_BRIDGE_EXE` overrides it (tests and development builds).
pub fn bridge_executable() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("AIROOM_MCP_BRIDGE_EXE").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    if !BRIDGE_SUPPORTED.load(Ordering::SeqCst) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    // After an in-place upgrade Linux reports "<path> (deleted)"; the new
    // binary at the original path supports the same flag.
    let raw = exe.to_string_lossy();
    let exe = match raw.strip_suffix(" (deleted)") {
        Some(path) => PathBuf::from(path),
        None => exe,
    };
    exe.is_file().then_some(exe)
}

#[cfg(unix)]
fn run(socket: PathBuf) -> i32 {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    let Ok(stream) = UnixStream::connect(&socket) else {
        eprintln!("airoom memory bridge: cannot connect to {}", socket.display());
        return 1;
    };
    let Ok(mut to_server) = stream.try_clone() else {
        return 1;
    };
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match stdin.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if to_server.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = to_server.shutdown(std::net::Shutdown::Write);
    });
    let mut from_server = stream;
    let mut stdout = std::io::stdout().lock();
    let mut buf = [0u8; 16 * 1024];
    loop {
        match from_server.read(&mut buf) {
            Ok(0) | Err(_) => return 0,
            Ok(n) => {
                if stdout.write_all(&buf[..n]).and_then(|_| stdout.flush()).is_err() {
                    return 0;
                }
            }
        }
    }
}

#[cfg(not(unix))]
fn run(_socket: PathBuf) -> i32 {
    eprintln!("airoom memory bridge is only available on Unix");
    1
}
