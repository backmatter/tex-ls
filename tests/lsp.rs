//! One session against the real binary, as an editor would run it.
mod common;

use common::Folder;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Client {
    child: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    folder: Folder,
    shown: std::collections::BTreeMap<String, Vec<String>>,
    next: u32,
}

fn receive(output: &mut impl BufRead) -> Value {
    let mut length = 0;
    loop {
        let mut line = String::new();
        assert!(output.read_line(&mut line).unwrap() > 0, "the server ended");
        match line.trim_end().strip_prefix("Content-Length: ") {
            Some(value) => length = value.parse().unwrap(),
            None if line.trim_end().is_empty() => break,
            None => panic!("header {line}"),
        }
    }
    let mut body = vec![0; length];
    output.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).expect("valid JSON")
}

impl Client {
    fn new(name: &str, files: &[(&str, &str)], capabilities: Value) -> Self {
        Self::with(name, files, capabilities, Value::Null)
    }

    fn with(name: &str, files: &[(&str, &str)], capabilities: Value, options: Value) -> Self {
        let folder = Folder::new(name, files);
        let mut command = Command::new(env!("CARGO_BIN_EXE_tex-ls"));
        command.env("TEX_LS_IPC_DIR", folder.join("ipc"));
        Self::start(folder, command, capabilities, options)
    }

    fn start(folder: Folder, mut command: Command, capabilities: Value, options: Value) -> Self {
        // Without a TeX installation the result is the same on every machine.
        command.arg("lsp").env("PATH", "").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let (sender, messages) = channel();
        std::thread::spawn(move || while sender.send(receive(&mut output)).is_ok() {});
        let mut client = Self { child, input, messages, folder, shown: Default::default(), next: 0 };
        let root = client.uri("");
        client
            .ask(
                "initialize",
                json!({"processId": null, "rootUri": root, "capabilities": capabilities, "initializationOptions": options}),
            )
            .unwrap();
        client.tell("initialized", json!({}));
        client
    }

    fn uri(&self, path: &str) -> String {
        texls::uri::to_uri(&self.folder.join(path)).trim_end_matches('/').to_owned()
    }

    fn send(&mut self, mut message: Value) {
        message["jsonrpc"] = "2.0".into();
        let body = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.input.flush().unwrap();
    }

    fn tell(&mut self, method: &str, params: Value) {
        self.send(json!({"method": method, "params": params}));
    }

    fn read(&mut self) -> Value {
        let message = self.messages.recv_timeout(Duration::from_secs(5));
        let message = message.unwrap_or_else(|_| panic!("nothing more after {:?}", self.shown));
        if message["method"] == "textDocument/publishDiagnostics" {
            let params = &message["params"];
            let items = params["diagnostics"].as_array().unwrap().iter();
            let found = items
                .map(|item| format!("{} {}", item["range"]["start"]["line"], item["message"].as_str().unwrap()))
                .collect();
            let name = params["uri"].as_str().unwrap().rsplit('/').next().unwrap();
            let before = self.shown.insert(name.to_owned(), found);
            assert_ne!(before.as_ref(), self.shown.get(name), "the same report twice");
        }
        message
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, Value> {
        self.next += 1;
        self.send(json!({"id": self.next, "method": method, "params": params}));
        loop {
            let mut message = self.read();
            if message["id"] == self.next {
                return if message["error"].is_null() {
                    Ok(message["result"].take())
                } else {
                    Err(message["error"].take())
                };
            }
        }
    }

    fn at(&self, path: &str, line: u32, character: u32) -> Value {
        json!({"textDocument": {"uri": self.uri(path)}, "position": {"line": line, "character": character}})
    }

    fn wait(&mut self, file: &str, expected: &[&str]) {
        for _ in 0..20 {
            if self.shown.get(file).is_some_and(|found| found == expected) {
                return;
            }
            self.read();
        }
        panic!("{file}: {:?}", self.shown);
    }

    fn change(&mut self, path: &str, version: i32, range: [u32; 4], text: &str) {
        let range = json!({"start": {"line": range[0], "character": range[1]}, "end": {"line": range[2], "character": range[3]}});
        let uri = self.uri(path);
        self.tell("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"range": range, "text": text}]}));
    }

    fn open(&mut self, path: &str, text: &str) {
        let uri = self.uri(path);
        self.tell(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "latex", "version": 1, "text": text}}),
        );
    }

    fn close(mut self) {
        self.ask("shutdown", Value::Null).unwrap();
        self.tell("exit", Value::Null);
        assert!(self.child.wait().unwrap().success());
    }
}

