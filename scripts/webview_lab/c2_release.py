"""Exercise the packaged window process without installing or changing user settings."""
import ctypes
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import uuid

ROOT = Path(__file__).resolve().parents[2]
CLOCK = ROOT / "examples/web-clock"
PROBE = b"""
window.addEventListener('DOMContentLoaded', () => {
    if (document.querySelector('time').textContent)
        aurix.call('probe', {ok:true});
});
"""


def check(exe, data, missing):
    token = uuid.uuid4().hex
    (data / "webview" / token).mkdir(parents=True)
    env = os.environ.copy()
    for key in list(env):
        if key.startswith("WEBVIEW2_") or key in ("AURIX_PYTHON", "XL_TOOLS_PYTHON", "PYTHONPATH"):
            del env[key]
    env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    env["AURIX_DATA_DIR"] = str(data)
    if missing:
        env["WEBVIEW2_BROWSER_EXECUTABLE_FOLDER"] = str(data / "missing-runtime")
    files = {s: (CLOCK / s).read_bytes() for s in ("ui/index.html", "ui/style.css", "ui/clock.js")}
    files["ui/clock.js"] += PROBE
    title = "C2 " + token
    header = dict(
        title=title, width=480, height=320, resizable=False,
        origin=f"https://p-{token}.aurix.invalid/",
        init=dict(session=token, command="open", methods=["probe"], query="", dark=False),
        files=[[k, len(v)] for k, v in files.items()],
    )
    messages = queue.Queue()

    def read(stream):
        for line in stream:
            if line.startswith(b"AURIX:"):
                messages.put(line[6:].strip())
        messages.put(None)

    with subprocess.Popen([exe, "--aurix-webview"], env=env,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        reader = threading.Thread(target=read, args=(proc.stdout,), daemon=True)
        reader.start()
        try:
            proc.stdin.write(json.dumps(header).encode() + b"\n" + b"".join(files.values()))
            proc.stdin.flush()
            first = messages.get(timeout=25)
            if missing:
                if not first or not first.startswith(b"error:") or proc.wait(timeout=15) == 0:
                    raise RuntimeError(f"Expected unavailable Runtime, got {first!r}")
                print("Missing Runtime reported", first)
                return
            request = json.loads(first)
            if request["session"] != token or request["method"] != "probe" or not request["params"]["ok"]:
                raise RuntimeError("Invalid clock request")
            user = ctypes.WinDLL("user32", use_last_error=True)
            user.FindWindowW.restype = ctypes.c_void_p
            hwnd = ctypes.c_void_p(user.FindWindowW("AurixWebPanel", title))
            pid = ctypes.c_ulong()
            if not hwnd.value or not user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid)) or pid.value != proc.pid:
                raise RuntimeError("Window owner mismatch")
            if not user.PostMessageW(hwnd, 0x0010, 0, 0):  # WM_CLOSE
                raise ctypes.WinError(ctypes.get_last_error())
            if messages.get(timeout=10) != b"closing" or proc.wait(timeout=15) != 0:
                raise RuntimeError("Window did not close cleanly")
            print("Clock RPC and WM_CLOSE passed")
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()
            reader.join(timeout=3)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="C2 中文 ") as folder:
        for simulate_missing in (True, False, False):
            check(Path(sys.argv[1]).resolve(strict=True), Path(folder), simulate_missing)
