#!/usr/bin/env python3
"""Compare findings with another server's lint command on real document folders.

A difference is a question, not a verdict: read the source to see who is right.

    agree.py NEW OLD CORPUS [--show N]
"""
import argparse, collections, concurrent.futures, json, pathlib, subprocess, time

RULES = {"undefined-ref": "undefined-ref", "undefined-citation": "undefined-citation", "duplicate-label": "duplicate-label"}


def run(command, cwd):
    try:
        done = subprocess.run(command, cwd=cwd, capture_output=True, text=True, timeout=10, errors="replace")
        return json.loads(done.stdout or "[]"), None
    except (subprocess.TimeoutExpired, json.JSONDecodeError) as error:
        return [], type(error).__name__


def compare(folder, new, old):
    ours, broken = run([new, "check", ".", "--json"], folder)
    theirs, failed = run([old, "lint", "--no-config", "--output", "json", *sum((["--select", rule] for rule in RULES), []), "."], folder)
    texts = {}

    def line(item):
        path = item["path"].removeprefix("./")
        if path not in texts:
            texts[path] = (folder / path).read_bytes()
        return path, texts[path].count(b"\n", 0, item["start"]) + 1

    a = {(item["path"], item["line"], item["code"]) for item in ours if item["code"] in RULES.values()}
    b = {(*line(item), RULES[item["rule"]]) for item in theirs if item["rule"] in RULES}
    syntax = [(item["path"], item["line"], item["message"]) for item in ours if item["code"] == "parse"]
    parse = [(*line(item), item["message"]) for item in theirs if item["rule"] == "parse"]
    return folder.name, a, b, syntax, parse, broken or failed


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("new"), args.add_argument("old"), args.add_argument("corpus", type=pathlib.Path)
    args.add_argument("--show", type=int, default=12)
    args = args.parse_args()
    folders = sorted(path for path in args.corpus.iterdir() if path.is_dir())
    started, total, only = time.time(), collections.Counter(), {"new": [], "old": [], "syntax": [], "parse": []}
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        for name, a, b, syntax, parse, failed in pool.map(lambda folder: compare(folder, args.new, args.old), folders):
            if failed:
                total[f"skipped: {failed}"] += 1
                continue
            total["folders"] += 1
            for path, line, code in a | b:
                side = "both" if (path, line, code) in a & b else "new" if (path, line, code) in a else "old"
                total[f"{code}: {side}"] += 1
                if side != "both":
                    only[side].append(f"{name}/{path}:{line} {code}")
            only["syntax"] += [f"{name}/{path}:{line} {text}" for path, line, text in syntax]
            only["parse"] += [f"{name}/{path}:{line} {text}" for path, line, text in parse]
    for key in sorted(total):
        print(f"{total[key]:7} {key}")
    for side, items in only.items():
        print(f"-- {side}: {len(items)}")
        step = max(1, len(items) // max(1, args.show))
        print("\n".join(items[::step][: args.show]))
    print(f"{time.time() - started:.0f}s")


main()
