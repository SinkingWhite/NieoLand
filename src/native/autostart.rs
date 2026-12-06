//! The Run value alone is not an enabled startup entry: it may name an old
//! installation, or Windows may have disabled it in Startup Apps.
use std::{os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{
            RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
            RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
        },
    },
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("NieoLand");

fn read_command(key: PCWSTR) -> Result<Option<String>, String> {
    let mut buffer = [0u16; 2048];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    result.ok().map_err(|e| format!("无法读取开机自启：{e}"))?;
    let length = (size as usize / 2).saturating_sub(1).min(buffer.len());
    Ok(Some(String::from_utf16_lossy(&buffer[..length])))
}

fn targets(command: &str, exe: &Path) -> bool {
    let command = command.trim();
    let target = if let Some(quoted) = command.strip_prefix('"') {
        quoted.split_once('"').map(|(path, _)| path)
    } else {
        // Historical entries had no arguments. Do not split a path at spaces.
        Some(command)
    };
    target.is_some_and(|target| {
        target
            .trim_start_matches(r"\\?\")
            .eq_ignore_ascii_case(exe.to_string_lossy().trim_start_matches(r"\\?\"))
    })
}

fn blocked(key: PCWSTR) -> bool {
    let mut buffer = [0u8; 12];
    let mut size = buffer.len() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    // Read only: changing StartupApproved bypasses Windows' own startup policy.
    result.is_ok()
        && size >= 4
        && matches!(u32::from_le_bytes(buffer[..4].try_into().unwrap()), 3 | 7)
}

pub fn autostart_status() -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位程序：{e}"))?;
    status(RUN, APPROVED, &exe)
}

fn status(run: PCWSTR, approved: PCWSTR, exe: &Path) -> Result<bool, String> {
    let Some(command) = read_command(run)? else {
        return Ok(false);
    };
    if !targets(&command, exe) {
        return Err("自启仍指向其他程序目录；重新开启可更新到当前 NieoLand".into());
    }
    if blocked(approved) {
        return Err("Windows 已禁用此自启项，请在「系统启动应用设置」中开启 NieoLand".into());
    }
    Ok(true)
}

fn autostart_enabled() -> bool {
    autostart_status().unwrap_or(false)
}

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位程序：{e}"))?;
    write(RUN, &exe, enabled)?;
    if enabled {
        autostart_status().and_then(|enabled| {
            if enabled {
                Ok(())
            } else {
                Err("自启注册未生效，请重试".into())
            }
        })?;
    }
    Ok(())
}

fn write(key: PCWSTR, exe: &Path, enabled: bool) -> Result<(), String> {
    let result = if enabled {
        let mut command = vec![b'"' as u16];
        command.extend(exe.as_os_str().encode_wide());
        command.extend("\" --autostart\0".encode_utf16());
        // Windows ignores Run commands longer than MAX_PATH, even if the
        // registry accepts the value.
        if command.len() > 260 {
            return Err("程序路径过长，Windows 无法自动启动；请移至较短路径后重试".into());
        }
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                NAME,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                (command.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, NAME) }
    };
    if !enabled && result == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    result.ok().map_err(|e| format!("无法保存开机自启：{e}"))
}

pub fn toggle_autostart() {
    if let Err(error) = set_autostart(!autostart_enabled()) {
        super::open("ms-settings:startupapps");
        eprintln!("{error}");
    }
}

/// Logon Run entries can arrive before Explorer has initialized the desktop.
pub fn wait_for_desktop() {
    use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
    std::thread::sleep(std::time::Duration::from_secs(3));
    for _ in 0..60 {
        if !unsafe { GetShellWindow() }.0.is_null() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        core::HSTRING,
        Win32::System::Registry::{RegDeleteTreeW, REG_BINARY},
    };

    #[test]
    fn quoted_paths_and_historical_commands_target_the_correct_copy() {
        let exe = Path::new(r"C:\Apps With Spaces\NieoLand\nieoland.exe");
        assert!(targets(
            r#""C:\Apps With Spaces\NieoLand\nieoland.exe" --autostart"#,
            exe
        ));
        assert!(targets(r"C:\Apps With Spaces\NieoLand\nieoland.exe", exe));
        assert!(!targets(r#""D:\old\nieoland.exe""#, exe));
    }

    #[test]
    fn registration_is_verified_and_windows_disabled_is_not_reported_as_enabled() {
        // Never touch the user's real Run or StartupApproved entries.
        let base = HSTRING::from(format!(
            r"Software\NieoLand\Tests\Autostart-{}",
            std::process::id()
        ));
        let run = HSTRING::from(format!(r"{}\Run", base));
        let approved = HSTRING::from(format!(r"{}\Approved", base));
        let (run, approved) = (PCWSTR(run.as_ptr()), PCWSTR(approved.as_ptr()));
        let exe = Path::new(r"C:\Apps With Spaces\nieoland.exe");
        assert!(!status(run, approved, exe).unwrap());
        write(run, exe, true).unwrap();
        assert!(status(run, approved, exe).unwrap());
        assert!(status(run, approved, Path::new(r"D:\old.exe")).is_err());
        let disabled = [3u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                approved,
                NAME,
                REG_BINARY.0,
                Some(disabled.as_ptr().cast()),
                12,
            )
        }
        .ok()
        .unwrap();
        assert!(status(run, approved, exe)
            .unwrap_err()
            .contains("Windows 已禁用"));
        write(run, exe, false).unwrap();
        assert!(!status(run, approved, exe).unwrap());
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(base.as_ptr())) }
            .ok()
            .unwrap();
    }
}
