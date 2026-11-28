use crate::{services, settings};
use serde::{Deserialize, Serialize};
use sherpa_rs::sherpa_rs_sys as sherpa;
use std::{
    ffi::{CStr, CString},
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::CloseHandle,
    Media::Audio::{
        eMultimedia, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEXTENSIBLE,
    },
    System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_MULTITHREADED,
        },
        Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE},
    },
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const RATE: usize = 16_000;
const VAD_FRAME: usize = 512;
const MAX_ROWS: usize = 80;
const PERIOD: Duration = Duration::from_millis(20);
const MAX_SPEECH_SECONDS: f32 = 20.0;
const PARTIAL_INTERVAL: Duration = Duration::from_millis(500);

mod blocks;
pub mod models;
mod recognition;
mod sentences;
pub const LANGUAGES: &[(&str, &str)] = &[("zh", "中文"), ("en", "英语"), ("ja", "日语")];
pub const TARGETS: &[&str] = &["仅原文", "简体中文", "英语", "日语"];

pub fn language_name(code: &str) -> &'static str {
    LANGUAGES
        .iter()
        .find(|(value, _)| *value == code)
        .map_or("日语", |(_, name)| *name)
}

fn recognition_language(code: &str) -> &'static CStr {
    match code {
        "zh" => c"zh",
        "en" => c"en",
        _ => c"ja",
    }
}

fn translation_request(
    config: &settings::TranslateSettings,
    text: String,
) -> Option<services::translation::Request> {
    let target = config.caption_target.as_str();
    let source = match config.caption_source.as_str() {
        "zh" => "简体中文",
        "en" => "英语",
        _ => "日语",
    };
    if !TARGETS[1..].contains(&target) || source == target {
        return None;
    }
    Some(services::translation::Request {
        input: text,
        source: source.into(),
        target: target.into(),
    })
}
const SILERO: &str =
    "R4kSo1997/sherpa-onnx-silero-vad-v5/resolve/4a6e5a75370a3ca741c950f8feda0dbed11c18ac";

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct State {
    pub running: bool,
    pub status: String,
    pub level: f32,
    pub rows: Vec<Row>,
    pub updated_ms: u64,
    pub language: String,
    pub target: String,
    pub partial: Option<Row>,
    pub downloading: bool,
}

#[derive(Clone, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Row {
    pub id: u64,
    #[serde(alias = "ja")]
    pub text: String,
    #[serde(alias = "zh")]
    pub translated: String,
    pub error: String,
    pub pending: bool,
}

impl State {
    pub fn latest(&self) -> Option<&Row> {
        self.partial.as_ref().or_else(|| self.rows.last())
    }
}

fn snapshot() -> PathBuf {
    settings::data_dir().join("live.json")
}

fn clear_marker() -> PathBuf {
    settings::data_dir().join("live.clear")
}

pub fn read() -> State {
    fs::read(snapshot())
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default()
}

pub fn clear() {
    let path = clear_marker();
    if fs::write(&path, []).is_ok() {
        let mut state = read();
        if !state.running {
            state.rows.clear();
            state.partial = None;
            state.updated_ms = 0;
            let _ = publish(&state);
        }
    }
}

pub fn reset() {
    let _ = fs::remove_file(snapshot());
    let _ = fs::remove_file(clear_marker());
}

/// Start the `--listen` subtitle worker for the current executable. The native
/// resident entry used to own this; the eframe entry needs it too, otherwise the
/// "开始聆听" button does nothing.
#[cfg(windows)]
pub fn spawn_caption() -> Option<std::process::Child> {
    reset();
    let exe = std::env::current_exe().ok()?;
    std::process::Command::new(exe)
        .arg("--listen")
        .env("NIEOLAND_LIVE_PARENT_PID", std::process::id().to_string())
        .spawn()
        .ok()
}

pub fn spawn_model_download() -> Option<std::process::Child> {
    std::process::Command::new(std::env::current_exe().ok()?)
        .arg("--caption-model-download")
        .env("NIEOLAND_LIVE_PARENT_PID", std::process::id().to_string())
        .spawn()
        .ok()
}

pub fn download_model() {
    if watch_parent().is_err() || fs::create_dir_all(settings::data_dir()).is_err() {
        return;
    }
    let mut state = read();
    state.running = false;
    state.downloading = true;
    state.status = "正在连接模型下载服务器…".into();
    let _ = publish(&state);
    let config = settings::Settings::load().translate;
    let result = models::selected(&config.caption_model)
        .map_err(Into::into)
        .and_then(|model| ensure_models(&mut state, model));
    state.downloading = false;
    state.status = match result {
        Ok(()) => "模型下载完成，可开始聆听".into(),
        Err(error) => format!("模型下载失败：{error}"),
    };
    let _ = publish(&state);
}

pub fn child_exited() {
    let mut state = read();
    if state.downloading {
        state.downloading = false;
        state.status = "模型下载进程已退出，可重新下载".into();
        let _ = publish(&state);
        return;
    }
    if state.running || state.status.is_empty() {
        state.running = false;
        state.level = 0.0;
        state.status = "语音识别进程已退出，请重新开始聆听".into();
        let _ = publish(&state);
    }
}

