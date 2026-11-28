"""Frame-by-frame capture of the expand / collapse morph.

Update-interval counters cannot prove what the screen looked like, so this reads
the real screen through a memory DC at ~100 fps and measures, for every frame:

  shell   - horizontal extent of the island fill (dark pixels on the gradient)
  page    - bright ink inside the page area (icons / text), i.e. "is the panel
            actually showing content, or is it an empty shell?"
  cap     - bright ink in the capsule strip plus its horizontal centre, i.e. "is
            the compact view visible and does it drift?"

Usage:
  python scripts/qa-frames.py --exe target/release/nieoland-ui-r7.exe --out verification/frames-r7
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

from PIL import Image

gdi = c.windll.gdi32
USER = c.windll.user32
USER.GetDC.argtypes = [w.HWND]
USER.GetDC.restype = w.HDC
USER.ReleaseDC.argtypes = [w.HWND, w.HDC]
gdi.CreateCompatibleDC.argtypes = [w.HDC]
gdi.CreateCompatibleDC.restype = w.HDC
gdi.CreateDIBSection.argtypes = [w.HDC, c.c_void_p, w.UINT, c.POINTER(c.c_void_p), w.HANDLE, w.DWORD]
gdi.CreateDIBSection.restype = w.HBITMAP
gdi.SelectObject.argtypes = [w.HDC, w.HGDIOBJ]
gdi.SelectObject.restype = w.HGDIOBJ
gdi.DeleteDC.argtypes = [w.HDC]
gdi.BitBlt.argtypes = [w.HDC, c.c_int, c.c_int, c.c_int, c.c_int, w.HDC, c.c_int, c.c_int, w.DWORD]
gdi.BitBlt.restype = w.BOOL

REGION = (700, 1000, 1240, 1440)  # x0, y0, x1, y1 in screen pixels


class BITMAPINFOHEADER(c.Structure):
    _fields_ = [("biSize", w.DWORD), ("biWidth", w.LONG), ("biHeight", w.LONG),
                ("biPlanes", w.WORD), ("biBitCount", w.WORD), ("biCompression", w.DWORD),
                ("biSizeImage", w.DWORD), ("biXPelsPerMeter", w.LONG),
                ("biYPelsPerMeter", w.LONG), ("biClrUsed", w.DWORD), ("biClrImportant", w.DWORD)]


class BITMAPINFO(c.Structure):
    _fields_ = [("bmiHeader", BITMAPINFOHEADER), ("bmiColors", w.DWORD * 3)]


class Grabber:
    def __init__(self, region):
        self.x0, self.y0, self.x1, self.y1 = region
        self.width = self.x1 - self.x0
        self.height = self.y1 - self.y0
        self.screen = USER.GetDC(None)
        self.dc = gdi.CreateCompatibleDC(self.screen)
        info = BITMAPINFO()
        info.bmiHeader.biSize = c.sizeof(BITMAPINFOHEADER)
        info.bmiHeader.biWidth = self.width
        info.bmiHeader.biHeight = -self.height
        info.bmiHeader.biPlanes = 1
        info.bmiHeader.biBitCount = 32
        info.bmiHeader.biCompression = 0
        bits = c.c_void_p()
        gdi.CreateDIBSection.restype = w.HBITMAP
        self.bitmap = gdi.CreateDIBSection(self.dc, c.byref(info), 0, c.byref(bits), None, 0)
        gdi.SelectObject(self.dc, self.bitmap)
        self.bits = bits
        self.buffer = (c.c_ubyte * (self.width * self.height * 4)).from_address(bits.value)

    def grab(self):
        if not gdi.BitBlt(self.dc, 0, 0, self.width, self.height, self.screen,
                          self.x0, self.y0, 0x00CC0020):
            raise c.WinError()
        return bytes(self.buffer)

    def close(self):
        USER.ReleaseDC(None, self.screen)
        gdi.DeleteDC(self.dc)


def measure(raw, width, height, capsule_y):
    """shell extent + bright ink in the page band and in the capsule band."""
    step = 2
    dark_columns = []
    for x in range(0, width, step):
        dark = 0
        for y in range(0, height, 8):
            index = (y * width + x) * 4
            lum = (raw[index] + raw[index + 1] + raw[index + 2]) // 3
            if lum < 110:
                dark += 1
        if dark >= 3:
            dark_columns.append(x)
    if not dark_columns:
        return {"shell": 0, "page_ink": 0, "cap_ink": 0, "cap_center": None}
    left, right = dark_columns[0], dark_columns[-1]
    page_ink = 0
    cap_ink = 0
    cap_xs = []
    for y in range(0, height, 2):
        band = "cap" if y >= capsule_y else "page"
        for x in range(left, right + 1, 2):
            index = (y * width + x) * 4
            lum = (raw[index] + raw[index + 1] + raw[index + 2]) // 3
            if lum > 200:
                if band == "cap":
                    cap_ink += 1
                    cap_xs.append(x)
                else:
                    page_ink += 1
    center = (sum(cap_xs) / len(cap_xs)) if cap_xs else None
    return {"shell": right - left, "page_ink": page_ink, "cap_ink": cap_ink,
            "cap_center": None if center is None else round(center, 1)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--ms", type=float, default=900.0)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    frames_dir = args.out / "frames"
    frames_dir.mkdir(exist_ok=True)
    ui = runpy.run_path(str(Path(__file__).with_name("capture-ui.py")))
    root, work = ui["backdrop"]()
    work = tuple(work)
    center = round(work[0] + (work[2] - work[0]) * .35)
    surface = (center, work[3] - 15)
    away = (round(work[0] + work[2] * .85), work[1] + 300)
    capsule_y = (work[3] - 70) - REGION[1]

    profile = tempfile.mkdtemp(prefix="NieoLand-frames-")
    data = Path(profile) / "NieoLand"
    data.mkdir(parents=True, exist_ok=True)
    (data / "config.json").write_text(json.dumps({"island": {
        "pos": .35, "theme": "dark", "edge": "bottom", "hover_expand_ms": 120,
        "collapse_delay_ms": 220, "expand_mode": "hover", "compact_view": "clock",
    }}), encoding="utf-8")
    process = subprocess.Popen([str(args.exe.resolve()), "--eframe-resident"],
                               env=dict(os.environ, LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand")),
                               creationflags=subprocess.CREATE_NO_WINDOW)
    grabber = Grabber(REGION)
    report = {"phases": {}}
    try:
        started = time.monotonic()
        while time.monotonic() - started < 15:
            if ui["windows"]("nieoland", process.pid):
                break
            root.update()
            time.sleep(0.02)

        def pump(seconds):
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                root.update()
                time.sleep(0.005)

        ui["move"](*away)
        pump(1.5)

        def record(name, trigger, ms):
            samples = []
            index = 0
            trigger()
            begin = time.perf_counter()
            while (time.perf_counter() - begin) * 1000 < ms:
                stamp = (time.perf_counter() - begin) * 1000
                raw = grabber.grab()
                stats = measure(raw, grabber.width, grabber.height, capsule_y)
                stats["ms"] = round(stamp, 1)
                samples.append(stats)
                if index % 3 == 0:
                    frame = Image.frombytes("RGB", (grabber.width, grabber.height), raw, "raw", "BGRX")
                    frame.save(frames_dir / f"{name}-{index:03d}.png")
                index += 1
            report["phases"][name] = {"frames": samples, "fps": round(index / (ms / 1000), 1)}
            return samples

        record("expand", lambda: ui["move"](*surface), args.ms)
        pump(0.6)
        record("collapse", lambda: ui["move"](*away), args.ms)
    finally:
        if process.poll() is None:
            process.terminate()
        grabber.close()
        root.destroy()
        (args.out / "frames.json").write_text(json.dumps(report, indent=1), encoding="utf-8")
        for name, phase in report["phases"].items():
            print(name, "fps", phase["fps"], "frames", len(phase["frames"]))


if __name__ == "__main__":
    main()
