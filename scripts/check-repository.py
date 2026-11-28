"""Check publishable source and optional Git history without printing secrets.

Uses only the standard library. This is a limited pattern scan, not a complete
secret detector; ignored runtime data and screenshot pixels are out of scope.
"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote


ROOT = Path(__file__).resolve().parents[1]
MAX_TEXT = 3 * 1024 * 1024
SECRETS = {
    "private key": re.compile(rb"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
    "provider key": re.compile(rb"\bsk-(?:proj-|ant-)?[A-Za-z0-9_-]{20,}"),
    "GitHub token": re.compile(rb"\bgh[pousr]_[A-Za-z0-9]{20,}"),
    "AWS access key": re.compile(rb"\bAKIA[0-9A-Z]{16}\b"),
}
PRIVATE_SUFFIXES = {".exe", ".dll", ".db", ".sqlite", ".sqlite3", ".nwbook", ".apkg", ".onnx", ".pfx", ".p12", ".pem", ".key", ".log", ".part"}
PRIVATE_NAMES = {"config.json", "auth.json", "accounts.bin", "mail.sqlite3", "translation-history.json", "notices.json", "clipboard.json", "usage-simulation.json", "power-simulation.json"}


def git(*args, data=None):
    return subprocess.check_output(["git", *args], cwd=ROOT, input=data)


def secret_findings(data, label):
    if b"\0" in data or len(data) > MAX_TEXT:
        return []
    return [f"{label}:{data[:match.start()].count(bytes([10])) + 1}: {kind}"
            for kind, pattern in SECRETS.items() for match in pattern.finditer(data)]


def source_findings():
    names = set(git("ls-files", "-z", "--cached", "--others", "--exclude-standard").decode("utf-8").split("\0"))
    findings = []
    count = 0
    for name in sorted(names - {""}):
        path = ROOT / name
        if not path.is_file():  # A moved tracked file can still be in the index.
            continue
        count += 1
        parts = Path(name).parts
        if (parts[0] in {"target", "verification", "experiments", "data", "dist"}
                or path.suffix.lower() in PRIVATE_SUFFIXES
                or path.name.lower() in PRIVATE_NAMES
                or (path.name.startswith(".env") and path.name != ".env.example")):
            findings.append(f"{name}: runtime data, credential or build artifact")
        if path.stat().st_size > MAX_TEXT:
            continue
        data = path.read_bytes()
        findings.extend(secret_findings(data, name))
        if path.suffix == ".md" and "archive" not in parts:
            text = data.decode("utf-8-sig")
            for target in re.findall(r"\]\(([^\s)]+)\)", text):
                if re.match(r"(?:[a-zA-Z][\w+.-]*:|#)", target):
                    continue
                target = unquote(target.split("#", 1)[0])
                if target and not (path.parent / target).exists():
                    findings.append(f"{name}: broken local link: {target}")
    # Git ignore rules must not hide generated residue inside the Rust source tree.
    for path in (ROOT / "src").rglob("*"):
        if ((path.is_dir() and path.name in {"__pycache__", "target", "node_modules"})
                or (path.is_file() and path.suffix.lower() in {".pyc", ".pyo", ".exe", ".dll", ".log"})):
            findings.append(f"{path.relative_to(ROOT)}: generated artifact inside src")
    print(f"Checked {count} source files (ignored files excluded; src artifacts checked separately).")
    return findings


def history_findings():
    objects = {}
    for line in git("rev-list", "--objects", "--all").decode("utf-8").splitlines():
        oid, _, name = line.partition(" ")
        if name:
            objects[oid] = name
    metadata = git("cat-file", "--batch-check", data="".join(f"{oid}\n" for oid in objects).encode())
    blobs = [line.split()[0] for line in metadata.splitlines()
             if len(line.split()) == 3 and line.split()[1] == b"blob" and int(line.split()[2]) <= MAX_TEXT]
    output = git("cat-file", "--batch", data=b"\n".join(blobs) + b"\n") if blobs else b""
    cursor = 0
    findings = []
    for _ in blobs:
        end = output.index(b"\n", cursor)
        oid, _, size = output[cursor:end].split()
        cursor = end + 1
        size = int(size)
        findings.extend(secret_findings(output[cursor:cursor + size],
                                       f"history {oid.decode()[:12]} {objects[oid.decode()]}"))
        cursor += size + 1
    print(f"Checked {len(blobs)} reachable historical blobs (large/binary content excluded).")
    return findings


def asset_findings():
    root = ROOT / "assets" / "provider-icons"
    sources = json.loads((root / "vector-sources.json").read_text(encoding="utf-8-sig"))
    findings = []
    for entry in sources["files"]:
        path = root / entry["file"]
        if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != entry["svg_sha256"]:
            findings.append(f"{path.relative_to(ROOT)}: SVG provenance checksum mismatch")
    print(f"Checked {len(sources['files'])} SVG provenance checksums.")
    return findings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--history", action="store_true")
    args = parser.parse_args()
    findings = source_findings()
    findings.extend(asset_findings())
    if args.history:
        findings.extend(history_findings())
    for finding in findings:
        print(finding)
    print(f"Repository check: {len(findings)} finding(s).")
    return bool(findings)


if __name__ == "__main__":
    sys.exit(main())
