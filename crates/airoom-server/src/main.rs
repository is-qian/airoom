use airoom_core::cli::ServeArgs;
use airoom_core::web::AssetLookup;
use clap::{Parser, Subcommand};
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
    #[command(flatten)]
    serve: ServeArgs,
}

#[derive(Subcommand, Debug)]
enum ServerSubcommand {
    /// Serve the desktop SSH client on a private Unix socket
    #[cfg(unix)]
    SshServe,
    /// Compatibility alias: start headless HTTP + SSE server
    Serve(ServeArgs),
}

fn embedded_asset_lookup() -> AssetLookup {
    Arc::new(|path: &str| lookup_embedded_ui(path))
}

fn main() {
    airoom_core::memory::bridge::run_mcp_bridge_if_requested();
    let args = ServerCli::parse();
    let serve = match args.command {
        #[cfg(unix)]
        Some(ServerSubcommand::SshServe) => {
            if let Err(err) = airoom_core::web::run_ssh_server(embedded_asset_lookup()) {
                eprintln!("SSH service failed: {err}");
                std::process::exit(1);
            }
            return;
        }
        Some(ServerSubcommand::Serve(serve)) => serve,
        None => args.serve,
    };

    if let Err(err) = serve.run(embedded_asset_lookup(), "airoom-server") {
        eprintln!("Failed to start airoom-server: {err}");
        std::process::exit(1);
    }
}