/// Windows deletes no folder that the server still uses.
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_file_opened_without_a_project_brings_its_document() {
    let folder = Folder::new("alone", FILES);
    let mut alone = Client::new("alone-home", &[], json!({}));
    let uri = texls::uri::to_uri(&folder.join("c/a.tex"));
    alone.tell("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": "latex", "version": 1, "text": FILES[1].1.replace("s:b", "s:c")}}));
    alone.wait("a.tex", &["1 there is no label `s:c`"]);
    alone.close();
}

#[test]
fn settings_of_a_file_outside_of_the_folders_can_change() {
    let mut client = Client::new("outside-home", &[("other.tex", "")], json!({}));
    let folder = Folder::new("outside", &[("tex-ls.toml", "")]);
    let settings = folder.join("tex-ls.toml");
    let text = "\\documentclass{article}\\begin{document}\n\\ref{x}\\end{document}\n";
    let uri = texls::uri::to_uri(&folder.join("a.tex"));
    client.tell(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "latex", "version": 1, "text": text}}),
    );
    client.wait("a.tex", &["1 there is no label `x`"]);
    std::fs::write(&settings, "[lint]\nignore = [\"undefined-reference\"]\n").unwrap();
    let change = json!({"uri": texls::uri::to_uri(&settings), "type": 2});
    client.tell("workspace/didChangeWatchedFiles", json!({"changes": [change]}));
    client.wait("a.tex", &[]);
    client.close();
}

const FILES: &[(&str, &str)] = &[
    (
        "main.tex",
        "\\documentclass{article}\n\\newcommand{\\norm}[1]{|#1|}\n\\begin{document}\n\\input{c/a}\n\\input{c/b}\n\\bibliography{refs}\n\\end{document}\n",
    ),
    ("c/a.tex", "\\section{Ä 𝒳}\\label{s:a}\nSee~\\ref{s:b}, \\cite{knuth} and $\\norm{x}$.\n"),
    ("c/b.tex", "\\section{B}\\label{s:b}\n"),
    ("refs.bib", "@book{knuth,\n  author = {Donald \\\"Knuth},\n  title = {The {TeXbook}},\n  year = 1984\n}\n"),
];

