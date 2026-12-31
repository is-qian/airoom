//! Command-line arguments shared by the `airoom` and `airoom-server` binaries.

use crate::error::Result;
use crate::web::{run_headless_serve, AssetLookup};
use std::path::PathBuf;

/// Arguments of the headless HTTP + SSE server for browser remote access.
#[derive(clap::Args, Debug, Clone)]
pub struct ServeArgs {
    /// Project directory to open (defaults to current working directory)
    pub path: Option<PathBuf>,
    /// Listen address, e.g. 127.0.0.1:8765 or 0.0.0.0:8765
    #[arg(long, default_value = "127.0.0.1:8765")]
    pub listen: String,
    /// Optional access token (defaults to saved config token or generated random token)
    #[arg(long)]
    pub token: Option<String>,
}

impl ServeArgs {
    pub fn run(self, assets: AssetLookup, binary_kind: &str) -> Result<()> {
        run_headless_serve(self.path, &self.listen, self.token, assets, binary_kind)
    }
}
