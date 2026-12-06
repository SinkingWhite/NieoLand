//! One Lyrix adapter for every player; networking stays in the --fetch worker.
use super::{
    FetchError, Lyrics, LyricsLine, LyricsWord, Request, MAX_LINES, MAX_LINE_TEXT, MAX_TEXT,
};
use lyrix::{models::LyricsData, MusicPlayer};
use std::{io::Read, path::Path, time::Duration};

/// SMTC IDs may be executable paths or packaged application IDs. Keep aliases
/// here; fetching and parsing always belong to Lyrix.
pub(crate) fn player(source: &str) -> Option<MusicPlayer> {
    let lower = source.to_lowercase().replace('\\', "/");
    let executable = lower.rsplit('/').next().unwrap_or(&lower);
    let canonical = if executable == "cloudmusic.exe" || lower.contains("netease.cloudmusic") {
        "cloudmusic.exe"
    } else if executable == "qqmusic.exe" || lower.contains("tencent.qqmusic") {
        "qqmusic.exe"
    } else if matches!(executable, "kugou" | "kugou.exe") || lower.contains("kugoumusic") {
        "kugou"
    } else if executable == "spotify.exe" || lower.contains("spotifyab.spotifymusic") {
        "Spotify.exe"
    } else if executable == "applemusic.exe" || lower.starts_with("appleinc.applemusicwin_") {
        "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"
    } else {
        source
    };
    lyrix::id2player(canonical).ok()
}

fn optional(text: &str) -> Option<&str> {
    (!text.trim().is_empty()).then_some(text.trim())
}

pub(super) fn fetch(request: &Request) -> Result<Lyrics, FetchError> {
    if request.title.trim().is_empty() {
        return Err(FetchError::IncompleteMetadata);
    }
    let path = cache_path(request);
    if !request.manual {
        if let Some(lyrics) = read_cache(&path) {
            super::trace(|| "Lyrix:缓存命中".into());
            return Ok(lyrics);
        }
    }
    // Lyrix's logger defaults to stdout, which is our JSON protocol. Disable
    // it before calling any provider; credentials must not enter library logs.
    lyrix::logger::set_console_output(false);
    lyrix::logger::set_level("none");
    let config = crate::settings::Settings::load();
    let session = lyrix::Session {
        spotify_cookie: optional(&config.media.spotify_cookie).map(str::to_owned),
        applemusic_token: None,
    };
    let native = player(&request.source);
    let can_authenticate = match native {
        Some(MusicPlayer::Spotify) => session.spotify_cookie.is_some(),
        Some(MusicPlayer::AppleMusic) => session.applemusic_token.is_some(),
        _ => true,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| FetchError::Unavailable("无法启动歌词服务".into()))?;
    let result = runtime.block_on(async {
        let client = lyrix::Lyrix::new(Some(session));
        let mut providers = Vec::new();
        if can_authenticate {
            if let Some(player) = native {
                providers.push(player);
            }
        }
        // Public word-timed lyrics also work for Spotify, Apple Music and
        // browser players without requiring a platform login.
        for provider in [
            MusicPlayer::Netease,
            MusicPlayer::QQMusic,
            MusicPlayer::Kugou,
        ] {
            if !providers.contains(&provider) {
                providers.push(provider);
            }
        }
        let mut best = None;
        let lookup = async {
            for provider in providers {
                let operation = client.get_lyrics_with_player(
                    &provider,
                    &request.title,
                    optional(&request.artist),
                    optional(&request.album),
                    optional(&request.album_artist),
                    (request.duration.max(0.0) * 1000.0) as u32,
                );
                let result = tokio::time::timeout(Duration::from_secs(6), operation).await;
                let Ok(Ok(data)) = result else {
                    super::trace(|| format!("Lyrix/{}:未取得歌词", provider.display_name()));
                    continue;
                };
                if !matches_track(&data, request) {
                    super::trace(|| format!("Lyrix/{}:曲目信息不匹配", provider.display_name()));
                    continue;
                }
                // Do not shift a full-track timeline unless SMTC reports the
                // preview's duration, rather than the full song's duration.
                let data = trim_trial(&client, data, request.duration);
                let Ok(lyrics) = convert(data) else { continue };
                super::trace(|| {
                    format!("Lyrix/{}:{}行", provider.display_name(), lyrics.lines.len())
                });
                let original = !super::romanized(&request.title, &lyrics);
                let word_timed = lyrics.lines.iter().any(|line| !line.words.is_empty());
                if original && word_timed {
                    best = Some(lyrics);
                    break;
                }
                if best
                    .as_ref()
                    .is_none_or(|kept| super::romanized(&request.title, kept) && original)
                {
                    best = Some(lyrics);
                }
            }
        };
        // Bound the whole library call even if a provider stalls or retries.
        let _ = tokio::time::timeout(Duration::from_secs(15), lookup).await;
        best.ok_or(FetchError::NotFound)
    });
    if let Ok(lyrics) = &result {
        if !super::romanized(&request.title, lyrics) {
            write_cache(&path, lyrics);
        }
    }
    result
}