#[test]
fn a_session_answers_and_reports_files_that_are_not_open() {
    let mut client = Client::new("session", FILES, json!({"textDocument": {"definition": {"linkSupport": true}}}));
    let (a, b) = (client.uri("c/a.tex"), client.uri("c/b.tex"));
    client.open("c/b.tex", FILES[2].1);

    let found = client.ask("textDocument/definition", client.at("c/a.tex", 1, 11)).unwrap();
    assert_eq!(found[0]["targetUri"], b.as_str());
    assert_eq!(found[0]["targetSelectionRange"]["start"], json!({"line": 0, "character": 18}));
    let all = json!({"includeDeclaration": true});
    let mut params = client.at("c/b.tex", 0, 19);
    params["context"] = all;
    assert_eq!(client.ask("textDocument/references", params).unwrap().as_array().unwrap().len(), 2);
    let hover = client.ask("textDocument/hover", client.at("c/a.tex", 1, 22)).unwrap();
    assert_eq!(hover["contents"]["value"], "`knuth` — Donald K\u{308}nuth · The TeXbook · 1984");
    let outline = client.ask("textDocument/documentSymbol", json!({"textDocument": {"uri": a}})).unwrap();
    assert_eq!(outline[0]["name"], "Ä 𝒳");
    assert_eq!(outline[0]["children"][0]["selectionRange"]["start"]["character"], 21, "UTF-16 columns");
    let symbols = client.ask("workspace/symbol", json!({"query": "norm"})).unwrap();
    assert_eq!(symbols[0]["name"], "\\norm");
    let links =
        client.ask("textDocument/documentLink", json!({"textDocument": {"uri": client.uri("main.tex")}})).unwrap();
    assert_eq!(links.as_array().unwrap().len(), 3);

    // Nothing but b.tex is open, and the breakage is in a.tex.
    client.change("c/b.tex", 2, [0, 18, 0, 21], "s:bee");
    client.wait("a.tex", &["1 there is no label `s:b`"]);
    client.change("c/b.tex", 3, [0, 18, 0, 23], "sec:intro");
    client.change("c/b.tex", 4, [1, 0, 1, 0], "\\ref{sec:intor}\n");
    client.wait("b.tex", &["1 there is no label `sec:intor`\ndid you mean `sec:intro`?"]);
    let range = json!({"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 9}});
    let actions = client
        .ask(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": b}, "range": range, "context": {"diagnostics": []}}),
        )
        .unwrap();
    assert_eq!(actions[0]["edit"]["changes"][&b][0]["newText"], "sec:intro");

    let mut params = client.at("c/b.tex", 0, 19);
    params["newName"] = "s:b".into();
    let edit = client.ask("textDocument/rename", params.clone()).unwrap();
    assert_eq!(edit["changes"].as_object().unwrap().len(), 1);
    params["newName"] = "s:a".into();
    assert!(
        client.ask("textDocument/rename", params).unwrap_err()["message"].as_str().unwrap().contains("already defined")
    );
    assert_eq!(client.ask("textDocument/unheardOf", json!({})).unwrap_err()["code"], -32601);

    // The unsaved text goes away with the editor's window.
    client.tell("textDocument/didClose", json!({"textDocument": {"uri": b}}));
    client.wait("a.tex", &[]);
    client.close();
}

#[test]
fn a_client_without_file_events_still_sees_changes_on_disk() {
    let files = [FILES, &[(".gitignore", "made/\n"), ("c/made/old.tex", "\\section{Old}\n")]].concat();
    let mut client = Client::new("disk", &files, json!({}));
    let query = client.at("c/a.tex", 1, 11);
    assert_eq!(client.ask("textDocument/definition", query.clone()).unwrap().as_array().unwrap().len(), 1);
    std::fs::remove_file(client.folder.join("c/b.tex")).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(client.ask("textDocument/definition", query).unwrap(), json!([]));
    client.wait("main.tex", &["4 there is no file `c/b`"]);
    let hidden = client.ask("workspace/symbol", json!({"query": "Old"})).unwrap();
    assert_eq!(hidden, json!([]), "the folder that changed has one that is left out");
    client.close();
}

#[test]
fn settings_and_folders_can_change_while_it_runs() {
    let files = &[
        (
            "one/main.tex",
            "\\documentclass{article}\\begin{document}\n\\section{One}\n\\begin{itemize}\\item a\\end{itemize}\n\\end{document}\n",
        ),
        ("one/tex-ls.toml", "[format]\nline-width = \"a\"\n"),
        ("two/other.tex", "\\section{Two}\n"),
    ];
    let mut client = Client::new("settings", files, json!({}));
    client.wait("tex-ls.toml", &["1 expected a number from 1 to 1000"]);
    let main = json!({"textDocument": {"uri": client.uri("one/main.tex")}});
    let children = |outline: &Value| outline[0]["children"].as_array().unwrap().len();
    let outline = client.ask("textDocument/documentSymbol", main.clone()).unwrap();
    assert_eq!((outline[0]["name"].as_str(), children(&outline)), (Some("One"), 0));
    client.tell("workspace/didChangeConfiguration", json!({"settings": {"tex-ls": {"outline": {"items": true}}}}));
    assert_eq!(children(&client.ask("textDocument/documentSymbol", main).unwrap()), 1);

    let found = |client: &mut Client| {
        client.ask("workspace/symbol", json!({"query": "Two"})).unwrap().as_array().unwrap().len()
    };
    assert_eq!(found(&mut client), 1);
    let folder = |name: &str| json!({"uri": client.uri(name), "name": name});
    let (all, two) = (json!([{"uri": client.uri(""), "name": "all"}]), folder("two"));
    client.tell("workspace/didChangeWorkspaceFolders", json!({"event": {"added": [folder("one")], "removed": all}}));
    assert_eq!(found(&mut client), 0);
    client.tell("workspace/didChangeWorkspaceFolders", json!({"event": {"added": [two], "removed": []}}));
    assert_eq!(found(&mut client), 1);

    let seen = client
        .ask(
            "workspace/executeCommand",
            json!({"command": "tex-ls.inspectProject", "arguments": [{"uri": client.uri("one/main.tex")}]}),
        )
        .unwrap();
    assert!(seen["settings"].as_str().unwrap().ends_with("one/tex-ls.toml"));
    assert_eq!(seen["documents"][0]["files"].as_array().unwrap().len(), 1);
    client.close();
}

#[test]
fn results_of_tex_are_read_from_disk() {
    let mut client = Client::new("build", FILES, json!({}));
    client.open("c/a.tex", FILES[1].1);
    let query = json!({"textDocument": {"uri": client.uri("c/a.tex")}, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 9, "character": 0}}});
    assert_eq!(client.ask("textDocument/inlayHint", query.clone()).unwrap(), json!([]));
    std::fs::write(client.folder.join("main.aux"), "\\relax\n\\@input{c/b.aux}\n\\newlabel{s:a}{{1}{1}}\n").unwrap();
    std::fs::write(client.folder.join("c/b.aux"), "\\newlabel{s:b}{{2}{3}}\n").unwrap();
    std::fs::write(
        client.folder.join("main.log"),
        "This is pdfTeX\n(./main.tex (./c/a.tex\n\nLaTeX Warning: Something odd on input line 2.\n\n))\n",
    )
    .unwrap();
    client.tell("textDocument/didSave", json!({"textDocument": {"uri": client.uri("c/a.tex")}}));
    client.wait("a.tex", &["1 Something odd"]);
    let hints = client.ask("textDocument/inlayHint", query).unwrap();
    let shown: Vec<_> = hints.as_array().unwrap().iter().map(|hint| hint["label"].as_str().unwrap()).collect();
    assert_eq!(shown, ["1", "2"]);
    // Lines have moved since TeX saw them.
    client.change("c/a.tex", 2, [0, 0, 0, 0], "\n");
    client.wait("a.tex", &[]);
    client.close();
}

