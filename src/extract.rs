use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

use crate::{
    entry::{self, Kind},
    export,
};

const THUMBNAIL_SIZE: (u32, u32) = (480, 120);

pub struct Copied {
    pub kind: Kind,
    pub mime: &'static str,
    pub hash: String,
    pub data: Vec<u8>,
}

/// Works out what was copied. `None` for copies that shouldn't be saved.
pub fn inspect(data: Vec<u8>, export_dir: &Path) -> Option<Copied> {
    let is_image = matches!(entry::detect(&data), Some((Kind::Image, _)));
    let data = if is_image { data } else { resolve(data)? };

    let (kind, mime) = entry::detect(&data)?;
    if kind == Kind::Files && export::is_ours(&data, export_dir) {
        return None;
    }

    let hash = entry::hash(kind, &data);

    Some(Copied {
        kind,
        mime,
        hash,
        data,
    })
}

/// Puts the data back on the clipboard. `wl-copy` serves it from its own process,
/// so big copies can't block recopy, and the clipboard survives quitting recopy.
pub fn copy(mime: Option<&str>, data: &[u8]) -> anyhow::Result<()> {
    let mut command = Command::new("wl-copy");
    if let Some(mime) = mime {
        command.args(["--type", mime]);
    }

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(data)?;
    }

    let status = child.wait()?;
    anyhow::ensure!(status.success(), "wl-copy failed: {status}");

    Ok(())
}

/// `wl-paste --type text` hands us only one text format, sometimes the wrong one.
fn resolve(data: Vec<u8>) -> Option<Vec<u8>> {
    if looks_like_paths(&data) {
        // file managers offer copied files both as plain paths and as a uri list
        return Some(clipboard("text/uri-list").unwrap_or(data));
    }

    if looks_like_html(&data) && clipboard_types().iter().any(|t| t.starts_with("image/")) {
        // an image copied in a browser, the image watcher saves the image itself
        return None;
    }

    Some(data)
}

pub fn save_thumbnail(data: &[u8], path: &Path) -> anyhow::Result<(u32, u32)> {
    let image = image::load_from_memory(data)?;
    let (max_width, max_height) = THUMBNAIL_SIZE;

    image.thumbnail(max_width, max_height).save(path)?;

    Ok((image.width(), image.height()))
}

/// `None` if tesseract isn't installed.
pub fn text_in_image(data: &[u8]) -> anyhow::Result<Option<String>> {
    let child = Command::new("tesseract")
        .args(["stdin", "stdout", "--psm", "3"])
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();

    let mut child = match child {
        Ok(child) => child,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(data)?;
    }

    let output = child.wait_with_output()?;
    Ok(Some(String::from_utf8_lossy(&output.stdout).into_owned()))
}

fn clipboard_types() -> Vec<String> {
    wl_paste(&["--list-types"])
        .map(|types| {
            String::from_utf8_lossy(&types)
                .lines()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn clipboard(mime: &str) -> Option<Vec<u8>> {
    if clipboard_types().iter().any(|t| t == mime) {
        wl_paste(&["--no-newline", "--type", mime])
    } else {
        None
    }
}

/// With a timeout, the app that owns the clipboard could otherwise block this forever.
fn wl_paste(args: &[&str]) -> Option<Vec<u8>> {
    let output = Command::new("timeout")
        .args(["2", "wl-paste"])
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;

    output.status.success().then_some(output.stdout)
}

fn looks_like_paths(data: &[u8]) -> bool {
    let text = String::from_utf8_lossy(data);
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();

    lines.peek().is_some() && lines.all(|line| line.starts_with('/'))
}

fn looks_like_html(data: &[u8]) -> bool {
    data.trim_ascii_start().starts_with(b"<")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_paths() {
        assert!(looks_like_paths(b"/home/me/cv.pdf"));
        assert!(looks_like_paths(b"/home/me/a.txt\n/home/me/b.txt\n"));
        assert!(!looks_like_paths(b"cd /home/me"));
        assert!(!looks_like_paths(b"/home/me/a.txt\nhello"));
        assert!(!looks_like_paths(b""));
    }

    #[test]
    fn detects_html() {
        assert!(looks_like_html(b"<img src=\"a.png\">"));
        assert!(looks_like_html(b"\n  <meta charset=\"utf-8\"><img>"));
        assert!(!looks_like_html(b"a < b"));
    }
}
