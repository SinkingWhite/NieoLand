use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};
use windows::{
    core::HSTRING,
    Foundation::TimeSpan,
    Media::{
        Control::GlobalSystemMediaTransportControlsSessionManager,
        Core::MediaSource,
        MediaPlaybackType,
        Playback::{MediaPlaybackItem, MediaPlayer},
    },
    Storage::StorageFile,
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};

const DEMO_TITLE: &str = "NieoLand 合成測試曲 Synthetic Track";
const DEMO_ARTIST: &str = "NieoLand QA";
const LYRIC_TITLE: &str = "Amazing Grace";
const LYRIC_ARTIST: &str = "Judy Collins";

fn write_silence(path: &Path, seconds: u32) -> io::Result<()> {
    const RATE: u32 = 8_000;
    const SAMPLE_BYTES: u16 = 2;
    let bytes = seconds * RATE * u32::from(SAMPLE_BYTES);
    let mut file = File::create(path)?;
    file.write_all(b"RIFF")?;
    file.write_all(&(36 + bytes).to_le_bytes())?;
    file.write_all(b"WAVEfmt ")?;
    file.write_all(&16_u32.to_le_bytes())?;
    file.write_all(&1_u16.to_le_bytes())?;
    file.write_all(&1_u16.to_le_bytes())?;
    file.write_all(&RATE.to_le_bytes())?;
    file.write_all(&(RATE * u32::from(SAMPLE_BYTES)).to_le_bytes())?;
    file.write_all(&SAMPLE_BYTES.to_le_bytes())?;
    file.write_all(&(SAMPLE_BYTES * 8).to_le_bytes())?;
    file.write_all(b"data")?;
    file.write_all(&bytes.to_le_bytes())?;
    // Extending the WAVE file fills the audio payload with zero PCM samples.
    file.set_len(u64::from(44 + bytes))
}

struct TemporaryWave(PathBuf);

impl Drop for TemporaryWave {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn verify_session(title: &str) -> windows::core::Result<bool> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
    let Ok(session) = manager.GetCurrentSession() else {
        return Ok(false);
    };
    let info = session.TryGetMediaPropertiesAsync()?.get()?;
    if info.Title()?.to_string_lossy() != title {
        return Ok(false);
    }
    let timeline = session.GetTimelineProperties()?;
    let status = session.GetPlaybackInfo()?.PlaybackStatus()?;
    println!(
        "SMTC current: {:?} / {:?}; status {}; position {:.2}s; end {:.2}s",
        info.Title()?.to_string_lossy(),
        info.Artist()?.to_string_lossy(),
        status.0,
        timeline.Position()?.Duration as f64 / 10_000_000.,
        timeline.EndTime()?.Duration as f64 / 10_000_000.,
    );
    Ok(true)
}

fn fixture(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let lyrics = args.iter().any(|arg| arg == "--lyrics");
    let (title, artist, duration) = if lyrics {
        (LYRIC_TITLE, LYRIC_ARTIST, 225)
    } else {
        (DEMO_TITLE, DEMO_ARTIST, 213)
    };
    if args.iter().any(|arg| arg == "--probe") {
        return if verify_session(title)? {
            Ok(())
        } else {
            Err("The Windows current SMTC session is not the fixture.".into())
        };
    }
    let seconds = args
        .windows(2)
        .find(|pair| pair[0] == "--seconds")
        .map_or(Ok(90), |pair| pair[1].parse::<u64>())?
        .clamp(1, 3600);
    let wave = TemporaryWave(
        env::temp_dir().join(format!("nieoland-smtc-fixture-{}.wav", std::process::id())),
    );
    write_silence(&wave.0, duration)?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(wave.0.as_os_str()))?.get()?;
    let source = MediaSource::CreateFromStorageFile(&file)?;
    let item = MediaPlaybackItem::Create(&source)?;
    let display = item.GetDisplayProperties()?;
    display.SetType(MediaPlaybackType::Music)?;
    display.MusicProperties()?.SetTitle(&HSTRING::from(title))?;
    display
        .MusicProperties()?
        .SetArtist(&HSTRING::from(artist))?;
    item.ApplyDisplayProperties(&display)?;
    let player = MediaPlayer::new()?;
    player.SetSource(&item)?;
    player.SetIsLoopingEnabled(true)?;
    player.Play()?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut registered = false;
    while Instant::now() < deadline {
        if verify_session(title).unwrap_or(false) {
            registered = true;
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    if !registered {
        return Err("The fixture did not become the current Windows SMTC session.".into());
    }
    let offset = if lyrics { 13 } else { 82 };
    player.PlaybackSession()?.SetPosition(TimeSpan {
        Duration: offset * 10_000_000,
    })?;
    println!("Fixture active for {seconds}s. The source is generated silent PCM.");
    thread::sleep(Duration::from_secs(seconds));
    player.Close()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|arg| arg == "--shell-message-source") {
        return shell_message_window().map_err(Into::into);
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let result = if args.iter().any(|arg| arg == "--get-mute") {
        audio_mute()
            .map(|muted| println!("{muted}"))
            .map_err(Into::into)
    } else {
        fixture(&args)
    };
    unsafe { RoUninitialize() };
    result
}

fn audio_mute() -> windows::core::Result<bool> {
    use windows::Win32::{
        Media::Audio::{
            eMultimedia, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
            MMDeviceEnumerator,
        },
        System::Com::{CoCreateInstance, CLSCTX_ALL},
    };
    unsafe {
        let audio: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint: IAudioEndpointVolume = audio
            .GetDefaultAudioEndpoint(eRender, eMultimedia)?
            .Activate(CLSCTX_ALL, None)?;
        Ok(endpoint.GetMute()?.as_bool())
    }
}

fn shell_message_window() -> windows::core::Result<()> {
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WNDCLASSW,
                WS_EX_TOOLWINDOW, WS_POPUP,
            },
        },
    };
    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        event: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, event, wp, lp) }
    }
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        let class = w!("NieoLand.QA.ShellMessage");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            w!("NieoLand QA message source"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )?;
        thread::sleep(Duration::from_secs(12));
        DestroyWindow(hwnd)
    }
}