#[cfg(unix)]
#[test]
fn a_viewer_and_the_editor_find_each_other() {
    let viewer = json!({"forwardSearch": {"executable": "/bin/sh", "args": ["-c", "\"echo $0 $1 $2 > $2.seen\"", "%l", "%f", "%p"]}});
    let client = json!({"window": {"showDocument": {"support": true}}});
    let mut client = Client::with("viewer", FILES, client, viewer);
    let ask = json!({"command": "tex-ls.forwardSearch", "arguments": [{"uri": client.uri("c/a.tex"), "position": {"line": 1, "character": 0}}]});
    assert_eq!(client.ask("workspace/executeCommand", ask.clone()).unwrap()["outcome"], "missingPdf");
    let pdf = client.folder.join("main.pdf");
    std::fs::write(&pdf, "").unwrap();
    assert_eq!(client.ask("workspace/executeCommand", ask).unwrap()["outcome"], "launched");
    let seen = client.folder.join("main.pdf.seen");
    let text = (0..50).find_map(|_| {
        std::thread::sleep(Duration::from_millis(20));
        std::fs::read_to_string(&seen).ok().filter(|text| text.ends_with('\n'))
    });
    let source = client.folder.join("c/a.tex");
    assert_eq!(text.unwrap(), format!("2 {} {}\n", source.display(), pdf.display()));

    let meeting = client.folder.join("ipc");
    let inverse = |file: &std::path::Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_tex-ls"));
        command.args(["inverse-search", "--line1", "2", "--input"]).arg(file).env("TEX_LS_IPC_DIR", &meeting);
        command.stderr(Stdio::null()).status().unwrap().success()
    };
    assert!(inverse(&source));
    let asked = loop {
        let message = client.read();
        if message["method"] == "window/showDocument" {
            break message;
        }
    };
    assert_eq!(asked["params"]["uri"], client.uri("c/a.tex").as_str());
    assert_eq!(asked["params"]["selection"]["start"]["line"], 1);
    // The same folder by another name, and a file of somebody else.
    let link = client.folder.with_extension("link");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&*client.folder, &link).unwrap();
    assert!(inverse(&link.join("c/a.tex")));
    std::fs::remove_file(&link).unwrap();
    let other = client.folder.with_extension("tex");
    std::fs::write(&other, "").unwrap();
    assert!(!inverse(&other));
    std::fs::remove_file(&other).unwrap();
    client.close();
}

