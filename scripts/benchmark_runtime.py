#!/usr/bin/env python3
"""Compare PNE and Bun on small JavaScript process workloads."""

from __future__ import annotations

import argparse
import os
import statistics
import subprocess
import tempfile
import time
from pathlib import Path


def run(command: list[str]) -> str:
    result = subprocess.run(command, capture_output=True, text=True, check=True)
    if result.stderr:
        raise RuntimeError(f"{command[0]} wrote to stderr: {result.stderr}")
    return result.stdout


def peak_rss_kb(command: list[str], samples: int) -> float | None:
    if not hasattr(os, "wait4") or os.name != "posix":
        return None
    readings = []
    for _ in range(samples):
        pid = os.fork()
        if pid == 0:
            null = os.open(os.devnull, os.O_WRONLY)
            os.dup2(null, 1)
            os.dup2(null, 2)
            os.execv(command[0], command)
        _, status, usage = os.wait4(pid, 0)
        if not os.WIFEXITED(status) or os.WEXITSTATUS(status) != 0:
            raise RuntimeError(f"{command[0]} failed while measuring peak RSS")
        readings.append(float(usage.ru_maxrss))
    return statistics.median(readings)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pne", required=True, help="path to optimized PNE executable")
    parser.add_argument("--bun", required=True, help="path to Bun executable")
    parser.add_argument("--samples", type=int, default=25)
    args = parser.parse_args()
    if args.samples < 5:
        parser.error("--samples must be at least 5")
    pne = str(Path(args.pne).resolve())
    bun = str(Path(args.bun).resolve())

    with tempfile.TemporaryDirectory(prefix="pne-bun-bench-") as temporary:
        root = Path(temporary)
        (root / "hello.js").write_text("console.log('hello', 42);\n")
        (root / "cpu.js").write_text(
            "let total = 0;\n"
            "for (let i = 0; i < 10_000_000; i++) total += i % 5;\n"
            "console.log(total);\n"
        )
        (root / "value.mjs").write_text("export const value = 42;\n")
        (root / "main.mjs").write_text(
            "import { value } from './value.mjs';\nconsole.log('module', value);\n"
        )
        (root / "hello.ts").write_text(
            "const value: number = 42;\nconsole.log('typescript', value);\n"
        )
        cases = {
            "version": ([pne, "--version"], [bun, "--version"]),
            "hello-js": ([pne, str(root / "hello.js")], [bun, str(root / "hello.js")]),
            "cpu-10m": ([pne, str(root / "cpu.js")], [bun, str(root / "cpu.js")]),
            "esm-import": ([pne, str(root / "main.mjs")], [bun, str(root / "main.mjs")]),
            "typescript": ([pne, str(root / "hello.ts")], [bun, str(root / "hello.ts")]),
        }
        for name, commands in cases.items():
            outputs = [run(command) for command in commands]
            if name != "version" and outputs[0] != outputs[1]:
                raise RuntimeError(f"{name} output differs: {outputs!r}")

        print("case,pne_median_ms,bun_median_ms,pne_over_bun")
        for name, commands in cases.items():
            samples = [[], []]
            for command in commands:
                for _ in range(3):
                    run(command)
            for sample in range(args.samples):
                order = (sample % 2, 1 - sample % 2)
                for index in order:
                    start = time.perf_counter()
                    run(commands[index])
                    samples[index].append((time.perf_counter() - start) * 1000)
            medians = [statistics.median(values) for values in samples]
            print(
                f"{name},{medians[0]:.3f},{medians[1]:.3f},"
                f"{medians[0] / medians[1]:.2f}x"
            )

        print("case,pne_peak_rss_kb,bun_peak_rss_kb")
        for name in ("hello-js", "cpu-10m"):
            values = [peak_rss_kb(command, 7) for command in cases[name]]
            formatted = ["n/a" if value is None else f"{value:.0f}" for value in values]
            print(f"{name},{formatted[0]},{formatted[1]}")

    sizes = [Path(path).stat().st_size for path in (pne, bun)]
    print(f"binary_size_bytes,pne={sizes[0]},bun={sizes[1]}")


if __name__ == "__main__":
    main()
