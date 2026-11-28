"""Capture SMTC and loopback subtitles from controlled Windows test inputs."""

import argparse
import ctypes as c
from ctypes import wintypes as w
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import winsound


sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("wisland_qa_ui", Path(__file__).with_name("capture-ui.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


def wait_until(check, seconds, label):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.12)
    raise RuntimeError(label)


def wait_expanded(pid, center):
    return wait_until(
        lambda: next((entry for entry in ui.windows("wisland")
                      if entry[1] != pid and entry[2][2] - entry[2][0] >= 640
                      and abs((entry[2][0] + entry[2][2]) / 2 - center) < 270), None),
        8, "Expanded renderer did not become visible",
    )


def dock_x(args, work):
    return round(work[0] + (work[2] - work[0]) * args.dock_ratio)


def fixture_run(args, work, profile, config):
    config["island"]["pos"] = args.dock_ratio
    away = (work[2] - 65, (work[1] + work[3]) // 2)
    return ui.Run(args.reference, args.executable, profile, config, away)


def media(args, evidence, work, profile):
    with tempfile.TemporaryDirectory(prefix="wisland-smtc-qa-") as directory:
        player = subprocess.Popen([args.smtc, "--seconds", "45", "--lyrics"], creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            probe = [str(args.smtc), "--lyrics", "--probe"]
            wait_until(lambda: subprocess.run(probe, capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW).returncode == 0,
                       10, "SMTC fixture was not selected as the Windows current session")
            config = {"island": {"theme": "dark", "auto_cycle_s": 0}}
            with fixture_run(args, work, profile, config) as app:
                center = dock_x(args, work)
                box = (center - 440, work[1], center + 440, work[1] + 78)
                title = wait_until(lambda: ui.rectangle(app.hwnd) if ui.rectangle(app.hwnd)[2] - ui.rectangle(app.hwnd)[0] >= 334 else None,
                                   12, "Rust did not show real SMTC metadata")
                evidence.capture("music-playing", box, app.hwnd)
                try:
                    left, _, right, _ = wait_until(
                        lambda: ui.rectangle(app.hwnd) if ui.rectangle(app.hwnd)[2] - ui.rectangle(app.hwnd)[0] >= 640 else None,
                        16, "Synced lyric width was not reached",
                    )
                    time.sleep(4.0)
                    evidence.capture("music-lyrics", box, app.hwnd)
                    first_line = ui.ImageGrab.grab((center - 200, work[1] + 7, center + 200, work[1] + 28))
                    deadline = time.monotonic() + 20
                    frames = 0
                    while time.monotonic() < deadline:
                        comparison = ui.ImageGrab.grab((center - 200, work[1] + 7, center + 200, work[1] + 28))
                        delta = ui.ImageChops.difference(first_line.convert("RGB"), comparison.convert("RGB"))
                        if delta.getbbox():
                            for frames in range(1, 5):
                                evidence.capture(f"music-lyric-transition-{frames}", box, app.hwnd)
                                time.sleep(0.035)
                            break
                        time.sleep(0.025)
                    return {"playing_width": title[2] - title[0], "lyric_width": right - left,
                            "lyrics": "captured", "transition_frames": frames}
                except RuntimeError as error:
                    return {"playing_width": title[2] - title[0], "lyrics": str(error)}
        finally:
            player.terminate()
            player.wait(timeout=5)


class LocalTranslation(BaseHTTPRequestHandler):
    def do_POST(self):
        self.server.requests_received += 1
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if not request.get("messages", [])[-1].get("content", "").strip():
            self.send_error(400)
            return
        response = {"choices": [{"message": {"content": "这是测试用的日语语音。"}}]}
        body = json.dumps(response).encode("utf-8")
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def mute_key():
    ui.USER.keybd_event(0xAD, 0, 0, 0)
    ui.USER.keybd_event(0xAD, 0, 2, 0)


def volume(args, evidence, work, profile):
    center = dock_x(args, work)
    top = work[1]
    config = {"island": {"theme": "dark", "auto_cycle_s": 0}, "media": {"auto_show": False}}
    with fixture_run(args, work, profile, config) as app:
        time.sleep(2.6)
        mute_key()
        try:
            box = (center - 190, top, center + 190, top + 78)
            if args.reference:
                def activity_extent():
                    extent = evidence.capture("activity-volume", box, app.hwnd)
                    return extent and extent[2] - extent[0] >= 260

                wait_until(activity_extent, 4, "Reference volume notification did not appear")
            else:
                wait_until(lambda: ui.rectangle(app.hwnd)[3] - ui.rectangle(app.hwnd)[1] >= 40,
                           4, "Audio endpoint activity did not appear")
                time.sleep(0.25)
                evidence.capture("activity-volume", box, app.hwnd)
        finally:
            mute_key()
        return {"observed": True, "mute_restored": True}


def alerts(args, evidence, work, profile):
    center = dock_x(args, work)
    top = work[1]
    away = (work[2] - 65, (work[1] + work[3]) // 2)
    box = (center - 215, top, center + 215, top + 78)
    config = {"island": {"theme": "dark", "expand_mode": "never", "auto_cycle_s": 0},
              "media": {"auto_show": False},
              "stocks": {"watchlist": ["sh000001", "hk00700", "usAAPL"], "pct_alert": 100.0}}

    def activity(app, filename, seconds):
        start = time.monotonic()
        wait_until(lambda: ui.rectangle(app.hwnd)[3] - ui.rectangle(app.hwnd)[1] >= 40,
                   seconds, f"{filename} did not reach the alert capsule")
        time.sleep(0.2)
        evidence.capture(filename, box, app.hwnd, start)

    fixture = profile / "qq.exe"
    shutil.copy2(args.smtc, fixture)
    with fixture_run(args, work, profile, config) as app:
        source = subprocess.Popen([fixture, "--shell-message-source"], creationflags=subprocess.CREATE_NO_WINDOW)
        try:
            windows = wait_until(lambda: ui.windows("wisland qa message source", source.pid, visible=False),
                                 5, "The shell event fixture had no HWND")
            message = ui.USER.RegisterWindowMessageW("SHELLHOOK")
            ui.USER.PostMessageW(app.hwnd, message, 0x8006, windows[0][0])
            activity(app, "activity-message", 4)
        finally:
            source.terminate()
            source.wait(timeout=5)

        time.sleep(4.2)
        changed = json.loads(app.settings.read_bytes())
        changed["stocks"]["pct_alert"] = 0.001
        changed["stocks"]["alerts"] = {code: {"above": 0.01} for code in changed["stocks"]["watchlist"]}
        app.settings.write_text(json.dumps(changed, ensure_ascii=False), encoding="utf-8")
        ui.click(center, top + 16, right=True)
        _, _, menu = wait_until(app.popup, 3, "The resident context menu did not open")
        ui.move(menu[0] + 70, menu[1] + 57)
        time.sleep(0.15)
        ui.click(menu[0] + 70, menu[1] + 57)
        wait_until(lambda: not app.popup(), 3, "The context menu did not complete the reload")
        ui.move(*away)
        try:
            activity(app, "activity-stock", 67)
            ledger = app.settings.parent / "stock_alerts.json"
            wait_until(ledger.is_file, 3, "The stock alert was not persisted")
            stock_status = "captured from Tencent quote data after reloading the threshold"
        except RuntimeError as error:
            stock_status = str(error)
        return {"messages": "captured from a controlled Win32 shell flash event", "stocks": stock_status}


def home_controls(args, evidence, work, profile):
    def playing_status(status):
        result = subprocess.run([args.smtc, "--probe"], capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
        return result.returncode == 0 and f"status {status};".encode() in result.stdout

    def muted():
        result = subprocess.run([args.smtc, "--get-mute"], capture_output=True, check=True, creationflags=subprocess.CREATE_NO_WINDOW)
        return result.stdout.strip() == b"true"

    center = dock_x(args, work)
    top = work[1]
    away = (work[2] - 65, (work[1] + work[3]) // 2)
    box = (center - 355, top, center + 355, top + 345)
    player = subprocess.Popen([args.smtc, "--seconds", "60"], creationflags=subprocess.CREATE_NO_WINDOW)
    try:
        wait_until(lambda: playing_status(4), 10, "The SMTC fixture did not enter the playing state")
        launcher = profile / "launcher.cmd"
        launcher.write_text('@echo off\necho launched > "%~dp0launcher-success.txt"\n', encoding="ascii")
        model_root = args.asr_profile / "Wisland-rs/models" if args.asr_profile else None
        if model_root:
            for src in model_root.rglob("*"):
                if src.is_file() and src.suffix != ".part":
                    dest = profile / "Wisland-rs/models" / src.relative_to(model_root)
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    os.link(src, dest)
        config = {"island": {"theme": "dark", "auto_cycle_s": 0}, "media": {"auto_show": False},
                  "launcher": [{"name": "测试启动器", "path": str(launcher)}]}
        with fixture_run(args, work, profile, config) as app:
            ui.move(center, top + 15)
            hwnd, _, _ = wait_expanded(app.process.pid, center)
            time.sleep(0.55)
            ui.click(center - 208, top + 194)
            wait_until(lambda: playing_status(5), 6, "Home playback control did not pause SMTC")
            ui.click(center - 208, top + 194)
            wait_until(lambda: playing_status(4), 6, "Home playback control did not resume SMTC")
            evidence.capture("home-playback-resumed", box, hwnd)
            ui.move(center + 198, top + 115)
            time.sleep(0.18)
            evidence.capture("home-expansion-hover", box, hwnd)
            ui.click(center + 198, top + 115)
            wait_until(lambda: app.saved_island().get("expand_mode") == "always", 3,
                       "Home expansion mode did not persist")
            ui.move(*away)
            time.sleep(0.8)
            assert ui.USER.IsWindowVisible(hwnd), "Home did not stay open while pinned"
            evidence.capture("home-playback-pinned", box, hwnd)
            results = {"smtc_pause_and_resume": True, "always_mode_persisted": True}

            def press(x, y):
                ui.move(center + x, top + y)
                time.sleep(0.17)
                ui.mouse(0x0002)
                time.sleep(0.065)
                ui.mouse(0x0004)

            initial_mute = muted()
            try:
                press(198, 185)
                wait_until(lambda: muted() != initial_mute, 3, "Home mute did not change Windows endpoint state")
                results["mute_toggled"] = True
            finally:
                if muted() != initial_mute:
                    mute_key()
                    wait_until(lambda: muted() == initial_mute, 3, "Could not restore Windows mute status")

            press(-286, 261)
            wait_until((profile / "launcher-success.txt").is_file, 5, "Home did not launch the configured entry")
            results["launcher_executed"] = True
            if model_root:
                press(268, 185)
                snapshot = profile / "Wisland-rs/live.json"
                wait_until(lambda: snapshot.is_file() and b'"running":true' in snapshot.read_bytes(), 8,
                           "Home did not start the subtitle worker")
                evidence.capture("home-subtitle-entry", box, hwnd)
                press(-280, 101)
                wait_until(lambda: not snapshot.is_file(), 5, "Home subtitle worker did not stop")
                results["subtitles_opened_and_stopped"] = True
                press(-208, 27)
                time.sleep(0.55)
            press(268, 115)
            get_style = ui.USER.GetWindowLongPtrW
            get_style.argtypes = [w.HWND, c.c_int]
            get_style.restype = c.c_ssize_t
            wait_until(lambda: app.saved_island().get("passthrough") and get_style(hwnd, -20) & 0x20,
                       3, "Home passthrough did not set the native click-through flag")
            results["native_passthrough"] = True
            return results
    finally:
        player.terminate()
        player.wait(timeout=5)


def subtitle(args, evidence, work):
    profile = args.asr_profile
    snapshot = profile / "Wisland-rs/live.json"
    with ThreadingHTTPServer(("127.0.0.1", 0), LocalTranslation) as server:
        server.requests_received = 0
        threading.Thread(target=server.serve_forever, daemon=True).start()
        config = {
            "island": {"theme": "dark", "auto_cycle_s": 0, "default_tab": "trans"},
            "translate": {"api_key": "local-qa-fixture", "base_url": f"http://127.0.0.1:{server.server_port}"},
        }
        center = dock_x(args, work)
        top = work[1]
        away = (work[2] - 65, (work[1] + work[3]) // 2)

        def state():
            try:
                return json.loads(snapshot.read_bytes())
            except (OSError, ValueError):
                return {}

        try:
            with fixture_run(args, work, profile, config) as app:
                ui.move(center, top + 15)
                hwnd, _, _ = wait_expanded(app.process.pid, center)
                time.sleep(0.35)
                ui.click(center - 185, top + 66)
                time.sleep(0.25)
                ui.click(center - 280, top + 101)
                wait_until(lambda: state().get("status") == "聆听中", 45,
                           "WASAPI or Japanese model did not enter the listening state")
                ui.move(*away)
                time.sleep(1.1)
                winsound.PlaySound(str(args.wav), winsound.SND_FILENAME | winsound.SND_ASYNC)
                def translated_rows():
                    rows = state().get("rows", [])
                    return rows if rows and rows[-1].get("zh") else None

                try:
                    rows = wait_until(translated_rows, 30, "No Japanese and Chinese pair reached the live snapshot")
                except RuntimeError as error:
                    raise RuntimeError(f"{error}. Japanese rows: {len(state().get('rows', []))}. "
                                       f"Translation requests: {server.requests_received}.") from error
                wait_until(lambda: ui.rectangle(app.hwnd)[3] - ui.rectangle(app.hwnd)[1] >= 60,
                           2, "Bilingual capsule did not become visible")
                time.sleep(0.35)
                evidence.capture("subtitle-compact", (center - 355, top, center + 355, top + 95), app.hwnd)
                ui.move(center, top + 18)
                hwnd, _, _ = wait_expanded(app.process.pid, center)
                time.sleep(0.55)
                ui.click(center - 185, top + 66)
                ui.move(center, top + 110)
                time.sleep(0.25)
                evidence.capture("subtitle-expanded", (center - 355, top, center + 355, top + 435), hwnd)
                ui.click(center - 280, top + 101)
                wait_until(lambda: not state().get("running", True) or not snapshot.exists(), 4,
                           "The subtitle stop control did not stop the worker")
                ui.move(*away)
                wait_until(lambda: ui.USER.IsWindowVisible(app.hwnd), 4,
                           "The resident capsule did not return after stopping subtitles")
                return {"listening": True, "recognized_row_count": len(rows), "translation_requests": server.requests_received,
                        "fixture_translation": True, "stopped_while_resident": True}
        finally:
            winsound.PlaySound(None, 0)
            server.shutdown()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--executable", type=Path, default=ui.ROOT / "target/release/wisland-rs.exe")
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--smtc", type=Path)
    parser.add_argument("--asr-profile", type=Path)
    parser.add_argument("--wav", type=Path)
    parser.add_argument("--volume", action="store_true")
    parser.add_argument("--alerts", action="store_true")
    parser.add_argument("--home", action="store_true")
    parser.add_argument("--dock-ratio", type=float, default=0.5)
    args = parser.parse_args()
    if not 0.18 <= args.dock_ratio <= 0.82:
        parser.error("Choose a dock ratio between 0.18 and 0.82 to leave room for the panel capture.")
    if not (args.smtc or (args.asr_profile and args.wav) or args.volume):
        parser.error("Set --smtc, --volume, or both --asr-profile and --wav.")
    if args.reference and (args.smtc or args.asr_profile or args.reference.resolve() == (ui.ROOT.parent / "wisland-original").resolve()):
        parser.error("Use an isolated reference archive with --volume.")
    if (args.alerts or args.home) and not args.smtc:
        parser.error("--alerts and --home need the --smtc fixture executable.")
    args.executable = args.executable.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    pos = w.POINT()
    ui.USER.GetCursorPos(c.byref(pos))
    bg, work = ui.backdrop()
    summary = {"reference": str(args.reference)} if args.reference else {
        "executable_sha256": hashlib.sha256(args.executable.read_bytes()).hexdigest()
    }
    failed = []

    def check(name, test, *params):
        try:
            summary[name] = test(*params)
        except (OSError, RuntimeError, ValueError, AssertionError, subprocess.SubprocessError) as error:
            summary[name] = {"error": str(error)}
            failed.append(f"{name}: {error}")

    try:
        evidence = ui.Evidence(args.output, work)
        with tempfile.TemporaryDirectory(prefix="wisland-service-qa-", ignore_cleanup_errors=True) as temp:
            if args.smtc and not (args.alerts or args.home):
                check("smtc", media, args, evidence, work, Path(temp))
            if args.asr_profile and args.wav:
                check("subtitles", subtitle, args, evidence, work)
            if args.volume:
                check("volume", volume, args, evidence, work, Path(temp))
            if args.alerts:
                check("alerts", alerts, args, evidence, work, Path(temp))
            if args.home:
                check("home", home_controls, args, evidence, work, Path(temp))
    finally:
        bg.destroy()
        ui.move(pos.x, pos.y)
        summary["frames"] = evidence.frames
        (args.output / "audit.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2), encoding="utf-8")
    if failed:
        raise SystemExit("\n".join(failed))


if __name__ == "__main__":
    main()
