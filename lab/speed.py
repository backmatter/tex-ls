#!/usr/bin/env python3
"""Compare language servers on generated projects through LSP.

All servers run at the same time and take turns, so that other work on the
machine hits all of them. Reported are the time from sending a message to having
the whole answer, and the CPU time per message including what the server does
afterwards. Other work can only make an answer later, never earlier, so the time
is the one that the fastest quarter of the answers stays within.

The last column is the best other server divided by the first one. Servers with a
lint configuration are limited to the checks that all of them have.

    speed.py [--shape paper|project|book] SERVER...
"""
import argparse, json, math, os, pathlib, select, shutil, statistics, subprocess, tempfile, time

SHAPES = {  # files, bytes per file, bytes of the edited file, bibliography entries
    "paper": (12, 20_000, 60_000, 150),
    "project": (1000, 3_000, 3_000, 1000),
    "book": (1000, 19_000, 1_000_000, 20_000),
}
PROSE = "Some prose about the topic with $x_i + y^2$ and \\emph{more} words to fill the line.\n"
CONFIG = '[lint]\nselect = ["undefined-ref", "undefined-citation", "duplicate-label"]\n'


def build(root, shape):
    files, size, active, entries = SHAPES[shape]
    (root / "c").mkdir()
    (root / "main.tex").write_text("\\documentclass{article}\n\\newcommand{\\norm}[1]{|#1|}\n\\begin{document}\n" + "".join(f"\\input{{c/f{i}}}\n" for i in range(files)) + "\\bibliography{refs}\n\\end{document}\n")
    for i in range(files):
        want, out, part = active if i == 0 else size, [], 0
        while sum(map(len, out)) < want if len(out) < 4 else part * len(block) < want:
            block = f"\\section{{S{i} {part}}}\\label{{s:{i}:{part}}}\n" + PROSE * 8 + f"See \\ref{{s:{(i + 1) % files}:0}} and \\cite{{k{(i + part) % entries}}} $\\norm{{x}}$.\n\n" + PROSE * 8
            out.append(block)
            part += 1
        (root / f"c/f{i}.tex").write_text("".join(out))
    (root / "refs.bib").write_text("".join(f"@article{{k{i},\n  author = {{A. Person{i}}},\n  title = {{Title number {i}}},\n  journal = {{J}},\n  year = {{2000}}\n}}\n" for i in range(entries)))
    for name in ("badness.toml", "tex-ls.toml"):
        (root / name).write_text(CONFIG)


