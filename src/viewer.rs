//! Between the source and the PDF. Forward search starts a viewer. Inverse
//! search is a viewer that starts `tex-ls inverse-search`, which finds the
//! server of the project and lets the editor show the line.
use crate::disk::variable;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(3);
/// Longer messages are not from a viewer.
const LONGEST: u64 = 1 << 16;

/// Puts source, PDF and line into an argument. One in quotes stays as it is.
fn fill(argument: &str, source: &str, pdf: &str, line: u32) -> String {
    if argument.len() > 1 && argument.starts_with('"') && argument.ends_with('"') {
        return argument[1..argument.len() - 1].to_owned();
    }
    let mut out = String::new();
    let mut rest = argument;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let line = line.to_string();
        let (new, length) = match rest.as_bytes().get(at + 1) {
            Some(b'f') => (source, 2),
            Some(b'p') => (pdf, 2),
            Some(b'l') => (line.as_str(), 2),
            Some(b'%') => ("%", 2),
            _ => ("%", 1),
        };
        out.push_str(new);
        rest = &rest[at + length..];
    }
    out + rest
}

/// Starts the viewer and does not wait for it.
pub fn show(program: &str, arguments: &[String], source: &Path, pdf: &Path, line: u32) -> std::io::Result<()> {
    let (source, pdf) = (source.to_string_lossy(), pdf.to_string_lossy());
    let arguments = arguments.iter().map(|argument| fill(argument, &source, &pdf, line));
    let mut command = Command::new(program);
    command.args(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn()?;
    // Somebody has to take note of its end.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// The folder where servers leave their addresses for this user.
fn meeting(own: Option<PathBuf>) -> std::io::Result<PathBuf> {
    let place = own.or_else(|| variable("TEX_LS_IPC_DIR"));
    if let Some(place) = place.or_else(|| Some(variable("XDG_RUNTIME_DIR")?.join("tex-ls"))) {
        create(&place)?;
        return Ok(place);
    }
    let user = variable("USER").or_else(|| variable("USERNAME")).unwrap_or_default();
    let user = user.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let place = std::env::temp_dir().join(format!("tex-ls-{user}"));
    create(&place)?;
    // Everybody can write there, so somebody else may have made it. Only the
    // owner of a folder can change who may read it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !std::fs::symlink_metadata(&place)?.is_dir() {
            return Err(std::io::ErrorKind::NotADirectory.into());
        }
        std::fs::set_permissions(&place, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(place)
}

fn create(folder: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.recursive(true).create(folder)
}

/// A word that only somebody who may read our files can know.
fn secret() -> String {
    let part = |number| {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u32(std::process::id() + number);
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(0), part(1))
}

/// The address of this server, which goes away with it.
pub struct Meeting(PathBuf);

impl Drop for Meeting {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Writes a file that only this user can read.
fn private(file: &Path, text: &str) -> std::io::Result<()> {
    // An earlier process with the same number did not end properly.
    let _ = std::fs::remove_file(file);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

/// Waits for viewers. `show` gets the file, the line and the column, counted
/// from zero, and says whether the editor can show it.
pub fn listen(
    own: Option<PathBuf>,
    roots: &[PathBuf],
    show: impl Fn(&Path, u32, u32) -> bool + Send + 'static,
) -> std::io::Result<Meeting> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    let secret = secret();
    let file = meeting(own)?.join(format!("{}.server", std::process::id()));
    let mut text = format!("{port} {secret}\n");
    for root in roots {
        text.push_str(&root.to_string_lossy());
        text.push('\n');
    }
    private(&file, &text)?;
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // With too many files open, the next try would fail at once.
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let _ = stream.set_read_timeout(Some(PATIENCE));
            let _ = stream.set_write_timeout(Some(PATIENCE));
            let mut lines = BufReader::new((&stream).take(LONGEST)).lines();
            let mut next = || lines.next().and_then(Result::ok);
            let (word, path, place) = (next(), next(), next());
            let mut place = place.iter().flat_map(|place| place.split(' ')).map_while(|part| part.parse().ok());
            if word.as_deref() == Some(&secret) {
                let shown = path
                    .zip(place.next())
                    .is_some_and(|(path, line)| show(Path::new(&path), line, place.next().unwrap_or(0)));
                let _ = (&stream).write_all(if shown { b"ok\n" } else { b"no\n" });
            }
        }
    });
    Ok(Meeting(file))
}

/// Asks the server whose project contains a file to show a line of it.
pub fn find(own: Option<PathBuf>, source: &Path, line: u32, column: u32) -> Result<(), String> {
    let mut servers = Vec::new();
    for entry in meeting(own).and_then(std::fs::read_dir).into_iter().flatten().flatten() {
        if entry.path().extension().is_none_or(|ending| ending != "server") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        let mut lines = text.lines();
        let address = lines.next().and_then(|line| line.split_once(' '));
        let Some((Ok(port), secret)) = address.map(|(port, secret)| (port.parse::<u16>(), secret.to_owned())) else {
            continue;
        };
        let inside = lines.filter(|root| source.starts_with(root)).map(str::len).max();
        servers.push((inside.unwrap_or(0), port, secret, entry.path()));
    }
    servers.sort_unstable_by(|a, b| b.cmp(a));
    for (_, port, secret, file) in servers {
        let Ok(mut stream) = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), PATIENCE) else {
            // Its server did not end properly.
            let _ = std::fs::remove_file(file);
            continue;
        };
        let _ = stream.set_read_timeout(Some(PATIENCE));
        let message = format!("{secret}\n{}\n{line} {column}\n", source.display());
        let mut answer = String::new();
        if stream.write_all(message.as_bytes()).is_ok()
            && stream.read_to_string(&mut answer).is_ok()
            && answer.trim() == "ok"
        {
            return Ok(());
        }
    }
    Err(format!("no editor with a tex-ls server shows {}", source.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_get_their_values() {
        let shown = |argument| fill(argument, "/a b.tex", "/a.pdf", 7);
        assert_eq!(shown("%l:1:%f"), "7:1:/a b.tex");
        assert_eq!(shown("%p#src:%l%f"), "/a.pdf#src:7/a b.tex");
        assert_eq!(shown("%%f 100%"), "%f 100%");
        assert_eq!(shown("\"code -g %f:%l\""), "code -g %f:%l");
    }
}
