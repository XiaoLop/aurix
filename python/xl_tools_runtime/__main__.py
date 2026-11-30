import argparse
import contextlib
import os
import re
import runpy
import sys
import traceback
from pathlib import Path

from .protocol import PluginError, Reporter, read_request


def load_environment(path):
    try:
        contents = path.read_text(encoding="utf-8-sig")
    except FileNotFoundError:
        return
    except (OSError, ValueError) as error:
        raise PluginError("无法读取 .env，请检查文件权限和 UTF-8 编码。") from error

    variables = {}
    for number, line in enumerate(contents.splitlines(), start=1):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        name, separator, value = line.partition("=")
        name, value = name.strip(), value.strip()
        if not separator or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) or "\0" in value:
            raise PluginError(f".env 第 {number} 行格式无效，请使用 NAME=value。")
        if value.startswith(('"', "'")):
            if len(value) < 2 or value[-1] != value[0]:
                raise PluginError(f".env 第 {number} 行的引号未闭合。")
            value = value[1:-1]
        variables[name] = value
    for name, value in variables.items():
        os.environ.setdefault(name, value)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--entry", type=Path, required=True)
    parser.add_argument("--env-file", type=Path)
    args = parser.parse_args()

    try:
        request = read_request(sys.stdin.buffer)
    except (ValueError, OSError) as error:
        print(f"无效的插件请求：{error}", file=sys.stderr)
        return 1

    reporter = Reporter(request["requestId"], sys.stdout.buffer)
    try:
        if args.env_file is not None:
            load_environment(args.env_file)
        with contextlib.redirect_stdout(sys.stderr):
            sys.path.insert(0, str(args.entry.parent))
            run = runpy.run_path(str(args.entry))["run"]
            text = run(
                request["commandId"],
                request["attachments"],
                request["query"],
                reporter.progress,
            )
        reporter.result(text)
    except PluginError as error:
        reporter.error(str(error))
    except Exception:
        traceback.print_exc()
        reporter.error("插件执行失败。请检查输入后重试。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
