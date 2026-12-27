//! Git decides what a pattern means, so it is asked. Windows cannot have some
//! of the names.
#![cfg(unix)]
use super::common::Folder;
use std::io::Write;
use std::process::{Command, Stdio};
use texls::exclude::Patterns;

#[test]
fn patterns_mean_what_they_mean_to_git() {
    let paths = [
        "a.tex",
        "b.tex",
        "build/a.tex",
        "build/b/a.tex",
        "x/build/a.tex",
        "x/y/a.tex",
        "x/y/z/a.tex",
        "x/a.tex",
        "ab.tex",
        "#a.tex",
        "!a.tex",
        "a b.tex",
        "end ",
        "[a].tex",
        "sub/doc/a.tex",
        "sub/doc/deep/b.tex",
        "doc/a.tex",
        "a-1.tex",
        "a-22.tex",
        "é.tex",
    ];
    let patterns = [
        "build",
        "build/",
        "/build",
        "/build/",
        "*.tex",
        "a?.tex",
        "a.tex\n!x/a.tex",
        "x/*\n!x/y",
        "**/y",
        "x/**",
        "x/**/a.tex",
        "\\#a.tex",
        "\\!a.tex",
        "# comment",
        "a b.tex  ",
        "end\\ ",
        "[ab].tex",
        "[!a].tex",
        "[^b].tex",
        "\\[a\\].tex",
        "sub/doc",
        "doc",
        "*/doc",
        "**/doc/a.tex",
        "a-[0-9].tex",
        "a-*",
        "x/y/*",
        "*\n!*/\n!*.tex",
        "/*\n!/x",
        "?.tex",
        "[]a].tex",
        "build/**\n!build/b/",
        "",
        "/",
        "x//a.tex",
        "[a-c]*",
        "**",
        "a**x",
    ];
    let folder = Folder::new("exclude", &paths.map(|path| (path, "")));
    let git = |arguments: &[&str], input: &str| {
        let mut command = Command::new("git");
        command.current_dir(&*folder).args(["-c", "core.quotepath=false", "-c", "core.excludesFile="]).args(arguments);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
        child.stdin.take()?.write_all(input.as_bytes()).ok()?;
        Some(String::from_utf8(child.wait_with_output().ok()?.stdout).unwrap())
    };
    if git(&["init", "-q"], "").is_none() {
        eprintln!("not checked: there is no git here");
        return;
    }
    let mut wrong = Vec::new();
    for lines in patterns {
        std::fs::write(folder.join(".gitignore"), lines).unwrap();
        let hidden = git(&["check-ignore", "-z", "--no-index", "--stdin"], &(paths.join("\0") + "\0")).unwrap();
        let mut ours = Patterns::default();
        ours.read(&folder);
        // Like the walk over a project, which does not enter a hidden folder.
        let hides = |path: &&str| {
            path.match_indices('/').any(|(end, _)| ours.hides(&folder.join(&path[..end]), true))
                || ours.hides(&folder.join(path), false)
        };
        let ours: Vec<&str> = paths.into_iter().filter(hides).collect();
        let git: Vec<&str> = hidden.split_terminator('\0').collect();
        if ours != git {
            wrong.push(format!("{lines:?}: {ours:?}, but git says {git:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
