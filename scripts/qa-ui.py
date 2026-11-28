"""Desktop QA harness for the resident (--eframe-resident) OpenGL renderer.

Captures the real desktop around the island: compact, mid-expansion, expanded and
collapsing states, plus 1:1 crops of the shoulder / corner / side edges. Also dumps
every top-level HWND the process owns (class, rect, extended style, capture
affinity) so layered/backdrop layers and DPI can be checked, and samples working
set plus idle CPU.

Usage:
  python scripts/qa-ui.py --executable target/release/nieoland.exe --output out --phase all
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

import psutil
from PIL import ImageGrab

USER = c.windll.user32
USER.GetClassNameW.argtypes = [w.HWND, c.c_wchar_p, c.c_int]
USER.GetWindowLongPtrW.restype = c.c_ssize_t
USER.GetWindowLongPtrW.argtypes = [w.HWND, c.c_int]
USER.GetWindowDisplayAffinity.argtypes = [w.HWND, c.POINTER(w.DWORD)]
USER.GetWindowLongW.restype = c.c_long
# Without explicit argtypes a 64-bit HWND is truncated to int and the call is lost.
USER.SetWindowPos.argtypes = [w.HWND, w.HWND, c.c_int, c.c_int, c.c_int, c.c_int, c.c_uint]
USER.SetWindowPos.restype = w.BOOL
USER.GetWindowLongW.argtypes = [w.HWND, c.c_int]
WNDENUM = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)

GWL_EXSTYLE = -20
GWL_STYLE = -16
EX = {
    "TOPMOST": 0x8, "TRANSPARENT": 0x20, "TOOLWINDOW": 0x80, "LAYERED": 0x80000,
    "NOACTIVATE": 0x8000000, "NOREDIRECTIONBITMAP": 0x200000,
}
AFFINITY = {0: "none", 1: "monitor", 2: "exclude"}


def exstyles(hwnd):
    ex = USER.GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
    return [name for name, bit in EX.items() if ex & bit]


def class_name(hwnd):
    buffer = c.create_unicode_buffer(256)
    USER.GetClassNameW(hwnd, buffer, 256)
    return buffer.value


def affinity(hwnd):
    value = w.DWORD()
    if not USER.GetWindowDisplayAffinity(hwnd, c.byref(value)):
        return "n/a"
    return AFFINITY.get(value.value, str(value.value))


def all_windows(pid):
    found = []

    @WNDENUM
    def collect(hwnd, _):
        owner = w.DWORD()
        USER.GetWindowThreadProcessId(hwnd, c.byref(owner))
        if owner.value == pid:
            rect = w.RECT()
            USER.GetWindowRect(hwnd, c.byref(rect))
            found.append({
                "hwnd": hex(hwnd), "class": class_name(hwnd),
                "visible": bool(USER.IsWindowVisible(hwnd)),
                "rect": [rect.left, rect.top, rect.right, rect.bottom],
                "ex": exstyles(hwnd), "capture": affinity(hwnd),
            })
        return True

    USER.EnumWindows(collect, 0)
    return found


def crop_around(center_x, work, half=470, height=470):
    return (center_x - half, work[1], center_x + half, work[1] + height)



def make_backdrop(style):
    """Full-work-area desktop stand-in. `bright` paints a white patch where the
    island sits: any opaque or stale rectangle then shows up immediately, and
    real translucency has an unmistakable reference behind it."""
    import tkinter as tk
    from PIL import Image, ImageDraw, ImageTk
    work = w.RECT()
    if not USER.SystemParametersInfoW(48, 0, c.byref(work), 0):
        raise c.WinError()
    width, height = work.right - work.left, work.bottom - work.top
    image = Image.new("RGB", (width, height))
    draw = ImageDraw.Draw(image)
    for y in range(0, height, 2):
        t = y / max(1, height)
        draw.rectangle([0, y, width, y + 2],
                       fill=(round(52 + 58 * t), round(74 + 22 * t), round(126 + 54 * t)))
    if style == "stripes":
        for x in range(0, width, 12):
            shade = 250 if (x // 12) % 2 == 0 else 18
            draw.rectangle([x, 0, x + 11, height], fill=(shade, shade, shade))
        for x in range(0, width, 96):
            draw.rectangle([x, 0, x + 3, height], fill=(220, 40, 40))
    if style == "bright":
        patch = (round(width * .35 - 360), round(height - 470), round(width * .35 + 360), height)
        draw.rectangle(patch, fill=(248, 248, 250))
        draw.rectangle((patch[0] - 4, patch[1] - 4, patch[2] + 4, patch[1]), fill=(20, 20, 24))
    root = tk.Tk()
    root.overrideredirect(True)
    root.attributes("-topmost", True)
    root.geometry(f"{width}x{height}{work.left:+d}{work.top:+d}")
    photo = ImageTk.PhotoImage(image)
    label = tk.Label(root, image=photo, borderwidth=0, highlightthickness=0)
    label.image = photo
    label.pack()
    root.update()
    return root, (work.left, work.top, work.right, work.bottom)



def hit_test(island):
    """Inside the capsule the island must be the window at that point; in the
    transparent corners of its canvas the click has to fall through."""
    rect = w.RECT()
    USER.GetWindowRect(island, c.byref(rect))
    probes = {
        "center": ((rect.left + rect.right) // 2, (rect.bottom + rect.top) // 2),
        "top_left_corner": (rect.left + 3, rect.top + 3),
        "top_right_corner": (rect.right - 3, rect.top + 3),
        "bottom_left_corner": (rect.left + 3, rect.bottom - 3),
        "above_canvas": ((rect.left + rect.right) // 2, rect.top - 6),
    }
    USER.SendMessageTimeoutW.restype = c.c_size_t
    result = {}
    for name, (x, y) in probes.items():
        # WindowFromPoint ignores WM_NCHITTEST; ask the window itself, which is
        # what the input system does when routing a click.
        code = c.c_size_t(0)
        USER.SendMessageTimeoutW(island, 0x0084, 0, (y << 16) | (x & 0xFFFF), 0x0002, 500,
                                 c.byref(code))
        hit = code.value & 0xFFFF
        if hit >= 0x8000:
            hit -= 0x10000
        result[name] = {"nchittest": hit, "passthrough": hit == -1}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--phase", default="all",
                        choices=["all", "open", "idle", "pages", "pet"])
    parser.add_argument("--edge", default="bottom")
    parser.add_argument("--pos", type=float, default=0.35)
    parser.add_argument("--extra-env", default="")
    parser.add_argument("--idle-seconds", type=float, default=8.0)
    parser.add_argument("--capture-exclude", action="store_true")
    parser.add_argument("--cycles", type=int, default=2)
    parser.add_argument("--hide", default="", help="comma separated page keys to hide")
    parser.add_argument("--compact-view", default="clock")
    parser.add_argument("--hover-ms", type=int, default=120)
    parser.add_argument("--click-expand", action="store_true")
    parser.add_argument("--auto-show", action="store_true")
    parser.add_argument("--live", action="store_true", help="write a fresh live.json subtitle snapshot")
    parser.add_argument("--backdrop", default="gradient",
                        choices=["gradient", "bright", "plain", "stripes"])
    parser.add_argument("--no-backdrop", action="store_true")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    ui = runpy.run_path(str(Path(__file__).with_name("capture-ui.py")))
    initial = w.POINT()
    ui["USER"].GetCursorPos(c.byref(initial))
    root, work = make_backdrop(args.backdrop)
    if args.no_backdrop:
        root.destroy()
        root = None
    center = round(work[0] + (work[2] - work[0]) * args.pos)
    away = (round(work[0] + (work[2] - work[0]) * (args.pos + 0.45)), work[1] + 300)
    middle = round(work[1] + (work[3] - work[1]) * 0.5)
    surface = {
        "bottom": (center, work[3] - 15),
        "top": (center, work[1] + 15),
        "left": (work[0] + 15, middle),
        "right": (work[2] - 15, middle),
    }[args.edge]
    top = work[3] - 520 if args.edge == "bottom" else work[1]
    report = {"executable": str(args.executable.resolve()), "edge": args.edge, "pos": args.pos,
              "work": list(work), "stages": {}}

    def pump(seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if root is not None:
                root.update()
            time.sleep(0.008)

    island_handles = []

    def grab(tag):
        # The desktop stand-in is a topmost Tk window and can end up above the
        # island; re-assert the island right before every capture so the frame is
        # deterministic.
        if island_handles:
            USER.SetWindowPos(island_handles[0], w.HWND(-1), 0, 0, 0, 0,
                              0x0001 | 0x0002 | 0x0010)
            time.sleep(0.05)
        path = args.output / f"{tag}.png"
        ImageGrab.grab().crop((max(0, center - 640), max(0, top), min(work[2], center + 640),
                               min(work[3], top + 520))).save(path)
        return str(path)

    def island(pid):
        return [item for item in all_windows(pid) if item["visible"]]

    profile = tempfile.mkdtemp(prefix="NieoLand-QA-")
    data = Path(profile) / "NieoLand"
    data.mkdir(parents=True, exist_ok=True)
    (data / "config.json").write_text(json.dumps({"island": {
        "pos": args.pos, "theme": "dark", "hover_expand_ms": args.hover_ms,
        "collapse_delay_ms": 220, "compact_view": args.compact_view,
        "auto_cycle_s": 0, "expand_mode": "hover", "edge": args.edge,
        "exclude_from_capture": bool(args.capture_exclude),
        "hidden_pages": [page for page in args.hide.split(",") if page],
    }, "media": {
        "auto_show": bool(args.auto_show), "lyrics": True,
    }}), encoding="utf-8")
    env = dict(os.environ, LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand"), NIEOLAND_TRACE_HOVER="1",
               NIEOLAND_TRACE_FRAME="1")
    for pair in filter(None, args.extra_env.split(",")):
        key, _, value = pair.partition("=")
        env[key.strip()] = value.strip()
    log = open(args.output / "trace.log", "wb")
    if args.live:
        import threading
        live = {
            "running": True, "status": "聆听中", "level": .4,
            "rows": [
                {"ja": "ちょっと待って、今の話をもう一度聞かせて", "zh": "等一下，刚才那段话能再说一次吗"},
                {"ja": "この曲はとても懐かしい感じがするね", "zh": "这首歌让人觉得很怀念呢"},
            ],
            "updated_ms": int(time.time() * 1000),
        }
        (data / "live.json").write_text(json.dumps(live), encoding="utf-8")

        def keep_fresh():
            # The capsule drops the subtitle view 7 s after the last update; refresh
            # so the measurement covers the steady subtitle state.
            while True:
                live["updated_ms"] = int(time.time() * 1000)
                try:
                    (data / "live.json").write_text(json.dumps(live), encoding="utf-8")
                except OSError:
                    return
                time.sleep(0.5)

        threading.Thread(target=keep_fresh, daemon=True).start()
    process = subprocess.Popen([str(args.executable.resolve()), "--eframe-resident"], env=env,
                               stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
    handle = None
    try:
        start = time.monotonic()
        while time.monotonic() - start < 20:
            found = ui["windows"]("nieoland", process.pid)
            if found:
                handle = found[0][0]
                break
            if process.poll() is not None:
                raise RuntimeError("renderer exited during startup")
            pump(0.02)
        if handle is None:
            raise RuntimeError("renderer window missing")
        # The desktop stand-in is a topmost Tk window; make sure it did not land
        # above the island before capturing.
        island_handles.append(handle)
        USER.SetWindowPos(handle, w.HWND(-1), 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)
        ui["move"](*away)
        pump(1.8)
        report["windows_compact"] = all_windows(process.pid)
        report["stages"]["compact"] = grab("compact")
        process_mem = psutil.Process(process.pid)
        report["compact_ws"] = process_mem.memory_info().rss
        if args.phase in ("all", "open"):
            for run in range(args.cycles):
                timeline = []
                frames = []
                ui["move"](*surface)
                started = time.monotonic()
                while time.monotonic() - started < 1.0:
                    rect = ui["rectangle"](handle)
                    timeline.append({"ms": round((time.monotonic() - started) * 1000, 1),
                                     "w": rect[2] - rect[0], "h": rect[3] - rect[1],
                                     "x": rect[0], "y": rect[1]})
                    pump(0.012)
                report["stages"][f"expand{run}"] = grab(f"expand{run}-settled")
                frames.append(grab(f"expand{run}-settled2"))
                ui["move"](*away)
                collapsing = []
                collapsed_at = time.monotonic()
                while time.monotonic() - collapsed_at < 0.8:
                    rect = ui["rectangle"](handle)
                    collapsing.append({"ms": round((time.monotonic() - collapsed_at) * 1000, 1),
                                       "w": rect[2] - rect[0], "h": rect[3] - rect[1]})
                    pump(0.012)
                report["stages"][f"expand{run}_timeline"] = timeline
                report["stages"][f"collapse{run}_timeline"] = collapsing
                report["stages"][f"collapse{run}"] = grab(f"collapse{run}")
                pump(0.6)
                report.setdefault("cycle_ws", []).append(process_mem.memory_info().rss)
        ui["move"](*surface)
        pump(1.2)
        for name, box in {
            "shoulder": (center - 470, top + 10, center - 340, top + 120),
            "corner-top-right": (center + 300, top + 5, center + 470, top + 130),
            "side-right": (center + 380, top + 150, center + 470, top + 300),
            "bottom-corner": (center - 470, top + 380, center - 340, top + 500),
        }.items():
            ImageGrab.grab().crop(box).save(args.output / f"zoom-{name}.png")
        ImageGrab.grab().save(args.output / "expanded-full.png")
        if args.click_expand:
            rect = ui["rectangle"](handle)
            report["click_before"] = list(rect)
            ui["move"](*surface)
            pump(0.3)
            ui["click"](*surface)
            pump(1.0)
            rect = ui["rectangle"](handle)
            report["click_after"] = list(rect)
            report["click_expanded"] = rect[3] - rect[1] > 100
            report["stages"]["click-expanded"] = grab("click-expanded")
        if args.phase == "pet":
            rect = ui["rectangle"](handle)
            centre = ((rect[0] + rect[2]) // 2 + 18, rect[1] + 82)
            for index in range(6):
                # Leaving and re-entering the near box rerolls the expression.
                ui["move"](centre[0] + 260, centre[1])
                pump(0.25)
                ui["move"](*centre)
                pump(0.45)
                ImageGrab.grab().crop((centre[0] - 160, centre[1] - 90,
                                       centre[0] + 160, centre[1] + 90)).save(
                    args.output / f"pet-{index}.png")
        if args.phase in ("all", "pages"):
            rect = ui["rectangle"](handle)
            captures = {}
            ui["move"](*surface)
            pump(0.8)

            def nav_targets():
                """Real nav widget centres, printed by the app when tracing is on."""
                found = {}
                try:
                    with open(args.output / "trace.log", "r", encoding="utf-8",
                              errors="replace") as stream:
                        for line in stream:
                            if not line.startswith("nieoland-nav "):
                                continue
                            parts = line.split()
                            if len(parts) >= 6:
                                found[parts[1]] = (int(parts[3]), int(parts[4]))
                except OSError:
                    pass
                return found

            report["nav_targets"] = nav_targets()
            for index, key in enumerate(ui["PAGES"]):
                if index:
                    # The active pill is wider than the others, so every click moves
                    # its neighbours; re-read the layout before each click (the app
                    # prints it every frame while tracing).
                    point = nav_targets().get(key)
                    if point is None:
                        point = (ui["navigation_x"](center, index - 1, index), rect[1] + 26)
                    ui["click"](*point)
                    pump(1.8 if key == "weather" else 1.2 if key == "stock" else 0.7)
                    rect = ui["rectangle"](handle)
                captures[key] = grab(f"page-{key}")
            report["pages"] = captures
            ui["move"](*surface)
            pump(0.4)
        report["windows_expanded"] = all_windows(process.pid)
        rect = ui["rectangle"](handle)
        point = w.POINT((rect[0] + rect[2]) // 2, (rect[1] + rect[3]) // 2)
        top = USER.WindowFromPoint(point)
        report["top_at_center"] = {"class": class_name(top), "island": top == handle,
                                   "hwnd": hex(top or 0)}
        report["hit_test"] = hit_test(handle)
        report["expanded_ws"] = process_mem.memory_info().rss
        ui["move"](*away)
        pump(2.0)
        report["windows_collapsed"] = all_windows(process.pid)
        report["idle_start_ws"] = process_mem.memory_info().rss
        before = process_mem.cpu_times()
        span = args.idle_seconds
        pump(span)
        after = process_mem.cpu_times()
        report["idle_cpu_percent_one_core"] = round(
            ((after.user + after.system) - (before.user + before.system)) / span * 100, 3)
        report["collapsed_ws"] = process_mem.memory_info().rss
        report["idle_end_ws"] = process_mem.memory_info().rss
        report["stages"]["idle"] = grab("idle")
    except Exception as error:  # noqa: BLE001
        report["error"] = repr(error)
        try:
            report["windows_error"] = all_windows(process.pid)
        except Exception:  # noqa: BLE001
            pass
    finally:
        if process.poll() is None:
            if handle:
                ui["USER"].PostMessageW(handle, 0x10, 0, 0)
            try:
                process.wait(timeout=4)
            except subprocess.TimeoutExpired:
                process.terminate()
                process.wait()
        report["exit_code"] = process.returncode
        pump(0.4)
        try:
            report["windows_after_exit"] = all_windows(process.pid)
        except Exception:  # noqa: BLE001
            report["windows_after_exit"] = "unavailable"
        log.close()
        if root is not None:
            root.destroy()
        ui["move"](initial.x, initial.y)
        (args.output / "qa.json").write_text(json.dumps(report, indent=2, ensure_ascii=False),
                                             encoding="utf-8")
        print(json.dumps({key: value for key, value in report.items()
                          if key not in ("stages",)}, indent=2, ensure_ascii=False)[:4000])


if __name__ == "__main__":
    main()
