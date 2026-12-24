use airoom_core::runtime::AppRuntime;
use std::{fs, path::PathBuf};

pub fn stage(rt: &AppRuntime, id: &str) -> PathBuf {
    let base = std::env::var_os("AIROOM_TEST_PLUGIN_DIR")
        .expect("Set AIROOM_TEST_PLUGIN_DIR to a signed plugin-catalog directory");
    let path = rt.global_dir().join("plugin-catalog").join(id);
    fs::create_dir_all(&path).unwrap();
    for entry in fs::read_dir(PathBuf::from(base).join(id)).unwrap() {
        let entry = entry.unwrap();
        assert!(entry.file_type().unwrap().is_file());
        fs::copy(entry.path(), path.join(entry.file_name())).unwrap();
    }
    path
}
pub fn install(rt: &AppRuntime, id: &str) {
    stage(rt, id);
    rt.plugins().manage(id, "install").unwrap();
}
