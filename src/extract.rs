//! Slow work that runs on background threads: thumbnails, text in images,
//! and finding out whether copied text is really a list of files.

use std::{
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

const THUMBNAIL_SIZE: (u32, u32) = (480, 120);

/// Saves a small version of the image to `path`. Returns the original size.
pub fn save_thumbnail(data: &[u8], path: &Path) -> anyhow::Result<(u32, u32)> {
    let image = image::load_from_memory(data)?;
    let (max_width, max_height) = THUMBNAIL_SIZE;
    image.thumbnail(max_width, max_height).save(path)?;
    Ok((image.width(), image.height()))
}

/// Runs the `tesseract` command. Returns `None` if it isn't installed.
pub fn text_in_image(data: &[u8]) -> anyhow::Result<Option<String>> {
    let child = Command::new("tesseract")
        .args(["stdin", "stdout", "--psm", "3"])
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

/// File managers put copied files on the clipboard twice: as `text/uri-list`
/// and as plain text paths. `wl-paste --type text` only gives us the paths,
/// so this asks for the file list. Returns `None` if there isn't one.
pub fn copied_files() -> Option<Vec<u8>> {
    let types = Command::new("wl-paste").arg("--list-types").output().ok()?;
    let has_files = String::from_utf8_lossy(&types.stdout)
        .lines()
        .any(|mime| mime.trim() == "text/uri-list");

    if !has_files {
        return None;
    }

    let uris = Command::new("wl-paste")
        .args(["--no-newline", "--type", "text/uri-list"])
        .output()
        .ok()?;
    uris.status.success().then_some(uris.stdout)
}

/// Whether every line of the text looks like an absolute path.
pub fn looks_like_paths(data: &[u8]) -> bool {
    let text = String::from_utf8_lossy(data);
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    lines.peek().is_some() && lines.all(|line| line.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::looks_like_paths;

    #[test]
    fn detects_paths() {
        assert!(looks_like_paths(b"/home/me/cv.pdf"));
        assert!(looks_like_paths(b"/home/me/a.txt\n/home/me/b.txt\n"));
        assert!(!looks_like_paths(b"cd /home/me"));
        assert!(!looks_like_paths(b"/home/me/a.txt\nhello"));
        assert!(!looks_like_paths(b""));
    }
}
