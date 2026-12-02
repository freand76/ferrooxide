#!/usr/bin/env python3
"""Compare the compiler's own type resolution with the lowering's (R4, see PLAN.md) over
the own suite (tests/suite) and sv-tests, and list the differences.

  tests/r4check.py [--suite | --svtests] [-j N]

Each test is compiled once with `--elab-only` and FX_R4CHECK=1: the compiler then resolves
every declaration's type as written (`compiler::resolve`) next to the lowering's resolved
type and prints a line `R4CHECK file:line: 'name': difference` for each one that differs,
and `R4CHECK: N declarations compared, M differ` at the end. This script prints the
difference lines (prefixed with the test) and the totals; the goal is 0 differences before
a slice switches a computation from the lowering to the compiler. FX_R4DEBUG=1 (passed
through) adds the scopes each failed lookup searched.

The sv-tests commands are those of tests/svtests.py (its `jobs()`), with --elab-only;
parsing-only tests are skipped. The totals count only the main compiler's declarations
(constant functions are compiled by compilers of their own, whose differences are listed
but not counted).
"""
import argparse
import importlib.util
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SUITE = ROOT / "tests/suite"

# the sv-tests job list and limits of tests/svtests.py
_spec = importlib.util.spec_from_file_location("svtests", ROOT / "tests/svtests.py")
svt = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(svt)

ENV = dict(os.environ, FX_R4CHECK="1")


def run(name, cmd, cwd):
    """Run one compile; (test name, R4CHECK lines)."""
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=300, env=ENV, preexec_fn=svt.limit, cwd=cwd)
        return name, [l for l in p.stderr.splitlines() if l.startswith("R4CHECK")]
    except subprocess.TimeoutExpired:
        return name, ["TIMEOUT"]


def suite_jobs():
    """Every .v test of the own suite, with its `// flags:` (as tests/suite.sh runs it)."""
    for f in sorted(SUITE.rglob("*.v")):
        m = re.search(r"^// flags:(.*)$", f.read_text(errors="replace"), re.M)
        flags = m.group(1).split() if m else []
        yield str(f.relative_to(SUITE)), [str(svt.BIN), "-q", "--elab-only", *flags, f.name], str(f.parent)


def svtests_jobs():
    for name, mode, _tags, cmd, *_ in svt.jobs():
        if mode in ("parsing", "preprocessing"):
            continue
        cmd = [c for c in cmd if c != "--elab-only"]
        cmd.insert(2, "--elab-only")
        yield name, cmd, str(svt.SV / "tests")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    which = ap.add_mutually_exclusive_group()
    which.add_argument("--suite", action="store_true", help="the own suite only")
    which.add_argument("--svtests", action="store_true", help="sv-tests only")
    ap.add_argument("-j", type=int, default=6, help="parallel runs (default 6)")
    a = ap.parse_args()
    jobs = []
    if not a.svtests:
        jobs += list(suite_jobs())
    if not a.suite:
        jobs += list(svtests_jobs())
    compared = differ = 0
    with ThreadPoolExecutor(a.j) as ex:
        for name, lines in ex.map(lambda j: run(*j), jobs):
            for l in lines:
                m = re.match(r"R4CHECK: (\d+) declarations compared, (\d+) differ", l)
                if m:
                    compared += int(m.group(1))
                    differ += int(m.group(2))
                else:
                    print(f"{name}: {l}", flush=True)
    print(f"r4check: {len(jobs)} tests, {compared} declarations compared, {differ} differ")
    return 1 if differ else 0


if __name__ == "__main__":
    sys.exit(main())
