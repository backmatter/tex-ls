#!/usr/bin/env python3
"""Plant mistakes in real documents and count which ones a server reports.

Silence looks like correctness in every other comparison. This is the check
against it.

    plant.py CORPUS NEW [OLD]
"""
import argparse, collections, concurrent.futures, json, pathlib, shutil, subprocess, tempfile

MISTAKES = {
    "reference": "\\ref{planted-nowhere}",
    "citation": "\\cite{planted-nowhere}",
    "duplicate": "\\label{planted-twice} \\label{planted-twice}",
    "command": "\\plantednowhere",
    "environment": "\\begin{itemize}",
}
RULES = {"undefined-reference": "reference", "undefined-ref": "reference", "undefined-citation": "citation", "unknown-command": "command", "duplicate-label": "duplicate", "syntax": "environment", "parse": "environment", "missing-file": "file"}


def main_file(folder):
    found = []
    for path in folder.rglob("*.tex"):
        data = path.read_bytes()
        if b"\\begin{document}" in data and b"\n\\end{document}" in data:
            found.append((len(data), path))
    return max(found)[1] if found else None


def found(command, folder, path, first):
    hits, blockers = set(), collections.Counter()
    try:
        done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=10, errors="replace")
    except subprocess.TimeoutExpired:
        return hits, collections.Counter({"no answer in 10 s": 1})
    data = path.read_bytes()
    for item in json.loads(done.stdout or "[]"):
        rule = RULES.get(item.get("code") or item.get("rule"))
        same = (folder / item["path"]).resolve() == path.resolve()
        line = item.get("line") or data.count(b"\n", 0, item["start"]) + 1
        if same and first <= line < first + len(MISTAKES) and rule == list(MISTAKES)[line - first]:
            hits.add(rule)
        elif rule == "file":
            blockers["missing-file"] += 1
    return hits, blockers


def plant(source, commands):
    with tempfile.TemporaryDirectory() as temporary:
        folder = pathlib.Path(temporary) / "p"
        shutil.copytree(source, folder, symlinks=True)
        path = main_file(folder)
        if not path:
            return source.name, None
        data = path.read_bytes()
        at = data.rindex(b"\n\\end{document}") + 1
        path.write_bytes(data[:at] + "".join(text + "\n" for text in MISTAKES.values()).encode() + data[at:])
        first = data.count(b"\n", 0, at) + 1
        return source.name, [found(command, folder, path, first) for command in commands]


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("corpus", type=pathlib.Path), args.add_argument("new"), args.add_argument("old", nargs="?")
    args = args.parse_args()
    commands = [[args.new, "check", ".", "--json"]]
    if args.old:
        commands.append([args.old, "lint", "--no-config", "--output", "json", "."])
    counts, missed, total = [collections.Counter() for _ in commands], [], 0
    folders = sorted(path for path in args.corpus.iterdir() if path.is_dir())
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        for name, results in pool.map(lambda folder: plant(folder, commands), folders):
            if results is None:
                continue
            total += 1
            for count, (hits, _) in zip(counts, results):
                count.update(hits)
            hits, blockers = results[0]
            if len(hits) < len(MISTAKES):
                missed.append(f"{name}: not found {', '.join(sorted(set(MISTAKES) - hits))} {dict(blockers) or ''}")
    print(f"{total} documents")
    for mistake in MISTAKES:
        print(f"{mistake:12}" + "".join(f"{count[mistake]:6}" for count in counts))
    print("\n".join(missed))


main()
