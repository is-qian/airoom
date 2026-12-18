use std::env;
use std::path::PathBuf;

include!("../scripts/embed_ui.rs");

fn main() {
    println!("cargo:rerun-if-changed=../scripts/embed_ui.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("../ui/dist");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    generate_embedded_ui(&dist_dir, &out_dir);

    println!("cargo:rustc-check-cfg=cfg(airoom_ssh_bundle)");
    println!("cargo:rerun-if-env-changed=AIROOM_SSH_SERVER");
    if let Ok(server) = env::var("AIROOM_SSH_SERVER") {
        println!("cargo:rerun-if-changed={server}");
        println!("cargo:rustc-cfg=airoom_ssh_bundle");
    }
    tauri_build::build();
}
