"""Capture real desktop input and window output against an isolated Wisland profile."""

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tkinter as tk

from PIL import Image, ImageChops, ImageTk, ImageGrab


ROOT = Path(__file__).resolve().parents[1]
USER = c.windll.user32
USER.SetProcessDpiAwarenessContext(c.c_void_p(-4))
USER.GetWindowRect.argtypes = [w.HWND, c.POINTER(w.RECT)]
USER.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
USER.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
USER.GetWindowDisplayAffinity.argtypes = [w.HWND, c.POINTER(w.DWORD)]
USER.GetDpiForWindow.argtypes = [w.HWND]
USER.IsWindowVisible.argtypes = [w.HWND]
USER.WindowFromPoint.argtypes = [w.POINT]
USER.WindowFromPoint.restype = w.HWND
WNDENUM = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)

PAGES = ("home", "msg", "stock", "weather", "ctl", "clip", "trans", "usage")
THEMES = ("dark", "light", "rouge", "sky")


def windows(title=None, pid=None, visible=True):
    found = []

    @WNDENUM
    def collect(hwnd, _):
        if visible and not USER.IsWindowVisible(hwnd):
            return True
        name = c.create_unicode_buffer(128)
        USER.GetWindowTextW(hwnd, name, len(name))
        owner = w.DWORD()
        USER.GetWindowThreadProcessId(hwnd, c.byref(owner))
        if (title is None or name.value.lower() == title) and (pid is None or pid == owner.value):
            found.append((hwnd, owner.value, rectangle(hwnd)))
        return True

    USER.EnumWindows(collect, 0)
    return found


def rectangle(hwnd):
    r = w.RECT()
    USER.GetWindowRect(hwnd, c.byref(r))
    return r.left, r.top, r.right, r.bottom


def wait_window(process, timeout=25):
    start = time.monotonic()
    while time.monotonic() - start <= timeout:
        result = windows("wisland", process.pid)
        if result:
            return result[0]
        if process.poll() is not None:
            raise RuntimeError(f"Process {process.pid} exited with code {process.returncode} before showing its window")
        time.sleep(0.015)
    raise RuntimeError(f"Visible island missing for process {process.pid} after {timeout} seconds")


def move(x, y):
    USER.SetCursorPos(round(x), round(y))


def mouse(flags, data=0):
    USER.mouse_event(flags, 0, 0, data & 0xFFFFFFFF, 0)


def click(x, y, right=False):
    move(x, y)
    mouse(0x0008 if right else 0x0002)
    mouse(0x0010 if right else 0x0004)


def navigation_x(center, active, target):
    widths = [34] * len(PAGES)
    widths[active] = 119 if PAGES[active] == "clip" else 106
    left = center - 208 - widths[0] / 2
    right = min(center + 208 + widths[-1] / 2, center + 270)
    gap = max(8, (right - left - sum(widths)) / (len(widths) - 1))
    return left + sum(widths[:target]) + target * gap + widths[target] / 2


def backdrop():
    work = w.RECT()
    if not USER.SystemParametersInfoW(48, 0, c.byref(work), 0):
        raise c.WinError()
    width, height = work.right - work.left, work.bottom - work.top
    canvas = Image.new("RGB", (128, 72))
    for y in range(72):
        for x in range(128):
            t = x / 127
            u = y / 71
            left = (71 + 18*u, 73 + 56*u, 127 + 35*u)
            right = (102 + 110*u, 77 + 70*u, 135 - 25*u)
            middle = (74, 54, 119)
            edge, amount = (left, t*2) if t < 0.5 else (right, (1-t)*2)
            canvas.putpixel((x, y), tuple(round(a*(1-amount) + b*amount) for a, b in zip(edge, middle)))
    root = tk.Tk()
    root.overrideredirect(True)
    root.attributes("-topmost", True)
    root.geometry(f"{width}x{height}{work.left:+d}{work.top:+d}")
    photo = ImageTk.PhotoImage(canvas.resize((width, height), Image.Resampling.BICUBIC))
    widget = tk.Label(root, image=photo, borderwidth=0, highlightthickness=0)
    widget.image = photo
    widget.pack()
    root.update()
    root.lift()
    root.update()
    c.windll.dwmapi.DwmFlush()
    time.sleep(0.25)
    return root, (work.left, work.top, work.right, work.bottom)


