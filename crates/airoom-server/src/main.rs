use airoom_core::web::{run_headless_serve, AssetLookup};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/embedded_ui.rs"));

#[derive(Parser, Debug)]
#[command(
    name = "airoom-server",
    about = "Headless airoom HTTP + SSE server (no desktop/Tauri/GTK dependencies)",
    args_conflicts_with_subcommands = true
)]
struct ServerCli {
    #[command(subcommand)]
    command: Option<ServerSubcommand>,
    /// Project directory to open (defaults to current working directory)
    path: Option<PathBuf>,
    /// Listen address, e.g. 127.0.0.1:8765 or 0.0.0.0:8765
    #[arg(long, default_value = "127.0.0.1:8765")]
    listen: String,
    /// Optional access token (defaults to saved config token or generated random token)
    #[arg(long)]
    token: Option<String>,
}

#[derive(Subcommand, Debug)]
enum ServerSubcommand {
    /// Serve the desktop SSH client on a private Unix socket
    #[cfg(unix)]
    SshServe,
    /// Compatibility alias: start headless HTTP + SSE server
    Serve {
        /// Project directory to open (defaults to current working directory)
        path: Option<PathBuf>,
        /// Listen address, e.g. 127.0.0.1:8765 or 0.0.0.0:8765
        #[arg(long, default_value = "127.0.0.1:8765")]
        listen: String,
        /// Optional access token (defaults to saved config token or generated random token)
        #[arg(long)]
        token: Option<String>,
    },
}

fn embedded_asset_lookup() -> AssetLookup {
    Arc::new(|path: &str| lookup_embedded_ui(path))
}

fn main() {
    let args = ServerCli::parse();
    let (path, listen, token) = match args.command {
        #[cfg(unix)]
        Some(ServerSubcommand::SshServe) => {
            if let Err(err) = airoom_core::web::run_ssh_server() {
                eprintln!("SSH service failed: {err}");
                std::process::exit(1);
            }
            return;
        }
        Some(ServerSubcommand::Serve {
            path,
            listen,
            token,
        }) => (path, listen, token),
        None => (args.path, args.listen, args.token),
    };

    if let Err(err) = run_headless_serve(
        path,
        &listen,
        token,
        embedded_asset_lookup(),
        "airoom-server",
    ) {
        eprintln!("Failed to start airoom-server: {err}");
        std::process::exit(1);
    }
}
