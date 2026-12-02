use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_TEXT_LENGTH: usize = 1000;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Text,
    Image,
    Files,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub hash: String,
    pub kind: Kind,
    pub mime: String,
    #[serde(alias = "preview")]
    pub text: String,
    pub copied_at: u64,
    #[serde(default)]
    pub pinned: bool,
    /// `None` until the image was read.
    #[serde(default)]
    pub image_text: Option<String>,
}

pub fn detect(data: &[u8]) -> Option<(Kind, &'static str)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((Kind::Image, "image/png"));
    }

    if data.starts_with(b"\xff\xd8\xff") {
        return Some((Kind::Image, "image/jpeg"));
    }

    let text = std::str::from_utf8(data).ok()?;

    // real text never has NUL bytes, UTF-16 text does
    if text.trim().is_empty() || text.contains('\0') {
        return None;
    }

    if non_empty_lines(text).all(|line| line.starts_with("file://")) {
        Some((Kind::Files, "text/uri-list"))
    } else {
        Some((Kind::Text, "text/plain;charset=utf-8"))
    }
}

/// Copying a line with or without its newline gives the same entry.
pub fn hash(kind: Kind, data: &[u8]) -> String {
    let data = if kind == Kind::Image {
        data
    } else {
        data.trim_ascii()
    };

    blake3::hash(data).to_string()
}

pub fn clean_text(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");

    // by characters, slicing a &str inside a multi-byte character panics
    words.chars().take(MAX_TEXT_LENGTH).collect()
}

pub fn file_names(uri_list: &str) -> String {
    non_empty_lines(uri_list)
        .map(file_name)
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// `now`, `5m`, `3h`, `2d`, `6w`
pub fn age(copied_at: u64, now: u64) -> String {
    let seconds = now.saturating_sub(copied_at);
    let (minute, hour, day, week) = (60, 60 * 60, 24 * 60 * 60, 7 * 24 * 60 * 60);

    match seconds {
        s if s < minute => "now".to_owned(),
        s if s < hour => format!("{}m", s / minute),
        s if s < day => format!("{}h", s / hour),
        s if s < week => format!("{}d", s / day),
        s => format!("{}w", s / week),
    }
}

fn non_empty_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty())
}

fn file_name(uri: &str) -> String {
    let path = uri.trim_start_matches("file://");
    let name = path
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path);

    percent_decode(name)
}

/// `My%20File.txt` -> `My File.txt`
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());

    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            decoded.push(byte);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }

    String::from_utf8_lossy(&decoded).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind_of(data: &[u8]) -> Option<Kind> {
        detect(data).map(|(kind, _)| kind)
    }

    #[test]
    fn detects_images() {
        assert_eq!(
            detect(b"\x89PNG\r\n\x1a\n..."),
            Some((Kind::Image, "image/png"))
        );
        assert_eq!(
            detect(b"\xff\xd8\xff\xe0..."),
            Some((Kind::Image, "image/jpeg"))
        );
    }

    #[test]
    fn detects_text_and_files() {
        assert_eq!(kind_of(b"hello"), Some(Kind::Text));
        assert_eq!(
            kind_of(b"file:///a.txt\nfile:///b.txt\n"),
            Some(Kind::Files)
        );
        assert_eq!(kind_of(b"file:///a.txt\nnot a uri"), Some(Kind::Text));
    }

    #[test]
    fn ignores_empty_and_binary() {
        assert_eq!(kind_of(b"  \n\t"), None);
        assert_eq!(kind_of(b"\xff\xfe\x00..."), None);
    }

    #[test]
    fn ignores_utf16_text() {
        assert_eq!(kind_of(b"h\0t\0t\0p\0s\0:\0/\0/\0"), None);
    }

    #[test]
    fn hash_ignores_whitespace_around_text() {
        assert_eq!(
            hash(Kind::Text, b"let a = 1;\n"),
            hash(Kind::Text, b"let a = 1;")
        );
        assert_ne!(hash(Kind::Text, b"a b"), hash(Kind::Text, b"ab"));
        assert_ne!(hash(Kind::Image, b"x\n"), hash(Kind::Image, b"x"));
    }

    #[test]
    fn clean_text_is_one_line() {
        assert_eq!(clean_text("  one\n\n two\tthree "), "one two three");
    }

    #[test]
    fn clean_text_is_cut_on_characters() {
        let long = "é".repeat(MAX_TEXT_LENGTH + 10);
        assert_eq!(clean_text(&long).chars().count(), MAX_TEXT_LENGTH);
    }

    #[test]
    fn shows_file_names() {
        let uris = "file:///home/me/My%20File.txt\nfile:///home/me/photos/\n";
        assert_eq!(file_names(uris), "My File.txt, photos");
    }

    #[test]
    fn shows_age() {
        let now = 10_000_000;

        assert_eq!(age(now, now), "now");
        assert_eq!(age(now - 59, now), "now");
        assert_eq!(age(now - 5 * 60, now), "5m");
        assert_eq!(age(now - 3 * 60 * 60, now), "3h");
        assert_eq!(age(now - 2 * 24 * 60 * 60, now), "2d");
        assert_eq!(age(now - 15 * 24 * 60 * 60, now), "2w");
        assert_eq!(age(now + 10, now), "now");
    }

    #[test]
    fn reads_old_history_files() {
        let json = r#"{"hash":"a","kind":"text","mime":"text/plain","preview":"hi","copied_at":0,"text_recognized":true}"#;
        let entry: Entry = serde_json::from_str(json).unwrap();

        assert_eq!(entry.text, "hi");
        assert!(!entry.pinned);
        assert_eq!(entry.image_text, None);
    }
}
