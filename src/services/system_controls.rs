use serde::{Deserialize, Serialize};
#[cfg(any(debug_assertions, feature = "dev-tools"))]
use std::fs;
use std::mem::size_of;
use windows::{
    core::{w, GUID},
    Win32::{
        Foundation::{LocalFree, HLOCAL, LPARAM, WPARAM},
        System::{
            Power::{
                GetSystemPowerStatus, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName,
                PowerSetActiveScheme, ACCESS_SCHEME, SYSTEM_POWER_STATUS,
            },
            Registry::{
                RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD,
            },
        },
        UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        },
    },
};

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
pub struct Power {
    pub present: Option<bool>,
    pub percent: Option<u8>,
    pub online: Option<bool>,
    pub charging: bool,
    pub saver: bool,
    pub simulated: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct Scheme {
    pub id: String,
    pub name: String,
    pub selected: bool,
}
#[derive(Clone, Default, Debug, Serialize)]
pub struct Snapshot {
    pub dark: Option<bool>,
    pub power: Power,
    pub schemes: Vec<Scheme>,
}

#[cfg(any(test, debug_assertions, feature = "dev-tools"))]
#[derive(Deserialize)]
struct MockPower {
    expires_at: i64,
    present: bool,
    percent: Option<u8>,
    online: bool,
    charging: bool,
    #[serde(default)]
    saver: bool,
}

#[cfg(any(test, debug_assertions, feature = "dev-tools"))]
fn simulated_power(bytes: &[u8], now: i64) -> Option<Power> {
    let mock: MockPower = serde_json::from_slice(bytes).ok()?;
    if mock.expires_at <= now
        || mock.percent.is_some_and(|value| value > 100)
        || (!mock.present && (mock.percent.is_some() || mock.charging))
        || (mock.charging && !mock.online)
    {
        return None;
    }
    Some(Power {
        present: Some(mock.present),
        percent: mock.percent,
        online: Some(mock.online),
        charging: mock.charging,
        saver: mock.saver,
        simulated: true,
    })
}

pub fn power() -> Power {
    #[cfg(any(debug_assertions, feature = "dev-tools"))]
    if let Some(mock) = fs::read(crate::settings::data_dir().join("power-simulation.json"))
        .ok()
        .and_then(|bytes| simulated_power(&bytes, chrono::Utc::now().timestamp()))
    {
        return mock;
    }
    unsafe {
        let mut status = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut status).is_err() {
            return Power::default();
        }
        Power {
            present: (status.BatteryFlag != 255).then_some(status.BatteryFlag & 128 == 0),
            percent: (status.BatteryLifePercent <= 100).then_some(status.BatteryLifePercent),
            online: match status.ACLineStatus {
                0 => Some(false),
                1 => Some(true),
                _ => None,
            },
            charging: status.BatteryFlag != 255 && status.BatteryFlag & 8 != 0,
            saver: status.SystemStatusFlag == 1,
            simulated: false,
        }
    }
}

const PERSONALIZE: windows::core::PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

unsafe fn theme_value(name: windows::core::PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    RegGetValueW(
        HKEY_CURRENT_USER,
        PERSONALIZE,
        name,
        RRF_RT_REG_DWORD,
        None,
        Some((&mut value as *mut u32).cast()),
        Some(&mut size),
    )
    .ok()
    .ok()?;
    Some(value)
}

pub fn dark_mode() -> Option<bool> {
    unsafe { theme_value(w!("AppsUseLightTheme")).map(|value| value == 0) }
}

pub fn set_dark(dark: bool) -> Result<(), String> {
    unsafe {
        let old_apps = theme_value(w!("AppsUseLightTheme")).unwrap_or(1);
        let old_system = theme_value(w!("SystemUsesLightTheme")).unwrap_or(1);
        let value = u32::from(!dark);
        let write = |name, value: &u32| {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PERSONALIZE,
                name,
                REG_DWORD.0,
                Some((value as *const u32).cast()),
                4,
            )
            .ok()
        };
        if let Err(error) = write(w!("AppsUseLightTheme"), &value)
            .and_then(|_| write(w!("SystemUsesLightTheme"), &value))
        {
            let _ = write(w!("AppsUseLightTheme"), &old_apps);
            let _ = write(w!("SystemUsesLightTheme"), &old_system);
            return Err(format!("主题切换失败：{error}"));
        }
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").0 as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
        Ok(())
    }
}

pub fn schemes() -> Vec<Scheme> {
    unsafe {
        let mut active = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(None, &mut active).is_ok() && !active.is_null() {
            let guid = *active;
            let _ = LocalFree(Some(HLOCAL(active.cast())));
            Some(guid)
        } else {
            None
        };
        let mut schemes = Vec::new();
        for index in 0..64 {
            let mut guid = GUID::zeroed();
            let mut size = size_of::<GUID>() as u32;
            if PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut guid as *mut GUID).cast()),
                &mut size,
            )
            .is_err()
            {
                break;
            }
            let mut name = [0u16; 256];
            let mut bytes = (name.len() * 2) as u32;
            if PowerReadFriendlyName(
                None,
                Some(&guid),
                None,
                None,
                Some(name.as_mut_ptr().cast()),
                &mut bytes,
            )
            .is_err()
            {
                continue;
            }
            let length = name
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(name.len());
            schemes.push(Scheme {
                id: format!("{guid:?}"),
                name: String::from_utf16_lossy(&name[..length]),
                selected: active == Some(guid),
            });
        }
        schemes
    }
}

pub fn set_scheme(id: &str) -> Result<(), String> {
    let hex = id.trim_matches(|c| c == '{' || c == '}').replace('-', "");
    if hex.len() != 32 {
        return Err("电源计划无效".into());
    }
    let guid =
        GUID::from_u128(u128::from_str_radix(&hex, 16).map_err(|_| "电源计划无效".to_owned())?);
    unsafe {
        PowerSetActiveScheme(None, Some(&guid))
            .ok()
            .map_err(|error| format!("切换电源计划失败：{error}"))
    }
}

pub fn snapshot() -> Snapshot {
    Snapshot {
        dark: dark_mode(),
        power: power(),
        schemes: schemes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_power_expires_and_rejects_invalid_states() {
        let charging =
            br#"{"expires_at":200,"present":true,"percent":48,"online":true,"charging":true}"#;
        let state = simulated_power(charging, 100).unwrap();
        assert!(state.simulated && state.charging);
        assert_eq!(state.percent, Some(48));
        assert!(simulated_power(charging, 200).is_none());
        assert!(simulated_power(
            br#"{"expires_at":200,"present":true,"percent":101,"online":true,"charging":true}"#,
            100
        )
        .is_none());
        assert!(simulated_power(
            br#"{"expires_at":200,"present":false,"percent":48,"online":true,"charging":true}"#,
            100
        )
        .is_none());
        assert!(simulated_power(
            br#"{"expires_at":200,"present":true,"percent":48,"online":false,"charging":true}"#,
            100
        )
        .is_none());
    }
}
