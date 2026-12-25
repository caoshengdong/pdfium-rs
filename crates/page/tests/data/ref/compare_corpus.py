#!/usr/bin/env python3
"""Compares the images of PDF files as PDFium and the port load them.

usage: compare_corpus.py <driver_images> <images example> <dir>...

Runs `driver_images <file>` (see build.sh) and `images --dump <file>` (the
example of this crate, built with --release) on every file of the
directories, several at a time, and compares what they print, line by line.
Where PDFium stops in a CHECK, it is started again with the next object.
"""

import concurrent.futures
import os
import re
import subprocess
import sys

LIMIT = 30


def run(command):
    try:
        done = subprocess.run(command, capture_output=True, timeout=LIMIT)
        return done.stdout.decode("latin-1"), done.returncode
    except subprocess.TimeoutExpired as expired:
        return (expired.stdout or b"").decode("latin-1"), "timeout"


def answers(program, path, restart):
    """The answer of each image, and what went wrong."""
    result, problems, first = {}, [], 1
    while True:
        out, status = run([*program, path, str(first)])
        lines = out.split("\n")
        for line in lines[:-1]:
            key, _, answer = line.partition(" ")
            result[key] = answer
        if status == 0:
            return result, problems
        broken = re.match(r"(\d+)\.\d", lines[-1])
        problems.append(f"{status} at {lines[-1] or '?'}")
        if not restart or not broken:
            return result, problems
        result[broken.group(0)] = "crash"
        first = int(broken.group(1)) + 1


def main():
    driver, example, *dirs = sys.argv[1:]
    paths = sorted(
        os.path.join(d, name) for d in dirs for name in os.listdir(d)
    )
    paths = [path for path in paths if os.path.isfile(path)]

    def one(path):
        cxx = answers([driver], path, True)
        rust = answers([example, "--dump"], path, False)
        return path, cxx, rust

    same = same_loaded = different = files = 0
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        for path, (cxx, cxx_bad), (rust, rust_bad) in pool.map(one, paths):
            files += bool(cxx.keys() - {"not"})
            if cxx_bad:
                print(f"{path}: PDFium: {cxx_bad}")
            if rust_bad:
                print(f"{path}: port: {rust_bad}")
            for key in sorted(cxx.keys() | rust.keys()):
                a, b = cxx.get(key), rust.get(key)
                if a == b:
                    if key != "not":
                        same += 1
                        same_loaded += a.startswith("1")
                else:
                    different += 1
                    print(f"{path} {key}\n  PDFium {a}\n  port   {b}")
    print(
        f"{len(paths)} files, {files} with images; {same} answers the same"
        f" ({same_loaded} of images that load), {different} different"
    )


if __name__ == "__main__":
    main()
