//! `file:` addresses and paths.
use crate::project::normal;
use std::path::{Path, PathBuf};

pub fn to_uri(path: &Path) -> String {
    let mut uri = String::from("file://");
    let text = slashed(path);
    // `\\server\folder` has the name of a computer in front.
    if let Some(shared) = text.strip_prefix("//").filter(|_| cfg!(windows)) {
        return to_uri(Path::new(&format!("/{shared}"))).replacen("///", "//", 1);
    }
    if !text.starts_with('/') {
        uri.push('/');
    }
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// A path as it is shown and compared: with `/` on every system.
pub fn slashed(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.replace('\\', "/") } else { text.into_owned() }
}

/// The way from a folder to a path, with `/` on every system.
pub fn relative(base: &Path, path: &Path) -> String {
    let same = base.components().zip(path.components()).take_while(|(a, b)| a == b).count();
    let up = base.components().skip(same).map(|_| "..".to_owned());
    let down = path.components().skip(same).map(|part| part.as_os_str().to_string_lossy().into_owned());
    up.chain(down).collect::<Vec<_>>().join("/")
}

pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.find('/')?;
    let shared = cfg!(windows) && path > 0 && !rest.starts_with("localhost/");
    let shared = if shared { format!("//{rest}") } else { String::new() };
    let rest = if shared.is_empty() { &rest[path..] } else { &shared };
    let mut bytes = Vec::with_capacity(rest.len());
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let digits = [input.next()?, input.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    let drive = cfg!(windows) && path.len() > 2 && path.as_bytes()[2] == b':';
    Some(normal(Path::new(if drive { &path[1..] } else { &path })))
}
