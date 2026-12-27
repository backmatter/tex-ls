"""Formats copies of real projects in every mode and checks that a second pass
changes nothing. With --compile it also builds each project before and after,
and compares the pages. With --fix it repairs instead of formatting, and
compares the errors of TeX, because a repair may change a page.

    python3 lab/tidy.py BINARY CORPUS [--compile N [--from M] [--fix]]
"""
import argparse
import concurrent.futures as futures
import os
import pathlib
import shutil
import subprocess
import tempfile

SOURCES = {".tex", ".ltx", ".bib", ".sty", ".cls", ".tikz", ".clo", ".def", ".cfg", ".bst", ".bbl"}
MODES = [
    ["--wrap", "preserve"],
    ["--wrap", "reflow", "--line-width", "72"],
    ["--wrap", "stable", "--line-width", "72"],
    ["--wrap", "sentence"],
    ["--wrap", "semantic"],
]


def run(binary, folder, *words):
    return subprocess.run([binary, "format", ".", "--root", folder, *words], capture_output=True, text=True, cwd=folder)


def copy(corpus, target, everything):
    for path in corpus.rglob("*"):
        if path.is_file() and (everything or path.suffix in SOURCES):
            to = target / path.relative_to(corpus)
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, to)


def twice(binary, corpus, mode):
    with tempfile.TemporaryDirectory() as folder:
        copy(corpus, pathlib.Path(folder), False)
        first = run(binary, folder, *mode)
        second = run(binary, folder, "--check", *mode)
        return mode, first.stderr.strip().splitlines(), second.stdout.split()


def pages(folder, main):
    """The text and the pictures of all pages, as hashes."""
    env = {**os.environ, "SOURCE_DATE_EPOCH": "0", "FORCE_SOURCE_DATE": "1", "max_print_line": "1000"}
    command = ["latexmk", "-pdf", "-interaction=nonstopmode", "-f", "-silent", main]
    try:
        subprocess.run(command, cwd=folder, env=env, capture_output=True, timeout=50)
    except subprocess.TimeoutExpired:
        return "slow"
    pdf = folder / (pathlib.Path(main).stem + ".pdf")
    if not pdf.exists():
        return None
    out = subprocess.run(["pdftoppm", "-r", "40", "-gray", str(pdf), str(folder / "page")], capture_output=True)
    shots = sorted(folder.glob("page*.pgm"))
    return [hash(shot.read_bytes()) for shot in shots] if out.returncode == 0 else None


def errors(folder, main):
    log = folder / (pathlib.Path(main).stem + ".log")
    lines = log.read_text(errors="replace").splitlines() if log.exists() else []
    return [line for line in lines if line.startswith("! ") or "undefined" in line]


def repair(binary, project):
    mains = [path for path in project.glob("*.tex") if "\\documentclass" in path.read_text(errors="replace")]
    if len(mains) != 1:
        return project.name, "skipped"
    seen = []
    with tempfile.TemporaryDirectory() as folder:
        for number, fix in enumerate([False, True]):
            copied = pathlib.Path(folder) / str(number)
            copy(project, copied, True)
            made = ""
            if fix:
                command = [binary, "check", "--no-config", "--fix", "--root", copied]
                made = subprocess.run(command, capture_output=True, text=True, cwd=copied).stderr
                if " edits" not in made:
                    return project.name, "nothing to repair"
            shots = pages(copied, mains[0].name)
            if shots == "slow":
                return project.name, "too slow"
            if shots is None:
                return project.name, "does not build" if not fix else "DIFFERENT: does not build any more"
            seen.append((len(shots), errors(copied, mains[0].name)))
    before, after = seen
    if len(after[1]) > len(before[1]):
        return project.name, "DIFFERENT: " + next(line for line in after[1] if line not in before[1])
    return project.name, "same" if before[0] == after[0] else f"same errors, {before[0]} and {after[0]} pages"


def compare(binary, project):
    mains = [path for path in project.glob("*.tex") if "\\documentclass" in path.read_text(errors="replace")]
    if len(mains) != 1:
        return project.name, "skipped"
    seen = []
    with tempfile.TemporaryDirectory() as folder:
        for number, mode in enumerate([None, MODES[0], MODES[1]]):
            copied = pathlib.Path(folder) / str(number)
            copy(project, copied, True)
            if mode:
                run(binary, copied, *mode)
            seen.append(pages(copied, mains[0].name))
            if seen[0] is None:
                return project.name, "does not build"
            if seen[-1] == "slow":
                return project.name, "too slow"
    if seen[0] == seen[1] == seen[2]:
        return project.name, "same"
    return project.name, f"DIFFERENT: preserve {seen[0] == seen[1]}, reflow {seen[0] == seen[2]}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("corpus", type=pathlib.Path)
    parser.add_argument("--compile", type=int, default=0, help="number of projects")
    parser.add_argument("--from", dest="start", type=int, default=0)
    parser.add_argument("--fix", action="store_true")
    options = parser.parse_args()
    binary = os.path.abspath(options.binary)
    with futures.ThreadPoolExecutor(4) as pool:
        if options.compile:
            projects = sorted(path for path in options.corpus.iterdir() if path.is_dir())
            projects = projects[options.start : options.start + options.compile]
            counts = {}
            for name, result in pool.map(lambda project: (repair if options.fix else compare)(binary, project), projects):
                counts[result.split(":")[0]] = counts.get(result.split(":")[0], 0) + 1
                if result.startswith("DIFF"):
                    print(name, result)
            print(counts)
            return
        for mode, notes, again in pool.map(lambda mode: twice(binary, options.corpus, mode), MODES):
            print(" ".join(mode), "|", notes[-1] if notes else "", "| changed again:", len(again))
            for path in again[:8]:
                print("   ", path)


main()
