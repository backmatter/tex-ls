#!/usr/bin/env python3
"""Count findings per rule in real document folders and show some of each.

    tally.py BINARY CORPUS [--rule ID] [--show N] [--args "--config FILE"]
"""
import argparse, collections, concurrent.futures, json, pathlib, random, shlex, subprocess, time

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("binary"), args.add_argument("corpus", type=pathlib.Path)
args.add_argument("--rule"), args.add_argument("--show", type=int, default=0), args.add_argument("--args", default="")
args = args.parse_args()
args.binary = pathlib.Path(args.binary).resolve()


def check(folder):
    begun = time.time()
    done = subprocess.run([args.binary, "check", ".", "--json", *shlex.split(args.args)], cwd=folder, capture_output=True, text=True, errors="replace", timeout=50)
    return folder, json.loads(done.stdout or "[]"), time.time() - begun


found, folders, slow = collections.defaultdict(list), collections.defaultdict(set), []
with concurrent.futures.ThreadPoolExecutor(3) as pool:
    for folder, items, seconds in pool.map(check, sorted(path for path in args.corpus.iterdir() if path.is_dir())):
        slow.append((seconds, folder.name))
        for item in items:
            found[item["code"]].append((folder, item))
            folders[item["code"]].add(folder)
random.seed(4)
for rule, items in sorted(found.items(), key=lambda pair: -len(pair[1])):
    if args.rule in (None, rule):
        print(f"{len(items):7} in {len(folders[rule]):3} projects  {rule}")
        for folder, item in random.sample(items, min(args.show, len(items))):
            lines = (folder / item["path"]).read_bytes().decode("utf-8", "replace").splitlines()
            line = lines[item["line"] - 1] if item["line"] <= len(lines) else ""
            at = max(0, item["column"] - 50)
            print(f"        {folder.name}/{item['path']}:{item['line']}: {item['message']}\n            {line.encode()[at:at + 110].decode('utf-8', 'replace').strip()}")
print("slowest:", *(f"{name} {seconds:.1f}s" for seconds, name in sorted(slow, reverse=True)[:3]))