fn matches_track(data: &LyricsData, request: &Request) -> bool {
    let Some(metadata) = &data.track_metadata else {
        return true;
    };
    let identity = metadata.title.as_deref().is_none_or(|title| {
        let artist = metadata.artist.as_deref().unwrap_or_default();
        super::same_song(&request.title, &request.artist, title, artist)
            || super::credit_match(
                &super::song_identity(&request.title, &request.artist),
                &request.title,
                &super::song_identity(title, artist),
                true,
            )
    });
    let duration = metadata
        .duration_ms
        .map_or(0.0, |duration| duration as f32 / 1000.0);
    // Preview metadata is validated against its own interval by trim_trial.
    let length = metadata.is_trial
        || request.duration <= 0.0
        || duration <= 0.0
        || (duration - request.duration).abs() <= (request.duration * 0.05).max(10.0);
    identity && length
}

fn trim_trial(client: &lyrix::Lyrix, data: LyricsData, duration: f32) -> LyricsData {
    let trial = data
        .track_metadata
        .as_ref()
        .filter(|m| m.is_trial)
        .and_then(|m| m.trial);
    if trial.is_some_and(|[_, length]| {
        duration > 0.0 && (duration * 1000.0 - length as f32).abs() < 2000.0
    }) {
        client.get_trial_part(data.clone()).unwrap_or(data)
    } else {
        data
    }
}

fn convert(data: LyricsData) -> Result<Lyrics, FetchError> {
    let mut lines = Vec::new();
    let mut bytes = 0usize;
    if data.lines.len() > MAX_LINES {
        return Err(FetchError::InvalidResponse("歌词行数过多".into()));
    }
    for line in data.lines {
        let t = line.start_time as f32 / 1000.0;
        let mut words = Vec::new();
        let mut text = line.text;
        if !line.syllables.is_empty() {
            text.clear();
            for syllable in line.syllables {
                text.push_str(&syllable.text);
                if text.len() > MAX_LINE_TEXT || words.len() >= MAX_LINE_TEXT {
                    return Err(FetchError::InvalidResponse("歌词行过长".into()));
                }
                words.push(LyricsWord {
                    t: t + syllable.start_time as f32 / 1000.0,
                    duration: syllable.duration as f32 / 1000.0,
                    text: syllable.text,
                });
            }
        }
        bytes = bytes.saturating_add(text.len());
        if text.len() > MAX_LINE_TEXT || bytes > MAX_TEXT {
            return Err(FetchError::InvalidResponse("歌词内容过大".into()));
        }
        lines.push(LyricsLine { t, text, words });
    }
    lines.sort_by(|a, b| a.t.total_cmp(&b.t));
    if !lines
        .iter()
        .any(|line| !line.text.trim().is_empty() && !super::is_credit(&line.text))
    {
        return Err(FetchError::NotFound);
    }
    Ok(Lyrics {
        lines,
        synced: true,
    })
}

