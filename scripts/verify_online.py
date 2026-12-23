"""Exercise production installations only on a fresh GitHub Windows runner."""
import base64
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import time
import winreg

from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey


def fetch(url):
    return subprocess.check_output(["curl.exe", "-fsSL", "--retry", "3", "--max-time", "180", url])


def version():
    key = (r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{B575D0A8-FB25-4D7A-BEF6-C8A73E251C98}_is1")
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as handle:
            return winreg.QueryValueEx(handle, "DisplayVersion")[0]
    except FileNotFoundError:
        return None


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted" or not __debug__:
        raise SystemExit("Requires a disposable GitHub runner with assertions enabled")
    app = Path(os.environ["LOCALAPPDATA"]) / "Programs" / "AURIX"
    exe = app / "aurix.exe"
    assert not app.exists() and version() is None
    target = os.environ["TARGET_VERSION"]
    root = Path(tempfile.mkdtemp(dir=os.environ["RUNNER_TEMP"]))
    profile = root / "profile"
    profile.mkdir()
    os.environ["AURIX_DATA_DIR"] = str(profile)
    key = Ed25519PublicKey.from_public_bytes(base64.b64decode(os.environ["AURIX_PUBLIC_KEY"]))
    url = f"https://github.com/{os.environ['AURIX_UPDATE_REPO']}/releases/download/v0.1.0/"
    setup = root / "AURIX-0.1.0-x64-Setup.exe"
    setup.write_bytes(fetch(url + setup.name))
    key.verify(base64.b64decode(fetch(url + setup.name + ".sig")), setup.read_bytes())
    assert digest(setup) == "08e9aa997a79a1240464efe596588cd8703142434ffb7376fb4e519d5667111d"
    subprocess.run([setup, "/VERYSILENT", "/NORESTART", "/NOCLOSEAPPLICATIONS",
                    "/SUPPRESSMSGBOXES", "/SP-"], check=True, timeout=180)
    assert version() == "0.1.0"
    old = digest(exe)
    print("Installed", version(), old)

    # Hosted Windows has no GPU. Supply software OpenGL to both GUI processes.
    mesa = root / "mesa.7z"
    mesa.write_bytes(fetch("https://github.com/pal1000/mesa-dist-win/releases/download/"
                           "26.3.2/mesa3d-26.3.2-release-msvc.7z"))
    assert digest(mesa) == "c84f03ab5732298821e9d72c9d459f5301a1f1a98ce9a195f0e5fabfc8056d08"
    subprocess.run(["7z", "e", mesa, "x64/opengl32.dll", "x64/libgallium_wgl.dll",
                    f"-o{app}"], check=True)
    data = profile / "plugin-data" / "probe.txt"
    data.parent.mkdir()
    data.write_bytes(b"keep")
    db = sqlite3.connect(profile / "aurix.db", isolation_level=None)
    db.execute("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT")
    db.executemany("INSERT INTO settings VALUES (?, ?)",
                   [("update.auto", "1"), ("update.download", "1"), ("probe", "keep")])

    def settings():
        return dict(db.execute("SELECT key, value FROM settings"))

    cache = profile / "updates" / "AURIX-Setup.exe"
    process = subprocess.Popen([exe, "--startup"], cwd=app)
    try:
        for _ in range(240):
            assert process.poll() is None, process.returncode
            if cache.exists():
                break
            time.sleep(1)
        else:
            raise RuntimeError(f"No automatic download, settings keys: {list(settings())}")
        state = settings()
        raw = state["update.manifest"].encode()
        key.verify(base64.b64decode(state["update.signature"]), raw)
        manifest = json.loads(raw)
        assert manifest["version"] == target
        asset = manifest["platforms"]["windows-x86_64"]
        key.verify(base64.b64decode(asset["signature"]), cache.read_bytes())
        assert digest(cache) == asset["sha256"] and cache.stat().st_size == asset["size"]
        print("Automatic download verified", asset["url"], digest(cache))
    finally:
        process.terminate()
        process.wait(timeout=30)

    subprocess.run(["cargo", "test", "--locked", "--features", "packaged", "--bin", "aurix",
                    "updater::tests::online_upgrade", "--", "--exact", "--nocapture"],
                   cwd="previous", check=True, timeout=240)
    for _ in range(180):
        if version() == target and settings().get("update.install_attempt") == "":
            break
        time.sleep(1)
    else:
        raise RuntimeError(f"Restart failed: {version()}, attempt={settings().get('update.install_attempt')}")
    time.sleep(3)
    subprocess.run(["pwsh", "-NoProfile", "-Command",
                    "if (-not (Get-Process aurix | Where-Object Path -eq $env:EXPECTED_EXE)) {exit 1}"],
                   env={**os.environ, "EXPECTED_EXE": str(exe)}, check=True)
    assert digest(exe) != old and settings()["probe"] == "keep" and data.read_bytes() == b"keep"
    assert settings()["update.manifest"] == ""
    print("Restart and data retention verified", version(), digest(exe))


if __name__ == "__main__":
    main()
