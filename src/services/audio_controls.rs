use std::{collections::BTreeMap, ffi::c_void, path::Path};
use windows::{
    core::{IUnknown, Interface, GUID, HRESULT, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, PROPERTYKEY},
        Media::Audio::{
            eCapture, eCommunications, eConsole, eMultimedia, AudioSessionStateExpired,
            Endpoints::IAudioEndpointVolume, IAudioSessionControl2, IAudioSessionManager2,
            IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
            DEVICE_STATE_ACTIVE,
        },
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
                CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
            },
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
};

#[derive(Clone, Debug, serde::Serialize)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub selected: bool,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct Target {
    pub device: String,
    pub session: String,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct AppVolume {
    pub id: String,
    pub name: String,
    pub path: String,
    pub volume: f32,
    pub muted: bool,
    pub targets: Vec<Target>,
}
#[derive(Clone, Debug, serde::Serialize)]
pub struct Microphone {
    pub name: String,
    pub muted: bool,
}
#[derive(Clone, Default, Debug, serde::Serialize)]
pub struct Snapshot {
    pub outputs: Vec<Output>,
    pub apps: Vec<AppVolume>,
    pub microphone: Option<Microphone>,
}

#[derive(Clone)]
pub enum Command {
    Volume(String, Vec<Target>, f32),
    Mute(String, Vec<Target>, bool),
    Output(String),
    Microphone(bool),
}

impl Command {
    pub fn key(&self) -> String {
        match self {
            Self::Volume(id, ..) => format!("volume:{id}"),
            Self::Mute(id, ..) => format!("mute:{id}"),
            Self::Output(_) => "output".into(),
            Self::Microphone(_) => "microphone".into(),
        }
    }
}

fn com<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = f();
        if initialized {
            CoUninitialize();
        }
        result
    }
}

unsafe fn string(value: PWSTR) -> String {
    let text = value.to_string().unwrap_or_default();
    CoTaskMemFree(Some(value.0.cast()));
    text
}

unsafe fn device_name(device: &IMMDevice) -> String {
    let value = (|| -> windows::core::Result<String> {
        let store = device.OpenPropertyStore(STGM_READ)?;
        let key = PROPERTYKEY {
            fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
            pid: 14,
        };
        let mut value = store.GetValue(&key)?;
        let text = PropVariantToStringAlloc(&value).map(|text| string(text));
        let _ = PropVariantClear(&mut value);
        text
    })();
    value.unwrap_or_else(|_| "音频设备".into())
}

unsafe fn process_path(pid: u32) -> String {
    let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return String::new();
    };
    let mut path = [0u16; 2048];
    let mut count = path.len() as u32;
    let result = QueryFullProcessImageNameW(
        process,
        PROCESS_NAME_WIN32,
        PWSTR(path.as_mut_ptr()),
        &mut count,
    );
    let _ = CloseHandle(process);
    result
        .map(|_| String::from_utf16_lossy(&path[..count as usize]))
        .unwrap_or_default()
}

pub fn snapshot(include_sessions: bool) -> Result<Snapshot, String> {
    com(|| unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let default = enumerator
            .GetDefaultAudioEndpoint(windows::Win32::Media::Audio::eRender, eMultimedia)
            .and_then(|device| device.GetId())
            .map(|id| string(id))
            .unwrap_or_default();
        let devices = enumerator
            .EnumAudioEndpoints(windows::Win32::Media::Audio::eRender, DEVICE_STATE_ACTIVE)?;
        let mut snapshot = Snapshot::default();
        let mut apps = BTreeMap::<String, AppVolume>::new();
        for index in 0..devices.GetCount()? {
            let device = devices.Item(index)?;
            let id = string(device.GetId()?);
            snapshot.outputs.push(Output {
                selected: id == default,
                id: id.clone(),
                name: device_name(&device),
            });
            if !include_sessions {
                continue;
            }
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = manager.GetSessionEnumerator() else {
                continue;
            };
            for index in 0..sessions.GetCount()? {
                let Ok(control) = sessions.GetSession(index) else {
                    continue;
                };
                if control.GetState().ok() == Some(AudioSessionStateExpired) {
                    continue;
                }
                let Ok(session) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(volume) = session.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                let Ok(instance) = session.GetSessionInstanceIdentifier() else {
                    continue;
                };
                let instance = string(instance);
                let system = session.IsSystemSoundsSession() == HRESULT(0);
                let path = process_path(session.GetProcessId().unwrap_or(0));
                let key = if system {
                    "system-sounds".into()
                } else if path.is_empty() {
                    instance.clone()
                } else {
                    path.to_lowercase()
                };
                let display = session
                    .GetDisplayName()
                    .map(|name| string(name))
                    .unwrap_or_default();
                let name = if system {
                    "系统声音".into()
                } else if !display.is_empty() && !display.starts_with('@') {
                    display
                } else {
                    Path::new(&path)
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or("应用音频")
                        .to_owned()
                };
                let level = volume.GetMasterVolume().unwrap_or(0.0);
                let muted = volume
                    .GetMute()
                    .map(|value| value.as_bool())
                    .unwrap_or(false);
                let app = apps.entry(key.clone()).or_insert_with(|| AppVolume {
                    id: key,
                    name,
                    path,
                    volume: level,
                    muted,
                    targets: Vec::new(),
                });
                app.volume = app.volume.max(level);
                app.muted &= muted;
                app.targets.push(Target {
                    device: id.clone(),
                    session: instance,
                });
            }
        }
        snapshot.apps = apps.into_values().collect();
        snapshot.apps.sort_by_key(|a| a.name.to_lowercase());
        snapshot.microphone = enumerator
            .GetDefaultAudioEndpoint(eCapture, eCommunications)
            .ok()
            .and_then(|device| {
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
                Some(Microphone {
                    name: device_name(&device),
                    muted: endpoint.GetMute().ok()?.as_bool(),
                })
            });
        Ok(snapshot)
    })
    .map_err(|error| format!("无法读取系统音频：{error}"))
}

