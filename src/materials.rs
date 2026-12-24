use std::path::PathBuf;

pub fn asset_directory() -> PathBuf {
    let executable = std::env::current_exe().ok();
    executable
        .as_deref()
        .and_then(|path| path.parent())
        .into_iter()
        .flat_map(std::path::Path::ancestors)
        .map(|directory| directory.join("assets"))
        .find(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets"))
}
