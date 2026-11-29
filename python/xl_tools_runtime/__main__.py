import argparse
import contextlib
import runpy
import sys
import traceback
from pathlib import Path

from .protocol import PluginError, Reporter, read_request


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--entry", type=Path, required=True)
    args = parser.parse_args()

    try:
        request = read_request(sys.stdin.buffer)
    except (ValueError, OSError) as error:
        print(f"无效的插件请求：{error}", file=sys.stderr)
        return 1

    reporter = Reporter(request["requestId"], sys.stdout.buffer)
    try:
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
