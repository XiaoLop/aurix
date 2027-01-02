# /// script
# requires-python = ">=3.12"
# dependencies = ["packaging==25.0", "jsonschema==4.26.0", "semver==3.0.4", "pydantic-core==2.50.5"]
# ///
"""Developer-only entry point. Run with uv run scripts/aurix_plugin.py."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from plugin_cli import archive, payload
from plugin_cli.manifest import ROOT, check_id, decode


def create(name, template):
    check_id(name)
    root = Path(name)
    doc = {
        "id": name,
        "name": name,
        "version": "0.1.0",
        "backend": {"runtime": "python", "entry": "main.py"},
        "commands": [
            {"id": "run", "title": name, "keywords": [name], "match": {"attachments": {"max": 0}}}
        ],
    }
    if template in ("webview", "webview-python"):
        sample = "web-clock" if template == "webview" else "web-json"
        # Use the package allowlist so local caches and build outputs never enter a template.
        doc, files = payload.directory(ROOT / "examples" / sample)
        doc.update(id=name, name=name, version="0.1.0")
        doc["commands"][0].update(title=name, keywords=[name])
        root.mkdir()
        for path, data in files.items():
            if path != "plugin.json":
                target = root / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(data)
    elif template == "form":
        sample = ROOT / "examples/live-form"
        fields = json.loads((sample / "plugin.json").read_bytes())
        doc.update(frontend=fields["frontend"], settings=fields["settings"])
    else:
        sample = ROOT / "examples/uppercase"
        doc["commands"][0].update(trigger="responsive")
        doc["commands"][0]["match"]["features"] = ["english"]
    if template in ("form", "command"):
        source = (sample / "main.py").read_text(encoding="utf-8")
        root.mkdir()
        (root / "main.py").write_text(source, encoding="utf-8", newline="\n")
    (root / "plugin.json").write_text(
        json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    return root


def run_dev(root, doc, args, files, cache):
    if doc.get("frontend", {}).get("kind") == "webview":
        print("WebView 请关联可信开发目录或导入安装包，在 AURIX 中运行。")
        return
    if not args.trust:
        if "requirements" in doc["backend"]:
            print("依赖插件请加 --trust 调试，或打包后导入宿主。")
            return
        print(f"将此目录关联到「插件与密钥」并授权即可热重载，或加 --trust 执行一次本地调试。\n{root}")
        return
    command = args.command or doc["commands"][0]["id"]
    if command not in {cmd["id"] for cmd in doc["commands"]}:
        raise ValueError(f"未知命令 {command}")
    params = decode(args.params.encode("utf-8"), "--params")
    if not isinstance(params, dict):
        raise ValueError("--params 必须是 JSON 对象")
    settings = {field["key"]: field["default"] for field in doc.get("settings", []) if "default" in field}
    body = {
        "version": 2,
        "requestId": "dev",
        "commandId": command,
        "input": args.input,
        "params": params,
        "attachments": [],
        "configuration": {"settings": settings, "environment": {}},
    }
    entry = root / doc["backend"]["entry"]
    env = {k: v for k, v in os.environ.items() if k.upper() in {"SYSTEMROOT", "WINDIR", "TEMP", "TMP"}}
    # Direct invocation deliberately bypasses candidate matching, never loading user preferences.
    print("仅调试可信代码，Python 无沙箱。使用清单默认值。", flush=True)
    extra = []
    if "requirements" in doc["backend"]:
        payload.wheels.validate(files, cache)
        extra = ["--packages", str(cache)]
    result = subprocess.run(
        [
            sys.executable,
            "-I",
            "-B",
            "-S",
            "-c",
            "import sys,runpy;sys.path.insert(0,sys.argv.pop(1));runpy.run_module('xl_tools_runtime',run_name='__main__')",
            str(ROOT / "python"),
            "--entry",
            str(entry),
            *extra,
        ],
        check=False,
        cwd=root,
        env=env,
        input=json.dumps(body).encode() + b"\n",
        capture_output=True,
        timeout=doc["backend"].get("timeout", 60),
    )
    if result.returncode:
        raise ValueError(f"调试 Worker 异常退出 {result.returncode}")
    events = [json.loads(line) for line in result.stdout.splitlines()]
    for event in events:
        print(json.dumps(event, ensure_ascii=False))
    if not events or events[-1]["type"] != "result":
        raise ValueError("调试调用失败")


def main():
    parser = argparse.ArgumentParser(prog="aurix-plugin", description="AURIX 插件开发工具")
    commands = parser.add_subparsers(dest="operation", required=True)
    new = commands.add_parser("create", help="创建插件目录")
    new.add_argument("id")
    new.add_argument("--template", choices=("command", "form", "webview", "webview-python"), default="command")
    for key, help_text in [
        ("validate", "校验目录或 .aurix 归档"),
        ("pack", "预览或生成归档"),
        ("dev", "显示开发目录或运行一次可信插件"),
    ]:
        cmd = commands.add_parser(key, help=help_text)
        cmd.add_argument("path", type=Path, nargs="?", default=Path.cwd())
        if key != "dev":
            cmd.add_argument("--target-python", choices=["embedded", "current"], default="embedded")
        if key == "pack":
            cmd.add_argument("--download", action="store_true", help="允许从 PyPI 补齐锁定 Wheel")
            cmd.add_argument("--dry-run", action="store_true", help="仅预览文件和摘要")
        if key == "dev":
            cmd.add_argument("--command", help="命令 ID，默认第一条")
            cmd.add_argument("--input", default="", help="调试输入正文")
            cmd.add_argument("--params", default="{}", help="结构化命令参数（JSON 对象）")
            cmd.add_argument("--trust", action="store_true", help="确认可信并以当前用户身份运行，无沙箱")
    args = parser.parse_args()
    path = (create(args.id, args.template) if args.operation == "create" else args.path).absolute()
    if args.operation == "dev" or getattr(args, "target_python", None) == "current":
        payload.TARGET = None
    if getattr(args, "download", False):
        from plugin_cli.download import download
        from plugin_cli.manifest import manifest
        if args.dry_run:
            parser.error("--dry-run 不允许同时下载文件")
        payload.inspect_path(path)
        with payload.exact_path(path, "plugin.json").open("rb") as stream:
            if "requirements" not in manifest(stream.read(payload.MAX_MANIFEST + 1)).get("backend", {}):
                parser.error("请先声明 backend.requirements")
        download(path)
    if args.operation == "validate" and path.is_file():
        doc, files = archive.verify(path)
    else:
        doc, files = payload.directory(path)
    print(f"{doc['id']} {doc['version']}  {path}")
    for name, data in sorted(archive.entries(files).items()):
        print(f"{archive.digest(data)}  {len(data):>9}  {name}")
    if args.operation == "pack" and not args.dry_run:
        target, sha = archive.pack(path, doc, files)
        print(f"SHA-256 {sha}  {target}")
    if args.operation == "dev":
        with tempfile.TemporaryDirectory() as cache:
            run_dev(path, doc, args, files, Path(cache))


if __name__ == "__main__":
    try:
        main()
    except (
        ValueError,
        OSError,
        OverflowError,
        RecursionError,
        zipfile.BadZipFile,
        NotImplementedError,
        subprocess.TimeoutExpired,
    ) as error:
        sys.exit(f"aurix-plugin 校验或执行失败，{error}")
