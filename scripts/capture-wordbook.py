"""Capture the populated wordbook and verify Rust persistence, export and AnkiConnect."""

import argparse
from contextlib import closing, contextmanager
import ctypes as c
from ctypes import wintypes as w
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
import time
import zipfile
import zlib


spec = importlib.util.spec_from_file_location("wisland_qa_ui", Path(__file__).with_name("capture-ui.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


class Keyboard(c.Structure):
    _fields_ = [("vk", w.WORD), ("scan", w.WORD), ("flags", w.DWORD), ("time", w.DWORD), ("extra", c.c_size_t)]


class Mouse(c.Structure):
    _fields_ = [
        ("dx", w.LONG), ("dy", w.LONG), ("data", w.DWORD),
        ("flags", w.DWORD), ("time", w.DWORD), ("extra", c.c_size_t),
    ]


class InputData(c.Union):
    _fields_ = [("keyboard", Keyboard), ("mouse", Mouse)]


class Input(c.Structure):
    _fields_ = [("kind", w.DWORD), ("data", InputData)]


def type_text(value):
    codepoints = value.encode("utf-16-le")
    events = []
    for index in range(0, len(codepoints), 2):
        unit = int.from_bytes(codepoints[index:index + 2], "little")
        for flags in (4, 6):
            events.append(Input(1, InputData(keyboard=Keyboard(0, unit, flags, 0, 0))))
    entries = (Input * len(events))(*events)
    if ui.USER.SendInput(len(entries), entries, c.sizeof(Input)) != len(entries):
        raise RuntimeError("SendInput did not deliver the full Unicode input")


def enter():
    ui.USER.keybd_event(0x0D, 0, 0, 0)
    ui.USER.keybd_event(0x0D, 0, 2, 0)


def until(predicate, label, timeout=8):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if result := predicate():
            return result
        time.sleep(0.1)
    raise RuntimeError(label)


def book_fixture(path):
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript("""
            CREATE TABLE cards (id integer primary key autoincrement, word text, reading text,
                meaning text, sentence text, sentence_zh text, audio text, image text, source text,
                created real, exported integer default 0, note text default '');
            INSERT INTO cards (word, reading, meaning, sentence, sentence_zh, audio, image, source, created)
                VALUES ('鳥','とり','鸟；禽类','鳥が飛ぶ','鸟在飞','','','Wisland QA',1),
                       ('猫','ねこ','猫；猫咪','白い猫','白猫','','','Wisland QA',2);
        """)


def dictionary_fixture(path):
    with closing(sqlite3.connect(path)) as db, db:
        db.executescript("""
            CREATE TABLE dicts (id integer primary key, title text, priority integer, enabled integer);
            CREATE TABLE terms (dict_id integer, term text, reading text, tags text, glossary text, score integer);
            INSERT INTO dicts VALUES (1, '日语词典 [QA]', 0, 1);
        """)
        definitions = {"t": ["狗；犬"], "h": "<div>狗；犬</div>"}
        gloss = zlib.compress(json.dumps(definitions, ensure_ascii=False).encode())
        db.execute("INSERT INTO terms VALUES (1, '犬', 'いぬ', '', ?, 1)", (gloss,))


@contextmanager
def fixture(path, create):
    path.parent.mkdir(exist_ok=True, parents=True)
    related = [path, Path(f"{path}-wal"), Path(f"{path}-shm")]
    with tempfile.TemporaryDirectory(prefix="wisland-wordbook-backup-") as directory:
        backup = Path(directory)
        for file in related:
            if file.exists():
                file.replace(backup / file.name)
        try:
            create(path)
            yield
        finally:
            for file in related:
                file.unlink(missing_ok=True)
                if (backup / file.name).exists():
                    (backup / file.name).replace(file)


class AnkiConnect(BaseHTTPRequestHandler):
    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        action = request["action"]
        actions = {
            "version": 6,
            "modelNames": ["译声·日语挖词"],
            "deckNames": ["日语::生词"],
            "addNote": len(self.server.notes) + 1,
        }
        if action == "addNote":
            self.server.notes.append(request["params"]["note"])
        body = json.dumps({"result": actions.get(action), "error": None}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def rows(path):
    with closing(sqlite3.connect(path)) as db:
        return db.execute("SELECT word, reading, meaning, exported FROM cards ORDER BY created").fetchall()


def contents(path, directory):
    with zipfile.ZipFile(path) as archive:
        assert archive.testzip() is None
        assert json.loads(archive.read("media")) == {}
        collection = Path(archive.extract("collection.anki2", directory))
    with closing(sqlite3.connect(collection)) as db:
        assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        assert db.execute("SELECT COUNT(*) FROM cards").fetchone() == (3,)
        return [value[0].split("\x1f")[0] for value in db.execute("SELECT flds FROM notes ORDER BY id")]


def exercise(args, desktop, evidence, work, profile, data, server):
    center = round(work[0] + (work[2] - work[0]) * args.dock_ratio)
    top = work[1]
    box = (center - 355, top, center + 355, top + 540)
    config = {
        "island": {"theme": "dark", "expand_mode": "always", "default_tab": "trans",
                   "pos": args.dock_ratio, "auto_cycle_s": 0},
        "learn": {"ankiconnect_url": f"127.0.0.1:{server.server_port}"},
    }
    cwd = args.reference or profile
    settings = cwd / ("config.json" if args.reference else "Wisland-rs/config.json")
    original_settings = settings.read_bytes() if settings.is_file() else None
    try:
        with ui.Run(args.reference, args.executable, profile, config, (work[2] - 110, top + 560)) as app:
            hwnd = app.expanded()
            time.sleep(1.2)
            scale = ui.USER.GetDpiForWindow(hwnd) / 96

            def click(x, y):
                ui.click(center + x * scale, top + y * scale)
                time.sleep(0.25)

            click(-108, 65)
            evidence.capture("wordbook-populated", box, hwnd)
            click(-203, 101)
            type_text("いぬ")
            enter()
            time.sleep(0.7)
            if args.reference and (popup := app.popup()):
                left, above, right, below = popup[2]
                lookup_box = (
                    max(work[0], min(box[0], left - 12)),
                    max(work[1], min(box[1], above - 12)),
                    min(work[2], max(box[2], right + 12)),
                    min(work[3], max(box[3], below + 12)),
                )
                evidence.capture("wordbook-lookup", lookup_box, popup[0])
            else:
                evidence.capture("wordbook-lookup", box, hwnd)
            if args.reference or args.screenshots_only:
                return {"reference": bool(args.reference), "geometry": ui.rectangle(hwnd), "dpi_scale": scale}

            click(-139, 343)
            added = until(lambda: [item for item in rows(data) if item[0] == "犬"], "Looked-up term was not saved")
            assert added == [("犬", "いぬ", "狗；犬", 0)], added
            time.sleep(0.8)
            evidence.capture("wordbook-added", box, hwnd)

            desktop.attributes("-topmost", False)
            desktop.update()
            click(-135, 143)
            dialog = until(lambda: next(iter(ui.windows("导出 anki 卡组")), None), "Anki Save As dialog did not open")
            package = profile / "fixture.apkg"
            ui.USER.SetForegroundWindow(w.HWND(dialog[0]))
            ui.USER.keybd_event(0x11, 0, 0, 0)
            ui.USER.keybd_event(0x41, 0, 0, 0)
            ui.USER.keybd_event(0x41, 0, 2, 0)
            ui.USER.keybd_event(0x11, 0, 2, 0)
            type_text(str(package))
            enter()
            until(lambda: [item[3] for item in rows(data)] == [1, 1, 1], "Cards were not marked as exported")
            exported = contents(package, profile)
            assert set(exported) == {"犬", "猫", "鳥"}, exported

            click(-254, 143)
            until(lambda: [item[3] for item in rows(data)] == [2, 2, 2], "Cards were not marked as synced")
            synced = sorted(note["fields"]["Word"] for note in server.notes)
            assert synced == sorted(exported), synced
            evidence.capture("wordbook-synced", box, hwnd)
            click(285, 190)
            until(lambda: len(rows(data)) == 2, "The selected word was not removed")
            return {"lookup": added, "export": exported, "sync": synced, "remaining": rows(data)}
    finally:
        if original_settings is not None:
            settings.write_bytes(original_settings)
        else:
            settings.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser()
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--reference", type=Path, help="Disposable runtime copy of the pinned source")
    source.add_argument("--executable", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--dock-ratio", type=float, default=0.23)
    parser.add_argument("--screenshots-only", action="store_true")
    args = parser.parse_args()
    if args.reference:
        args.reference = args.reference.resolve()
        if (args.reference / ".git").exists():
            parser.error("Use a disposable runtime copy rather than the original checkout")
    else:
        args.executable = args.executable.resolve()
    args.output.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="wisland-wordbook-qa-") as directory:
        profile = Path(directory)
        rust = profile / "Wisland-rs"
        book = (args.reference / "data" if args.reference else rust) / "wordbook/wordbook.db"
        dictionary = (args.reference or rust) / "models/dict/dictionary.db"
        with fixture(book, book_fixture), fixture(dictionary, dictionary_fixture):
            server = ThreadingHTTPServer(("127.0.0.1", 0), AnkiConnect)
            server.notes = []
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            desktop, work = ui.backdrop()
            try:
                evidence = ui.Evidence(args.output, work)
                checks = exercise(args, desktop, evidence, work, profile, book, server)
                result = json.dumps({"checks": checks, "frames": evidence.frames}, ensure_ascii=False, indent=2)
                (args.output / "report.json").write_text(result, encoding="utf-8")
                print(result)
                blank = [name for name, frame in evidence.frames.items()
                         if not frame["pixel_change_bounds_in_capture"]]
                if blank:
                    raise RuntimeError(f"Missing visible wordbook evidence: {', '.join(blank)}")
            finally:
                desktop.destroy()
                server.shutdown()
                server.server_close()
                thread.join()


if __name__ == "__main__":
    main()
