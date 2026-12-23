"""Build the AURIX Windows installer with private Python and OCR runtimes."""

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
BUNDLED_PLUGINS = tuple(item["id"] for item in json.loads((ROOT / "plugins/bundled.json").read_bytes()))
OCR_LANGUAGES = ("chi_sim", "eng")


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
        "--bin", "aurix", "--message-format=json-render-diagnostics",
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
        raise RuntimeError("Cargo did not report the built AURIX executable.")
    return executable


def stage_plugins(destination):
    for name in BUNDLED_PLUGINS:
        source = ROOT / "plugins" / name
        manifest = json.loads((source / "plugin.json").read_bytes())
        if manifest["id"] != name:
            raise ValueError(f"Bundled plugin ID mismatch in {source}")
        shutil.copytree(
            source, destination / name,
            ignore=shutil.ignore_patterns("__pycache__", ".env", ".env.*", "plugin-data"),
        )


def stage_runtime(stage):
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

    # Only the isolated installer helper adds this directory to sys.path.
    import packaging
    if packaging.__version__ != "25.0":
        raise RuntimeError("Use make package with packaging==25.0")
    source = Path(packaging.__file__).parent
    helper = runtime / "installer"
    shutil.copytree(source, helper / "packaging", ignore=shutil.ignore_patterns("__pycache__"))
    shutil.copytree(source.parent / "packaging-25.0.dist-info" / "licenses", helper / "licenses")
    shutil.copytree(ROOT / "assets/webview2", stage / "payload/webview2")
    stage_plugins(stage / "payload" / "plugins")
    subprocess.run(
        [
            runtime / "python.exe", "-B", "-c",
            "import sys, xl_tools_runtime.protocol; assert sys.flags.isolated",
        ],
        cwd=stage,
        check=True,
    )


def tesseract_directory(configured):
    candidates = [Path(configured)] if configured else [
        *map(Path, os.get_exec_path()),
        Path(os.environ["LOCALAPPDATA"]) / "Programs" / "Tesseract-OCR",
        Path(os.environ["ProgramFiles"]) / "Tesseract-OCR",
    ]
    for directory in candidates:
        if directory.is_absolute() and (directory / "tesseract.exe").is_file() and all(
            (directory / "tessdata" / f"{language}.traineddata").is_file()
            for language in OCR_LANGUAGES
        ):
            return directory
    raise RuntimeError(
        "Set AURIX_TESSERACT_DIR or --tesseract-dir to an absolute path containing "
        "64-bit Tesseract 5 and tessdata/chi_sim.traineddata and tessdata/eng.traineddata."
    )


def ocr_strip_tool():
    configured = os.environ.get("AURIX_OCR_STRIP")
    if configured:
        tool = shutil.which(configured)
        if not tool:
            raise RuntimeError(f"AURIX_OCR_STRIP was set but the tool was not found: {configured}")
        return tool

    for name in ("x86_64-w64-mingw32-strip.exe", "strip.exe"):
        tool = shutil.which(name)
        if tool and "GNU strip" in subprocess.run(
            [tool, "--version"], capture_output=True, text=True, errors="replace",
        ).stdout:
            return tool
    raise RuntimeError(
        "Install MinGW-w64 Binutils, set AURIX_OCR_STRIP to its GNU strip tool, "
        "or use --keep-ocr-debug to package the original OCR binaries."
    )


def stage_ocr(stage, source, strip_tool):
    runtime = stage / "payload" / "ocr"
    models = runtime / "tessdata"
    models.mkdir(parents=True)
    executable = runtime / "tesseract.exe"
    shutil.copyfile(source / executable.name, executable)
    for library in source.glob("*.dll"):
        shutil.copyfile(library, runtime / library.name)
    if strip_tool:
        print("Removing debug information from the staged OCR binaries...", flush=True)
        for binary in (executable, *sorted(runtime.glob("*.dll"))):
            subprocess.run([strip_tool, "--strip-debug", binary], check=True)
    for language in OCR_LANGUAGES:
        model = f"{language}.traineddata"
        shutil.copyfile(source / "tessdata" / model, models / model)
    for name in ("doc", "licenses", "LICENSE", "LICENSE.txt", "NOTICE", "NOTICE.txt"):
        notice = source / name
        if notice.is_dir():
            shutil.copytree(notice, runtime / name)
        elif notice.is_file():
            shutil.copyfile(notice, runtime / name)

    env = os.environ.copy()
    env.pop("TESSDATA_PREFIX", None)
    env["PATH"] = str(Path(env["SYSTEMROOT"]) / "System32")
    options = dict(cwd=runtime, env=env, check=True, text=True, encoding="utf-8", errors="replace")
    version = subprocess.run([executable, "--version"], capture_output=True, **options).stdout
    heading = version.partition("\n")[0]
    if not heading.removeprefix("tesseract ").removeprefix("v").startswith("5."):
        raise RuntimeError(f"Expected Tesseract 5, got: {heading}")
    languages = subprocess.run(
        [executable, "--list-langs", "--tessdata-dir", "tessdata"], capture_output=True, **options,
    ).stdout.splitlines()
    if not set(OCR_LANGUAGES).issubset(languages):
        raise RuntimeError(f"The staged OCR runtime did not list both language models: {languages}")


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
    parser.add_argument("--application", type=Path,
                        help="Package an already built aurix.exe without rebuilding it.")
    parser.add_argument("--verify-upgrade", action="store_true",
                        help="Test an isolated upgrade before publishing the installer.")
    parser.add_argument("--output-dir", type=Path, help="Override the installer output directory.")
    parser.add_argument(
        "--tesseract-dir",
        default=os.environ.get("AURIX_TESSERACT_DIR", os.environ.get("XL_TOOLS_TESSERACT_DIR")),
    )
    parser.add_argument(
        "--keep-ocr-debug", action="store_true",
        help="Package the original Tesseract binaries with their debug information.",
    )
    args = parser.parse_args()

    if sys.platform != "win32":
        parser.error("Run the packaging command on Windows.")
    compiler = installer_compiler()
    tesseract = tesseract_directory(args.tesseract_dir)
    strip_tool = None if args.keep_ocr_debug else ocr_strip_tool()
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    # Inherit the user profile's integrity level when publishing the executable.
    output_dir = args.output_dir or Path(os.environ["LOCALAPPDATA"]) / "AURIX" / "packages"
    output_dir.mkdir(parents=True, exist_ok=True)
    filename = f"AURIX-{version}-x64-Setup.exe"

    executable = args.application or build_application(args.cargo)
    with tempfile.TemporaryDirectory(prefix="aurix-package-") as directory:
        stage = Path(directory)
        stage_runtime(stage)
        stage_ocr(stage, tesseract, strip_tool)
        payload = stage / "payload"
        shutil.copyfile(executable, payload / "aurix.exe")
        if args.verify_upgrade:
            from verify_upgrade import verify_upgrade
            verify_upgrade(compiler, ROOT / "packaging/windows.iss", payload, version)
        # Plugin settings and credentials belong to the user profile.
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
