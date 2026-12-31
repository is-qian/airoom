use crate::error::Result;
use crate::models::RemoteServerStatus;
use crate::runtime::AppRuntime;
use crate::web::{generate_remote_token, start_web_server, AssetLookup, WebServerHandle};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tokio::sync::Mutex;

const DEFAULT_BIND: &str = "127.0.0.1:8765";

/// The browser remote access server that the desktop app can turn on and off.
pub struct RemoteAccess {
    runtime: Arc<AppRuntime>,
    startup_workspace_id: Option<String>,
    assets: AssetLookup,
    server: Mutex<Option<WebServerHandle>>,
}

impl RemoteAccess {
    pub fn new(
        runtime: Arc<AppRuntime>,
        startup_workspace_id: Option<String>,
        assets: AssetLookup,
    ) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            startup_workspace_id,
            assets,
            server: Mutex::new(None),
        })
    }

    pub async fn status(&self) -> Result<RemoteServerStatus> {
        if let Some(handle) = self.server.lock().await.as_ref() {
            return Ok(handle.status.clone());
        }
        let cfg = self.runtime.get_global_config()?;
        Ok(RemoteServerStatus {
            running: false,
            enabled: cfg.remote_access.enabled,
            bind_addr: cfg.remote_access.bind_addr,
            token: cfg.remote_access.token,
            urls: Vec::new(),
        })
    }

    /// Save the settings and start, restart or stop the server to match them.
    pub async fn configure(
        &self,
        enabled: bool,
        bind_addr: &str,
        token: Option<String>,
        regenerate_token: bool,
    ) -> Result<RemoteServerStatus> {
        let mut cfg = self.runtime.get_global_config()?;
        let mut guard = self.server.lock().await;
        let bind = match bind_addr.trim() {
            "" => DEFAULT_BIND.to_string(),
            s => s.to_string(),
        };
        let token = if regenerate_token {
            generate_remote_token()
        } else if let Some(t) = token.filter(|s| !s.trim().is_empty()) {
            t.trim().to_string()
        } else if !cfg.remote_access.token.trim().is_empty() {
            cfg.remote_access.token.trim().to_string()
        } else {
            generate_remote_token()
        };

        cfg.remote_access.enabled = enabled;
        cfg.remote_access.bind_addr = bind.clone();
        cfg.remote_access.token = token.clone();

        if enabled {
            if let Some(existing) = guard.as_ref() {
                if existing.status.bind_addr == bind && existing.status.token == token {
                    self.runtime.save_global_config(cfg)?;
                    return Ok(existing.status.clone());
                }
            }
        }
        if let Some(prev) = guard.take() {
            prev.stop_and_wait().await;
        }
        self.runtime.save_global_config(cfg)?;
        if !enabled {
            return Ok(RemoteServerStatus {
                running: false,
                enabled: false,
                bind_addr: bind,
                token,
                urls: Vec::new(),
            });
        }
        let handle = self.start(&bind, token).await?;
        let status = handle.status.clone();
        *guard = Some(handle);
        Ok(status)
    }

    /// Start the server immediately on the given address and token. Used by
    /// headless `serve` mode so the active TCP listener is managed through
    /// the same `RemoteAccess` handle as the desktop app.
    pub async fn start_on(
        &self,
        bind_addr: &str,
        token: String,
    ) -> Result<RemoteServerStatus> {
        let mut guard = self.server.lock().await;
        if let Some(prev) = guard.take() {
            prev.stop_and_wait().await;
        }
        let handle = self.start(bind_addr, token).await?;
        let status = handle.status.clone();
        *guard = Some(handle);
        Ok(status)
    }

    /// Start the server at launch if the saved settings ask for it.
    pub async fn start_from_config(&self) -> Result<()> {
        let mut cfg = self.runtime.get_global_config()?;
        if !cfg.remote_access.enabled {
            return Ok(());
        }
        if cfg.remote_access.token.trim().is_empty() {
            cfg.remote_access.token = generate_remote_token();
            self.runtime.save_global_config(cfg.clone())?;
        }
        let mut guard = self.server.lock().await;
        if guard.is_none() {
            *guard = Some(
                self.start(&cfg.remote_access.bind_addr, cfg.remote_access.token)
                    .await?,
            );
        }
        Ok(())
    }

    /// Stop the server and wait until it no longer accepts connections.
    pub async fn stop(&self) {
        if let Some(srv) = self.server.lock().await.take() {
            srv.stop_and_wait().await;
        }
    }

    // Boxed: the server's connections call back into `dispatch`, which can
    // reach this method again. The type cycle would otherwise hide `Send`.
    fn start<'a>(
        &'a self,
        bind: &'a str,
        token: String,
    ) -> Pin<Box<dyn Future<Output = Result<WebServerHandle>> + Send + 'a>> {
        Box::pin(start_web_server(
            Arc::clone(&self.runtime),
            bind,
            token,
            self.startup_workspace_id.clone(),
            Arc::clone(&self.assets),
        ))
    }
}