class Server:
    def __init__(self, binary, root):
        self.name, self.root, self.next, self.data = pathlib.Path(binary).name, root, 0, bytearray()
        self.version, self.out, self.space = 1, {}, bytearray(1 << 16)
        self.started = time.perf_counter()
        command = [os.path.abspath(shutil.which(binary) or binary)] + ([] if "texlab" in self.name else ["lsp"])
        self.process = subprocess.Popen(command, bufsize=0, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, cwd=root)
        self.input, self.output = self.process.stdin.fileno(), self.process.stdout.fileno()
        os.set_blocking(self.input, False)
        # The CPU clock of another process, in nanoseconds.
        self.clock = (~self.process.pid << 3) | 2

    @staticmethod
    def pack(**message):
        body = json.dumps({"jsonrpc": "2.0", **message}).encode()
        return b"Content-Length: %d\r\n\r\n" % len(body) + body

    def read(self):
        # A new buffer for every read would cost more than a small answer.
        self.data += memoryview(self.space)[: os.readv(self.output, [self.space])]

    def send(self, data):
        """Writes, and reads if the server cannot go on before that."""
        while data:
            try:
                data = data[os.write(self.input, data):]
            except BlockingIOError:
                if select.select([self.output], [self.input], [], 45)[0]:
                    self.read()

    def message(self, wait):
        """The next message and when its last byte arrived."""
        while True:
            head = self.data.find(b"\r\n\r\n")
            if head >= 0:
                size = next(int(line.split(b":")[1]) for line in self.data[:head].split(b"\r\n") if line.lower().startswith(b"content-length"))
                end = head + 4 + size
                if len(self.data) >= end:
                    now, body = time.perf_counter(), bytes(self.data[head + 4 : end])
                    del self.data[:end]
                    message = json.loads(body)
                    if "method" in message and "id" in message:
                        self.send(self.pack(id=message["id"], result=None))
                    return now, message
            if not select.select([self.output], [], [], wait)[0]:
                return None, None
            self.read()

    def ask(self, method, params, before=b""):
        self.next += 1
        request = self.pack(id=self.next, method=method, params=params)
        begun = time.perf_counter()
        if before:
            self.send(before)
        self.send(request)
        while True:
            now, message = self.message(45)
            if message is None:
                raise TimeoutError(f"{self.name}: no answer within 45 seconds")
            if message.get("id") == self.next and "method" not in message:
                return (now - begun) * 1000, message.get("result")

    def tell(self, method, params):
        self.send(self.pack(method=method, params=params))

    def stop(self):
        self.process.kill()
        self.process.wait()

    def cpu(self):
        return time.clock_gettime(self.clock) * 1000

    def quiet(self, limit, pause=0.1, rest=0.2):
        """Waits until the server has nothing left to do. `rest` is the CPU time in
        milliseconds that does not count, because some servers never stop entirely."""
        end, last = time.time() + limit, -math.inf
        while time.time() < end and (now := self.cpu()) - last > rest:
            last = now
            while self.message(pause)[1] is not None and time.time() < end:
                pass

    def change(self, line, start, end, new):
        self.version += 1
        place = {"start": {"line": line, "character": start}, "end": {"line": line, "character": end}}
        return self.pack(method="textDocument/didChange", params={"textDocument": {"uri": self.uri, "version": self.version}, "contentChanges": [{"range": place, "text": new}]})

    def start(self):
        root, path = self.root, self.root / "c/f0.tex"
        text, self.uri = path.read_text(), path.as_uri()
        self.ask("initialize", {"processId": None, "rootUri": root.as_uri(), "workspaceFolders": [{"uri": root.as_uri(), "name": "p"}], "capabilities": {"workspace": {"didChangeWatchedFiles": {"dynamicRegistration": True}}, "textDocument": {"publishDiagnostics": {}, "documentSymbol": {"hierarchicalDocumentSymbolSupport": True}, "completion": {"completionItem": {}, "completionList": {"itemDefaults": ["editRange", "insertTextFormat"]}}}}})
        self.tell("initialized", {})
        # Badness resolves names across files only once the main file is open.
        for opened in (root / "main.tex", path):
            self.tell("textDocument/didOpen", {"textDocument": {"uri": opened.as_uri(), "languageId": "latex", "version": 1, "text": opened.read_text()}})
        self.lines = text.split("\n")
        self.row = next(i for i, line in enumerate(self.lines) if line.startswith("See"))
        self.document = {"textDocument": {"uri": self.uri}}
        self.label = {**self.document, "position": {"line": self.row, "character": self.lines[self.row].index("{s:") + 2}}
        self.cite = {**self.document, "position": {"line": self.row, "character": self.lines[self.row].index("\\cite{k") + 7}}
        # Ready means that a name in another file resolves.
        while not self.ask("textDocument/definition", self.label)[1] and time.perf_counter() - self.started < 45:
            time.sleep(0.001)
        self.out["start ms"] = (time.perf_counter() - self.started) * 1000
        self.quiet(10, 0.5)
        self.out["start cpu"] = self.cpu()


def quarter(times):
    """The time that the fastest quarter stays within."""
    return statistics.quantiles(times, n=4, method="inclusive")[0] if len(times) > 1 else times[0]


def typing(server):
    return server.ask("textDocument/definition", server.label, server.change(server.row - 3, 5, 5, "a"))


