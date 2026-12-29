//! Make the installed CLI available to new shells. Track only our additions.
use super::{InstallError, Places};
use serde_json::{Value, json};

#[cfg(target_os = "linux")]
pub(super) fn change(p: &Places, state: &mut Value, install: bool, sandbox: bool) -> Result<(), InstallError> {
    use super::files::edit_file;
    use std::{fs, os::unix::fs::symlink};
    const LINE: &str = r#"# Xenolith CLI
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) export PATH="$PATH:$HOME/.local/bin" ;;
esac
"#;
    let bin = p.home.join(".local/bin");
    let link = bin.join("xenolith");
    let ours = || fs::read_link(&link).is_ok_and(|path| path == p.agent);
    let err = |e: std::io::Error| InstallError(e.to_string());
    if install {
        fs::create_dir_all(&bin).map_err(err)?;
        if !ours() {
            symlink(&p.agent, &link).map_err(|_| InstallError(format!("Could not create {}. Existing commands are left alone.", link.display())))?;
            state["cliLink"] = json!(true);
        }
        if !sandbox && std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|dir| dir == bin) {
            return Ok(());
        }
    } else if state["cliLink"] == true && ours() {
        fs::remove_file(&link).map_err(err)?;
        state["cliLink"] = Value::Null;
    }
    let allowed = [".bash_profile", ".bash_login", ".profile", ".zprofile"];
    let profile = match state["cliProfile"].as_str() {
        Some(n) if allowed.contains(&n) => n.to_string(),
        _ if !install => return Ok(()),
        _ if !sandbox && std::env::var("SHELL").is_ok_and(|s| s.ends_with("/zsh")) => ".zprofile".into(),
        _ => allowed[..2].iter().find(|n| p.home.join(n).exists()).copied().unwrap_or(".profile").into(),
    };
    let file = p.home.join(&profile);
    if file.is_symlink() {
        return Err(InstallError(format!("Leaving symbolic link {} alone", file.display())));
    }
    let changed = edit_file(&file, |old| {
        let text = old.unwrap_or_default();
        if install {
            if text.contains(LINE) {
                return Ok(None);
            }
            let newline = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
            Ok(Some(format!("{text}{newline}{LINE}")))
        } else {
            if !text.contains(LINE) {
                return Ok(None);
            }
            Ok(Some(text.replacen(LINE, "", 1)))
        }
    })?;
    if install && changed {
        state["cliProfile"] = json!(profile)
    }
    if !install {
        state["cliProfile"] = Value::Null
    }
    Ok(())
}

#[cfg(any(test, windows))]
fn updated(path: &str, dir: &str, add: bool) -> Option<String> {
    let mut parts: Vec<_> = path.split(';').collect();
    let same = |s: &&str| s.trim().trim_matches('"').trim_end_matches('\\').eq_ignore_ascii_case(dir);
    if add {
        if parts.iter().any(same) {
            return None;
        }
        return Some(if path.is_empty() { dir.into() } else { format!("{path};{dir}") });
    }
    let index = parts.iter().rposition(same)?;
    parts.remove(index);
    Some(parts.join(";"))
}

#[cfg(windows)]
pub(super) fn change(p: &Places, state: &mut Value, install: bool, sandbox: bool) -> Result<(), InstallError> {
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
            System::Registry::*,
            UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE},
        },
        core::w,
    };
    let dir = p.runtime.to_str().filter(|s| !s.contains([';', '%'])).ok_or_else(|| InstallError("Cannot represent the runtime directory in PATH".into()))?;
    if !install && state["cliPath"].as_str() != Some(dir) {
        return Ok(());
    }
    // A sandbox never reads or writes the real user's environment.
    let simulated = p.home.join("user-path.txt");
    let mut kind = REG_EXPAND_SZ;
    let current = if sandbox {
        std::fs::read_to_string(&simulated).unwrap_or_default()
    } else {
        let mut buf = vec![0u16; 32768];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: the registry strings are terminated and size bounds this UTF-16 buffer.
        let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), RRF_NOEXPAND | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, &mut kind, buf.as_mut_ptr().cast(), &mut size) };
        match status {
            ERROR_FILE_NOT_FOUND => {
                kind = REG_EXPAND_SZ;
                String::new()
            }
            ERROR_SUCCESS => String::from_utf16(&buf[..(size as usize / 2).saturating_sub(1)]).map_err(|_| InstallError("Invalid user PATH".into()))?,
            _ => return Err(InstallError(format!("Cannot read user PATH ({status})"))),
        }
    };
    let Some(next) = updated(&current, dir, install) else { return Ok(()) };
    if sandbox {
        std::fs::write(&simulated, next).map_err(|e| InstallError(e.to_string()))?;
    } else {
        let data: Vec<u16> = next.encode_utf16().chain([0]).collect();
        if data.len() > 32767 {
            return Err(InstallError("User PATH is full".into()));
        }
        // SAFETY: use the original registry type and the complete terminated buffer.
        let status = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, w!("Environment"), w!("Path"), kind, data.as_ptr().cast(), (data.len() * 2) as u32) };
        if status != ERROR_SUCCESS {
            return Err(InstallError(format!("Cannot update user PATH ({status})")));
        }
        // SAFETY: a static UTF-16 string remains valid throughout this broadcast.
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, w!("Environment") as isize, SMTO_ABORTIFHUNG, 1000, std::ptr::null_mut());
        }
    }
    state["cliPath"] = if install { json!(dir) } else { Value::Null };
    Ok(())
}

#[cfg(test)]
#[test]
fn path_round_trip() {
    let original = r"%USERPROFILE%\bin;C:\Program Files\tools;";
    let dir = r"C:\App Data\Xenolith\runtime";
    let added = updated(original, dir, true).unwrap();
    assert_eq!(updated(&added, &dir.to_uppercase(), true), None);
    assert_eq!(updated(&added, dir, false).unwrap(), original);
    assert_eq!(updated(original, dir, false), None);
}
