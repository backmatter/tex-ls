#!/usr/bin/env python3
"""Asks two servers the same questions in real projects and shows where only one
of them has an answer. answers.py TEX-LS OTHER CORPUS [--kinds hover,link] [--show N]

It finds questions and not verdicts.
"""
import argparse, collections, concurrent.futures, json, os, pathlib, random, re, time
from speed import Server

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("ours"), args.add_argument("other"), args.add_argument("corpus", type=pathlib.Path)
args.add_argument("--kinds", default="definition,references,hover,rename,completion,outline,link"), args.add_argument("--show", type=int, default=12)
args.add_argument("--places", type=int, default=60), args.add_argument("--match", default=""), args.add_argument("--skip")
args.add_argument("--seconds", type=float, default=4, help="for the questions about places, for each server and project")
args.add_argument("--every", type=int, default=1, help="only every Nth project"), args.add_argument("--start", type=int, default=0)
args = args.parse_args()
WORD = re.compile(r"\\(?:[A-Za-z@]+)|(?<=[{,\[])[A-Za-z][\w:.\-/]+(?=[},\]=])")
ABILITIES = {
    "workspace": {"workspaceFolders": True, "symbol": {}},
    "textDocument": {
        "hover": {"contentFormat": ["markdown"]}, "definition": {"linkSupport": False},
        "documentSymbol": {"hierarchicalDocumentSymbolSupport": True}, "rename": {"prepareSupport": True},
        "completion": {"completionItem": {"snippetSupport": True}}, "signatureHelp": {},
    },
}


def places(answer):
    items = answer if isinstance(answer, list) else [answer] if answer else []
    return sorted({(pathlib.Path(item.get("uri") or item.get("targetUri", "")).name, (item.get("range") or item["targetSelectionRange"])["start"]["line"] + 1) for item in items})


def titles(symbols):
    for symbol in symbols or []:
        yield symbol["name"]
        yield from titles(symbol.get("children"))


def settle(server):
    """Waits until a server has read everything. Some never stop entirely."""
    end, last = time.time() + 6, -100.0
    while time.time() < end and (now := server.cpu()) - last > 15:
        last = now
        while server.message(0.25)[1] is not None and time.time() < end:
            pass


def ask(server, kind, uri, line, column):
    """What the server says about one place."""
    place = {"textDocument": {"uri": uri}, "position": {"line": line, "character": column}}
    if kind == "definition":
        return places(server.ask("textDocument/definition", place)[1])
    if kind == "references":
        return places(server.ask("textDocument/references", {**place, "context": {"includeDeclaration": True}})[1])
    if kind == "hover":
        hover = server.ask("textDocument/hover", place)[1]
        return json.dumps(hover["contents"]) if hover else ""
    if kind == "rename":
        return bool(server.ask("textDocument/prepareRename", place)[1])
    place["position"]["character"] += 2
    items = server.ask("textDocument/completion", place)[1] or []
    return [item["label"] for item in (items["items"] if isinstance(items, dict) else items)]


def compare(folder):
    chance, out = random.Random(folder.name), []
    files = [path for path in sorted(folder.rglob("*")) if path.suffix in (".tex", ".sty", ".cls", ".bib") and path.is_file()]
    texts = {path: path.read_bytes().decode("utf-8", "replace").replace("\r\n", "\n") for path in files}
    found = []
    for path, text in texts.items():
        lines = text.split("\n")
        for number, line in enumerate(lines):
            if len(line) < 400 and not line.lstrip().startswith("%"):
                found += [(path, number, word.start() + 1, word[0]) for word in WORD.finditer(line)]
    # Every word once is worth more than one word many times.
    chance.shuffle(found)
    seen, chosen = set(), []
    for place in found:
        if place[3] not in seen and len(chosen) < args.places:
            seen.add(place[3])
            chosen.append(place)
    opened = sorted({place[0] for place in chosen}, key=str)
    servers = [Server(binary, folder) for binary in (args.ours, args.other)]
    answers = []
    for server in servers:
        server.ask("initialize", {"processId": None, "rootUri": folder.as_uri(), "workspaceFolders": [{"uri": folder.as_uri(), "name": "p"}], "capabilities": ABILITIES})
        server.tell("initialized", {})
        for path in opened:
            server.tell("textDocument/didOpen", {"textDocument": {"uri": path.as_uri(), "languageId": "bibtex" if path.suffix == ".bib" else "latex", "version": 1, "text": texts[path]}})
    for server in servers:
        settle(server)
        mine, limit = {}, time.time() + args.seconds
        for path, line, column, word in chosen:
            for kind in args.kinds.split(","):
                if kind not in ("outline", "link") and time.time() < limit:
                    mine[path, line, column, word, kind] = ask(server, kind, path.as_uri(), line, column)
        for path in opened if "outline" in args.kinds else []:
            document = {"textDocument": {"uri": path.as_uri()}}
            for title in titles(server.ask("textDocument/documentSymbol", document)[1]):
                mine[path, 0, 0, title, "outline"] = 1
            text = texts[path].split("\n")
            for link in server.ask("textDocument/documentLink", document)[1] or []:
                start, end = link["range"]["start"], link["range"]["end"]
                mine[path, start["line"], start["character"], text[start["line"]][start["character"]:end["character"]], "link"] = 1
        if args.match:
            print(server.name, len(mine), f"{time.time() - limit + args.seconds:.1f}s")
        answers.append(mine)
        server.stop()
    ours, other = answers
    for key in {**other, **ours}:
        path, line, column, word, kind = key
        if kind not in ("outline", "link") and not (key in ours and key in other):
            continue  # One of them had no time for it.
        out.append((kind, bool(ours.get(key)), bool(other.get(key)), f"{path.relative_to(folder.parent)}:{line + 1}:{column}", word, str(ours.get(key))[:160], str(other.get(key))[:160]))
    return out


begun, count, only = time.time(), collections.Counter(), collections.defaultdict(list)
folders = [path for path in sorted(args.corpus.resolve().iterdir()) if path.is_dir() and args.match in path.name and path.name != args.skip][args.start :: args.every]
with concurrent.futures.ThreadPoolExecutor(5) as pool:
    jobs = {pool.submit(compare, folder): folder for folder in folders}
    for job in concurrent.futures.as_completed(jobs):
        try:
            rows = job.result()
        except Exception as error:
            print(jobs[job].name, repr(error)[:200])
            continue
        for kind, ours, other, place, word, a, b in rows:
            count[kind, ours, other] += 1
            if ours != other:
                only[kind, "ours" if ours else "other"].append((place, word, a if ours else b))
print(f"{'':12}{'both':>8}{'ours':>8}{'other':>8}{'none':>8}")
for kind in sorted({kind for kind, _, _ in count}):
    print(f"{kind:12}" + "".join(f"{count[kind, *which]:8}" for which in ((True, True), (True, False), (False, True), (False, False))))
for (kind, who), rows in sorted(only.items()):
    if who == "other":
        print(f"\n{kind}: only {who}, {len(rows)}")
        words = collections.Counter(word for _, word, _ in rows)
        random.Random(1).shuffle(rows)
        shown = set()
        for place, word, answer in rows:
            if word not in shown and len(shown) < args.show:
                shown.add(word)
                print(f"  {word[:40]:40} x{words[word]:<3} {place[-70:]:70} {answer}")
print(f"{time.time() - begun:.0f}s")