pub fn stopped() {
    let mut state = read();
    state.running = false;
    state.level = 0.0;
    state.status = if state.downloading {
        "已取消模型下载"
    } else {
        "已停止聆听"
    }
    .into();
    state.downloading = false;
    for row in &mut state.rows {
        if row.pending {
            row.pending = false;
            row.error = "翻译已停止".into();
        }
    }
    let _ = publish(&state);
}

fn publish(state: &State) -> Result<()> {
    let path = snapshot();
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, serde_json::to_vec(state)?)?;
    fs::rename(temporary, path)?;
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn watch_parent() -> Result<()> {
    let Some(pid) = crate::env_value("LIVE_PARENT_PID") else {
        return Ok(());
    };
    let pid = pid.to_string_lossy().parse::<u32>()?;
    // The handles are owned by this child and the OS closes them when the child exits.
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? };
    let raw = parent.0 as isize;
    thread::spawn(move || {
        unsafe {
            let parent = windows::Win32::Foundation::HANDLE(raw as *mut _);
            WaitForSingleObject(parent, INFINITE);
            let _ = CloseHandle(parent);
        }
        std::process::exit(0);
    });
    Ok(())
}

pub fn run() {
    if watch_parent().is_err() || fs::create_dir_all(settings::data_dir()).is_err() {
        return;
    }

    let mut state = State {
        running: true,
        status: "正在连接下载服务器…".into(),
        ..State::default()
    };
    let _ = publish(&state);
    if let Err(error) = listen(&mut state) {
        state.running = false;
        state.level = 0.0;
        state.status = error.to_string();
        let _ = publish(&state);
    }
}

fn listen(state: &mut State) -> Result<()> {
    let (start_audio, audio) = start_capture();
    audio.recv()??;
    let config = settings::Settings::load().translate;
    state.language = config.caption_source.clone();
    state.target = config.caption_target.clone();
    let model = models::selected(&config.caption_model)?;
    if !model.ready() {
        return Err("请先下载所选的识别模型，再开始聆听".into());
    }
    state.status = format!("正在加载 {}…", model.title);
    publish(state)?;
    let recognizer =
        recognition::Worker::new(model.paths(&models::root()), config.caption_source.clone())?;
    let mut vad = Vad::new(&models::root().join("silero_vad.onnx"))?;
    start_audio.send(())?;

    let (request, jobs) = mpsc::sync_channel::<(u64, services::translation::Request)>(32);
    let (translated, updates) = mpsc::channel();
    let translation_enabled =
        !config.api_key.trim().is_empty() && translation_request(&config, String::new()).is_some();
    if translation_enabled {
        let jobs = std::sync::Arc::new(std::sync::Mutex::new(jobs));
        for _ in 0..2 {
            let jobs = jobs.clone();
            let translated = translated.clone();
            let translate = config.clone();
            thread::spawn(move || loop {
                let job = jobs
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .recv();
                let Ok((id, request)) = job else {
                    return;
                };
                let result = services::translation::subtitle(&translate, &request);
                if translated.send((id, result)).is_err() {
                    return;
                }
            });
        }
    }

    state.status = "聆听中".into();
    publish(state)?;
    let mut pending = Vec::with_capacity(VAD_FRAME * 2);
    let mut next_id = 0;
    let mut epoch = 0;
    let mut assembler = sentences::Assembler::default();
    let mut partial_at = Instant::now() - PARTIAL_INTERVAL;
    let mut published_level = 0.0_f32;
    let mut level_at = Instant::now();
    let mut last_publish = Instant::now();
    let mut dirty = false;
    loop {
        let samples = audio.recv()??;
        let peak = samples
            .iter()
            .map(|sample| sample.abs())
            .fold(0.0, f32::max);
        state.level = (peak * 2.0).clamp(0.0, 1.0).max(state.level * 0.80);
        pending.extend(samples);
        let mut frames = pending.chunks_exact(VAD_FRAME);
        for frame in &mut frames {
            vad.accept(frame);
        }
        let remainder = frames.remainder().len();
        let consumed = pending.len() - remainder;
        pending.drain(..consumed);

        if fs::remove_file(clear_marker()).is_ok() {
            state.rows.clear();
            state.partial = None;
            state.updated_ms = 0;
            epoch += 1;
            next_id += 1;
            recognizer.clear();
            assembler.clear();
            vad.reset();
            dirty = true;
        }
        while let Some(segment) = vad.pop() {
            recognizer.submit(recognition::Job {
                epoch,
                id: next_id,
                final_result: true,
                samples: segment,
            })?;
            next_id += 1;
        }
        if partial_at.elapsed() >= PARTIAL_INTERVAL {
            if let Some(samples) = vad.partial_audio() {
                recognizer.submit(recognition::Job {
                    epoch,
                    id: next_id,
                    final_result: false,
                    samples,
                })?;
                partial_at = Instant::now();
            }
        }
        let status = if vad.detected() {
            "正在识别…"
        } else {
            "聆听中"
        };
        if state.status != status {
            state.status = status.into();
            dirty = true;
        }
        for decoded in recognizer.results.try_iter() {
            for id in assembler.apply(state, decoded, epoch, next_id) {
                if translation_enabled {
                    let row = state.rows.iter_mut().find(|row| row.id == id).unwrap();
                    if let Some(job) = translation_request(&config, row.text.clone()) {
                        match request.try_send((id, job)) {
                            Ok(()) => row.pending = true,
                            Err(_) => row.error = "翻译队列已满，本句仅保留原文".into(),
                        }
                    }
                }
            }
            dirty = true;
        }
        for (id, result) in updates.try_iter() {
            let latest =
                state.partial.is_none() && state.rows.last().is_some_and(|row| row.id == id);
            if let Some(row) = state.rows.iter_mut().find(|row| row.id == id) {
                row.pending = false;
                match result {
                    Ok(text) => row.translated = text,
                    Err(error) => row.error = error,
                }
                if latest {
                    state.updated_ms = now_ms();
                }
                dirty = true;
            }
        }

        if level_at.elapsed() >= Duration::from_millis(100)
            && ((state.level - published_level).abs() >= 0.02
                || (state.level < 0.005 && published_level != 0.0))
        {
            if state.level < 0.005 {
                state.level = 0.0;
            }
            published_level = state.level;
            level_at = Instant::now();
            dirty = true;
        }
        if dirty && last_publish.elapsed() >= Duration::from_millis(20) {
            // A reader may transiently hold the previous snapshot. Retry at the next audio block.
            if publish(state).is_ok() {
                dirty = false;
                last_publish = Instant::now();
            }
        }
    }
}

