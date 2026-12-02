use serde::{Deserialize, Serialize};

/// How much text of an entry is kept for showing and searching.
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
    /// The text that's shown and searched: the copied text, the file names,
    /// or for images their size plus any text found in them.
    #[serde(alias = "preview")]
    pub text: String,
    pub copied_at: u64,
    /// For images: whether `text` already includes the text found in the image.
    #[serde(default)]
    pub text_recognized: bool,
    #[serde(default)]
    pub pinned: bool,
}

pub fn detect(data: &[u8]) -> Option<(Kind, &'static str)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((Kind::Image, "image/png"));
    }

    if data.starts_with(b"\xff\xd8\xff") {
        return Some((Kind::Image, "image/jpeg"));
    }

    let text = std::str::from_utf8(data).ok()?;
    if text.trim().is_empty() {
        return None;
    }

    if non_empty_lines(text).all(|line| line.starts_with("file://")) {
        Some((Kind::Files, "text/uri-list"))
    } else {
        Some((Kind::Text, "text/plain;charset=utf-8"))
    }
}

/// Puts the text on one line and shortens it.
pub fn clean_text(text: &str) -> String {
    let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Cut by characters: cutting a &str inside a multi-byte character panics.
    words.chars().take(MAX_TEXT_LENGTH).collect()
}

pub fn file_names(uri_list: &str) -> String {
    non_empty_lines(uri_list)
        .map(file_name)
        .collect::<Vec<_>>()
        .join(", ")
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
    fn reads_old_history_files() {
        let json = r#"{"hash":"a","kind":"text","mime":"text/plain","preview":"hi","copied_at":0}"#;
        let entry: Entry = serde_json::from_str(json).unwrap();
        assert_eq!(entry.text, "hi");
        assert!(!entry.text_recognized);
    }
}
