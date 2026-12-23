"""Exercise the Inno file upgrade in a disposable directory, never the live installation."""
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import uuid

import win32cred


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def digest(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").digest()


def verify_upgrade(compiler, script, payload, version):
    with tempfile.TemporaryDirectory(prefix="aurix-upgrade-") as work, ExitStack() as cleanup:
        root = Path(work)
        app = root / "Test Install"
        profile = root / "Test Profile"
        profile.mkdir()
        env = {**os.environ, "AURIX_DATA_DIR": str(profile)}

        def compile_setup(source, tag):
            subprocess.run([
                compiler, "/Q", "/DUpgradeSmoke=1", f"/DAppVersion={tag}",
                f"/DPayloadDir={source}", f"/O{root}", script,
            ], check=True, timeout=240)
            return root / f"AURIX-{tag}-x64-Setup.exe"

        def install(setup, *options):
            result = subprocess.run([
                setup, f"/DIR={app}", "/VERYSILENT", "/NORESTART", "/NOCLOSEAPPLICATIONS",
                "/SUPPRESSMSGBOXES", "/SP-", *options,
            ], cwd=root, env=env, timeout=180)
            return result.returncode

        # A minimal old installation with deliberately different file contents.
        old = root / "baseline"
        for folder in ["webview2", "ocr", "python", "plugins"]:
            (old / folder).mkdir(parents=True)
        for name in ["aurix.exe", "python/python.exe", "ocr/tesseract.exe",
                     "webview2/WebView2Loader.dll", "plugins/legacy.txt"]:
            (old / name).write_bytes(b"baseline")
        baseline = compile_setup(old, "0.0.0")
        candidate = compile_setup(payload, version)
        require(install(baseline) == 0, "Baseline installation failed")
        require(not (app / "restart.ok").exists(), "Unexpected restart during fresh install")
        exe = app / "aurix.exe"
        require(exe.read_bytes() == b"baseline", "Wrong baseline executable")
        (app / "xl-tools.exe").write_bytes(b"legacy")
        database = profile / "aurix.db"
        db = sqlite3.connect(database)
        try:
            db.execute("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT")
            db.execute("INSERT INTO settings VALUES ('update.auto', '0')")
            db.commit()
        finally:
            db.close()
        revision = uuid.uuid4().hex
        target = f"AURIX/plugins/local-test/token/{revision}"
        kind = win32cred.CRED_TYPE_GENERIC
        token = uuid.uuid4().hex
        win32cred.CredWrite(dict(Type=kind, TargetName=target, CredentialBlob=token,
                                 Persist=win32cred.CRED_PERSIST_LOCAL_MACHINE), 0)
        cleanup.callback(win32cred.CredDelete, target, kind, 0)
        files = {
            "plugins/local-test/plugin.json": json.dumps({"id": "local-test", "version": "1.0.0"}),
            "plugin-data/local-test/settings.json": json.dumps({"secrets": {"token": revision}}),
            "plugin-state/local-test/state.json": '{"enabled":true}',
            "plugin-data/local-test/user.txt": "示例数据",
            "webview/local-test/preferences": "{}",
            ".env": "SYNTHETIC=test",
        }
        for name, text in files.items():
            file = profile / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text, encoding="utf-8")
        expected = {f: digest(f) for f in profile.rglob("*") if f.is_file()}

        def check_profile():
            require(win32cred.CredRead(target, kind, 0)["CredentialBlob"] == token.encode("utf-16-le"),
                    "Synthetic plugin credential changed")
            require(all(digest(f) == h for f, h in expected.items()), "User data changed")
            db = sqlite3.connect(database)
            try:
                require(db.execute("PRAGMA integrity_check").fetchone() == ("ok",), "Bad database")
                require(db.execute("SELECT value FROM settings WHERE key='update.auto'").fetchone()
                        == ("0",), "Lost user settings")
            finally:
                db.close()

        # Windows denies replacement of the open executable. Retry after releasing the lock.
        with exe.open("rb") as lock:
            require(install(candidate, "/AURIXUPDATE=1") != 0, "Locked install unexpectedly succeeded")
            require(lock.read() == b"baseline", "Failed update damaged the old executable")
        require(not (app / "restart.ok").exists(), "Restarted after failed upgrade")
        check_profile()
        require(install(candidate, "/AURIXUPDATE=1") == 0, "Upgrade retry failed")
        require((app / "restart.ok").is_file(), "Update restart hook was not called")
        require(not (app / "xl-tools.exe").exists(), "Legacy executable not removed")
        for file in payload.rglob("*"):
            if file.is_file():
                require(digest(file) == digest(app / file.relative_to(payload)),
                        f"Installed file differs: {file.relative_to(payload)}")
        check_profile()
        subprocess.run([app / "python/python.exe", "-B", "-c", "import xl_tools_runtime.protocol"],
                       cwd=app, check=True, env=env, timeout=30)
        ocr = subprocess.run([app / "ocr/tesseract.exe", "--list-langs", "--tessdata-dir", "tessdata"],
                             cwd=app / "ocr", capture_output=True, check=True, timeout=30)
        require({b"eng", b"chi_sim"} <= set(ocr.stdout.splitlines()), "Missing OCR languages")
        print("Upgrade smoke passed: locked failure, retry, restart hook, data, credential, payload, Python and OCR")