fn cache_path(request: &Request) -> std::path::PathBuf {
    // Keep album/version and source separate; a cached LRC must never prevent
    // upgrading the same title to real syllable timing.
    let key = format!(
        "lyrix-1|{}|{}|{}|{}|{:?}|{:.0}",
        request.source.to_lowercase(),
        request.title,
        request.artist,
        request.album,
        request.song_id,
        request.duration
    );
    let hash = key.bytes().fold(14695981039346656037u64, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    });
    crate::settings::data_dir()
        .join("lyrics")
        .join(format!("lyrix-{hash:016x}.json"))
}

fn read_cache(path: &Path) -> Option<Lyrics> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > (4 * MAX_TEXT) as u64 {
        return None;
    }
    let lyrics: Lyrics = serde_json::from_reader(file.take((4 * MAX_TEXT + 1) as u64)).ok()?;
    let valid = lyrics.synced
        && !lyrics.lines.is_empty()
        && lyrics.lines.len() <= MAX_LINES
        && lyrics.lines.iter().any(|line| !line.text.trim().is_empty())
        && lyrics
            .lines
            .iter()
            .map(|line| line.text.len())
            .sum::<usize>()
            <= MAX_TEXT
        && lyrics.lines.windows(2).all(|pair| pair[0].t <= pair[1].t)
        && lyrics.lines.iter().all(|line| {
            line.t.is_finite()
                && line.t >= 0.0
                && line.text.len() <= MAX_LINE_TEXT
                && line.words.iter().all(|word| {
                    word.t.is_finite()
                        && word.t >= line.t
                        && word.duration.is_finite()
                        && word.duration >= 0.0
                })
                && (line.words.is_empty()
                    || line
                        .words
                        .iter()
                        .map(|word| word.text.as_str())
                        .collect::<String>()
                        == line.text)
        });
    valid.then_some(lyrics)
}

