"""Run the release compare example in separate processes on macOS or Linux."""

import argparse
import csv
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def swap_bytes():
    """System-wide page counts around one child, not per-process I/O."""
    if sys.platform != "darwin":
        return None
    stats = subprocess.check_output(["/usr/bin/vm_stat"], text=True)
    pages = dict(re.findall(r"^(Swapins|Swapouts):\s+(\d+)", stats, re.M))
    return [int(pages[k]) * os.sysconf("SC_PAGE_SIZE") for k in ("Swapins", "Swapouts")]


def measure(command, env):
    # wait4 reports the peak RSS for this particular child. A cumulative
    # process maximum would also include setup and previous trials.
    with tempfile.TemporaryFile() as output:
        before = swap_bytes()
        pid = os.posix_spawn(
            command[0], command, env,
            file_actions=[(os.POSIX_SPAWN_DUP2, output.fileno(), 1)],
        )
        _, status, usage = os.wait4(pid, 0)
        after = swap_bytes()
        code = os.waitstatus_to_exitcode(status)
        if code:
            raise subprocess.CalledProcessError(code, command)
        output.seek(0)
        fields = output.read().decode().strip().split(",")
    if len(fields) != 9 or fields[:2] != command[1:3] or fields[-1] != command[-1]:
        raise ValueError(f"Unexpected result from {command}: {fields}")
    rss_bytes = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    swap = [b - a for a, b in zip(before, after)] if before else [None, None]
    return [*fields, rss_bytes, *swap]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, help="path to the release compare example")
    parser.add_argument(
        "--log-rows", type=int, nargs="+", choices=(14, 16, 19, 21, 22),
        default=[14, 16, 19],
    )
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--threads", type=int, default=8)
    parser.add_argument("--wiring", choices=("identity", "adjacent"), default="identity")
    args = parser.parse_args()
    if args.runs < 1 or args.threads < 1:
        parser.error("use a positive thread and run count")
    binary = str(args.binary.resolve(strict=True))
    env = dict(os.environ, RAYON_NUM_THREADS=str(args.threads), DETERMINISTIC_TEST_RNG="1")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow([
        "run", "pcs", "log_rows", "threads", "claims", "preprocess_us",
        "prove_us", "verify_us", "estimated_proof_bytes", "wiring", "peak_rss_bytes",
        "swapins_bytes", "swapouts_bytes",
    ])
    for n in map(str, args.log_rows):
        with tempfile.TemporaryDirectory() as work:
            srs = str(Path(work) / "test.srs")
            subprocess.run([binary, "setup", n, srs], env=env, check=True)
            commands = [[binary, "kzg", n, srs, args.wiring], [binary, "akita", n, args.wiring]]
            for run in range(args.runs + 1):
                for command in commands:
                    result = measure(command, env)
                    if run:  # Exclude the first pair as a warm-up.
                        writer.writerow([run, *result])
                        sys.stdout.flush()
                commands.reverse()


if __name__ == "__main__":
    main()
