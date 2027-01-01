//! Shared input bounds for library administration. Hosts grant access separately.
#![forbid(unsafe_code)]
use std::path::Path;

pub const MAX_FOLDERS: usize = 64;
pub const MAX_PATH_BYTES: usize = 4096;

pub fn valid_folder(path: &str) -> bool {
    path.len() <= MAX_PATH_BYTES && !path.contains('\0') && Path::new(path).is_absolute()
}

pub fn folders(paths: &[String]) -> bool {
    paths.len() <= MAX_FOLDERS && paths.iter().all(|p| valid_folder(p))
}

pub fn scan(paths: &[String], unavailable: &[String], replace: bool) -> Result<(), &'static str> {
    if !folders(paths) || !folders(unavailable) {
        return Err(
            "folders must contain at most 64 absolute server paths of at most 4096 bytes without NUL",
        );
    }
    if replace && paths.is_empty() {
        return Err("replace requires at least one folder");
    }
    Ok(())
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
