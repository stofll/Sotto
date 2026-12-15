use std::path::{Path, PathBuf};

pub(crate) fn data_dir_in(dir: &Path) -> Option<PathBuf> {
    dir.join("portable.flag")
        .is_file()
        .then(|| dir.join("data"))
}

/// The marker travels with the application; no machine-specific absolute paths.
pub fn data_dir() -> Option<PathBuf> {
    data_dir_for(std::env::current_exe)
}

fn data_dir_for(current_exe: impl FnOnce() -> std::io::Result<PathBuf>) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    data_dir_in(current_exe().ok()?.parent()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_uses_the_marker_beside_the_executable() {
        let dir = tempfile::tempdir().unwrap();
        let executable = || Ok(dir.path().join("Sotto.exe"));
        std::fs::write(dir.path().join("portable.flag"), "").unwrap();
        #[cfg(windows)]
        assert_eq!(data_dir_for(executable), Some(dir.path().join("data")));
        #[cfg(not(windows))]
        assert_eq!(data_dir_for(executable), None);
    }

    #[test]
    fn portable_marker_selects_adjacent_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(data_dir_in(dir.path()), None);
        std::fs::write(dir.path().join("portable.flag"), "").unwrap();
        assert_eq!(data_dir_in(dir.path()), Some(dir.path().join("data")));
    }
}
