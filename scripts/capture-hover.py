"""Measure hover handoff and look for solid black or white frames on the dark theme."""

import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import time


sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("capture_ui", Path(__file__).with_name("capture-ui.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


def move_toward_capsule(center, top, stop_after=0.46):
    ui.move(center, top + 320)
    time.sleep(0.12)
    started = time.monotonic()
    while (elapsed := time.monotonic() - started) < stop_after:
        ui.move(center, top + 320 - 280 * (elapsed / 0.46))
        time.sleep(0.009)


def capture(executable, output, work, ratio, runs, approach=False):
    left, top, right, bottom = work
    center = round(left + (right - left) * ratio)
    away = (right - 65, (top + bottom) // 2)
    box = (center - 345, top, center + 345, top + 342)
    backdrop = ui.ImageGrab.grab(box, all_screens=True).convert("RGB")
    results = []
    for index in range(runs):
        config = {
            "island": {"theme": "dark", "pos": ratio, "auto_cycle_s": 0, "hover_expand_ms": 120},
            "media": {"auto_show": False},
            "stocks": {"watchlist": []},
        }
        with tempfile.TemporaryDirectory(prefix="wisland-hover-qa-", ignore_cleanup_errors=True) as profile:
            with ui.Run(None, executable, Path(profile), config, away) as app:
                time.sleep(1.15)
                if approach:
                    move_toward_capsule(center, top)
                start = time.monotonic()
                trace_start_us = time.time_ns() // 1000
                ui.move(center, top + 15)
                frames = []
                handoff = None
                visible_renderer = None
                visible_navigation = None
                while time.monotonic() - start < 2.25:
                    resident = bool(ui.USER.IsWindowVisible(app.hwnd))
                    elapsed = round((time.monotonic() - start) * 1000, 1)
                    if handoff is None and not resident:
                        handoff = elapsed
                    frame = ui.ImageGrab.grab(box, all_screens=True).convert("RGB")
                    colors = frame.getcolors(frame.width * frame.height)
                    black = next((count for count, color in colors if color == (0, 0, 0)), 0)
                    white = sum(count for count, color in colors if min(color) >= 245)
                    if resident and visible_navigation is None and white < 2000:
                        # Use the two outer navigation regions where the compact clock never draws.
                        marks = 0
                        resident_rect = ui.rectangle(app.hwnd)
                        if resident_rect[2] - resident_rect[0] >= 600:
                            for band in ((75, 16, 205, 43), (480, 16, 640, 43)):
                                sample = frame.crop(band)
                                marks += sum(count for count, pixel in sample.getcolors(sample.width * sample.height)
                                             if min(pixel) > 115)
                        if marks >= 30:
                            visible_navigation = elapsed
                            frame.save(output / f"{index}-first-visible-navigation.png")
                    if not resident and visible_renderer is None and white < 2000:
                        diff = ui.ImageChops.difference(frame, backdrop).convert("L")
                        changed = sum(diff.histogram()[18:])
                        if changed > 2000:
                            visible_renderer = elapsed
                            frame.save(output / f"{index}-first-visible-renderer.png")
                    if black or white > 2000 or len(frames) in (5, 10, 15, 20):
                        frame.save(output / f"{index}-hover-{len(frames)}.png")
                    frames.append({"ms": elapsed, "resident_visible": resident,
                                   "black_pixels": black, "white_pixels": white})
                result = {"renderer_handoff_ms": handoff, "visible_renderer_ms": visible_renderer,
                          "visible_navigation_ms": visible_navigation,
                          "samples": frames}
                if os.environ.get("WISLAND_TRACE_HOVER"):
                    events = []
                    for line in (Path(profile) / "process.log").read_text(errors="replace").splitlines():
                        if line.startswith("wisland-hover "):
                            _, stamp, pid, event = line.split()
                            events.append({"ms": round((int(stamp) - trace_start_us) / 1000, 1),
                                           "pid": int(pid), "event": event})
                    result["trace"] = events
                results.append(result)
                ui.move(*away)
    return {"executable_sha256": hashlib.sha256(executable.read_bytes()).hexdigest(), "crop": box, "runs": results}


def interaction_checks(executable, work, ratio):
    left, top, right, bottom = work
    center = round(left + (right - left) * ratio)
    away = (right - 65, (top + bottom) // 2)
    config = {"island": {"theme": "dark", "pos": ratio, "auto_cycle_s": 0, "hover_expand_ms": 120},
              "media": {"auto_show": False}, "stocks": {"watchlist": []}}
    with tempfile.TemporaryDirectory(prefix="wisland-hover-input-", ignore_cleanup_errors=True) as profile:
        with ui.Run(None, executable, Path(profile), config, away) as app:
            time.sleep(0.5)
            ui.move(center, top + 15)
            time.sleep(0.060)
            ui.move(*away)
            time.sleep(0.45)
            short_hover_stayed_compact = (ui.USER.IsWindowVisible(app.hwnd)
                                          and ui.rectangle(app.hwnd)[3] <= top + 37)
            short_hover_log = (Path(profile) / "process.log").read_text(errors="replace")
            start = time.monotonic()
            ui.move(center, top + 15)
            first_click_ms = None
            ready_ms = None
            while time.monotonic() - start < 4.0:
                hit = ui.USER.WindowFromPoint(w.POINT(round(ui.navigation_x(center, 0, 1)), top + 27))
                if not ui.USER.IsWindowVisible(app.hwnd) and hit:
                    # Confirm the current QA profile owns the expanded hit window before sending input.
                    if any(hwnd == hit and pid != app.process.pid and abs((rect[0] + rect[2]) / 2 - center) < 10
                           and rect[2] - rect[0] > 600 for hwnd, pid, rect in ui.windows("wisland")):
                        ready_ms = round((time.monotonic() - start) * 1000, 1)
                        ui.click(ui.navigation_x(center, 0, 1), top + 27)
                        deadline = time.monotonic() + 1.5
                        while time.monotonic() < deadline:
                            try:
                                page = app.saved_island().get("default_tab")
                            except (PermissionError, FileNotFoundError):
                                # Windows can briefly deny a read while replacing config.json.
                                page = None
                            if page == "msg":
                                first_click_ms = round((time.monotonic() - start) * 1000, 1)
                                break
                            time.sleep(0.01)
                        break
                time.sleep(0.01)
            ui.move(*away)
    return {"short_hover_stayed_compact": bool(short_hover_stayed_compact),
            "short_hover_cancel_logged": "resident-hover-cancelled" in short_hover_log,
            "short_hover_opened_renderer": "renderer-uncloaked" in short_hover_log,
            "expanded_hit_test_ms": ready_ms, "first_click_persisted_ms": first_click_ms}


def approach_abort(executable, work, ratio):
    left, top, right, bottom = work
    center = round(left + (right - left) * ratio)
    away = (right - 65, (top + bottom) // 2)
    config = {"island": {"theme": "dark", "pos": ratio, "auto_cycle_s": 0, "hover_expand_ms": 120},
              "media": {"auto_show": False}, "stocks": {"watchlist": []}}
    with tempfile.TemporaryDirectory(prefix="wisland-approach-abort-", ignore_cleanup_errors=True) as profile:
        with ui.Run(None, executable, Path(profile), config, away) as app:
            time.sleep(0.6)
            move_toward_capsule(center, top, stop_after=0.29)
            ui.move(*away)
            time.sleep(0.65)
            log = (Path(profile) / "process.log").read_text(errors="replace")
            return {"approach_preloaded": "resident-approach-preload" in log,
                    "cancelled": "resident-hover-cancelled" in log,
                    "opened": "renderer-uncloaked" in log,
                    "stayed_compact": (bool(ui.USER.IsWindowVisible(app.hwnd))
                                       and ui.rectangle(app.hwnd)[3] <= top + 37)}


def reference_clicks(reference, output, work, ratio):
    left, top, right, bottom = work
    center = round(left + (right - left) * ratio)
    away = (right - 65, (top + bottom) // 2)
    box = (center - 345, top, center + 345, top + 345)
    config = {"island": {"theme": "dark", "pos": ratio, "auto_cycle_s": 0, "default_tab": "home",
                         "hover_expand_ms": 120},
              "media": {"auto_show": False}, "stocks": {"watchlist": []}}
    settings = reference / "config.json"
    previous = settings.read_bytes() if settings.is_file() else None
    evidence = ui.Evidence(output, work)
    results = []
    try:
        with tempfile.TemporaryDirectory(prefix="wisland-reference-click-", ignore_cleanup_errors=True) as profile:
            for index, dwell in enumerate((260, 280, 300, 320, 340, 360, 280, 300, 320)):
                with ui.Run(reference, None, Path(profile), config, away) as app:
                    time.sleep(1.0)
                    start = time.monotonic()
                    ui.move(center, top + 15)
                    time.sleep(max(0, dwell / 1000 - (time.monotonic() - start)))
                    click_at = round((time.monotonic() - start) * 1000, 1)
                    ui.click(ui.navigation_x(center, 0, 1), top + 27)
                    time.sleep(0.35)
                    evidence.moving(f"click-{index}", box, app.hwnd)
                    ui.move(*away)
                    time.sleep(1.05)
                    selected = app.saved_island().get("last_tab")
                    results.append({"click_target_ms": dwell, "click_actual_ms": click_at,
                                    "saved_tab": selected, "click_selected_messages": selected == "msg"})
    finally:
        if previous is None:
            settings.unlink(missing_ok=True)
        else:
            settings.write_bytes(previous)
    return {"reference": str(reference), "results": results, "frames": evidence.frames}


def preview_clicks(executable, output, work, ratio):
    left, top, right, bottom = work
    center = round(left + (right - left) * ratio)
    away = (right - 65, (top + bottom) // 2)
    box = (center - 345, top, center + 345, top + 380)
    config = {"island": {"theme": "dark", "pos": ratio, "auto_cycle_s": 0, "default_tab": "home",
                         "hover_expand_ms": 120},
              "media": {"auto_show": False}, "stocks": {"watchlist": []}}
    evidence = ui.Evidence(output, work)
    results = []
    for index, dwell in enumerate((330, 365, 405, 365, 365)):
        with tempfile.TemporaryDirectory(prefix="wisland-preview-click-", ignore_cleanup_errors=True) as profile:
            with ui.Run(None, executable, Path(profile), config, away) as app:
                time.sleep(0.9)
                start = time.monotonic()
                ui.move(center, top + 15)
                time.sleep(max(0, dwell / 1000 - (time.monotonic() - start)))
                resident_at_click = bool(ui.USER.IsWindowVisible(app.hwnd))
                click_at = round((time.monotonic() - start) * 1000, 1)
                ui.click(ui.navigation_x(center, 0, 1), top + 27)
                time.sleep(0.045)
                evidence.capture(f"preview-click-{index}", box, app.hwnd, start=start)
                deadline = time.monotonic() + 3.5
                while ui.USER.IsWindowVisible(app.hwnd) and time.monotonic() < deadline:
                    time.sleep(0.01)
                visible_handoff = not ui.USER.IsWindowVisible(app.hwnd)
                evidence.capture(f"rendered-click-{index}", box, start=start)
                log = (Path(profile) / "process.log").read_text(errors="replace")
                results.append({"click_actual_ms": click_at, "resident_visible_at_click": resident_at_click,
                                "resident_accepted_click": "resident-preview-click" in log,
                                "rendered_page": app.saved_island().get("default_tab"),
                                "visible_handoff": visible_handoff})
    return {"results": results, "frames": evidence.frames}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--executable", type=Path, default=ui.ROOT / "target/release/wisland-rs.exe")
    parser.add_argument("--reference", type=Path, help="Capture first-click timing from a writable pinned archive.")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--dock-ratio", type=float, default=0.5)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--check-interaction", action="store_true")
    parser.add_argument("--preview-clicks", action="store_true")
    parser.add_argument("--approach", action="store_true", help="Move toward the capsule before measuring entry.")
    args = parser.parse_args()
    if not 0.18 <= args.dock_ratio <= 0.82:
        parser.error("Choose a dock ratio between 0.18 and 0.82 to leave room for the panel capture.")
    if args.runs < 1:
        parser.error("At least one hover sample is required.")
    if args.reference and args.reference.resolve().is_relative_to(ui.ROOT.parent / "wisland-original"):
        parser.error("Use a temporary archive to keep wisland-original read-only.")
    args.output.mkdir(parents=True, exist_ok=True)
    pointer = w.POINT()
    ui.USER.GetCursorPos(c.byref(pointer))
    background, work = ui.backdrop()
    try:
        if args.reference:
            report = reference_clicks(args.reference.resolve(), args.output, work, args.dock_ratio)
        else:
            executable = args.executable.resolve()
            report = capture(executable, args.output, work, args.dock_ratio, args.runs, args.approach)
            if args.approach:
                report["approach_abort"] = approach_abort(executable, work, args.dock_ratio)
            if args.check_interaction:
                report["interaction"] = [interaction_checks(executable, work, args.dock_ratio) for _ in range(3)]
            if args.preview_clicks:
                report["preview_clicks"] = preview_clicks(executable, args.output, work, args.dock_ratio)
        (args.output / "audit.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    finally:
        background.destroy()
        ui.move(pointer.x, pointer.y)


if __name__ == "__main__":
    main()