fn normalize_gain(samples: &mut [f32]) {
    let peak = samples
        .iter()
        .map(|sample| sample.abs())
        .fold(0.0, f32::max);
    if peak > 0.0001 {
        let gain = (0.85 / peak).clamp(1.0, 6.0);
        for sample in samples {
            *sample = (*sample * gain).clamp(-1.0, 1.0);
        }
    }
}

fn ensure_models(state: &mut State, model: &models::Spec) -> Result<()> {
    fs::create_dir_all(model.directory())?;
    let files = model.resources(&models::root());
    let total: u64 = files
        .iter()
        .filter(|file| file_size(&file.path) != file.size)
        .map(|file| file.size)
        .sum();
    if total == 0 {
        fs::write(model.directory().join("MODEL_LICENSE.txt"), model.license())?;
        return Ok(());
    }

    let client: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(25)))
        .timeout_recv_body(Some(Duration::from_secs(1800)))
        .build()
        .into();
    let custom = std::env::var("HF_ENDPOINT").unwrap_or_default();
    let endpoints = [
        custom.trim().trim_end_matches('/'),
        "https://huggingface.co",
        "https://hf-mirror.com",
    ];
    let mut done = 0_u64;
    for file in files {
        let models::Resource {
            path,
            repo,
            name,
            size,
        } = file;
        if file_size(&path) == size {
            continue;
        }
        let mut urls: Vec<_> = endpoints
            .iter()
            .filter(|endpoint| endpoint.starts_with("https://"))
            .map(|endpoint| format!("{endpoint}/{repo}/{name}?download=true"))
            .collect();
        urls.dedup();
        if name == "silero_vad.onnx" {
            urls.push("https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx".into());
        }
        let mut last_report = Instant::now() - Duration::from_secs(1);
        let mut progress = |bytes| {
            if last_report.elapsed() >= Duration::from_millis(500) {
                let received = done + bytes;
                state.status = format!(
                    "正在下载识别模型 {:.0}%（{:.0} / {:.0} MB）",
                    received as f64 * 100.0 / total as f64,
                    received as f64 / 1e6,
                    total as f64 / 1e6,
                );
                let _ = publish(state);
                last_report = Instant::now();
            }
        };
        let mut success = false;
        for url in urls {
            if download(&client, &url, &path, size, &mut progress).is_ok() {
                success = true;
                break;
            }
        }
        if !success {
            return Err("模型下载失败，检查网络或代理后再点一次会接着下载".into());
        }
        done += size;
    }
    fs::write(model.directory().join("MODEL_LICENSE.txt"), model.license())?;
    Ok(())
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn download(
    client: &ureq::Agent,
    url: &str,
    path: &Path,
    size: u64,
    progress: &mut impl FnMut(u64),
) -> Result<()> {
    let partial = path.with_file_name(format!(
        "{}.part",
        path.file_name().unwrap().to_string_lossy()
    ));
    let mut offset = file_size(&partial);
    if offset == size {
        fs::rename(&partial, path)?;
        return Ok(());
    }
    if offset > size {
        offset = 0;
    }
    let mut request = client.get(url).header("Accept-Encoding", "identity");
    if offset > 0 {
        request = request.header("Range", format!("bytes={offset}-"));
    }
    let mut response = request.call()?;
    match response.status().as_u16() {
        200 => offset = 0,
        206 if offset > 0 => {
            let expected = format!("bytes {offset}-{}/{size}", size - 1);
            let range = response
                .headers()
                .get("Content-Range")
                .and_then(|value| value.to_str().ok());
            if range != Some(expected.as_str()) {
                return Err("模型下载的续传范围不匹配".into());
            }
        }
        _ => return Err("模型下载服务器返回错误".into()),
    }

    let mut output = OpenOptions::new()
        .create(true)
        .write(true)
        .append(offset > 0)
        .truncate(offset == 0)
        .open(&partial)?;
    let mut input = response
        .body_mut()
        .with_config()
        .limit(size - offset + 1)
        .reader();
    let mut buffer = vec![0_u8; 128 * 1024];
    progress(offset);
    loop {
        let length = input.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        if offset + length as u64 > size {
            return Err("模型下载大小不匹配".into());
        }
        output.write_all(&buffer[..length])?;
        offset += length as u64;
        progress(offset);
    }
    if offset != size {
        return Err("模型下载未完成".into());
    }
    drop(output);
    fs::rename(&partial, path)?;
    Ok(())
}

