use std::env;
use std::path::PathBuf;

include!("../scripts/embed_ui.rs");

fn main() {
    println!("cargo:rerun-if-changed=../scripts/embed_ui.rs");
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("../ui/dist");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    generate_embedded_ui(&dist_dir, &out_dir);

    tauri_build::build();
}
