"""Capture every page deterministically: one launch per page, no clicking.

Clicking the nav bar is fragile (the active pill changes width, a stray double
click flips the island into "長關" and it collapses), so each page is opened the
way the setting does: `expand_mode=always` + `default_tab=<page>` in an isolated
profile, then one screenshot. Slower than clicking, but reproducible.

Usage:
  python scripts/qa-pages.py --executable target/release/nieoland-ui-r5.exe --output out
"""

import argparse
import ctypes as c
from ctypes import wintypes as w
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import time

from PIL import ImageGrab

USER = c.windll.user32
USER.SetWindowPos.argtypes = [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, c.c_uint]

PAGES = ["home", "msg", "stock", "weather", "ctl", "clip", "trans", "usage"]
SLOW = {"weather": 5.0, "stock": 4.0}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--theme", default="dark")
    parser.add_argument("--backdrop", default="gradient")
    parser.add_argument("--settle", type=float, default=2.2)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    ui = runpy.run_path(str(Path(__file__).with_name("capture-ui.py")))
    root, work = ui["backdrop"]()
    work = tuple(work)
    center = round(work[0] + (work[2] - work[0]) * .35)
    crop = (center - 640, work[3] - 520, center + 640, work[3])
    report = {"executable": str(args.executable.resolve()), "pages": {}}

    def pump(seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            root.update()
            time.sleep(0.01)

    def capture(path):
        ImageGrab.grab().crop(crop).save(path)

    try:
        for key in PAGES:
            profile = tempfile.mkdtemp(prefix=f"NieoLand-page-{key}-")
            data = Path(profile) / "NieoLand"
            data.mkdir(parents=True, exist_ok=True)
            (data / "config.json").write_text(json.dumps({"island": {
                "pos": .35, "theme": args.theme, "edge": "bottom",
                "expand_mode": "always", "default_tab": key, "compact_view": "clock",
                "hover_expand_ms": 120, "collapse_delay_ms": 320,
            }}), encoding="utf-8")
            env = dict(os.environ, LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand"), NIEOLAND_TRACE_HOVER="1")
            process = subprocess.Popen([str(args.executable.resolve()), "--eframe-resident"],
                                       env=env, creationflags=subprocess.CREATE_NO_WINDOW)
            try:
                started = time.monotonic()
                handle = None
                while time.monotonic() - started < 20:
                    found = ui["windows"]("nieoland", process.pid)
                    if found:
                        handle = found[0][0]
                        break
                    if process.poll() is not None:
                        raise RuntimeError("renderer exited during startup")
                    pump(0.02)
                if handle is None:
                    raise RuntimeError("renderer window missing")
                pump(SLOW.get(key, args.settle))
                USER.SetWindowPos(handle, w.HWND(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)
                pump(0.15)
                capture(args.output / f"page-{key}.png")
                report["pages"][key] = {"rect": list(ui["rectangle"](handle))}
            except Exception as error:  # noqa: BLE001
                report["pages"][key] = {"error": repr(error)}
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=4)
                    except subprocess.TimeoutExpired:
                        process.kill()
    finally:
        root.destroy()
        (args.output / "pages.json").write_text(json.dumps(report, indent=2, ensure_ascii=False),
                                                encoding="utf-8")
        print(json.dumps(report["pages"], ensure_ascii=False)[:600])


if __name__ == "__main__":
    main()
