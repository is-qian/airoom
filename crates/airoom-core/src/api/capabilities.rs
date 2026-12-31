use super::{ApiContext, Origin};
use serde_json::{json, Value};

/// External tools found on the host PATH.
pub(crate) fn host_tools() -> Vec<&'static str> {
    let paths = std::env::var_os("PATH").unwrap_or_default();
    ["codex", "claude", "agy", "git"]
        .into_iter()
        .filter(|name| {
            std::env::split_paths(&paths).any(|dir| is_executable(&dir.join(name)))
        })
        .collect()
}

#[cfg(unix)]
fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &std::path::Path) -> bool {
    path.with_extension("exe").is_file() || path.is_file()
}

/// What the host can do for this caller. Clients decide what to show from
/// this instead of guessing from the kind of window they run in.
pub fn capabilities(ctx: &ApiContext) -> Value {
    let origin = ctx.origin;
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "binary": ctx.runtime.binary_kind(),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "origin": origin,
        "tools": host_tools(),
        "features": {
            "serialMonitor": ctx.runtime.serial_monitor_supported(),
            "selfUpdate": origin != Origin::Ssh,
            "remoteAccessAdmin": origin.local() && ctx.remote_access.is_some(),
            "importHostPaths": origin.local(),
        },
    })
}
