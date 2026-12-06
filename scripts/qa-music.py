"""Check the real lyrics worker protocol with isolated, synthetic word timings.

--online additionally checks public providers; it never reads account credentials.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def cache_name(request):
    key = (
        f"lyrix-1|{request['source'].lower()}|{request['title']}|"
        f"{request['artist']}|{request['album']}|None|{request['duration']:.0f}"
    )
    value = 14695981039346656037
    for byte in key.encode("utf-8"):
        value = ((value ^ byte) * 1099511628211) & ((1 << 64) - 1)
    return f"lyrix-{value:016x}.json"


def fetch(exe, request, profile, timeout):
    started = time.monotonic()
    output = subprocess.run(
        [str(exe), "--fetch"],
        input=json.dumps({"LyricsForSource": request}).encode("utf-8"),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True,
        env=dict(os.environ, NIEOLAND_DATA_DIR=str(profile)),
        timeout=timeout, creationflags=subprocess.CREATE_NO_WINDOW,
    )
    result = json.loads(output.stdout)  # Also rejects library logs on stdout.
    assert "Ok" in result, f"Lyrics unavailable: {result.get('Err')}"
    lyrics = result["Ok"]
    return lyrics, {
        "source": request["source"],
        "lines": len(lyrics["lines"]),
        "words": sum(len(line.get("words", [])) for line in lyrics["lines"]),
        "synced": lyrics["synced"],
        "elapsed_ms": round((time.monotonic() - started) * 1000),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--online", action="store_true")
    args = parser.parse_args()
    exe = args.exe.resolve()
    report = {"exe": str(exe), "cached_workers": [], "online": []}
    synthetic = {
        "synced": True, "lines": [
            {"t": 10.0, "text": "你好 music", "words": [
                {"t": 10.0, "duration": 0.5, "text": "你"},
                {"t": 10.5, "duration": 0.5, "text": "好"},
                {"t": 11.5, "duration": 1.5, "text": " music"},
            ]},
            {"t": 14.0, "text": "下一句", "words": []},
        ],
    }
    expected = json.loads(json.dumps(synthetic))
    for line in expected["lines"]:
        if not line["words"]:
            del line["words"]
    with tempfile.TemporaryDirectory(prefix="NieoLand-music-qa-") as temporary:
        profile = Path(temporary)
        cache = profile / "lyrics"
        cache.mkdir()
        for source in [
            "cloudmusic.exe", "QQMusic.exe", "KuGou.exe", "Spotify.exe",
            "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify",
            "AppleInc.AppleMusicWin_nzyj5cx40ttqa!App",
        ]:
            request = {
                "source": source, "title": "Synthetic Track", "artist": "QA Artist",
                "album": "QA Album", "album_artist": "QA Artist",
                "duration": 100.0, "song_id": None, "manual": False,
            }
            (cache / cache_name(request)).write_text(
                json.dumps(synthetic, ensure_ascii=False), encoding="utf-8")
            actual, summary = fetch(exe, request, profile, 8)
            assert actual == expected, (
                "Word timings or Unicode changed across IPC: "
                f"expected={json.dumps(expected, ensure_ascii=True, sort_keys=True)} "
                f"actual={json.dumps(actual, ensure_ascii=True, sort_keys=True)}"
            )
            report["cached_workers"].append(summary)
        if args.online:
            for source in ["QQMusic.exe", "KuGou.exe"]:
                request = {
                    "source": source, "title": "晴天", "artist": "周杰伦",
                    "album": "叶惠美", "album_artist": "周杰伦",
                    "duration": 269.0, "song_id": None, "manual": True,
                }
                actual, summary = fetch(exe, request, profile, 90)
                assert actual["synced"] and actual["lines"]
                report["online"].append(summary)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
