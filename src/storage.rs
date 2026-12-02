use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::Context;
use directories::ProjectDirs;

use crate::entry::{Entry, Kind};

/// Pinned entries don't count towards this.
const MAX_ENTRIES: usize = 300;

/// Pinned entries first, then the rest, newest first.
/// The data of each entry is in `blobs/<hash>`, image thumbnails in `thumbnails/<hash>.png`.
pub struct History {
    dir: PathBuf,
    export_dir: PathBuf,
    entries: Vec<Entry>,
}

impl History {
    pub fn load() -> anyhow::Result<Self> {
        let dirs = ProjectDirs::from("org", "codeberg.edryal", env!("CARGO_PKG_NAME"))
            .context("could not find the home directory")?;

        Self::load_from(
            dirs.data_dir().to_path_buf(),
            dirs.cache_dir().join("files"),
        )
    }

    pub fn load_from(dir: PathBuf, export_dir: PathBuf) -> anyhow::Result<Self> {
        fs::create_dir_all(dir.join("blobs"))?;
        fs::create_dir_all(dir.join("thumbnails"))?;

        // exports are only needed while they're on the clipboard, which is gone after a restart
        let _ = fs::remove_dir_all(&export_dir);
        fs::create_dir_all(&export_dir)?;

        let path = dir.join("history.json");
        let json = match fs::read(&path) {
            Ok(json) => json,
            Err(e) if e.kind() == io::ErrorKind::NotFound => b"[]".to_vec(),
            Err(e) => return Err(e.into()),
        };

        let mut history = Self {
            dir,
            export_dir,
            entries: Vec::new(),
        };

        match serde_json::from_slice(&json) {
            Ok(entries) => {
                history.entries = entries;
                history.tidy();
                history.remove_unused_files();
            }
            Err(e) => {
                // keep the broken file and the data instead of deleting it all
                eprintln!("history.json is corrupt, starting empty: {e}");
                fs::rename(&path, path.with_extension("json.corrupt"))?;
            }
        }

        Ok(history)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn index_of(&self, hash: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.hash == hash)
    }

    pub fn pinned_count(&self) -> usize {
        self.entries.iter().take_while(|entry| entry.pinned).count()
    }

    pub fn data(&self, hash: &str) -> anyhow::Result<Vec<u8>> {
        fs::read(self.blob_path(hash)).with_context(|| format!("missing data for {hash}"))
    }

    /// Entries copied as files, see `export`.
    pub fn export_dir(&self) -> &Path {
        &self.export_dir
    }

    pub fn blob_path(&self, hash: &str) -> PathBuf {
        self.dir.join("blobs").join(hash)
    }

    pub fn thumbnail_path(&self, hash: &str) -> PathBuf {
        self.dir.join("thumbnails").join(format!("{hash}.png"))
    }

    /// The data has to be written to `blob_path` first.
    /// Returns where the entry was put and how many old ones were dropped from the end.
    pub fn add(&mut self, entry: Entry) -> (usize, usize) {
        let index = self.pinned_count();
        self.entries.insert(index, entry);

        let limit = index + MAX_ENTRIES;
        let dropped = self.entries.len().saturating_sub(limit);
        for old in self.entries.split_off(limit.min(self.entries.len())) {
            self.delete_files(&old.hash);
        }

        self.save();
        (index, dropped)
    }

    /// To the top of its group, pinned or not. Returns the new index.
    pub fn move_to_top(&mut self, index: usize) -> usize {
        let top = if self.entries[index].pinned {
            0
        } else {
            self.pinned_count()
        };

        if index != top {
            let entry = self.entries.remove(index);
            self.entries.insert(top, entry);
            self.save();
        }

        top
    }

    /// Returns the new index.
    pub fn toggle_pin(&mut self, index: usize) -> usize {
        let mut entry = self.entries.remove(index);
        entry.pinned = !entry.pinned;

        let top = if entry.pinned { 0 } else { self.pinned_count() };
        self.entries.insert(top, entry);

        self.save();
        top
    }

    pub fn set_image_text(&mut self, hash: &str, text: String) -> Option<usize> {
        let index = self.index_of(hash)?;
        self.entries[index].image_text = Some(text);

        self.save();
        Some(index)
    }