fn c_path(path: &Path) -> Result<CString> {
    Ok(CString::new(path.to_str().ok_or("无法读取模型文件路径")?)?)
}

struct Decoder(*const sherpa::SherpaOnnxOfflineRecognizer);

impl Decoder {
    fn new(paths: &models::Paths, language: &str) -> Result<Self> {
        let model = c_path(&paths.model)?;
        let decoder = c_path(&paths.decoder)?;
        let tokens = c_path(&paths.tokens)?;
        unsafe {
            // Unset Sherpa model families and options use the native C API defaults.
            let mut config: sherpa::SherpaOnnxOfflineRecognizerConfig = std::mem::zeroed();
            config.feat_config.sample_rate = RATE as i32;
            config.feat_config.feature_dim = 80;
            match paths.kind {
                models::Kind::Whisper => {
                    config.model_config.whisper.encoder = model.as_ptr();
                    config.model_config.whisper.decoder = decoder.as_ptr();
                    config.model_config.whisper.language = recognition_language(language).as_ptr();
                    config.model_config.whisper.task = c"transcribe".as_ptr();
                    config.model_config.model_type = c"whisper".as_ptr();
                }
                models::Kind::SenseVoice => {
                    config.model_config.sense_voice.model = model.as_ptr();
                    config.model_config.sense_voice.language =
                        recognition_language(language).as_ptr();
                    config.model_config.sense_voice.use_itn = 1;
                    config.model_config.model_type = c"sense_voice".as_ptr();
                }
            }
            config.model_config.tokens = tokens.as_ptr();
            config.model_config.provider = c"cpu".as_ptr();
            config.model_config.num_threads = 6;
            config.decoding_method = c"greedy_search".as_ptr();
            let recognizer = sherpa::SherpaOnnxCreateOfflineRecognizer(&config);
            if recognizer.is_null() {
                return Err("中英日识别模型加载失败".into());
            }
            Ok(Self(recognizer))
        }
    }

    fn transcribe(&self, samples: &[f32]) -> String {
        unsafe {
            let stream = sherpa::SherpaOnnxCreateOfflineStream(self.0);
            if stream.is_null() {
                return String::new();
            }
            sherpa::SherpaOnnxAcceptWaveformOffline(
                stream,
                RATE as i32,
                samples.as_ptr(),
                samples.len() as i32,
            );
            sherpa::SherpaOnnxDecodeOfflineStream(self.0, stream);
            let result = sherpa::SherpaOnnxGetOfflineStreamResult(stream);
            #[cfg(test)]
            if let Some(result) = result.as_ref() {
                eprintln!(
                    "ASR metadata: tokens={} timestamps={}",
                    result.count,
                    !result.timestamps.is_null()
                );
            }
            let text = result
                .as_ref()
                .filter(|result| !result.text.is_null())
                .map(|result| {
                    CStr::from_ptr(result.text)
                        .to_string_lossy()
                        .trim()
                        .to_owned()
                })
                .unwrap_or_default();
            if !result.is_null() {
                sherpa::SherpaOnnxDestroyOfflineRecognizerResult(result);
            }
            sherpa::SherpaOnnxDestroyOfflineStream(stream);
            text
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { sherpa::SherpaOnnxDestroyOfflineRecognizer(self.0) }
    }
}

struct Vad {
    handle: *const sherpa::SherpaOnnxVoiceActivityDetector,
    blocks: blocks::Blocks,
}

impl Vad {
    fn new(model: &Path) -> Result<Self> {
        let model = c_path(model)?;
        unsafe {
            let mut config: sherpa::SherpaOnnxVadModelConfig = std::mem::zeroed();
            config.sample_rate = RATE as i32;
            config.provider = c"cpu".as_ptr();
            config.num_threads = 1;
            config.silero_vad = sherpa::SherpaOnnxSileroVadModelConfig {
                model: model.as_ptr(),
                threshold: 0.5,
                min_silence_duration: 0.6,
                min_speech_duration: 0.20,
                max_speech_duration: MAX_SPEECH_SECONDS,
                window_size: VAD_FRAME as i32,
            };
            let vad = sherpa::SherpaOnnxCreateVoiceActivityDetector(&config, 30.0);
            if vad.is_null() {
                return Err("语音活动检测模型加载失败".into());
            }
            Ok(Self {
                handle: vad,
                blocks: blocks::Blocks::default(),
            })
        }
    }

