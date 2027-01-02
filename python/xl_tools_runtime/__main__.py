import argparse
import contextlib
import os
import re
import runpy
import sys
import traceback
from pathlib import Path

from . import _configure
from .protocol import PluginError, Reporter, read_request


def read_environment(path):
    try:
        contents = path.read_text(encoding="utf-8-sig")
    except FileNotFoundError:
        return {}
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
    return variables


def load_environment_files(paths):
    # Parse all files before applying any values so retries cannot inherit partial reads.
    variables = {}
    for path in reversed(paths):
        try:
            variables.update(read_environment(path))
        except PluginError as error:
            print(f"{path}: {error}", file=sys.stderr)
            raise
    for name, value in variables.items():
        os.environ.setdefault(name, value)


def dispatch(plugin, request, reporter):
    if request.get("type") == "rpc":
        methods = plugin.get("METHODS", {})
        handler = methods.get(request["method"]) if isinstance(methods, dict) else None
        if not callable(handler):
            raise PluginError(f"插件未导出 RPC 方法：{request['method']}")
        return handler(request["params"], reporter)
    command = (request["commandId"], request["attachments"], request["input"], request["params"])
    if request.get("type") == "action":
        handler = plugin.get("on_action")
        if handler is None:
            raise PluginError("此插件没有声明面板动作处理程序。")
        result = handler(*command, request["action"], reporter)
    elif "run_panel" in plugin:
        result = plugin["run_panel"](*command, reporter)
    else:
        return plugin["run"](*command, reporter)
    return "" if result is None else result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--entry", type=Path, required=True)
    parser.add_argument("--packages", type=Path)
    parser.add_argument("--runtime", type=Path)
    parser.add_argument("--env-file", type=Path, action="append", default=[])
    parser.add_argument("--worker", action="store_true")
    args = parser.parse_args()

    stdin = sys.stdin.buffer
    output = sys.stdout.buffer
    # The SDK and standard library precede the plugin and its private wheels.
    sys.path.append(str(args.entry.parent))
    if args.runtime:
        import sysconfig
        args.packages = args.runtime / f"{sys.implementation.cache_tag}-{sysconfig.get_platform()}"
    if args.packages:
        if not args.packages.is_dir():
            raise PluginError("依赖环境缺失，请刷新插件或重新安装。")
        sys.path.append(str(args.packages))
    plugin = None
    while True:
        try:
            request = read_request(stdin)
            if request is None:
                if args.worker:
                    return 0
                raise ValueError("未收到插件请求")
            if not args.worker and stdin.read(1):
                raise ValueError("一次性模式只接受一条请求")
        except (ValueError, OSError) as error:
            print(f"无效的插件请求：{error}", file=sys.stderr)
            return 1

        reporter = Reporter(request["requestId"], output, request.get("canToast") is True)
        try:
            with contextlib.redirect_stdout(sys.stderr):
                config = request.pop("configuration", None)
                if plugin is None and config is not None:
                    _configure(config.get("settings", {}))
                    os.environ.update(config.get("environment", {}))
                if plugin is None:
                    load_environment_files(args.env_file)
                    plugin = runpy.run_path(str(args.entry))
                result = dispatch(plugin, request, reporter)
            if request.get("type") == "rpc":
                reporter.rpc_result(result)
            else:
                reporter.result(result)
        except PluginError as error:
            reporter.error(str(error))
        except Exception:
            traceback.print_exc()
            reporter.error("插件执行失败。请检查输入后重试。")
        if not args.worker:
            return 0


if __name__ == "__main__":
    raise SystemExit(main())
