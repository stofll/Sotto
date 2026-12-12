use std::path::{Path, PathBuf};

pub(crate) fn data_dir_in(dir: &Path) -> Option<PathBuf> {
    dir.join("portable.flag")
        .is_file()
        .then(|| dir.join("data"))
}

/// The marker travels with the application; no machine-specific absolute paths.
pub fn data_dir() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    data_dir_in(std::env::current_exe().ok()?.parent()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_marker_selects_adjacent_data_directory() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(data_dir_in(dir.path()), None);
        std::fs::write(dir.path().join("portable.flag"), "").unwrap();
        assert_eq!(data_dir_in(dir.path()), Some(dir.path().join("data")));
    }
}
