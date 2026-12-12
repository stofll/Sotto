//! Windows per-user installer operations. Never copy the process PATH into HKCU:
//! it already contains the system PATH, with environment references expanded.
use std::io;
use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ, REG_SZ};
use winreg::types::{FromRegValue, ToRegValue};
use winreg::{RegKey, RegValue};

fn same_dir(entry: &str, bin: &str) -> bool {
    let path = entry.trim().trim_matches('"').trim_end_matches(['\\', '/']);
    path.replace('/', "\\").to_lowercase() == bin.to_lowercase()
}

fn edit(path: &str, bin: &str, install: bool) -> Option<String> {
    let mut entries: Vec<_> = path.split(';').collect();
    let index = entries.iter().rposition(|entry| same_dir(entry, bin));
    if install {
        if index.is_some() {
            return None;
        }
        let separator = if path.is_empty() || path.ends_with(';') {
            ""
        } else {
            ";"
        };
        Some(format!("{path}{separator}{bin}"))
    } else {
        entries.remove(index?);
        Some(entries.join(";"))
    }
}

fn updated_value(value: &RegValue, bin: &str, install: bool) -> io::Result<Option<RegValue>> {
    if !matches!(value.vtype, REG_SZ | REG_EXPAND_SZ) || !value.bytes.len().is_multiple_of(2) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let raw = if value.bytes.is_empty() {
        std::ffi::OsString::new()
    } else {
        std::ffi::OsString::from_reg_value(value)?
    };
    let path = raw.to_str().ok_or(io::ErrorKind::InvalidData)?;
    if path.contains('\0') || bin.contains([';', '%']) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // The setup process can still have an old PATH after a reinstall. Only
    // consider entries that are actually present in the user's registry.
    if install
        && value.vtype == REG_EXPAND_SZ
        && path.split(';').any(|entry| {
            let Some((name, suffix)) = entry
                .trim()
                .trim_matches('"')
                .strip_prefix('%')
                .and_then(|s| s.split_once('%'))
            else {
                return false;
            };
            std::env::var(name).is_ok_and(|base| same_dir(&format!("{base}{suffix}"), bin))
        })
    {
        return Ok(None);
    }
    let Some(next) = edit(path, bin, install) else {
        return Ok(None);
    };
    if install && next.encode_utf16().count() >= 32767 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut result = next.to_reg_value();
    if value.vtype == REG_EXPAND_SZ {
        result.vtype = REG_EXPAND_SZ;
    }
    Ok(Some(result))
}

// A relocated installation must be able to retire the old entry even if the
// old executable is gone. Accept only the directory recorded as ours by Setup.
fn owned_bin(user: &RegKey) -> io::Result<std::path::PathBuf> {
    let setup = user.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sotto")?;
    let added: u32 = setup.get_value("SottoCliPathAdded")?;
    let dir =
        std::path::PathBuf::from(setup.get_value::<std::ffi::OsString, _>("SottoCliPathBin")?);
    if added != 1 || !dir.is_absolute() || !dir.ends_with("bin") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(dir)
}

fn change(install: bool) -> io::Result<bool> {
    let exe = std::env::current_exe()?;
    let root = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if root.join("portable.flag").try_exists()? {
        return Ok(false);
    }
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let dir = if install {
        root.join("bin")
    } else {
        owned_bin(&user)?
    };
    let bin = dir.to_str().ok_or(io::ErrorKind::InvalidInput)?;
    if install && !dir.join("sotto.exe").is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    let flags = KEY_QUERY_VALUE | KEY_SET_VALUE;
    let environment = if install {
        user.create_subkey_with_flags("Environment", flags)?.0
    } else {
        user.open_subkey_with_flags("Environment", flags)?
    };
    let current = match environment.get_raw_value("Path") {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => RegValue {
            vtype: REG_EXPAND_SZ,
            bytes: Vec::new(),
        },
        Err(e) => return Err(e),
    };
    let Some(next) = updated_value(&current, bin, install)? else {
        return Ok(false);
    };
    environment.set_raw_value("Path", &next)?;
    Ok(true)
}

pub fn update(install: bool) -> i32 {
    match change(install) {
        Ok(true) => 0,
        Ok(false) => 2,
        Err(_) => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BIN: &str = r"C:\Профиль пользователя\Sotto\bin";

    #[test]
    fn install_and_remove_preserve_long_unexpanded_registry_values() {
        let path = format!(r"%USERPROFILE%\bin;{};D:\Other", r"C:\Folder;".repeat(450));
        for kind in [REG_SZ, REG_EXPAND_SZ] {
            let mut original = path.to_reg_value();
            original.vtype = kind;
            let added = updated_value(&original, BIN, true).unwrap().unwrap();
            assert_eq!(
                String::from_reg_value(&added).unwrap(),
                format!("{path};{BIN}")
            );
            assert!(updated_value(&added, BIN, true).unwrap().is_none());
            let removed = updated_value(&added, BIN, false).unwrap().unwrap();
            assert_eq!(removed.bytes, original.bytes);
            assert_eq!(removed.vtype, original.vtype);
        }
    }

    #[test]
    fn matches_whole_directories_and_preserves_manual_edits() {
        let variant = r#""c:\профиль пользователя\SOTTO\bin\""#;
        assert_eq!(edit(variant, BIN, true), None);
        let manual = format!("{BIN}ary;;%TOOLS%;{variant};E:\\after");
        assert_eq!(
            edit(&manual, BIN, false),
            Some(format!("{BIN}ary;;%TOOLS%;E:\\after"))
        );
        assert_eq!(edit("", BIN, true).as_deref(), Some(BIN));
        assert_eq!(
            edit("C:\\Tools;", BIN, true),
            Some(format!("C:\\Tools;{BIN}"))
        );
        assert_eq!(edit(BIN, BIN, false).as_deref(), Some(""));
        assert_eq!(edit("D:\\manual", BIN, false), None);
        let empty = RegValue {
            bytes: Vec::new(),
            vtype: REG_EXPAND_SZ,
        };
        let new = updated_value(&empty, BIN, true).unwrap().unwrap();
        assert_eq!(String::from_reg_value(&new).unwrap(), BIN);
    }

    #[test]
    fn existing_expandable_user_path_is_not_claimed() {
        let bin = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join("Sotto")
            .join("bin");
        let mut path = r"%LOCALAPPDATA%\Sotto\bin".to_reg_value();
        path.vtype = REG_EXPAND_SZ;
        assert!(updated_value(&path, bin.to_str().unwrap(), true)
            .unwrap()
            .is_none());
    }

    #[test]
    fn malformed_or_unsafe_paths_are_never_rewritten() {
        let mut path = "example".to_reg_value();
        assert!(updated_value(&path, "C:\\a;b", true).is_err());
        assert!(updated_value(&path, "%TOOLS%\\bin", true).is_err());
        path.bytes.push(0);
        assert!(updated_value(&path, BIN, true).is_err());
        assert!(updated_value(&123u32.to_reg_value(), BIN, true).is_err());
        assert!(updated_value(&"X".repeat(32760).to_reg_value(), BIN, true).is_err());
    }
}
