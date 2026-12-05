use std::path::PathBuf;

fn base_dir() -> Result<PathBuf, String> {
    let (variable, suffix) = if cfg!(windows) {
        ("APPDATA", "crossglide")
    } else {
        ("HOME", ".config/crossglide")
    };
    std::env::var_os(variable)
        .map(|dir| PathBuf::from(dir).join(suffix))
        .ok_or_else(|| format!("the {variable} environment variable is not set"))
}

pub fn config_file() -> Result<PathBuf, String> {
    Ok(base_dir()?.join("config.toml"))
}

pub fn log_file() -> Result<PathBuf, String> {
    Ok(base_dir()?.join("crossglide.log"))
}

#[cfg(any(windows, target_os = "macos"))]
pub fn install_dir() -> Result<PathBuf, String> {
    let (variable, suffix) = if cfg!(windows) {
        ("LOCALAPPDATA", "crossglide")
    } else {
        ("HOME", "Library/Application Support/crossglide")
    };
    std::env::var_os(variable)
        .map(|dir| PathBuf::from(dir).join(suffix))
        .ok_or_else(|| format!("the {variable} environment variable is not set"))
}