pub fn apply(command: Command) -> Result<(), String> {
    com(|| unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        match command {
            Command::Output(id) => set_output(&id),
            Command::Microphone(muted) => {
                let device = enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                endpoint.SetMute(muted, std::ptr::null())
            }
            Command::Volume(_, targets, _) | Command::Mute(_, targets, _) if targets.is_empty() => {
                Err(windows::core::Error::new(
                    HRESULT(0x80070490u32 as i32),
                    "音频会话已退出",
                ))
            }
            command => {
                let (targets, level, mute) = match command {
                    Command::Volume(_, targets, value) => {
                        (targets, Some(value.clamp(0.0, 1.0)), None)
                    }
                    Command::Mute(_, targets, value) => (targets, None, Some(value)),
                    _ => unreachable!(),
                };
                let mut applied = false;
                for target in targets {
                    let result = (|| -> windows::core::Result<bool> {
                        let device = enumerator
                            .GetDevice(PCWSTR::from_raw(wide(&target.device).as_ptr()))?;
                        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                        let sessions = manager.GetSessionEnumerator()?;
                        for index in 0..sessions.GetCount()? {
                            let session: IAudioSessionControl2 =
                                sessions.GetSession(index)?.cast()?;
                            if string(session.GetSessionInstanceIdentifier()?) != target.session {
                                continue;
                            }
                            let volume: ISimpleAudioVolume = session.cast()?;
                            if let Some(level) = level {
                                volume.SetMasterVolume(level, std::ptr::null())?;
                            }
                            if let Some(muted) = mute {
                                volume.SetMute(muted, std::ptr::null())?;
                            }
                            return Ok(true);
                        }
                        Ok(false)
                    })();
                    applied |= result.unwrap_or(false);
                }
                if applied {
                    Ok(())
                } else {
                    Err(windows::core::Error::new(
                        HRESULT(0x80070490u32 as i32),
                        "音频会话已退出，请重试",
                    ))
                }
            }
        }
    })
    .map_err(|error| format!("音频操作失败：{error}"))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

// IPolicyConfig's first ten methods precede SetDefaultEndpoint in its COM ABI.
#[repr(C)]
struct PolicyVtable {
    base: windows::core::IUnknown_Vtbl,
    unused: [usize; 10],
    set_default_endpoint: unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        windows::Win32::Media::Audio::ERole,
    ) -> HRESULT,
}

unsafe fn set_output(id: &str) -> windows::core::Result<()> {
    let client: IUnknown = CoCreateInstance(
        &GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9),
        None,
        CLSCTX_ALL,
    )?;
    let mut raw = std::ptr::null_mut();
    Interface::query(
        &client,
        &GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8),
        &mut raw,
    )
    .ok()?;
    let policy = IUnknown::from_raw(raw);
    let vtable = &**(Interface::as_raw(&policy) as *const *const PolicyVtable);
    let id = wide(id);
    for role in [eConsole, eMultimedia] {
        (vtable.set_default_endpoint)(Interface::as_raw(&policy), PCWSTR(id.as_ptr()), role)
            .ok()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a Windows audio output device; run manually with --ignored"]
    fn controls_only_the_created_silent_test_session() {
        com(|| unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator
                .GetDefaultAudioEndpoint(windows::Win32::Media::Audio::eRender, eMultimedia)?;
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let master: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            let master_before = (
                master.GetMasterVolumeLevelScalar()?,
                master.GetMute()?.as_bool(),
            );
            let guid = windows::Win32::System::Com::CoCreateGuid()?;
            let session: IAudioSessionControl2 =
                manager.GetAudioSessionControl(Some(&guid), 0)?.cast()?;
            let volume: ISimpleAudioVolume = session.cast()?;
            let targets = vec![Target {
                device: string(device.GetId()?),
                session: string(session.GetSessionInstanceIdentifier()?),
            }];
            apply(Command::Volume("test".into(), targets.clone(), 0.37))
                .expect("write silent session volume");
            assert!((volume.GetMasterVolume()? - 0.37).abs() < 0.001);
            apply(Command::Mute("test".into(), targets, true)).expect("mute silent test session");
            assert!(volume.GetMute()?.as_bool());
            assert_eq!(
                master_before,
                (
                    master.GetMasterVolumeLevelScalar()?,
                    master.GetMute()?.as_bool()
                )
            );
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn default_output_policy_interface_is_available_without_switching_devices() {
        com(|| unsafe {
            let client: IUnknown = CoCreateInstance(
                &GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9),
                None,
                CLSCTX_ALL,
            )?;
            let mut raw = std::ptr::null_mut();
            Interface::query(
                &client,
                &GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8),
                &mut raw,
            )
            .ok()?;
            let _policy = IUnknown::from_raw(raw);
            Ok(())
        })
        .unwrap();
    }
}
