"""Build the XL Tools Windows installer with its private Python runtime."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
from urllib.request import urlopen
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
PYTHON_VERSION = "3.14.10"
PYTHON_TAG = "314"
PYTHON_SHA256 = "90905e64a840557d8c1bc4f5b74db3d7ee85e3ffb217611cac1c7813acea4159"
BUNDLED_PLUGINS = ("calculator", "image-tools", "pdf-tools", "translation")


def installer_compiler():
    configured = os.environ.get("ISCC")
    if configured:
        compiler = shutil.which(configured)
        if not compiler:
            raise RuntimeError(f"ISCC was set but the compiler was not found: {configured}")
        return compiler

    compiler = shutil.which("ISCC.exe")
    if compiler:
        return compiler

    for root in (
        Path(os.environ["LOCALAPPDATA"]) / "Programs",
        Path(os.environ["ProgramFiles(x86)"]),
        Path(os.environ["ProgramFiles"]),
    ):
        for version in (7, 6):
            candidate = root / f"Inno Setup {version}" / "ISCC.exe"
            if candidate.is_file():
                return candidate
    raise RuntimeError("Install Inno Setup 6.3 or newer, or set ISCC to the path to ISCC.exe.")


def build_application(cargo):
    args = [
        cargo, "build", "--locked", "--release", "--features", "packaged",
        "--bin", "xl-tools", "--message-format=json-render-diagnostics",
    ]
    executable = None
    with subprocess.Popen(args, cwd=ROOT, stdout=subprocess.PIPE, text=True, encoding="utf-8") as build:
        for line in build.stdout:
            message = json.loads(line)
            if message["reason"] == "compiler-artifact" and message["executable"]:
                executable = Path(message["executable"])
        if build.wait():
            raise subprocess.CalledProcessError(build.returncode, args)
    if executable is None or not executable.is_file():
        raise RuntimeError("Cargo did not report the built XL Tools executable.")
    return executable


def stage_runtime(stage, uv):
    archive = stage / "python.zip"
    url = f"https://www.python.org/ftp/python/{PYTHON_VERSION}/python-{PYTHON_VERSION}-embed-amd64.zip"
    print(f"Downloading embedded Python {PYTHON_VERSION}...", flush=True)
    with urlopen(url, timeout=60) as response, archive.open("wb") as output:
        shutil.copyfileobj(response, output)
    with archive.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != PYTHON_SHA256:
            raise RuntimeError("The embedded Python download did not match its SHA-256 checksum.")

    runtime = stage / "payload" / "python"
    with ZipFile(archive) as package:
        package.extractall(runtime)
    (runtime / f"python{PYTHON_TAG}._pth").write_text(
        f"python{PYTHON_TAG}.zip\n.\npackages\n", encoding="ascii"
    )
    packages = runtime / "packages"
    shutil.copytree(
        ROOT / "python" / "xl_tools_runtime",
        packages / "xl_tools_runtime",
        ignore=shutil.ignore_patterns("__pycache__"),
    )

    for name in BUNDLED_PLUGINS:
        source = ROOT / "plugins" / name
        shutil.copytree(
            source, stage / "payload" / "plugins" / name,
            ignore=shutil.ignore_patterns("__pycache__"),
        )
    requirements = stage / "requirements.txt"
    subprocess.run(
        [
            uv, "export", "--locked", "--extra", "pdf-tools", "--no-emit-project",
            "--format", "requirements.txt", "--output-file", requirements, "--quiet",
        ],
        cwd=ROOT,
        check=True,
    )
    subprocess.run(
        [
            uv, "pip", "install", "--python", sys.executable, "--require-hashes",
            "--only-binary", ":all:", "--python-platform", "windows",
            "--python-version", PYTHON_VERSION, "--link-mode", "copy",
            "--target", packages, "-r", requirements,
        ],
        cwd=ROOT,
        check=True,
    )
    subprocess.run(
        [
            runtime / "python.exe", "-B", "-c",
            "import sys, pypdf, xl_tools_runtime.protocol; assert sys.flags.isolated",
        ],
        cwd=stage,
        check=True,
    )


def publish_installer(source, destination):
    # The build temp directory can be on a different drive from the repository.
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as output:
        temporary = Path(output.name)
    try:
        shutil.copyfile(source, temporary)
        temporary.replace(destination)
    finally:
        temporary.unlink(missing_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cargo", default="cargo")
    parser.add_argument("--uv", default="uv")
    args = parser.parse_args()

    if sys.platform != "win32":
        parser.error("Run the packaging command on Windows.")
    compiler = installer_compiler()
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    output_dir = ROOT / "target" / "package"
    output_dir.mkdir(parents=True, exist_ok=True)
    filename = f"XL-Tools-{version}-x64-Setup.exe"

    executable = build_application(args.cargo)
    with tempfile.TemporaryDirectory(prefix="xl-tools-package-") as directory:
        stage = Path(directory)
        stage_runtime(stage, args.uv)
        payload = stage / "payload"
        shutil.copyfile(executable, payload / "xl-tools.exe")
        env_file = ROOT / ".env"
        if env_file.is_file():
            shutil.copyfile(env_file, payload / env_file.name)
        subprocess.run(
            [
                compiler, f"/DAppVersion={version}", f"/DPayloadDir={payload}",
                f"/O{stage}", ROOT / "packaging" / "windows.iss",
            ],
            check=True,
        )
        publish_installer(stage / filename, output_dir / filename)
    print(f"Installer: {output_dir / filename}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Packaging failed: {error}")