class Evidence:
    def __init__(self, output, work):
        self.output = output
        self.work = work
        self.background = ImageGrab.grab(work, all_screens=True).convert("RGB")
        self.frames = {}

    def capture(self, name, box, hwnd=None, start=None):
        affinity = w.DWORD()
        affinity_known = hwnd and USER.GetWindowDisplayAffinity(hwnd, c.byref(affinity))
        image = ImageGrab.grab(box, all_screens=True).convert("RGB")
        elapsed = (time.monotonic() - start) * 1000 if start is not None else None
        offset_x, offset_y = self.work[:2]
        local_box = (box[0] - offset_x, box[1] - offset_y, box[2] - offset_x, box[3] - offset_y)
        delta = ImageChops.difference(image, self.background.crop(local_box))
        red, green, blue = delta.split()
        changed = ImageChops.lighter(ImageChops.lighter(red, green), blue)
        extent = changed.point(lambda value: 255 if value > 14 else 0).getbbox()
        image.save(self.output / f"{name}.png")
        self.frames[name] = {
            "capture_box": box,
            "window_rect": rectangle(hwnd) if hwnd else None,
            "window_dpi": USER.GetDpiForWindow(hwnd) if hwnd else None,
            "display_affinity_before_capture": affinity.value if affinity_known else None,
            "pixel_change_bounds_in_capture": extent,
            "elapsed_ms": round(elapsed, 1) if elapsed is not None else None,
        }
        return extent

    def moving(self, name, box, hwnd, start=None):
        # The reference may briefly exclude itself while its backdrop worker samples the desktop.
        for _ in range(6):
            if self.capture(name, box, hwnd, start) is not None:
                return


