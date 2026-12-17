# /// script
# requires-python = ">=3.12"
# dependencies = ["packaging==25.0", "jsonschema==4.26.0", "semver==3.0.4", "pydantic-core==2.50.5"]
# ///
"""Run B2/B3/C2 in a private copy of a Windows release payload."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import b3_fixtures
from plugin_cli.manifest import ROOT
from webview_lab import c2_fixtures


def fixtures(base):
    def cli(*args):
        subprocess.run([sys.executable, "-X", "utf8", ROOT / "scripts/aurix_plugin.py", *args],
                       cwd=base, check=True, stdout=subprocess.DEVNULL)

    cli("create", "hello-world")
    cli("pack", "hello-world")
    manifest = base / "hello-world/plugin.json"
    doc = json.loads(manifest.read_bytes())
    doc.update(version="0.2.0", permissions=["network"])
    manifest.write_text(json.dumps(doc), encoding="utf8")
    cli("pack", "hello-world")
    b3_fixtures.generate(base / "b3")
    c2_fixtures.build(base / "c2")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("payload", type=Path)
    parser.add_argument("test_exe", type=Path, help="cargo test --features packaged --no-run binary")
    parser.add_argument("--cycles", type=int, default=12)
    args = parser.parse_args()
    if args.cycles < 1:
        parser.error("--cycles must be positive")
    with tempfile.TemporaryDirectory(prefix="AURIX 发布 ") as temp:
        base = Path(temp)
        fixtures(base)
        payload = shutil.copytree(args.payload, base / "payload")
        exe = shutil.copyfile(args.test_exe, payload / "plugin-tests.exe")
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("AURIX_", "XL_TOOLS_", "PYTHON", "WEBVIEW2_"))}
        env.update(
            PATH=str(Path(env["SYSTEMROOT"]) / "System32"),
            AURIX_B2_PACKAGE=str(base / "hello-world/dist/hello-world-0.1.0.aurix"),
            AURIX_B3_FIXTURES=str(base / "b3"),
            AURIX_C2_FIXTURES=str(base / "c2"),
            AURIX_C2_CYCLES=str(args.cycles),
        )
        for test in ("b2_packaged_import", "b3_offline_workers", "c2_installed_windows"):
            result = subprocess.run(
                [exe, test, "--ignored"], cwd=payload, env=dict(env, AURIX_DATA_DIR=str(base / test)),
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180 + args.cycles * 40,
            )
            print(result.stdout.decode("utf8", "replace"), flush=True)
            result.check_returncode()
            if b"test result: ok. 1 passed;" not in result.stdout:
                raise RuntimeError(f"Expected exactly one passing packaged test for {test}")
        subprocess.run([sys.executable, ROOT / "scripts/webview_lab/c2_release.py",
                        payload / "aurix.exe"], check=True)


if __name__ == "__main__":
    main()