    fn detected(&self) -> bool {
        unsafe { sherpa::SherpaOnnxVoiceActivityDetectorDetected(self.handle) != 0 }
    }

    fn reset(&mut self) {
        unsafe { sherpa::SherpaOnnxVoiceActivityDetectorReset(self.handle) };
        self.blocks = blocks::Blocks::default();
    }

    fn partial_audio(&self) -> Option<Vec<f32>> {
        self.blocks.partial()
    }

    fn accept(&mut self, samples: &[f32]) {
        unsafe {
            sherpa::SherpaOnnxVoiceActivityDetectorAcceptWaveform(
                self.handle,
                samples.as_ptr(),
                samples.len() as i32,
            )
        };
        let mut ended = None;
        unsafe {
            while sherpa::SherpaOnnxVoiceActivityDetectorEmpty(self.handle) == 0 {
                let segment = sherpa::SherpaOnnxVoiceActivityDetectorFront(self.handle);
                if let Some(segment) = segment.as_ref() {
                    ended = Some(segment.start.max(0) as usize + segment.n.max(0) as usize);
                }
                if !segment.is_null() {
                    sherpa::SherpaOnnxDestroySpeechSegment(segment);
                }
                sherpa::SherpaOnnxVoiceActivityDetectorPop(self.handle);
            }
        }
        self.blocks.accept(samples, self.detected(), ended);
    }

    fn pop(&mut self) -> Option<Vec<f32>> {
        self.blocks.pop()
    }
}

impl Drop for Vad {
    fn drop(&mut self) {
        unsafe { sherpa::SherpaOnnxDestroyVoiceActivityDetector(self.handle) }
    }
}

type Audio = std::result::Result<Vec<f32>, String>;

fn start_capture() -> (mpsc::Sender<()>, mpsc::Receiver<Audio>) {
    let (start, ready) = mpsc::channel();
    let (send, receive) = mpsc::sync_channel(150);
    thread::spawn(move || {
        if let Err(error) = capture(ready, &send) {
            let _ = send.send(Err(format!("系统音频采集不可用（{error}）")));
        }
    });
    (start, receive)
}

fn capture(start: mpsc::Receiver<()>, send: &mpsc::SyncSender<Audio>) -> Result<()> {
    let _com = Com::new()?;
    let source = Loopback::open()?;
    send.send(Ok(Vec::new())).map_err(|_| "字幕已停止")?;
    start.recv()?;
    unsafe { source.client.Start()? };
    let mut resampler = Resampler::new(source.rate);
    loop {
        let mut block = Vec::new();
        source.read(&mut resampler, &mut block)?;
        if block.is_empty() {
            // WASAPI can stop delivering packets while the endpoint is silent.
            // Keep VAD time moving so the last utterance still reaches the decoder.
            block.resize(RATE / 50, 0.0);
        }
        match send.try_send(Ok(block)) {
            Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
            Err(mpsc::TrySendError::Disconnected(_)) => return Ok(()),
        }
        thread::sleep(PERIOD);
    }
}

struct Com;

impl Com {
    fn new() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

enum SampleFormat {
    Float32,
    Int16,
    Int24,
    Int32,
}

impl SampleFormat {
    fn from_tag(tag: u32, bits: u16) -> Result<Self> {
        match (tag, bits) {
            (3, 32) => Ok(Self::Float32),
            (1, 16) => Ok(Self::Int16),
            (1, 24) => Ok(Self::Int24),
            (1, 32) => Ok(Self::Int32),
            _ => Err("无法识别系统音频格式".into()),
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Int16 => 2,
            Self::Int24 => 3,
            _ => 4,
        }
    }