def relabel(server):
    column = server.lines[0].index("\\label{") + 7
    return server.ask("textDocument/definition", server.label, server.change(0, column, column + 1, "tu"[server.version % 2]))


OPERATIONS = {
    # An empty request shows what pipes and this script take.
    "nothing": lambda server: server.ask("nothing/atAll", {}),
    "type": typing,
    "label": relabel,
    "definition": lambda server: server.ask("textDocument/definition", server.label),
    "references": lambda server: server.ask("textDocument/references", {**server.label, "context": {"includeDeclaration": True}}),
    "complete": lambda server: server.ask("textDocument/completion", server.cite),
    "outline": lambda server: server.ask("textDocument/documentSymbol", server.document),
    "symbols": lambda server: server.ask("workspace/symbol", {"query": "s:7"}),
}


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("servers", nargs="+")
    args.add_argument("--shape", choices=SHAPES, default="project")
    args.add_argument("--rounds", type=int, default=40)
    args.add_argument("--turns", type=int, default=4)
    args.add_argument("--starts", type=int, default=5)
    args = args.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        roots = [pathlib.Path(folder).resolve() / f"p{index}" for index in range(len(args.servers))]
        for root in roots:
            root.mkdir()
            build(root, args.shape)
        servers, starts = [], []
        for turn in range(args.starts):
            for server in servers:
                server.stop()
            servers = []
            for binary, root in zip(args.servers, roots):
                servers.append(Server(binary, root))
                servers[-1].start()
            starts.append([dict(server.out) for server in servers])
        for index, server in enumerate(servers):
            times = [turn[index]["start ms"] for turn in starts]
            server.out["start ms"] = quarter(times)
            server.out["start cpu"] = statistics.median(turn[index]["start cpu"] for turn in starts)
        for name, step in OPERATIONS.items():
            times, spent = {server: [] for server in servers}, dict.fromkeys(servers, 0.0)
            for turn in range(args.turns):
                for server in servers:
                    # The first requests after a pause also measure waking up.
                    for _ in range(3):
                        step(server)
                    server.quiet(3)
                    before = server.cpu()
                    for _ in range(args.rounds // args.turns):
                        took, result = step(server)
                        times[server].append(took)
                        if name in ("type", "label"):
                            # Nobody types without pauses. Without this one, the
                            # work after an edit would count for the next edit.
                            server.quiet(0.15)
                    server.quiet(3)
                    spent[server] += server.cpu() - before
                    server.out[name + " found"] = len(result["items"] if isinstance(result, dict) and "items" in result else result or [])
            for server in servers:
                server.out[name + " ms"] = quarter(times[server])
                server.out[name + " cpu"] = spent[server] / len(times[server])
        for server in servers:
            server.quiet(3)
            before = server.cpu()
            time.sleep(2)
            server.out["idle cpu/s"] = (server.cpu() - before) / 2
            status = open(f"/proc/{server.process.pid}/status").read()
            server.out["rss MB"] = int(status.split("VmRSS:")[1].split()[0]) / 1024
            server.stop()
    print(f"{args.shape}, load {os.getloadavg()[0]:.0f} on {os.cpu_count()} cores")
    print(f"{'':18}" + "".join(f"{server.name:>13}" for server in servers) + f"{'ratio':>9}")
    for key in sorted(servers[0].out, key=lambda key: (["start", "nothing", "type", "label", "definition", "references", "complete", "outline", "symbols", "idle", "rss"].index(key.split()[0]), key.split()[1] == "found", key.split()[1] == "cpu")):
        row = [server.out[key] for server in servers]
        if key.endswith("found"):
            print(f"{key:18}" + "".join(f"{value:13}" for value in row))
            continue
        ratio = f"{min(row[1:]) / row[0]:8.1f}x" if len(row) > 1 and row[0] > 0.0005 and not key.startswith("idle") else ""
        print(f"{key:18}" + "".join(f"{value:13.3f}" for value in row) + ratio)


if __name__ == "__main__":
    main()