class Run:
    def __init__(self, reference, executable, working, config, away):
        self.reference = reference
        self.executable = executable
        self.working = working
        self.config = config
        self.away = away
        self.settings = (self.reference / "config.json" if self.reference else
                         self.working / "NieoLand" / "config.json")
        self.process = None

    def __enter__(self):
        env = dict(os.environ)
        if self.config is not None:
            self.settings.parent.mkdir(exist_ok=True, parents=True)
            self.settings.write_text(json.dumps(self.config, ensure_ascii=False), encoding="utf-8")
        move(*self.away)
        if self.reference:
            env.update(WISLAND_CONSOLE="1", PYTHONDONTWRITEBYTECODE="1")
            env["PYTHONPATH"] = str(self.reference / ".venv/Lib/site-packages")
            args = [sys.executable, self.reference / "run.pyw"]
        else:
            env["LOCALAPPDATA"] = str(self.working)
            env["NIEOLAND_DATA_DIR"] = str(self.working / "NieoLand")
            args = [self.executable]
        self.log = (self.working / "process.log").open("wb")
        self.process = subprocess.Popen(
            args, env=env, cwd=self.reference or ROOT, stdout=self.log, stderr=subprocess.STDOUT,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            self.hwnd, _, self.rect = wait_window(self.process)
            return self
        except RuntimeError as error:
            self.__exit__(None, None, None)
            log = (self.working / "process.log").read_text(encoding="utf-8", errors="replace")
            raise RuntimeError(f"{error}\n{log}") from error

    def __exit__(self, *_):
        if self.process.poll() is None:
            if hasattr(self, "hwnd"):
                USER.PostMessageW(self.hwnd, 0x0010, 0, 0)
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                self.process.wait(timeout=3)
        self.log.close()

    def expanded(self):
        start = time.monotonic()
        center = (self.rect[0] + self.rect[2]) / 2
        while time.monotonic() - start <= 6:
            if self.reference:
                time.sleep(0.75)
                return self.hwnd
            window = next((item[0] for item in windows("wisland")
                           if item[1] != self.process.pid and item[2][2] - item[2][0] > 600
                           and abs((item[2][2] + item[2][0]) / 2 - center) < 270), None)
            if window:
                return window
            time.sleep(0.03)
        raise RuntimeError("Expanded renderer did not open within 6 seconds")

    def saved_island(self):
        return json.loads(self.settings.read_text(encoding="utf-8-sig"))["island"]

    def popup(self):
        return next((item for item in windows(pid=self.process.pid) if item[0] != self.hwnd
                     and item[2][2] - item[2][0] > 100 and item[2][3] - item[2][1] > 150), None)

    def tray_rect(self):
        class IconIdentifier(c.Structure):
            _fields_ = [("size", w.DWORD), ("window", w.HWND), ("icon", w.UINT), ("guid", c.c_ubyte * 16)]

        identify = c.windll.shell32.Shell_NotifyIconGetRect
        identify.argtypes = [c.POINTER(IconIdentifier), c.POINTER(w.RECT)]
        self.tray_callback_window = None
        for hwnd, _, _ in windows(pid=self.process.pid, visible=False):
            window_class = c.create_unicode_buffer(128)
            USER.GetClassNameW(w.HWND(hwnd), window_class, len(window_class))
            if "TrayIconMessageWindowClass" not in window_class.value and window_class.value != "tray_icon_app":
                continue
            for icon in range(8):
                identifier = IconIdentifier(c.sizeof(IconIdentifier), hwnd, icon)
                rect = w.RECT()
                if identify(c.byref(identifier), c.byref(rect)) >= 0 and rect.right > rect.left:
                    self.tray_callback_window = hwnd
                    return rect.left, rect.top, rect.right, rect.bottom
        return None


def dismiss_menu():
    USER.keybd_event(0x1B, 0, 0, 0)
    USER.keybd_event(0x1B, 0, 2, 0)


def capture(args, work, working, evidence):
    left, top, right, bottom = work
    center = round(left + (right - left) * args.dock_ratio)
    away = (right - 65, (top + bottom) // 2)
    compact_box = (center - 185, top, center + 185, top + 82)
    expanded_box = (center - 355, top, center + 355, top + 520)
    checks = {}

    def shot(name, box, hwnd=None, start=None):
        for attempt in range(6 if args.reference and start is None else 1):
            if attempt:
                time.sleep(0.04)
            extent = evidence.capture(name, box, hwnd, start)
            if extent is not None:
                return extent
        return None

    def run(reuse=False, **island):
        baseline = dict(theme="dark", auto_cycle_s=0, hover_expand_ms=120, pos=args.dock_ratio)
        baseline.update(island)
        return Run(args.reference, args.executable, working, None if reuse else {"island": baseline}, away)

    def capture_menus():
        with run(expand_mode="never") as app:
            click(center, top + 17, right=True)
            time.sleep(0.3)
            popup = app.popup()
            shot("context-menu", (center - 115, top, center + 315, top + 395), popup[0] if popup else None)
            checks["context_menu_window_rect"] = popup[2] if popup else None
            dismiss_menu()
            time.sleep(0.25)

            rect = app.tray_rect()
            if rect is not None and rect[3] > bottom:
                # Win+B focuses the notification area on an auto-hidden taskbar.
                for key, flags in ((0x5B, 0), (0x42, 0), (0x42, 2), (0x5B, 2)):
                    USER.keybd_event(key, 0, flags, 0)
                time.sleep(1.0)
                rect = app.tray_rect()
            checks["tray_shell_rect"] = rect
            if rect is None or app.popup() is not None:
                return

            def open_tray(bounds):
                click((bounds[0] + bounds[2]) / 2, (bounds[1] + bounds[3]) / 2, right=True)
                time.sleep(0.35)
                return app.popup()

            icon = ImageGrab.grab(rect, all_screens=True)
            popup = open_tray(rect)
            if popup is None:
                dismiss_menu()
                click((rect[0] + rect[2]) / 2, (rect[1] + rect[3]) / 2)
                time.sleep(0.45)
                overflow_icon = app.tray_rect()
                if overflow_icon is not None and overflow_icon != rect:
                    icon = ImageGrab.grab(overflow_icon, all_screens=True)
                    popup = open_tray(overflow_icon)
            if popup is not None:
                icon.save(args.output / "tray-icon.png")
                ImageGrab.grab(popup[2], all_screens=True).save(args.output / "tray-menu.png")
                checks["tray_menu_window_rect"] = popup[2]
            dismiss_menu()
            if popup is None and not args.reference and app.tray_callback_window:
                move(center + 220, top + 75)
                USER.PostMessageW(w.HWND(app.tray_callback_window), 6002, 0, 0x0204)
                time.sleep(0.25)
                popup = app.popup()
                if popup is not None:
                    ImageGrab.grab(popup[2], all_screens=True).save(args.output / "tray-menu-callback.png")
                    checks["tray_menu_callback_rect"] = popup[2]
                dismiss_menu()

    if args.tray_only:
        capture_menus()
        return checks

    with run(hover_expand_ms=650) as app:
        point = (center, top + 16)

        def double_click():
            move(*point)
            time.sleep(0.085)
            for _ in range(2):
                mouse(0x0002)
                time.sleep(0.045)
                mouse(0x0004)
                time.sleep(0.065)

        double_click()
        move(*away)
        time.sleep(0.12)
        move(*point)
        time.sleep(1.3)
        shot("long-off", expanded_box, app.hwnd)
        checks["double_click_saved_mode"] = app.saved_island().get("expand_mode")
        double_click()
        move(*away)
        time.sleep(0.16)
        move(*point)
        time.sleep(1.45)
        checks["second_double_click_saved_mode"] = app.saved_island().get("expand_mode")
        try:
            restored = app.expanded()
            move(center, top + 110)
            time.sleep(.2)
            shot("long-off-restored", expanded_box, restored)
            checks["second_double_click_expanded"] = True
        except RuntimeError:
            shot("long-off-restored-failure", expanded_box, app.hwnd)
            checks["second_double_click_expanded"] = False

    if args.reference:
        with run(expand_mode="never") as app:
            move(center, top + 16)
            time.sleep(1.25)
            extent = shot("long-off-configured", expanded_box, app.hwnd)
            checks["configured_long_off_stays_compact"] = bool(extent and extent[3] - extent[1] < 45)

    with run(edge_strip=True) as app:
        time.sleep(0.32)
        shot("strip", compact_box, app.hwnd)
        move(center, top + 2)
        try:
            expanded = app.expanded()
            checks["strip_expanded_on_first_hover"] = True
        except RuntimeError:
            checks["strip_expanded_on_first_hover"] = False
            move(*away)
            time.sleep(0.2)
            move(center + 1, top + 2)
            try:
                expanded = app.expanded()
            except RuntimeError:
                expanded = None
        if expanded:
            time.sleep(0.55)
            shot("strip-expanded", expanded_box, expanded)
        checks["strip_expanded"] = bool(expanded)
        move(*away)
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline:
            rect = rectangle(app.hwnd)
            if USER.IsWindowVisible(app.hwnd) and rect[3] - rect[1] <= 5:
                break
            time.sleep(0.05)
        extent = shot("strip-return", compact_box, app.hwnd)
        rect = rectangle(app.hwnd)
        checks["strip_returned"] = bool(extent and extent[3] - extent[1] <= 5) if args.reference else (
            bool(USER.IsWindowVisible(app.hwnd) and rect[3] - rect[1] <= 5))
    if args.edge_modes_only:
        return checks

    with run() as app:
        time.sleep(2.0)
        compact = shot("clock", compact_box, app.hwnd)
        start = time.monotonic()
        move(center, top + 15)
        for index, target in enumerate((0, .12, .20, .31, .45, .62, .87, 1.15, 1.50)):
            time.sleep(max(0, start + target - time.monotonic()))
            visible = next((item[0] for item in windows("wisland")), None)
            shot(f"hover-{index:02d}", expanded_box, visible, start=start)
            if not args.reference and not USER.IsWindowVisible(app.hwnd):
                checks.setdefault("renderer_handoff_ms", round((time.monotonic() - start) * 1000, 1))
        expanded = app.expanded()
        move(center, top + 112)
        time.sleep(0.24)
        shot("page-home", expanded_box, expanded)
        if not args.reference:
            for index, page in enumerate(PAGES[1:], start=1):
                click(navigation_x(center, index - 1, index), top + 26)
                time.sleep(4.0 if page == "weather" else 1.2 if page == "stock" else 0.8)
                shot(f"page-{page}", expanded_box, expanded)
            click(navigation_x(center, 7, 6), top + 26)
            time.sleep(0.4)
            click(center - 181, top + 64)
            time.sleep(0.2)
            shot("subtitle-panel", expanded_box, expanded)
        move(*away)
        time.sleep(1.5)
        collapse = shot("hover-return", compact_box, app.hwnd)
        checks["hover_collapsed_extent"] = collapse
        checks["initial_compact_extent"] = compact

    if args.reference:
        for page in PAGES[1:]:
            with run(expand_mode="always", default_tab=page) as app:
                time.sleep(1.2)
                shot(f"page-{page}", expanded_box, app.hwnd)
                if page == "trans":
                    click(center - 181, top + 64)
                    time.sleep(0.3)
                    shot("subtitle-panel", expanded_box, app.hwnd)

    for theme in THEMES[1:]:
        with run(theme=theme, expand_mode="always") as app:
            expanded = app.expanded()
            time.sleep(0.5)
            shot(f"theme-{theme}", (expanded_box[0], top, expanded_box[2], top + 342), expanded)

    with run(compact_view="pet", expand_mode="never") as app:
        time.sleep(0.35)
        shot("pet", compact_box, app.hwnd)
        for label, dx in (("left", -52), ("right", 52)):
            move(center + dx, top + 15)
            time.sleep(0.28)
            shot(f"pet-{label}", compact_box, app.hwnd)
        move(center, top + 15)
        time.sleep(0.18)
        shot("pet-near", compact_box, app.hwnd)
        mouse(0x0002)
        try:
            time.sleep(0.16)
            shot("pet-pressed", compact_box, app.hwnd)
            for dx, dy in ((6, 20), (9, 27), (12, 34), (16, 41), (21, 48)):
                move(center + dx, top + dy)
                time.sleep(.045)
            start = time.monotonic()
            evidence.moving("drag-neck", (center - 205, top, center + 205, top + 135), app.hwnd, start)
            move(center + 75, top + 180)
            time.sleep(0.28)
            evidence.moving("drag-detached", (center - 190, top, center + 270, top + 245), app.hwnd, start)
        finally:
            mouse(0x0004)
        time.sleep(1.4)
        shot("drag-snap", (center - 155, top, center + 275, top + 93), app.hwnd)
        saved = app.saved_island()
        checks["drag_saved_island"] = {key: saved.get(key) for key in ("edge", "screen", "screen_name", "pos")}

    saved_position = checks["drag_saved_island"].get("pos")
    if saved_position is not None:
        with run(reuse=True) as app:
            time.sleep(0.35)
            shot("drag-restart", (center - 155, top, center + 275, top + 93), app.hwnd)

    capture_menus()
    return checks


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--reference", type=Path, help="Writable temporary git archive with an installed reference venv")
    parser.add_argument("--executable", type=Path, default=ROOT / "target/release/wisland-rs.exe")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--edge-modes-only", action="store_true")
    parser.add_argument("--tray-only", action="store_true")
    parser.add_argument("--dock-ratio", type=float, default=0.5)
    args = parser.parse_args()
    if not 0.18 <= args.dock_ratio <= 0.82:
        parser.error("Choose a dock ratio between 0.18 and 0.82 to leave room for the panel capture.")
    if args.reference and args.reference.resolve() == (ROOT.parent / "wisland-original").resolve():
        parser.error("Use a temporary git archive to keep wisland-original read-only.")
    args.output.mkdir(parents=True, exist_ok=True)
    args.executable = args.executable.resolve()
    checksum = hashlib.sha256(args.executable.read_bytes()).hexdigest() if not args.reference else None
    pointer = w.POINT()
    USER.GetCursorPos(c.byref(pointer))
    bg, work = backdrop()
    try:
        if args.tray_only:
            bg.attributes("-topmost", False)
            bg.update()
        evidence = Evidence(args.output, work)
        with tempfile.TemporaryDirectory(prefix="wisland-ui-", ignore_cleanup_errors=True) as directory:
            checks = capture(args, work, Path(directory), evidence)
        if args.tray_only:
            required = ()
        elif args.edge_modes_only:
            required = ("long-off-restored", "strip-expanded")
        else:
            required = ("long-off-restored", "strip-expanded", "subtitle-panel",
                        *(f"page-{page}" for page in PAGES),
                        *(f"theme-{theme}" for theme in THEMES[1:]))
        if args.reference and not args.tray_only:
            required += ("long-off-configured",)
        blank = [name for name in required
                 if not evidence.frames.get(name, {}).get("pixel_change_bounds_in_capture")]
        report = {
            "executable_sha256": checksum,
            "reference": str(args.reference) if args.reference else None,
            "monitor_count": USER.GetSystemMetrics(80),
            "primary_work_area": work,
            "dock_ratio": args.dock_ratio,
            "behavior": checks,
            "frames": evidence.frames,
            "missing_or_invisible_frames": blank,
        }
        if checksum and checksum != hashlib.sha256(args.executable.read_bytes()).hexdigest():
            raise RuntimeError("Executable changed during capture")
        (args.output / "audit.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
        if blank:
            raise RuntimeError(f"Missing visible evidence: {', '.join(blank)}")
    finally:
        bg.destroy()
        move(pointer.x, pointer.y)


if __name__ == "__main__":
    main()
