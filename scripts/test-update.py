#!/usr/bin/env python3
"""Updates a real copy of the app on Linux, from this version to a made-up newer one.

It builds both, installs this one with install.sh in a temporary home, serves the newer one from
this machine as if it were GitHub, and works the window without showing it: look for updates,
install, restart. Then it checks that the new version is the one running and that stories, answers
and an unfinished request are still there. Nothing outside target/test-update is touched and
GitHub is never asked. It needs a GPU driver, so GitHub Actions doesn't run it.

Usage: scripts/test-update.py
"""

import hashlib
import http.server
import json
import os
import platform
import re
import shutil
import signal
import socket
import subprocess
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "target/test-update"
PAGES = {}


class GitHub(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = PAGES.get(self.path)
        self.send_response(404 if body is None else 200)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_):
        pass


class Window:
    """The app's window, through the inspector that debug builds of Rune have."""

    def __init__(self, path):
        end = time.time() + 30
        while True:
            self.socket = socket.socket(socket.AF_UNIX)
            try:
                self.socket.connect(str(path))
                break
            except OSError:
                self.socket.close()
                if time.time() > end:
                    raise SystemExit("The window did not open")
                time.sleep(0.05)
        self.lines = self.socket.makefile()
        self.n = 0

    def ask(self, method, **params):
        self.n += 1
        call = {"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}
        self.socket.sendall((json.dumps(call) + "\n").encode())
        for line in self.lines:
            answer = json.loads(line)
            if answer.get("id") == self.n:
                if "error" in answer:
                    raise SystemExit(f"{method} {params}: {answer['error']}")
                return answer["result"]
        raise SystemExit(f"{method} {params}: the window closed")

    def tap(self, key):
        # Until it is there and has stopped moving.
        self.wait(key=key)
        self.wait(idle=True)
        self.ask("input", type="tap", key=key)

    def press(self, name):
        self.ask("input", type="key", name=name)

    def wait(self, **what):
        self.ask("wait", timeout=30, **what)


def build(source, url, to):
    env = os.environ | {"TWOUP_RELEASE": "1", "TWOUP_UPDATE_URL": url}
    command = ["cargo", "build", "--locked", "--profile", "ci", "--target-dir", ROOT / "target"]
    subprocess.run(command, cwd=source, env=env, check=True)
    shutil.copy2(ROOT / "target/ci/twoup", to)


def package(binary, version):
    """What scripts/package.sh makes on Linux, without the licenses."""
    name = f"twoup-{version}-linux-{platform.machine()}"
    folder = WORK / "packages" / name
    folder.mkdir(parents=True)
    shutil.copy2(binary, folder / "twoup")
    for f in ["scripts/install.sh", "assets/icon/twoup.svg", "LICENSE"]:
        shutil.copy2(ROOT / f, folder)
    file = folder.parent / f"{name}.tar.gz"
    subprocess.run(["tar", "-C", folder.parent, "-czf", file, name], check=True)
    return folder, file


def main():
    old = re.search(r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    a, b, c = old.split(".")
    new = f"{a}.{b}.{int(c) + 1}"
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), GitHub)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}"

    print(f"Building {old} and {new}", flush=True)
    source = WORK / "source"
    files = subprocess.run(["git", "ls-files", "-co", "--exclude-standard", "-z", "Cargo.*", "src", "assets"], cwd=ROOT, check=True, stdout=subprocess.PIPE).stdout
    for f in filter(None, files.decode().split("\0")):
        (source / f).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / f, source / f)
    for f in ["Cargo.toml", "Cargo.lock"]:
        text = (source / f).read_text()
        (source / f).write_text(text.replace(f'name = "twoup"\nversion = "{old}"', f'name = "twoup"\nversion = "{new}"'))
    # Outside the package around it.
    with (source / "Cargo.toml").open("a") as f:
        f.write("\n[workspace]\n")
    build(ROOT, url, WORK / "old")
    build(source, url, WORK / "new")

    home = WORK / "home"
    home.mkdir()
    # Short: the path of a socket can't be longer than 108 bytes.
    place = Path(os.path.relpath(WORK / "window"))
    env = {k: v for k, v in os.environ.items() if not k.startswith(("XDG_", "TWOUP_"))}
    env |= {"HOME": str(home), "XDG_BIN_HOME": str(home / "bin"), "XDG_DATA_HOME": str(home / "data"), "TWOUP_GH": "off", "RUNE_INSPECT_SOCKET": str(place)}
    folder, _ = package(WORK / "old", old)
    subprocess.run([folder / "install.sh"], env=env, check=True, stdout=subprocess.DEVNULL)
    app = home / "bin/twoup"
    inbox = home / "data/twoup/inbox"

    def twoup(*command):
        return subprocess.run([app, *command], env=env, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()

    assert twoup("--version") == f"twoup {old}"
    for pr in ["1", "2"]:
        twoup("add", "--repo", "acme/shop", "--pr", pr, "--title", f"Change {pr}", "--ask", "Make it faster", "--agent", "Test", "--metric", "Page load,840,310,ms")

    _, file = package(WORK / "new", new)
    data = file.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    asset = {"name": file.name, "size": len(data), "digest": f"sha256:{digest}"}
    PAGES["/latest"] = json.dumps({"tag_name": f"v{new}", "body": "- Something new.", "assets": [asset]}).encode()
    PAGES[f"/download/v{new}/{file.name}.sha256"] = f"{digest}  {file.name}\n".encode()

    print("Working the old version", flush=True)
    log = (WORK / "log").open("w")
    process = subprocess.Popen([app, "--realtime"], env=env, stdout=log, stderr=log)
    other = None
    try:
        w = Window(place)
        # One is approved, and the other one has a request that isn't finished.
        w.tap("pr-acme/shop-1")
        # A decision right after something came in doesn't count: nobody can have read it.
        time.sleep(1.5)
        w.press("a")
        w.tap("pr-acme/shop-2")
        w.press("r")
        w.wait(key="composer")
        w.tap("note")
        w.ask("input", type="type", text="Half a thought")
        w.wait(text="Half a thought")
        assert twoup("reply", "--repo", "acme/shop", "--pr", "1").startswith("approved")

        # The first try fails, and changes nothing.
        w.tap("updates")
        w.wait(text=f"Twoup {new} is available")
        w.wait(text="Something new.")
        PAGES[f"/download/v{new}/{file.name}"] = data[:-1] + bytes([data[-1] ^ 1])
        w.tap("update-go")
        w.wait(text="arrived damaged")
        assert twoup("--version") == f"twoup {old}"

        PAGES[f"/download/v{new}/{file.name}"] = data
        w.tap("update-go")
        w.wait(text=f"Twoup {new} is installed")
        assert twoup("--version") == f"twoup {new}"
        assert process.poll() is None, "it restarted without being asked"
        assert sorted(p.name for p in app.parent.iterdir()) == ["twoup"], "something was left next to the app"
        kept = {f: f.read_bytes() for f in inbox.rglob("*") if f.name in ("story.json", "decision.json")}
        # A press right after it finishes is taken for one that was meant for "Cancel".
        time.sleep(1)
        try:
            w.tap("update-go")
        except SystemExit:
            pass  # It closes before it can answer.
        process.wait(30)

        print("Looking at the new version", flush=True)
        end = time.time() + 30
        while other is None:
            assert time.time() < end, "the new version did not start"
            time.sleep(0.05)
            for p in Path("/proc").glob("[0-9]*/exe"):
                try:
                    if p.readlink() == app:
                        other = int(p.parent.name)
                except OSError:
                    pass
        w = Window(place)
        w.wait(text=f"Twoup was updated to {new}")
        w.wait(key="pr-acme/shop-2")
        w.tap("pr-acme/shop-2")
        w.press("r")
        w.wait(text="Half a thought")
        assert len(kept) == 3 and all(f.read_bytes() == b for f, b in kept.items()), "the inbox changed"
        assert twoup("reply", "--repo", "acme/shop", "--pr", "1").startswith("approved")
        w.tap("cancel")
        w.tap("updates")
        w.wait(text="You have the latest version")
    finally:
        if process.poll() is None:
            process.kill()
        if other:
            os.kill(other, signal.SIGKILL)
        server.shutdown()
    print(f"Updated {old} to {new}. Stories, answers and the unfinished request were kept.")


if __name__ == "__main__":
    main()