    pub fn remove(&mut self, index: usize) {
        let entry = self.entries.remove(index);
        self.delete_files(&entry.hash);

        self.save();
    }

    pub fn clear(&mut self) {
        for entry in self.entries.split_off(self.pinned_count()) {
            self.delete_files(&entry.hash);
        }

        self.save();
    }

    /// Fixes files written by older versions.
    fn tidy(&mut self) {
        // a stable sort, the order inside both groups stays the same
        self.entries.sort_by_key(|entry| !entry.pinned);

        // UTF-16 text, saved before it was filtered out
        self.entries
            .retain(|entry| !(entry.kind == Kind::Text && entry.text.contains('\0')));

        // the text found in images used to be appended to `text`, it gets read again
        for entry in &mut self.entries {
            if entry.kind == Kind::Image && entry.image_text.is_none() {
                entry.text = entry.text.split(' ').take(4).collect::<Vec<_>>().join(" ");
            }
        }
    }

    fn remove_unused_files(&self) {
        let _ = fs::remove_dir_all(self.dir.join("thumbs"));

        let used: HashSet<&str> = self.entries.iter().map(|e| e.hash.as_str()).collect();
        for folder in ["blobs", "thumbnails"] {
            let Ok(files) = fs::read_dir(self.dir.join(folder)) else {
                continue;
            };

            for file in files.flatten() {
                let path = file.path();
                let hash = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();

                if !used.contains(hash) {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }

    fn delete_files(&self, hash: &str) {
        let _ = fs::remove_file(self.blob_path(hash));
        let _ = fs::remove_file(self.thumbnail_path(hash));
    }

    /// Failing to save is only logged: memory stays the source of truth,
    /// so the list on screen can't get out of sync, and the next save writes everything.
    fn save(&self) {
        if let Err(e) = self.write() {
            eprintln!("could not save history: {e:#}");
        }
    }

    /// Through a temp file, so a crash can't leave a half-written history.
    fn write(&self) -> anyhow::Result<()> {
        let path = self.dir.join("history.json");
        let temp_path = path.with_extension("json.temp");

        fs::write(&temp_path, serde_json::to_vec(&self.entries)?)?;
        fs::rename(temp_path, path)?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_history(test_name: &str) -> History {
        let dir = std::env::temp_dir().join(format!("recopy-{test_name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        History::load_from(dir.join("data"), dir.join("files")).unwrap()
    }

    fn reload(history: &History) -> History {
        History::load_from(history.dir.clone(), history.export_dir.clone()).unwrap()
    }

    fn entry(hash: &str, kind: Kind, text: &str) -> Entry {
        Entry {
            hash: hash.into(),
            kind,
            mime: String::new(),
            text: text.into(),
            copied_at: 0,
            pinned: false,
            image_text: None,
        }
    }

    fn add_text(history: &mut History, hash: &str) {
        fs::write(history.blob_path(hash), hash).unwrap();
        history.add(entry(hash, Kind::Text, hash));
    }

    fn add_text_without_blob(history: &mut History, hash: &str) {
        history.add(entry(hash, Kind::Text, hash));
    }

    fn hashes(history: &History) -> Vec<&str> {
        history.entries().iter().map(|e| e.hash.as_str()).collect()
    }

    #[test]
    fn saves_and_loads() {
        let mut history = empty_history("load");
        add_text(&mut history, "a");
        add_text(&mut history, "b");

        let loaded = reload(&history);
        assert_eq!(hashes(&loaded), ["b", "a"]);
        assert_eq!(loaded.data("a").unwrap(), b"a");
    }

    #[test]
    fn moves_and_removes() {
        let mut history = empty_history("move");
        for hash in ["a", "b", "c"] {
            add_text(&mut history, hash);
        }

        assert_eq!(history.move_to_top(2), 0);
        assert_eq!(hashes(&history), ["a", "c", "b"]);

        history.remove(0);
        assert_eq!(hashes(&history), ["c", "b"]);
        assert!(history.data("a").is_err());
    }

    #[test]
    fn pinned_entries_stay_on_top() {
        let mut history = empty_history("pin");
        for hash in ["a", "b", "c"] {
            add_text(&mut history, hash);
        }

        assert_eq!(history.toggle_pin(2), 0);
        assert_eq!(hashes(&history), ["a", "c", "b"]);

        add_text(&mut history, "d");
        assert_eq!(hashes(&history), ["a", "d", "c", "b"]);

        assert_eq!(history.move_to_top(3), 1);
        assert_eq!(hashes(&history), ["a", "b", "d", "c"]);

        assert_eq!(history.toggle_pin(0), 0);
        assert_eq!(history.pinned_count(), 0);
    }

    #[test]
    fn clear_keeps_pinned() {
        let mut history = empty_history("clear");
        for hash in ["a", "b", "c"] {
            add_text(&mut history, hash);
        }
        history.toggle_pin(1);

        history.clear();
        assert_eq!(hashes(&history), ["b"]);
        assert!(history.data("b").is_ok());
        assert!(history.data("a").is_err());
    }

    #[test]
    fn pinned_entries_are_never_dropped() {
        let mut history = empty_history("pin-limit");
        add_text(&mut history, "pinned");
        history.toggle_pin(0);

        for i in 0..=MAX_ENTRIES {
            add_text(&mut history, &i.to_string());
        }

        assert_eq!(history.entries().len(), MAX_ENTRIES + 1);
        assert_eq!(history.entries()[0].hash, "pinned");
        assert!(history.data("0").is_err());
    }

    #[test]
    fn image_text_is_set_not_appended() {
        let mut history = empty_history("image-text");
        history.add(entry("img", Kind::Image, "Image 10 × 10"));

        history.set_image_text("img", "hello".into());
        history.set_image_text("img", "hello".into());

        let image = &history.entries()[0];
        assert_eq!(image.text, "Image 10 × 10");
        assert_eq!(image.image_text.as_deref(), Some("hello"));
    }

    #[test]
    fn tidies_old_history_files() {
        let history = empty_history("tidy");

        let mut pinned = entry("pinned", Kind::Text, "x");
        pinned.pinned = true;
        let old_image = entry(
            "img",
            Kind::Image,
            "Image 702 × 242 text from an old version",
        );

        let json = serde_json::to_vec(&[old_image, pinned]).unwrap();
        fs::write(history.dir.join("history.json"), json).unwrap();

        let loaded = reload(&history);
        assert_eq!(hashes(&loaded), ["pinned", "img"]);
        assert_eq!(loaded.entries()[1].text, "Image 702 × 242");
    }

    #[test]
    fn keeps_working_when_saving_fails() {
        let mut history = empty_history("read-only");
        add_text(&mut history, "a");

        fs::remove_dir_all(history.dir.parent().unwrap()).unwrap();
        add_text_without_blob(&mut history, "b");
        history.toggle_pin(1);

        assert_eq!(hashes(&history), ["a", "b"]);
        assert!(history.entries()[0].pinned);
    }

    #[test]
    fn survives_a_corrupt_history() {
        let history = empty_history("corrupt");
        fs::write(history.dir.join("history.json"), b"{ not json").unwrap();

        let loaded = reload(&history);
        assert!(loaded.entries().is_empty());
        assert!(loaded.dir.join("history.json.corrupt").exists());
    }

    #[test]
    fn empties_exports_on_load() {
        let history = empty_history("exports");
        fs::create_dir_all(history.export_dir.join("abc")).unwrap();

        let loaded = reload(&history);
        assert_eq!(fs::read_dir(loaded.export_dir()).unwrap().count(), 0);
    }

    #[test]
    fn removes_unused_files_on_load() {
        let mut history = empty_history("unused");
        add_text(&mut history, "kept");
        fs::write(history.blob_path("orphan"), b"x").unwrap();
        fs::write(history.thumbnail_path("orphan"), b"x").unwrap();
        fs::create_dir_all(history.dir.join("thumbs")).unwrap();

        let loaded = reload(&history);
        assert!(loaded.data("kept").is_ok());
        assert!(loaded.data("orphan").is_err());
        assert!(!loaded.thumbnail_path("orphan").exists());
        assert!(!loaded.dir.join("thumbs").exists());
    }
}
