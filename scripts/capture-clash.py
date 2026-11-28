"""Capture the Control page against an isolated, mutable Clash HTTP fixture."""

import argparse
from contextlib import contextmanager
import ctypes as c
from ctypes import wintypes as w
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit


sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("capture_ui", Path(__file__).with_name("capture-ui.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)

FIRST = "JMS-123@c51s2.xxx:443"
SECOND = "JMS-456@ec3s3.xxx:443"


class Controller(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def send_json(self, value, status=200):
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = urlsplit(self.path).path
        state = self.server.state
        self.server.requests.append(["GET", path])
        if path == "/version":
            self.send_json({"version": "fixture"})
        elif path == "/configs":
            self.send_json({"mode": state["mode"], "tun": {"enable": state["tun"]}})
        elif path == "/connections":
            polls = self.server.requests.count(["GET", path])
            self.send_json({"uploadTotal": polls * 1024, "downloadTotal": polls * 10000})
        elif path == "/proxies":
            self.send_json({"proxies": {
                "GLOBAL": {"all": ["Proxy"], "now": "Proxy"},
                "Proxy": {"type": "Selector", "all": [FIRST, SECOND], "now": state["node"]},
                FIRST: {"type": "Shadowsocks", "history": [{"delay": 65}]},
                SECOND: {"type": "Shadowsocks", "history": [{"delay": 87}]},
            }})
        elif path.endswith("/delay"):
            self.send_json({"delay": 65})
        else:
            self.send_json({}, 404)

    def do_PATCH(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append(["PATCH", self.path, body])
        if self.path != "/configs":
            self.send_json({}, 404)
            return
        if "mode" in body:
            self.server.state["mode"] = body["mode"]
        if "tun" in body:
            self.server.state["tun"] = bool(body["tun"]["enable"])
        self.send_json({})

    def do_PUT(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.requests.append(["PUT", self.path, body])
        if self.path != "/proxies/Proxy" or body.get("name") not in (FIRST, SECOND):
            self.send_json({}, 404)
            return
        self.server.state["node"] = body["name"]
        self.send_json({})


@contextmanager
def server():
    with ThreadingHTTPServer(("127.0.0.1", 0), Controller) as fixture:
        fixture.state = {"mode": "rule", "tun": False, "node": FIRST}
        fixture.requests = []
        thread = Thread(target=fixture.serve_forever)
        thread.start()
        try:
            yield fixture
        finally:
            fixture.shutdown()
            thread.join()


def wait_for(check, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.05)
    raise RuntimeError("The live UI did not make the expected fixture request.")


def capture(args, work, path, fixture):
    left, top, right, bottom = work
    center = round(left + (right - left) * args.dock_ratio)
    away = (right - 65, (top + bottom) // 2)
    (path / "config.yaml").write_text(f"external-controller: 127.0.0.1:{fixture.server_port}\n",
                                     encoding="utf-8")
    config = {"island": {"theme": "dark", "auto_cycle_s": 0, "pos": args.dock_ratio,
                         "expand_mode": "always", "default_tab": "ctl"},
              "clash": {"config_dir": str(path)}, "stocks": {"watchlist": []}}
    evidence = ui.Evidence(args.output, work)

    def shot(name):
        box = (center - 350, top, center + 350, top + 310)
        if evidence.capture(name, box) is None:
            raise RuntimeError(f"The controller received requests but {name} was not visible.")

    with ui.Run(args.reference, args.executable.resolve(), path, config, away) as app:
        app.expanded()
        wait_for(lambda: ["GET", "/proxies"] in fixture.requests)
        wait_for(lambda: fixture.requests.count(["GET", "/connections"]) >= 2)
        time.sleep(0.3)
        shot("control-clash")
        if args.actions:
            # Click inside the TUN tile and the last mode segment, with offsets
            # captured from the static fixture on the 96 DPI reference desktop.
            tun, mode, node, selection = args.actions
            ui.click(center + tun[0], top + tun[1])
            wait_for(lambda: fixture.state["tun"])
            ui.click(center + mode[0], top + mode[1])
            wait_for(lambda: fixture.state["mode"] == "direct")
            shot("control-clash-modified")
            ui.click(center + node[0], top + node[1])
            time.sleep(0.45)
            shot("control-clash-nodes")
            ui.click(center + selection[0], top + selection[1])
            wait_for(lambda: fixture.state["node"] == SECOND)
            ui.move(*away)
            time.sleep(0.35)
            shot("control-clash-selected")
    return {"requests": fixture.requests, "final": fixture.state,
            "actions_tested": bool(args.actions), "frames": evidence.frames}


def coordinate(value):
    return tuple(map(int, value.split(",", 1)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path)
    parser.add_argument("--executable", type=Path, default=ui.ROOT / "target/release/wisland-rs.exe")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--dock-ratio", type=float, default=0.23)
    parser.add_argument("--actions", type=coordinate, nargs=4, metavar="X,Y")
    args = parser.parse_args()
    if args.reference and args.reference.resolve().is_relative_to(ui.ROOT.parent / "wisland-original"):
        parser.error("Use a temporary archive to keep wisland-original read-only.")
    args.output.mkdir(parents=True, exist_ok=True)
    pointer = w.POINT()
    ui.USER.GetCursorPos(c.byref(pointer))
    background, work = ui.backdrop()
    try:
        with server() as fixture, tempfile.TemporaryDirectory(
            prefix="wisland-clash-", ignore_cleanup_errors=True
        ) as path:
            report = capture(args, work, Path(path), fixture)
        report["executable_sha256"] = None if args.reference else hashlib.sha256(args.executable.read_bytes()).hexdigest()
        (args.output / "audit.json").write_text(json.dumps(report, indent=2), encoding="utf-8")
    finally:
        background.destroy()
        ui.move(pointer.x, pointer.y)


if __name__ == "__main__":
    main()
