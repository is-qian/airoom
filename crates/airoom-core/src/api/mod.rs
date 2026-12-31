//! Transport-independent API.
//!
//! Every client (desktop window over Tauri IPC, desktop SSH window over a Unix
//! socket tunnel, browser over TCP HTTP) reaches the backend through
//! [`dispatch`]. Transports only parse their wire format, authenticate, and
//! report the [`Origin`] of the call.

mod capabilities;
mod remote_access;
mod routes;

pub use capabilities::capabilities;
pub use remote_access::RemoteAccess;

use crate::error::AiRoomError;
use crate::runtime::AppRuntime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// Largest accepted request body, shared by every transport.
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

/// Where a request came from. Decides what the caller may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// The main desktop window, in the same process as the runtime.
    Local,
    /// A desktop SSH window through the private Unix socket of `ssh-serve`.
    Ssh,
    /// A browser or script over TCP with a valid access token.
    Remote,
}

impl Origin {
    /// Whether the caller sits on the same machine as the runtime and can use
    /// host-only operations (host paths, remote access admin, local-only plugin
    /// capabilities).
    pub fn local(self) -> bool {
        self == Origin::Local
    }

    pub fn require_local(self) -> crate::error::Result<()> {
        if self.local() {
            Ok(())
        } else {
            Err(AiRoomError::Permission(
                "Requires the local desktop app".into(),
            ))
        }
    }
}

/// Everything a route needs besides the request itself.
#[derive(Clone)]
pub struct ApiContext {
    pub runtime: Arc<AppRuntime>,
    pub startup_workspace_id: Option<String>,
    /// Only the desktop process can manage its remote access server.
    pub remote_access: Option<Arc<RemoteAccess>>,
    pub origin: Origin,
}

pub struct ApiRequest<'a> {
    pub method: &'a str,
    /// Path without the query string, still percent-encoded.
    pub path: &'a str,
    pub query: HashMap<String, String>,
    pub body: &'a [u8],
}

impl<'a> ApiRequest<'a> {
    /// Build a request from a raw target such as `/api/x?y=1`.
    pub fn from_target(method: &'a str, target: &'a str, body: &'a [u8]) -> Self {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        Self {
            method,
            path,
            query: parse_query(query),
            body,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
}

impl ApiResponse {
    pub fn ok(body: Value) -> Self {
        Self { status: 200, body }
    }

    pub fn error(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            body: json!({ "error": message.into(), "code": code }),
        }
    }

    pub fn unauthorized() -> Self {
        Self::error(401, "unauthorized", "Unauthorized")
    }

    pub fn payload_too_large() -> Self {
        Self::error(413, "payload_too_large", "Request body too large")
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// The single mapping from backend errors to API errors.
impl From<AiRoomError> for ApiResponse {
    fn from(err: AiRoomError) -> Self {
        match err {
            AiRoomError::NotFound(msg) => Self::error(404, "not_found", msg),
            AiRoomError::InvalidInput(msg) => Self::error(400, "invalid_input", msg),
            AiRoomError::Permission(msg) => Self::error(403, "permission", msg),
            other => Self::error(500, "internal", other.to_string()),
        }
    }
}

/// Route one request. Never fails: errors become JSON error responses.
pub async fn dispatch(ctx: &ApiContext, req: ApiRequest<'_>) -> ApiResponse {
    if req.body.len() > MAX_BODY_BYTES {
        return ApiResponse::payload_too_large();
    }
    match routes::route(ctx, &req).await {
        Ok((status, body)) => ApiResponse { status, body },
        Err(err) => err.into(),
    }
}

pub(crate) fn parse_json_body<T: for<'de> Deserialize<'de>>(body: &[u8]) -> crate::error::Result<T> {
    serde_json::from_slice(body)
        .map_err(|e| AiRoomError::InvalidInput(format!("Invalid JSON body: {e}")))
}

pub(crate) fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