fn write_cache(path: &Path, lyrics: &Lyrics) {
    let Some(parent) = path.parent() else { return };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(lyrics) else {
        return;
    };
    if bytes.len() <= 4 * MAX_TEXT {
        let _ = super::atomic_write(path, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrix::{
        models::{LineInfo, TrackMetadata},
        parsers::IParsers,
    };

    fn request() -> Request {
        Request {
            source: "Spotify.exe".into(),
            title: "Synthetic Track".into(),
            artist: "Test Artist".into(),
            album: "Test Album".into(),
            album_artist: String::new(),
            duration: 100.0,
            song_id: None,
            manual: false,
        }
    }

    fn lyrics(lines: Vec<LineInfo>) -> Lyrics {
        convert(LyricsData {
            lines,
            ..Default::default()
        })
        .unwrap()
    }

    #[test]
    fn executable_and_packaged_ids_use_the_same_lyrix_players() {
        for (id, expected) in [
            ("QQMusic.exe", MusicPlayer::QQMusic),
            (r"C:\Music\QQMusic.exe", MusicPlayer::QQMusic),
            ("KuGou.exe", MusicPlayer::Kugou),
            ("kugou", MusicPlayer::Kugou),
            ("cloudmusic.exe", MusicPlayer::Netease),
            ("Spotify.exe", MusicPlayer::Spotify),
            (
                "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
                MusicPlayer::Spotify,
            ),
            (
                "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
                MusicPlayer::AppleMusic,
            ),
            ("AppleMusic.exe", MusicPlayer::AppleMusic),
        ] {
            assert_eq!(player(id), Some(expected), "{id}");
        }
        assert_eq!(player("chrome.exe"), None);
    }

    #[test]
    fn yrc_qrc_and_krc_share_absolute_word_timing() {
        let yrc = lyrix::parsers::netease::NeteaseParser
            .parse("[10000,2000](10000,1000,0)你(11000,1000,0)好".into())
            .unwrap();
        let qrc = lyrix::parsers::qqmusic::QQMusicParser
            .parse("[10000,2000]你(10000,1000)好(11000,1000)".into())
            .unwrap();
        let krc = lyrix::parsers::kugou::KugouParser
            .parse("[10000,2000]<0,1000,0>你<1000,1000,0>好".into())
            .unwrap();
        for lines in [yrc, qrc, krc] {
            let lyrics = lyrics(lines);
            assert_eq!(lyrics.lines[0].text, "你好");
            let words = &lyrics.lines[0].words;
            assert_eq!(words[0].t, 10.0);
            assert_eq!(words[1].t, 11.0);
            assert_eq!(words[1].duration, 1.0);
            assert_eq!(words[0].progress(9.0), 0.0);
            assert_eq!(words[0].progress(10.5), 0.5);
            assert_eq!(words[0].progress(11.0), 1.0);
            assert_eq!(words[1].progress(11.5), 0.5);
            // Seeking backwards recomputes progress from track time.
            assert_eq!(words[1].progress(10.0), 0.0);
        }
    }

    #[test]
    fn apple_ttml_preserves_word_gaps_and_unicode() {
        let line = lyrix::parsers::applemusic::AppleMusicParser {}.parse_syllables_line(
            r#"<p begin="10.000" end="13.000"><span begin="10.000" end="11.000">你</span><span begin="12.000" end="13.000">好</span></p>"#
        ).unwrap();
        let lyrics = lyrics(vec![line]);
        assert_eq!(lyrics.lines[0].text, "你好");
        assert_eq!(lyrics.lines[0].words[1].t, 12.0);
        assert_eq!(lyrics.lines[0].words[1].progress(11.5), 0.0);
    }

    #[test]
    fn plain_lrc_and_old_wire_lyrics_do_not_invent_word_timing() {
        let old: Lyrics =
            serde_json::from_str(r#"{"synced":true,"lines":[{"t":10.0,"text":"你好"}]}"#).unwrap();
        assert!(old.lines[0].words.is_empty());
        let lrc = super::super::parse_lrc("[00:10.00]你好");
        assert!(lrc.lines[0].words.is_empty());
        assert_eq!(lrc.index_at(9.9), None);
        assert_eq!(lrc.index_at(10.0), Some(0));
        let zero = LyricsWord {
            t: 12.0,
            duration: 0.0,
            text: "好".into(),
        };
        assert_eq!(zero.progress(11.0), 0.0);
        assert_eq!(zero.progress(12.0), 1.0);
    }

    #[test]
    fn cache_and_ipc_keep_words_and_reject_corrupt_timelines() {
        let path = std::env::temp_dir().join(format!(
            "nieoland-lyrix-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let lyrics = lyrics(vec![LineInfo {
            start_time: 10000,
            syllables: vec![lyrix::models::TextInfo {
                start_time: 500,
                duration: 1000,
                text: "你好".into(),
            }],
            ..Default::default()
        }]);
        write_cache(&path, &lyrics);
        let loaded = read_cache(&path).unwrap();
        assert_eq!(loaded.lines[0].words[0].t, 10.5);
        let wire = serde_json::to_string(&loaded).unwrap();
        let back: Lyrics = serde_json::from_str(&wire).unwrap();
        assert_eq!(back.lines[0].words[0].text, "你好");
        let mut corrupt = back;
        corrupt.lines[0].words[0].text = "不匹配".into();
        write_cache(&path, &corrupt);
        assert!(read_cache(&path).is_none());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn different_versions_and_sources_have_separate_caches_and_matching() {
        let mut other = request();
        let original = cache_path(&other);
        other.album.push_str(" Live");
        assert_ne!(original, cache_path(&other));
        other = request();
        other.source = "QQMusic.exe".into();
        assert_ne!(original, cache_path(&other));
        let mut data = LyricsData {
            track_metadata: Some(TrackMetadata {
                title: Some("Other Track".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!matches_track(&data, &request()));
        data.track_metadata = Some(TrackMetadata {
            title: Some("Synthetic Track".into()),
            artist: Some("Test Artist".into()),
            duration_ms: Some(200000),
            ..Default::default()
        });
        assert!(!matches_track(&data, &request()));
        data.track_metadata.as_mut().unwrap().duration_ms = Some(101000);
        assert!(matches_track(&data, &request()));
    }
}