/// Everybody can write into the folder for temporary files.
#[cfg(unix)]
#[test]
fn an_address_is_not_left_where_a_link_leads() {
    let left = |is_link: bool| {
        let folder = Folder::new("address", &[]);
        let place = folder.join("tex-ls-me");
        if is_link {
            std::fs::create_dir(folder.join("other")).unwrap();
            std::os::unix::fs::symlink(folder.join("other"), &place).unwrap();
        }
        let mut command = Command::new(env!("CARGO_BIN_EXE_tex-ls"));
        command.env("TMPDIR", &*folder).env("USER", "me").env_remove("XDG_RUNTIME_DIR").env_remove("TEX_LS_IPC_DIR");
        let client = json!({"window": {"showDocument": {"support": true}}});
        let mut client = Client::start(folder, command, client, Value::Null);
        client.ask("workspace/symbol", json!({"query": ""})).unwrap();
        let files = std::fs::read_dir(place).unwrap().count();
        client.close();
        files
    };
    assert_eq!((left(false), left(true)), (1, 0));
}

#[test]
fn folders_of_one_window_have_their_own_settings() {
    let words = "one two three four five six seven eight nine ten\n";
    let files = &[("a/main.tex", words), ("b/main.tex", words), ("b/tex-ls.toml", "[build]\nroot = \"main.tex\"\n")];
    let client = json!({"workspace": {"configuration": true}});
    let mut client = Client::with("scopes", files, client, json!({"lineWidth": 200}));
    let folders: Vec<Value> = ["a", "b"].iter().map(|name| json!({"uri": client.uri(name), "name": name})).collect();
    let all = json!([{"uri": client.uri(""), "name": "all"}]);
    client.tell("workspace/didChangeWorkspaceFolders", json!({"event": {"added": folders, "removed": all}}));
    let asked = loop {
        let message = client.read();
        if message["method"] == "workspace/configuration" {
            break message;
        }
    };
    assert_eq!(asked["params"]["items"][1]["scopeUri"], client.uri("a").as_str());
    client.send(json!({"id": asked["id"], "result": [{"lineWidth": 200}, {"lineWidth": 20}, {"lineWidth": 30}]}));
    let mut lines = |path: &str| {
        let params =
            json!({"textDocument": {"uri": client.uri(path)}, "options": {"tabSize": 2, "insertSpaces": true}});
        client.ask("textDocument/formatting", params).unwrap().as_array().unwrap().len() + 1
    };
    assert_eq!((lines("a/main.tex"), lines("b/main.tex")), (3, 2));
    client.close();
}

#[test]
fn a_hint_in_the_file_names_its_document() {
    let files = &[
        (
            "paper/main.tex",
            "\\documentclass{article}\\begin{document}\\input{../shared/text/part}\\label{x}\\end{document}\n",
        ),
        ("shared/text/part.tex", "% !TeX root = ../../paper/main\n\\ref{x}\\ref{y}\n"),
    ];
    let folder = Folder::new("hint", files);
    let mut client = Client::new("hint-home", &[("other.tex", "")], json!({}));
    let uri = texls::uri::to_uri(&folder.join("shared/text/part.tex"));
    client.tell(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "latex", "version": 1, "text": files[1].1}}),
    );
    client.wait("part.tex", &["1 there is no label `y`"]);
    client.close();
}

#[test]
fn an_editor_learns_what_changes_in_files_it_did_not_touch() {
    let files = &[
        (
            "main.tex",
            "\\documentclass{article}\n\\input{own}\n\\begin{document}\n\\input{made/a}\\see{x}\n\\end{document}\n",
        ),
        ("own.tex", "\\newcommand{\\see}[1]{#1}\n"),
        ("made/a.tex", "\\ref{nowhere}\n"),
        ("tex-ls.toml", "exclude = [\"made\"]\n"),
    ];
    let mut client = Client::new("others", files, json!({"workspace": {"semanticTokens": {"refreshSupport": true}}}));
    client.open("main.tex", files[0].1);
    client.wait("main.tex", &[]);
    client.open("own.tex", files[1].1);
    // Now `\see` is a reference in the other file.
    client.change("own.tex", 2, [0, 21, 0, 23], "\\ref{#1}");
    while client.read()["method"] != "workspace/semanticTokens/refresh" {}
    client.wait("main.tex", &["3 there is no label `x`"]);
    // The settings leave this one out, so it is only reported while it is open.
    assert!(!client.shown.contains_key("a.tex"));
    client.open("made/a.tex", files[2].1);
    client.wait("a.tex", &["0 there is no label `nowhere`"]);
    let uri = client.uri("made/a.tex");
    client.tell("textDocument/didClose", json!({"textDocument": {"uri": uri}}));
    client.wait("a.tex", &[]);
    client.close();
}
