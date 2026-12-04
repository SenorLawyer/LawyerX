//! Per-user install and uninstall, built into the program (no installer needed, no admin
//! rights): `lawyerx --install` and `lawyerx --uninstall`.
//!
//! Install copies the program to `%LOCALAPPDATA%\Programs\LawyerX`, adds a Start menu
//! shortcut, and registers it under the current user's "Installed apps" so it can be removed
//! from Windows Settings. Uninstall undoes all of that; settings and history are kept.

use std::path::{Path, PathBuf};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::System::Registry::{RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ};

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LawyerX";

/// Where the program is installed for the current user.
pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("LawyerX"))
}

/// The Start menu shortcut's path.
pub fn shortcut_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs\LawyerX.lnk"))
}

/// The values Windows' "Installed apps" list reads, for a program at `exe`.
pub fn uninstall_values(exe: &Path, version: &str, size_kb: u32) -> Vec<(&'static str, Value)> {
    let dir = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
    vec![
        ("DisplayName", Value::Text("LawyerX".into())),
        ("DisplayVersion", Value::Text(version.into())),
        ("Publisher", Value::Text("LawyerX".into())),
        ("DisplayIcon", Value::Text(format!("\"{}\",0", exe.display()))),
        ("InstallLocation", Value::Text(dir)),
        ("UninstallString", Value::Text(format!("\"{}\" --uninstall", exe.display()))),
        ("QuietUninstallString", Value::Text(format!("\"{}\" --uninstall", exe.display()))),
        ("EstimatedSize", Value::Number(size_kb)),
        ("NoModify", Value::Number(1)),
        ("NoRepair", Value::Number(1)),
    ]
}

pub enum Value {
    Text(String),
    Number(u32),
}

fn write_values(path: &str, values: &[(&str, Value)]) -> bool {
    let p = super::wide(path);
    let mut key = HKEY::default();
    unsafe {
        if RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), Some(0), PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut key, None).is_err() {
            return false;
        }
        let mut ok = true;
        for (name, value) in values {
            let n = super::wide(name);
            let r = match value {
                Value::Text(s) => {
                    let v = super::wide(s);
                    RegSetValueExW(key, PCWSTR(n.as_ptr()), Some(0), REG_SZ, Some(std::slice::from_raw_parts(v.as_ptr() as *const u8, v.len() * 2)))
                }
                Value::Number(x) => RegSetValueExW(key, PCWSTR(n.as_ptr()), Some(0), REG_DWORD, Some(&x.to_le_bytes())),
            };
            ok &= r.is_ok();
        }
        let _ = RegCloseKey(key);
        ok
    }
}

/// Where a shortcut (.lnk) points (ShortcutHelpers.GetShortcutTargetPath).
pub(crate) fn shortcut_target(link: &Path) -> Option<String> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    if !link.exists() {
        return None;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = shell.cast().ok()?;
        file.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        shell.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        Some(super::from_wide(&buf))
    }
}

/// Creates a shortcut (.lnk) to `target`.
pub(crate) fn create_shortcut(link: &Path, target: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        shell.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            shell.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        shell.SetDescription(&HSTRING::from("Screen capture"))?;
        let file: IPersistFile = shell.cast()?;
        file.Save(&HSTRING::from(link.as_os_str()), true)?;
    }
    Ok(())
}

/// Copies this program (and `lx.exe` beside it, if present) into the install folder,
/// registers it, and returns the installed program's path.
pub fn install(version: &str) -> Result<PathBuf, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = install_dir().ok_or("LOCALAPPDATA is not set")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let exe = dir.join("lawyerx.exe");
    if me != exe {
        std::fs::copy(&me, &exe).map_err(|e| format!("could not copy the program (is the installed copy running?): {e}"))?;
        if let Some(lx) = me.parent().map(|d| d.join("lx.exe")).filter(|p| p.exists()) {
            let _ = std::fs::copy(lx, dir.join("lx.exe"));
        }
    }
    if let Some(link) = shortcut_path() {
        create_shortcut(&link, &exe).map_err(|e| format!("Start menu shortcut: {}", e.message()))?;
    }
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    if !write_values(UNINSTALL_KEY, &uninstall_values(&exe, version, size_kb)) {
        return Err("could not register with Windows' installed apps".into());
    }
    Ok(exe)
}

/// After an update replaced the installed program: Windows' installed apps list shows the
/// version that now runs. Does nothing for a copy that is not the installed one.
pub fn refresh_registration(version: &str) {
    let (Ok(me), Some(dir)) = (std::env::current_exe(), install_dir()) else { return };
    let exe = dir.join("lawyerx.exe");
    if !me.eq(&exe) {
        return;
    }
    let size_kb = std::fs::metadata(&exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    let _ = write_values(UNINSTALL_KEY, &uninstall_values(&exe, version, size_kb));
}

/// Removes the shortcut and the registration, start-with-Windows and Explorer entries.
/// Settings and history are kept. Call `remove_folder_after_exit` last.
pub fn uninstall() -> Result<(), String> {
    if let Some(link) = shortcut_path() {
        let _ = std::fs::remove_file(link);
    }
    let _ = super::wins::set_autostart(false);
    let _ = super::wins::set_shell_entry(super::wins::ShellEntry::Upload, false);
    let _ = super::wins::set_shell_entry(super::wins::ShellEntry::Edit, false);
    let _ = super::wins::set_send_to(false);
    let k = super::wide(UNINSTALL_KEY);
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()));
    }
    Ok(())
}

/// Deletes the install folder shortly after this process exits (call it just before exiting).
/// Only the install folder, and only when this is the installed copy.
pub fn remove_folder_after_exit() -> Result<(), String> {
    // A running program cannot delete itself: a detached command waits a moment, then
    // removes the folder. Only the install folder, and only if this is the installed copy.
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(dir) = install_dir().filter(|d| me.starts_with(d)) {
        use std::os::windows::process::CommandExt;
        const DETACHED: u32 = 0x0000_0008;
        const NO_WINDOW: u32 = 0x0800_0000;
        let script = format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", dir.display());
        std::process::Command::new("cmd").args(["/c", &script]).creation_flags(DETACHED | NO_WINDOW).spawn().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_points_at_the_program_and_its_uninstall_command() {
        let exe = Path::new(r"C:\Users\me\AppData\Local\Programs\LawyerX\lawyerx.exe");
        let v = uninstall_values(exe, "0.1.0", 13_000);
        let text = |name: &str| v.iter().find(|(n, _)| *n == name).map(|(_, v)| match v {
            Value::Text(s) => s.clone(),
            Value::Number(n) => n.to_string(),
        });
        assert_eq!(text("UninstallString").unwrap(), r#""C:\Users\me\AppData\Local\Programs\LawyerX\lawyerx.exe" --uninstall"#);
        assert_eq!(text("InstallLocation").unwrap(), r"C:\Users\me\AppData\Local\Programs\LawyerX");
        assert_eq!(text("DisplayIcon").unwrap(), r#""C:\Users\me\AppData\Local\Programs\LawyerX\lawyerx.exe",0"#);
        assert_eq!(text("EstimatedSize").unwrap(), "13000");
        assert!(install_dir().unwrap().ends_with(r"Programs\LawyerX"));
        assert!(shortcut_path().unwrap().ends_with(r"Start Menu\Programs\LawyerX.lnk"));
    }
}
