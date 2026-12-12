//! Expose the signed helper from an installed app without editing shell startup files.
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

fn helper(exe: &Path, home: &Path) -> Option<PathBuf> {
    let relative = Path::new("Sotto.app/Contents/MacOS/Sotto");
    // Never link to an image, a translocated application, or a build directory.
    [PathBuf::from("/Applications"), home.join("Applications")]
        .into_iter()
        .find(|root| root.join(relative) == exe)
        .map(|root| root.join("Sotto.app/Contents/Helpers/sotto"))
}

fn link_once(
    target: &Path,
    marker: &Path,
    system_bins: &[PathBuf],
    local_bin: &Path,
    search: impl Iterator<Item = PathBuf>,
) -> io::Result<()> {
    if marker.try_exists()? || !target.is_file() {
        return Ok(());
    }

    // Finder may have a shorter PATH than the user's shell. Check all candidates
    // before creating a link that could shadow an existing command.
    if let Some(parent) = marker.parent() {
        fs::create_dir_all(parent)?;
    }
    for dir in system_bins
        .iter()
        .cloned()
        .chain([local_bin.to_owned()])
        .chain(search)
    {
        let path = dir.join("sotto");
        if path.symlink_metadata().is_ok() {
            if fs::read_link(path).is_ok_and(|link| link == target) {
                fs::File::create_new(marker)?;
            }
            return Ok(());
        }
    }

    for dir in system_bins.iter().map(PathBuf::as_path).chain([local_bin]) {
        if dir == local_bin {
            fs::create_dir_all(dir)?;
        }
        let link = dir.join("sotto");
        match symlink(target, &link) {
            Ok(()) => {
                // A user who removes the link should not get it back at each launch.
                if let Err(error) = fs::File::create_new(marker) {
                    if fs::read_link(&link).is_ok_and(|path| path == target) {
                        fs::remove_file(link)?;
                    }
                    return Err(error);
                }
                return Ok(());
            }
            Err(e)
                if dir != local_bin
                    && matches!(
                        e.kind(),
                        io::ErrorKind::NotFound
                            | io::ErrorKind::PermissionDenied
                            | io::ErrorKind::ReadOnlyFilesystem
                    ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn on_launch() {
    if cfg!(debug_assertions) || crate::user_data::env_override("SOTTO_DATA_DIR").is_some() {
        return;
    }
    let (Ok(exe), Some(home)) = (std::env::current_exe(), dirs::home_dir()) else {
        return;
    };
    let Some(target) = helper(&exe, &home) else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("sotto-cli-link".into())
        .spawn(move || {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let other_bins = [".cargo/bin", "bin", "go/bin", ".bun/bin"].map(|dir| home.join(dir));
            let result = link_once(
                &target,
                &crate::user_data::data_dir().join("cli-linked"),
                &["/opt/homebrew/bin".into(), "/usr/local/bin".into()],
                &home.join(".local/bin"),
                std::env::split_paths(&path)
                    .filter(|p| p.is_absolute())
                    .chain(other_bins),
            );
            if result.is_err() {
                log::warn!("Could not link the Sotto command-line tool");
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn only_installed_bundles_supply_a_helper() {
        let home = Path::new("/Users/example");
        for root in [PathBuf::from("/Applications"), home.join("Applications")] {
            assert_eq!(
                helper(&root.join("Sotto.app/Contents/MacOS/Sotto"), home),
                Some(root.join("Sotto.app/Contents/Helpers/sotto"))
            );
        }
        for path in [
            "/Volumes/Sotto/Sotto.app/Contents/MacOS/Sotto",
            "/tmp/Sotto.app/Contents/MacOS/Sotto",
            "/tmp/target/debug/Sotto",
        ] {
            assert_eq!(helper(Path::new(path), home), None);
        }
    }

    #[test]
    fn link_follows_updates_and_respects_manual_removal() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("helper");
        let marker = dir.path().join("linked");
        let local = dir.path().join(".local/bin");
        let bins = [dir.path().join("missing"), dir.path().join("bin")];
        fs::create_dir(&bins[1]).unwrap();
        let install = || link_once(&target, &marker, &bins, &local, std::iter::empty()).unwrap();
        install();
        assert!(!marker.exists());
        fs::write(&target, "first").unwrap();
        install();
        let link = bins[1].join("sotto");
        assert_eq!(fs::read_link(&link).unwrap(), target);
        fs::remove_file(&target).unwrap();
        fs::write(&target, "updated").unwrap();
        assert_eq!(fs::read_to_string(&link).unwrap(), "updated");
        fs::remove_file(&link).unwrap();
        install();
        assert!(!link.exists() && !local.exists());
    }

    #[test]
    fn marker_failure_leaves_no_new_link_and_preserves_a_preexisting_link() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("helper");
        let marker = dir.path().join("linked");
        let bin = dir.path().join("bin");
        let link = bin.join("sotto");
        fs::write(&target, "helper").unwrap();
        // A dangling marker fails create_new even when the tests run as root.
        symlink("missing", &marker).unwrap();
        let install = || link_once(&target, &marker, &[], &bin, std::iter::empty());
        assert!(install().is_err());
        assert!(link.symlink_metadata().is_err());
        symlink(&target, &link).unwrap();
        assert!(install().is_err());
        assert_eq!(fs::read_link(link).unwrap(), target);
    }

    #[test]
    fn existing_commands_and_dangling_links_are_never_replaced() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("helper");
        let marker = dir.path().join("linked");
        let local = dir.path().join(".local/bin");
        let other = dir.path().join("sotto");
        fs::write(&target, "helper").unwrap();
        fs::write(&other, "other").unwrap();
        let install = || {
            link_once(
                &target,
                &marker,
                &[],
                &local,
                [dir.path().to_owned()].into_iter(),
            )
            .unwrap()
        };
        install();
        assert!(!marker.exists() && !local.exists());
        assert_eq!(fs::read_to_string(&other).unwrap(), "other");
        fs::remove_file(&other).unwrap();
        symlink("missing", &other).unwrap();
        install();
        assert!(!marker.exists() && !local.exists());
        fs::remove_file(&other).unwrap();
        install();
        assert_eq!(fs::read_link(local.join("sotto")).unwrap(), target);
    }
}
