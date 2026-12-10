#!/usr/bin/env python3
"""Checks CODEMAP.md against the tracked source files.

Usage: python3 tool/codemap.py [--base REV] [--strict]
"""
import argparse
import re
import subprocess
import sys

MAP = "CODEMAP.md"
SOURCE = re.compile(r"\.(rs|slint|kt|java)$")


def git(*args):
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.split("\n")


def mapped(path):
    return bool(SOURCE.search(path)) and not path.startswith("concord/")


def warn(github, message, path=None):
    if github:
        print(f"::warning file={path or MAP}::{message}")
    else:
        print(f"warning: {message}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--base", help="revision to compare with for changed files")
    parser.add_argument("--strict", action="store_true", help="exit 1 when anything is reported")
    parser.add_argument("--github", action="store_true", help="print GitHub Actions annotations")
    args = parser.parse_args()

    files = {p for p in git("ls-files") if mapped(p)}
    with open(MAP, encoding="utf-8") as handle:
        entries = set(re.findall(r"^- `([^`]+)` \[[TSML]\]", handle.read(), re.M))

    problems = 0
    for path in sorted(files - entries):
        warn(args.github, f"{path} has no line in {MAP}", path)
        problems += 1
    for path in sorted(entries - files):
        warn(args.github, f"{MAP} lists {path}, which is not tracked")
        problems += 1

    if args.base:
        changed = [p for p in git("diff", "--name-only", f"{args.base}...HEAD") if p]
        touched = [p for p in changed if mapped(p)]
        if touched and MAP not in changed:
            shown = ", ".join(touched[:10]) + (f" and {len(touched) - 10} more" if len(touched) > 10 else "")
            warn(args.github, f"{len(touched)} mapped files changed but {MAP} did not; check their lines: {shown}")
            problems += 1

    print(f"codemap: {len(files)} files, {len(entries)} lines, {problems} warnings")
    return 1 if args.strict and problems else 0


if __name__ == "__main__":
    sys.exit(main())