    fn value(&self, sample: &[u8]) -> f32 {
        match self {
            Self::Float32 => {
                let value = f32::from_le_bytes(sample.try_into().unwrap());
                if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            }
            Self::Int16 => i16::from_le_bytes(sample.try_into().unwrap()) as f32 / 32_768.0,
            Self::Int24 => {
                i32::from_le_bytes([0, sample[0], sample[1], sample[2]]) as f32 / 2_147_483_648.0
            }
            Self::Int32 => i32::from_le_bytes(sample.try_into().unwrap()) as f32 / 2_147_483_648.0,
        }
    }
}

struct Loopback {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    format: SampleFormat,
    channels: usize,
    stride: usize,
    rate: usize,
}

impl Loopback {
    fn open() -> Result<Self> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let endpoint = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
            let mix_ptr = client.GetMixFormat()?;
            if mix_ptr.is_null() {
                return Err("系统音频设备未提供混音格式".into());
            }
            let mix = mix_ptr.read_unaligned();
            let layout = (|| {
                let mut tag = u32::from(mix.wFormatTag);
                if tag == 0xfffe && mix.cbSize >= 22 {
                    tag = mix_ptr
                        .cast::<WAVEFORMATEXTENSIBLE>()
                        .read_unaligned()
                        .SubFormat
                        .data1;
                }
                let format = SampleFormat::from_tag(tag, mix.wBitsPerSample)?;
                let channels = usize::from(mix.nChannels);
                let stride = usize::from(mix.nBlockAlign);
                let rate = mix.nSamplesPerSec as usize;
                if channels == 0 || stride < channels * format.bytes() || rate == 0 {
                    return Err("系统音频混音格式无效".into());
                }
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    1_000_000,
                    0,
                    mix_ptr,
                    None,
                )?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>((format, channels, stride, rate))
            })();
            CoTaskMemFree(Some(mix_ptr.cast()));
            let (format, channels, stride, rate) = layout?;
            let capture = client.GetService()?;
            Ok(Self {
                client,
                capture,
                format,
                channels,
                stride,
                rate,
            })
        }
    }

    fn read(&self, resampler: &mut Resampler, output: &mut Vec<f32>) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0_u32;
                let mut flags = 0_u32;
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                if frames == 0 || data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0
                {
                    for _ in 0..frames {
                        resampler.add(0.0, output);
                    }
                } else {
                    let bytes = std::slice::from_raw_parts(data, frames as usize * self.stride);
                    let sample_size = self.format.bytes();
                    for frame in bytes.chunks_exact(self.stride) {
                        let mono = frame[..self.channels * sample_size]
                            .chunks_exact(sample_size)
                            .map(|sample| self.format.value(sample))
                            .sum::<f32>()
                            / self.channels as f32;
                        resampler.add(mono, output);
                    }
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

struct Resampler {
    rate: usize,
    phase: usize,
    sum: f32,
    count: u32,
}

impl Resampler {
    fn new(rate: usize) -> Self {
        Self {
            rate,
            phase: 0,
            sum: 0.0,
            count: 0,
        }
    }

    fn add(&mut self, sample: f32, output: &mut Vec<f32>) {
        self.sum += sample;
        self.count += 1;
        self.phase += RATE;
        if self.phase >= self.rate {
            let value = self.sum / self.count as f32;
            while self.phase >= self.rate {
                self.phase -= self.rate;
                output.push(value);
            }
            self.sum = 0.0;
            self.count = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_results_never_finalize_and_old_results_cannot_restore_cleared_text() {
        let mut state = State::default();
        let mut assembler = sentences::Assembler::default();
        let decoded = |epoch, id, final_result, text: &str| recognition::Decoded {
            epoch,
            id,
            final_result,
            text: text.into(),
        };
        assert!(assembler
            .apply(&mut state, decoded(0, 0, false, "hello"), 0, 0)
            .is_empty());
        assert!(state.rows.is_empty());
        assert_eq!(state.partial.as_ref().unwrap().text, "hello");
        assert!(assembler
            .apply(&mut state, decoded(0, 0, false, "hello world"), 0, 0)
            .is_empty());
        assert_eq!(state.partial.as_ref().unwrap().text, "hello world");
        assert_eq!(
            assembler.apply(&mut state, decoded(0, 0, true, "Hello world."), 0, 1),
            vec![0]
        );
        assert!(state.partial.is_none());
        assert_eq!(state.rows.len(), 1);
        assert!(assembler
            .apply(&mut state, decoded(0, 0, false, "stale"), 0, 1)
            .is_empty());
        assert!(state.partial.is_none());
        assert!(assembler
            .apply(&mut state, decoded(0, 0, true, "duplicate"), 0, 1)
            .is_empty());
        state.rows.clear();
        assert!(assembler
            .apply(&mut state, decoded(0, 1, false, "old epoch"), 1, 2)
            .is_empty());
        assert!(state.latest().is_none());
    }

    #[test]
    #[ignore = "requires local model and NIEOLAND_ASR_TEST_DATA; feeds audio in real time"]
    fn rolling_recognition_publishes_before_sentence_end() {
        let root =
            std::env::var_os("NIEOLAND_ASR_TEST_MODELS").map_or_else(models::root, PathBuf::from);
        let model = models::selected(
            &std::env::var("NIEOLAND_ASR_TEST_MODEL").unwrap_or_else(|_| "whisper-base".into()),
        )
        .unwrap();
        let recognizer = recognition::Worker::new(model.paths(&root), "en".into()).unwrap();
        let mut vad = Vad::new(&models::root().join("silero_vad.onnx")).unwrap();
        let path =
            c_path(&PathBuf::from(std::env::var("NIEOLAND_ASR_TEST_DATA").unwrap()).join("en.wav"))
                .unwrap();
        let wave = unsafe { sherpa::SherpaOnnxReadWave(path.as_ptr()) };
        assert!(!wave.is_null());
        let mut audio = unsafe {
            std::slice::from_raw_parts((*wave).samples, (*wave).num_samples as usize).to_vec()
        };
        unsafe { sherpa::SherpaOnnxFreeWave(wave) };
        audio.extend(vec![0.0; RATE * 2]);
        audio.resize(audio.len().div_ceil(VAD_FRAME) * VAD_FRAME, 0.0);
        let start = Instant::now();
        let mut id = 0;
        let mut state = State::default();
        let mut assembler = sentences::Assembler::default();
        let mut first_partial = None;
        let mut first_final_submitted = None;
        let mut final_count = 0;
        let mut partial_count = 0;
        for (index, frame) in audio.chunks_exact(VAD_FRAME).enumerate() {
            vad.accept(frame);
            while let Some(segment) = vad.pop() {
                first_final_submitted.get_or_insert(start.elapsed());
                recognizer
                    .submit(recognition::Job {
                        epoch: 0,
                        id,
                        final_result: true,
                        samples: segment,
                    })
                    .unwrap();
                id += 1;
            }
            if index % 16 == 0 {
                if let Some(samples) = vad.partial_audio() {
                    recognizer
                        .submit(recognition::Job {
                            epoch: 0,
                            id,
                            final_result: false,
                            samples,
                        })
                        .unwrap();
                }
            }
            for event in recognizer.results.try_iter() {
                if !event.final_result && !event.text.is_empty() {
                    first_partial.get_or_insert(start.elapsed());
                    partial_count += 1;
                }
                if event.final_result {
                    final_count += 1;
                }
                assembler.apply(&mut state, event, 0, id);
            }
            let target = Duration::from_secs_f64(((index + 1) * VAD_FRAME) as f64 / RATE as f64);
            if let Some(wait) = target.checked_sub(start.elapsed()) {
                thread::sleep(wait);
            }
        }
        let drain = Instant::now();
        while final_count < id && drain.elapsed() < Duration::from_secs(8) {
            if let Ok(event) = recognizer.results.recv_timeout(Duration::from_millis(100)) {
                if event.final_result {
                    final_count += 1;
                }
                assembler.apply(&mut state, event, 0, id);
            }
        }
        println!("ROLLING {} first_partial={:?} first_sentence_end={:?} partials={partial_count} finals={final_count} text={:?}", model.title, first_partial, first_final_submitted, state.rows.iter().map(|row| &row.text).collect::<Vec<_>>());
        assert!(first_partial.unwrap() < first_final_submitted.unwrap());
        assert!(partial_count >= 2);
        assert_eq!(final_count, id);
    }

    #[test]
    fn subtitle_languages_and_targets_are_independent_of_text_translation() {
        let mut config = settings::TranslateSettings::default();
        config.source_language = "韩语".into();
        config.target_language = "法语".into();
        for (code, name) in [("zh", "简体中文"), ("en", "英语"), ("ja", "日语")] {
            config.caption_source = code.into();
            assert_eq!(recognition_language(code).to_str().unwrap(), code);
            for target in ["简体中文", "英语", "日语"] {
                config.caption_target = target.into();
                let request = translation_request(&config, "字幕".into());
                if name == target {
                    assert!(request.is_none());
                } else {
                    let request = request.unwrap();
                    assert_eq!(request.source, name);
                    assert_eq!(request.target, target);
                }
            }
        }
        config.caption_target = "仅原文".into();
        assert!(translation_request(&config, "test".into()).is_none());
        let legacy: Row = serde_json::from_str(r#"{"ja":"原文","zh":"译文"}"#).unwrap();
        assert_eq!(legacy.text, "原文");
        assert_eq!(legacy.translated, "译文");
    }

    #[test]
    #[ignore = "requires downloaded Whisper base model and NIEOLAND_ASR_TEST_DATA WAV fixtures"]
    fn decode_three_language_samples() {
        let samples =
            PathBuf::from(std::env::var("NIEOLAND_ASR_TEST_DATA").expect("fixture folder"));
        let root =
            std::env::var_os("NIEOLAND_ASR_TEST_MODELS").map_or_else(models::root, PathBuf::from);
        let model = models::selected(
            &std::env::var("NIEOLAND_ASR_TEST_MODEL").unwrap_or_else(|_| "whisper-base".into()),
        )
        .unwrap();
        for code in ["zh", "en", "ja"] {
            let loaded = Instant::now();
            let decoder = Decoder::new(&model.paths(&root), code).unwrap();
            let load_seconds = loaded.elapsed().as_secs_f32();
            let path = c_path(&samples.join(format!("{code}.wav"))).unwrap();
            let wave = unsafe { sherpa::SherpaOnnxReadWave(path.as_ptr()) };
            assert!(!wave.is_null());
            let (audio, rate) = unsafe {
                let value = &*wave;
                (
                    std::slice::from_raw_parts(value.samples, value.num_samples as usize).to_vec(),
                    value.sample_rate,
                )
            };
            unsafe { sherpa::SherpaOnnxFreeWave(wave) };
            assert_eq!(rate, RATE as i32);
            let start = Instant::now();
            let mut vad = Vad::new(&settings::data_dir().join("models/silero_vad.onnx")).unwrap();
            let mut padded = audio.clone();
            padded.extend(vec![0.0; RATE * 2]);
            padded.resize(padded.len().div_ceil(VAD_FRAME) * VAD_FRAME, 0.0);
            for frame in padded.chunks_exact(VAD_FRAME) {
                vad.accept(frame);
            }
            let mut parts = Vec::new();
            while let Some(mut segment) = vad.pop() {
                normalize_gain(&mut segment);
                parts.push(decoder.transcribe(&segment));
            }
            assert!(!parts.is_empty(), "VAD must detect {code} speech");
            let text = parts.join(" ");
            println!(
                "ASR {code}: load={load_seconds:.2}s audio={:.2}s decode={:.2}s text={text}",
                audio.len() as f32 / RATE as f32,
                start.elapsed().as_secs_f32()
            );
            assert!(!text.is_empty());
            match code {
                "zh" => assert!(text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))),
                "ja" => assert!(text.chars().any(|c| ('\u{3040}'..='\u{30ff}').contains(&c))),
                _ => assert!(text.chars().any(|c| c.is_ascii_alphabetic())),
            }
        }
    }

    #[test]
    #[ignore = "requires local Whisper model and NIEOLAND_ASR_TEST_DATA WAV fixtures"]
    fn breath_pause_keeps_one_recognition_context() {
        let path = PathBuf::from(std::env::var("NIEOLAND_ASR_TEST_DATA").unwrap()).join("en.wav");
        let path = c_path(&path).unwrap();
        let wave = unsafe { sherpa::SherpaOnnxReadWave(path.as_ptr()) };
        assert!(!wave.is_null());
        let mut audio = unsafe {
            assert_eq!((*wave).sample_rate, RATE as i32);
            std::slice::from_raw_parts((*wave).samples, (*wave).num_samples as usize).to_vec()
        };
        unsafe { sherpa::SherpaOnnxFreeWave(wave) };
        audio.splice(RATE * 14 / 5..RATE * 14 / 5, vec![0.0; RATE * 17 / 20]);
        audio.extend(vec![0.0; RATE * 2]);
        audio.resize(audio.len().div_ceil(VAD_FRAME) * VAD_FRAME, 0.0);
        let mut vad = Vad::new(&models::root().join("silero_vad.onnx")).unwrap();
        let decoder = Decoder::new(
            &models::selected("whisper-base")
                .unwrap()
                .paths(&models::root()),
            "en",
        )
        .unwrap();
        let mut results = Vec::new();
        for frame in audio.chunks_exact(VAD_FRAME) {
            vad.accept(frame);
            while let Some(mut block) = vad.pop() {
                normalize_gain(&mut block);
                results.push(decoder.transcribe(&block));
            }
        }
        println!(
            "BREATH inserted_pause=0.85s blocks={} text={results:?}",
            results.len()
        );
        assert_eq!(
            results.len(),
            1,
            "a breath should keep both sides in the same ASR context"
        );
        let text = results[0].to_lowercase();
        assert!(text.contains("tribal") && text.contains("gold"));
        assert!(vad.partial_audio().is_none());
    }

    #[test]
    #[ignore = "requires local Whisper model and NIEOLAND_ASR_TEST_DATA WAV fixtures"]
    fn long_playback_keeps_audio_blocks_bounded() {
        let path = PathBuf::from(std::env::var("NIEOLAND_ASR_TEST_DATA").unwrap()).join("en.wav");
        let path = c_path(&path).unwrap();
        let wave = unsafe { sherpa::SherpaOnnxReadWave(path.as_ptr()) };
        assert!(!wave.is_null());
        let sample = unsafe {
            assert_eq!((*wave).sample_rate, RATE as i32);
            std::slice::from_raw_parts((*wave).samples, (*wave).num_samples as usize).to_vec()
        };
        unsafe { sherpa::SherpaOnnxFreeWave(wave) };
        let mut audio = sample.repeat(4);
        audio.extend(vec![0.0; RATE * 2]);
        audio.resize(audio.len().div_ceil(VAD_FRAME) * VAD_FRAME, 0.0);
        let mut vad = Vad::new(&models::root().join("silero_vad.onnx")).unwrap();
        let decoder = Decoder::new(
            &models::selected("whisper-base")
                .unwrap()
                .paths(&models::root()),
            "en",
        )
        .unwrap();
        let mut assembler = sentences::Assembler::default();
        let mut state = State::default();
        let mut count = 0;
        for frame in audio.chunks_exact(VAD_FRAME) {
            vad.accept(frame);
            while let Some(mut block) = vad.pop() {
                assert!(block.len() <= blocks::MAX_AUDIO);
                normalize_gain(&mut block);
                let text = decoder.transcribe(&block);
                println!(
                    "LONG block={count} seconds={:.2} text={text:?}",
                    block.len() as f32 / RATE as f32
                );
                let rows = assembler.apply(
                    &mut state,
                    recognition::Decoded {
                        epoch: 0,
                        id: count,
                        final_result: true,
                        text,
                    },
                    0,
                    count + 1,
                );
                assert_eq!(rows.len(), 1);
                count += 1;
            }
        }
        assert!(count >= 4);
        assert_eq!(state.rows.len(), count as usize);
        assert!(vad.partial_audio().is_none());
    }
}
