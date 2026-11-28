"""Compare visible hover expansion with a persistent eframe renderer."""

import argparse
import ctypes
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

import psutil
from PIL import ImageGrab


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    ui = runpy.run_path(str(Path(__file__).with_name("capture-ui.py")))
    user = ui["USER"]
    initial = w.POINT()
    user.GetCursorPos(ctypes.byref(initial))
    user.GetForegroundWindow.restype = w.HWND
    user.SetForegroundWindow.argtypes = [w.HWND]
    foreground = user.GetForegroundWindow()
    root, work = ui["backdrop"]()
    center = round(work[0] + (work[2] - work[0]) * .35)
    away = (center, work[1] + 430)
    crop = (center - 355, work[1], center + 355, work[1] + 430)
    report = {"sha256": hashlib.sha256(args.executable.read_bytes()).hexdigest(), "modes": {}}

    def wait(seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            root.update()
            time.sleep(.01)

    try:
        for backend in ("vulkan", "dx12", "glow"):
            with tempfile.TemporaryDirectory(prefix="nieoland-resident-") as profile:
                data = Path(profile) / "NieoLand"
                data.mkdir()
                (data / "config.json").write_text(json.dumps({"island": {
                    "pos": .35, "theme": "dark", "hover_expand_ms": 120,
                    "auto_cycle_s": 0, "expand_mode": "hover"
                }}), encoding="utf-8")
                env = dict(os.environ, LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand"), NIEOLAND_RENDERER=backend, NIEOLAND_TRACE_HOVER="1")
                ui["move"](*away)
                wait(.1)
                with tempfile.TemporaryFile() as log:
                    start = time.monotonic()
                    process = subprocess.Popen([str(args.executable.resolve()), "--eframe-resident"], env=env,
                                               stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
                    hwnd = None
                    try:
                        while time.monotonic() - start < 15:
                            windows = ui["windows"]("nieoland", process.pid)
                            if windows:
                                hwnd = windows[0][0]
                                break
                            if process.poll() is not None:
                                raise RuntimeError("Renderer exited during startup")
                            wait(.02)
                        if hwnd is None:
                            raise RuntimeError("Renderer window missing")
                        wait(2)
                        ui["move"](*away)
                        wait(1.6)
                        memory = psutil.Process(process.pid)
                        trials = []
                        for trial in range(3):
                            root.update()
                            bounds = ui["rectangle"](hwnd)
                            if bounds[3] - bounds[1] > 50:
                                raise RuntimeError("Capsule did not collapse before measured hover")
                            compact = ImageGrab.grab(crop)
                            compact.save(args.output / f"{backend}-compact-{trial}.png")
                            idle_ws = memory.memory_info().rss
                            start = time.monotonic()
                            ui["move"](center, work[1] + 15)
                            frames = []
                            motion = None
                            content = None
                            while time.monotonic() - start < .9:
                                root.update()
                                frame = ImageGrab.grab(crop)
                                now = (time.monotonic() - start) * 1000
                                bounds = ui["rectangle"](hwnd)
                                if motion is None and bounds[3] - bounds[1] > 50:
                                    motion = round(now, 1)
                                eyes = frame.crop((305, 102, 435, 172)).convert("L").histogram()
                                if content is None and sum(eyes[150:]) >= 40:
                                    content = round(now, 1)
                                frames.append({"ms": round(now, 1), "width": bounds[2]-bounds[0], "height": bounds[3]-bounds[1]})
                                if len(frames) in (4, 7, 10):
                                    frame.save(args.output / f"{backend}-hover-{trial}-{len(frames)}.png")
                            frame.save(args.output / f"{backend}-expanded-{trial}.png")
                            active_ws = memory.memory_info().rss
                            ui["move"](*away)
                            wait(1.6)
                            before = memory.cpu_times()
                            wait(3)
                            after = memory.cpu_times()
                            trials.append({"first_native_motion_ms": motion, "first_visible_content_ms": content, "idle_ws": idle_ws,
                                           "active_ws": active_ws, "collapsed_ws": memory.memory_info().rss,
                                           "idle_cpu_percent_one_core": round(((after.user+after.system)-(before.user+before.system))/3*100, 3),
                                           "frames": frames})
                        ui["move"](center, work[1] + 15)
                        wait(.9)
                        ui["click"](ui["navigation_x"](center, 0, 1), work[1] + 28)
                        wait(.5)
                        ImageGrab.grab(crop).save(args.output / f"{backend}-messages.png")
                        ui["move"](*away)
                        wait(1.6)
                        log.seek(0)
                        trace = log.read().decode("utf-8", "replace")
                        command = f"Get-Process -Id {process.pid} | Select-Object Id,WorkingSet64,CPU | ConvertTo-Json -Compress"
                        measured = subprocess.run(["powershell.exe", "-NoProfile", "-Command", command],
                                                  capture_output=True, text=True, timeout=10,
                                                  creationflags=subprocess.CREATE_NO_WINDOW, check=True)
                        report["modes"][backend] = {"trials": trials, "trace": trace,
                                                   "powershell": json.loads(measured.stdout)}
                    except Exception as error:
                        log.seek(0)
                        report["modes"][backend] = {"error": str(error), "trace": log.read().decode("utf-8", "replace")}
                    finally:
                        if process.poll() is None:
                            if hwnd:
                                user.PostMessageW(hwnd, 0x10, 0, 0)
                            try:
                                process.wait(timeout=3)
                            except subprocess.TimeoutExpired:
                                process.terminate()
                                process.wait()
                print(backend, report["modes"][backend].get("error", "completed"), flush=True)
        (args.output / "audit.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    finally:
        root.destroy()
        ui["move"](initial.x, initial.y)
        if foreground:
            user.SetForegroundWindow(foreground)


if __name__ == "__main__":
    main()
