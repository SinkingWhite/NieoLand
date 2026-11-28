"""Capture a real drag to another Windows display and verify the saved dock on restart."""

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import time


sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("capture_ui", Path(__file__).with_name("capture-ui.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


def monitors():
    class MonitorInfo(c.Structure):
        _fields_ = [("size", w.DWORD), ("area", w.RECT), ("work", w.RECT),
                    ("flags", w.DWORD), ("name", w.WCHAR * 32)]

    result = []
    callback = c.WINFUNCTYPE(w.BOOL, w.HMONITOR, w.HDC, c.POINTER(w.RECT), w.LPARAM)

    @callback
    def collect(handle, *_):
        info = MonitorInfo(size=c.sizeof(MonitorInfo))
        if ui.USER.GetMonitorInfoW(w.HMONITOR(handle), c.byref(info)):
            work = info.work
            result.append({"name": info.name, "primary": bool(info.flags & 1),
                           "work": (work.left, work.top, work.right, work.bottom)})
        return True

    if not ui.USER.EnumDisplayMonitors(None, None, collect, 0):
        raise c.WinError()
    return result


def capture(args, displays, profile):
    primary = next(display for display in displays if display["primary"])
    secondary = next(display for display in displays if not display["primary"])
    left, top, right, bottom = primary["work"]
    away = (right - 64, (top + bottom) // 2)
    config = {"island": {"theme": "dark", "expand_mode": "never", "pos": 0.23,
                         "auto_cycle_s": 0, "screen_name": primary["name"]},
              "media": {"auto_show": False}, "stocks": {"watchlist": []}}

    def run(settings):
        return ui.Run(args.reference, args.executable.resolve(), profile, settings, away)

    def screenshot(name, rectangle):
        ui.ImageGrab.grab(rectangle, all_screens=True).save(args.output / f"{name}.png")

    target_left, target_top, target_right, _ = secondary["work"]
    target_x = round(target_left + (target_right - target_left) * 0.67)
    target_y = target_top + 8
    with run(config) as app:
        x1, y1, x2, y2 = app.rect
        start = ((x1 + x2) / 2, (y1 + y2) / 2)
        if not (left <= start[0] < right and top <= start[1] < bottom):
            raise RuntimeError(f"Initial capsule {app.rect} is outside the primary display")
        screenshot("before-drag", app.rect)
        ui.move(*start)
        ui.mouse(0x0002)
        try:
            time.sleep(0.29)
            for step in range(1, 21):
                t = step / 20
                ui.move(start[0] + (target_x - start[0]) * t,
                        start[1] + (target_y - start[1]) * t)
                time.sleep(0.018)
        finally:
            ui.mouse(0x0004)
        time.sleep(1.2)
        position = app.saved_island()
        snapped = ui.rectangle(app.hwnd)
        screenshot("destination", snapped)

    with run(None) as app:
        time.sleep(0.4)
        restarted = ui.rectangle(app.hwnd)
        screenshot("destination-restart", restarted)

    expected_ratio = (target_x - target_left) / (target_right - target_left)
    saved_display = position.get("screen_name", "")
    # Qt persists its QScreen name. The cross-display geometry checks below
    # confirm that its saved display resolves to the intended Windows work area.
    named = bool(saved_display) if args.reference else saved_display.casefold() == secondary["name"].casefold()
    passed = (named
              and position.get("edge") == "top"
              and abs(position.get("pos", -1.0) - expected_ratio) < 0.02
              and target_left <= snapped[0] < snapped[2] <= target_right
              and abs(snapped[1] - target_top) <= 3
              and all(abs(a - b) <= 3 for a, b in zip(snapped, restarted)))
    return {"status": "pass" if passed else "fail", "drag_destination": (target_x, target_y),
            "saved": {key: position.get(key) for key in ("screen_name", "edge", "pos")},
            "after_drag": snapped, "after_restart": restarted}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, help="Writable temporary pinned reference archive")
    parser.add_argument("--executable", type=Path, default=ui.ROOT / "target/release/wisland-rs.exe")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.reference and args.reference.resolve().is_relative_to(ui.ROOT.parent / "wisland-original"):
        parser.error("Use a temporary archive to keep wisland-original read-only.")
    args.output.mkdir(parents=True, exist_ok=True)
    displays = monitors()
    report = {"monitors": displays, "reference": str(args.reference) if args.reference else None,
              "executable_sha256": None if args.reference else hashlib.sha256(args.executable.read_bytes()).hexdigest()}
    if len(displays) < 2:
        report.update(status="not_run", reason="The interactive desktop has only one active display.")
    else:
        pointer = w.POINT()
        ui.USER.GetCursorPos(c.byref(pointer))
        with tempfile.TemporaryDirectory(prefix="wisland-cross-display-", ignore_cleanup_errors=True) as directory:
            try:
                report.update(capture(args, displays, Path(directory)))
            finally:
                ui.move(pointer.x, pointer.y)
    (args.output / "audit.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    return {"pass": 0, "not_run": 2, "fail": 1}[report["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
