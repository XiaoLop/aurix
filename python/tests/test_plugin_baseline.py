"""A0 characterization and optional Worker timing. Run directly to benchmark."""
from contextlib import contextmanager
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
CALCULATOR = ROOT / "plugins/calculator/main.py"


@contextmanager
def worker(entry, env_file):
    with subprocess.Popen(
        [sys.executable, "-I", "-B", "-c",
         "import sys,runpy; sys.path.insert(0,sys.argv.pop(1)); "
         "runpy.run_module('xl_tools_runtime',run_name='__main__')",
         str(ROOT / "python"), "--worker", "--entry", str(entry),
         "--env-file", str(env_file)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, cwd=env_file.parent,
    ) as process:
        try:
            yield process
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                raise
            if process.returncode:
                raise RuntimeError(f"Worker exited with {process.returncode}")


def invoke(process, number):
    request = dict(version=2, requestId=str(number), commandId="calculate",
                   input="1+2", params={}, attachments=[])
    process.stdin.write(json.dumps(request).encode() + b"\n")
    process.stdin.flush()
    response = json.loads(process.stdout.readline())
    if response["requestId"] != str(number):
        raise ValueError(response)
    return response


class PluginBaseline(unittest.TestCase):
    def test_broken_shared_env_blocks_unrelated_calculator(self):
        with tempfile.TemporaryDirectory() as folder:
            env = Path(folder) / ".env"
            env.write_text("INVALID LINE", encoding="utf-8")
            with worker(CALCULATOR, env) as process:
                # A3 should allow the calculator to run without translation settings.
                error = invoke(process, 1)
                self.assertEqual(error["type"], "error")
                self.assertIn(".env", error["message"])
                env.write_text("", encoding="utf-8")
                self.assertEqual(invoke(process, 2)["text"], "3")


def benchmark():
    cold, warm, memory = [], [], []
    with tempfile.TemporaryDirectory() as folder:
        for _ in range(20):
            start = time.perf_counter_ns()
            with worker(CALCULATOR, Path(folder) / ".env") as process:
                for number in range(11):
                    if number:
                        start = time.perf_counter_ns()
                    result = invoke(process, number)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if result.get("text") != "3":
                        raise ValueError(result)
                    (warm if number else cold).append(elapsed)
                if sys.platform == "win32":
                    memory.append(int(subprocess.check_output([
                        "powershell.exe", "-NoProfile", "-Command",
                        f"(Get-Process -Id {process.pid}).WorkingSet64"
                    ])) / 2**20)
    for label, samples in [("cold ms", cold), ("warm ms", warm), ("idle MiB", memory)]:
        if samples:
            samples.sort()
            print(label, len(samples),
                  [round(samples[math.ceil(p * len(samples)) - 1], 4) for p in (.5, .95)])


if __name__ == "__main__":
    benchmark()
