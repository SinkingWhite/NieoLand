"""Check --media emits while its parent lives and exits on stdin EOF."""
import argparse
import json
import os
from pathlib import Path
from queue import Queue, Empty
import subprocess
from threading import Thread
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    messages = Queue()
    started = time.perf_counter()
    child = subprocess.Popen([str(args.exe.resolve()), '--media'],
        env=dict(os.environ, NIEOLAND_MEDIA_PARENT_PID=str(os.getpid())),
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        creationflags=subprocess.CREATE_NO_WINDOW)
    Thread(target=lambda: messages.put(child.stdout.readline()), daemon=True).start()
    report = {'exe': str(args.exe.resolve())}
    try:
        try:
            line = messages.get(timeout=5)
            report['first_message'] = json.loads(line)
            report['first_message_ms'] = (time.perf_counter()-started)*1000
            report['emits_while_parent_alive'] = True
        except Empty:
            report['emits_while_parent_alive'] = False
        child.stdin.close()
        try:
            report['exit_code_on_eof'] = child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            report['exit_code_on_eof'] = None
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=5)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report,indent=2),encoding='utf-8')
    print(json.dumps(report,indent=2))
    if not report['emits_while_parent_alive'] or report['exit_code_on_eof'] != 0:
        raise SystemExit(1)


if __name__ == '__main__':
    main()
