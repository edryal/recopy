use std::{collections::HashSet, fs, io, path::PathBuf};

use anyhow::Context;
use directories::ProjectDirs;

use crate::entry::Entry;

/// Pinned entries don't count towards this.
const MAX_ENTRIES: usize = 300;

/// The history: pinned entries first, then the rest, newest first. Saved as `history.json`.
/// The copied data of each entry is in `blobs/<hash>` and image thumbnails in `thumbnails/<hash>.png`.
pub struct History {
    dir: PathBuf,
    entries: Vec<Entry>,
}

impl History {
    pub fn load() -> anyhow::Result<Self> {
        let dirs = ProjectDirs::from("org", "codeberg.edryal", env!("CARGO_PKG_NAME"))
            .context("could not find the home directory")?;
        Self::load_from(dirs.data_dir().to_path_buf())
    }

    pub fn load_from(dir: PathBuf) -> anyhow::Result<Self> {
        fs::create_dir_all(dir.join("blobs"))?;
        fs::create_dir_all(dir.join("thumbnails"))?;

        let entries = match fs::read(dir.join("history.json")) {
            Ok(json) => serde_json::from_slice(&json).context("history.json is corrupt")?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };

        let history = Self { dir, entries };
        history.remove_unused_files();
        Ok(history)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn index_of(&self, hash: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.hash == hash)
    }

    pub fn data(&self, hash: &str) -> anyhow::Result<Vec<u8>> {
        fs::read(self.blob_path(hash)).with_context(|| format!("missing data for {hash}"))
    }

    pub fn thumbnail_path(&self, hash: &str) -> PathBuf {
        self.dir.join("thumbnails").join(format!("{hash}.png"))
    }

    pub fn pinned_count(&self) -> usize {
        self.entries.iter().take_while(|entry| entry.pinned).count()
    }

    /// Adds the entry below the pinned ones. Returns where it was put and how
    /// many old entries were dropped from the end to stay under the limit.
    pub fn add(&mut self, entry: Entry, data: &[u8]) -> anyhow::Result<(usize, usize)> {
        fs::write(self.blob_path(&entry.hash), data)?;
        let index = self.pinned_count();
        self.entries.insert(index, entry);

        let limit = index + MAX_ENTRIES;
        let dropped = self.entries.len().saturating_sub(limit);
        for old in self.entries.split_off(limit.min(self.entries.len())) {
            self.delete_files(&old.hash);
        }

        self.save()?;
        Ok((index, dropped))
    }

    /// Adds the text found in an image to its entry, so the image can be searched.
    pub fn add_recognized_text(
        &mut self,
        hash: &str,
        found: &str,
    ) -> anyhow::Result<Option<(usize, Entry)>> {
        let Some(index) = self.index_of(hash) else {
            return Ok(None);
        };

        let entry = &mut self.entries[index];
        if !found.is_empty() {
            entry.text = format!("{} {found}", entry.text);
        }
        entry.text_recognized = true;
        let entry = entry.clone();

        self.save()?;
        Ok(Some((index, entry)))
    }

    /// Moves an entry to the top of its group (pinned or not). Returns its new index.
    pub fn move_to_top(&mut self, index: usize) -> anyhow::Result<usize> {
        let entry = self.entries.remove(index);
        self.insert_on_top(entry)
    }

    /// Pins or unpins an entry. Returns its new index.
    pub fn toggle_pin(&mut self, index: usize) -> anyhow::Result<usize> {
        let mut entry = self.entries.remove(index);
        entry.pinned = !entry.pinned;
        self.insert_on_top(entry)
    }

    fn insert_on_top(&mut self, entry: Entry) -> anyhow::Result<usize> {
        let index = if entry.pinned { 0 } else { self.pinned_count() };
        self.entries.insert(index, entry);
        self.save()?;
        Ok(index)
    }

    pub fn remove(&mut self, index: usize) -> anyhow::Result<()> {
        if index < self.entries.len() {
            let entry = self.entries.remove(index);
            self.delete_files(&entry.hash);
            self.save()?;
        }
        Ok(())
    }

    /// Deletes every entry except the pinned ones.
    pub fn clear(&mut self) -> anyhow::Result<()> {
        let unpinned = self.entries.split_off(self.pinned_count());
        for entry in unpinned {
            self.delete_files(&entry.hash);
        }
        self.save()
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.dir.join("blobs").join(hash)
    }

    /// Deletes data and thumbnails that no entry uses anymore, and the `thumbs/` folder of older versions.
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

    /// Writes a temp file and renames it, so a crash can't leave a half-written file.
    fn save(&self) -> anyhow::Result<()> {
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
    use crate::entry::Kind;

    fn empty_history(test_name: &str) -> History {
        let dir = std::env::temp_dir().join(format!("recopy-{test_name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        History::load_from(dir).unwrap()
    }

    fn text_entry(hash: &str) -> Entry {
        Entry {
            hash: hash.into(),
            kind: Kind::Text,
            mime: "text/plain;charset=utf-8".into(),
            text: hash.into(),
            copied_at: 0,
            text_recognized: false,
            pinned: false,
        }
    }

    fn hashes(history: &History) -> Vec<&str> {
        history.entries().iter().map(|e| e.hash.as_str()).collect()
    }

    #[test]
    fn saves_and_loads() {
        let mut history = empty_history("load");
        history.add(text_entry("a"), b"aaa").unwrap();
        history.add(text_entry("b"), b"bbb").unwrap();

        let loaded = History::load_from(history.dir.clone()).unwrap();
        assert_eq!(hashes(&loaded), ["b", "a"]);
        assert_eq!(loaded.data("a").unwrap(), b"aaa");
    }

    #[test]
    fn moves_and_removes() {
        let mut history = empty_history("move");
        for hash in ["a", "b", "c"] {
            history.add(text_entry(hash), hash.as_bytes()).unwrap();
        }

        assert_eq!(history.move_to_top(2).unwrap(), 0);
        assert_eq!(hashes(&history), ["a", "c", "b"]);

        history.remove(0).unwrap();
        assert_eq!(hashes(&history), ["c", "b"]);
        assert!(history.data("a").is_err());
    }

    #[test]
    fn removes_unused_files_on_load() {
        let mut history = empty_history("unused");
        history.add(text_entry("kept"), b"x").unwrap();
        fs::write(history.dir.join("blobs").join("orphan"), b"x").unwrap();
        fs::write(history.thumbnail_path("orphan"), b"x").unwrap();
        fs::create_dir_all(history.dir.join("thumbs")).unwrap();

        let loaded = History::load_from(history.dir.clone()).unwrap();
        assert!(loaded.data("kept").is_ok());
        assert!(loaded.data("orphan").is_err());
        assert!(!loaded.thumbnail_path("orphan").exists());
        assert!(!loaded.dir.join("thumbs").exists());
    }

    #[test]
    fn adds_recognized_text() {
        let mut history = empty_history("recognized");
        history.add(text_entry("img"), b"x").unwrap();

        let (index, entry) = history
            .add_recognized_text("img", "hello")
            .unwrap()
            .unwrap();
        assert_eq!(index, 0);
        assert_eq!(entry.text, "img hello");
        assert!(entry.text_recognized);
    }

    #[test]
    fn pinned_entries_stay_on_top() {
        let mut history = empty_history("pin");
        for hash in ["a", "b", "c"] {
            history.add(text_entry(hash), hash.as_bytes()).unwrap();
        }

        assert_eq!(history.toggle_pin(2).unwrap(), 0);
        assert_eq!(hashes(&history), ["a", "c", "b"]);

        assert_eq!(history.add(text_entry("d"), b"d").unwrap(), (1, 0));
        assert_eq!(hashes(&history), ["a", "d", "c", "b"]);

        assert_eq!(history.move_to_top(3).unwrap(), 1);
        assert_eq!(hashes(&history), ["a", "b", "d", "c"]);

        assert_eq!(history.toggle_pin(0).unwrap(), 0);
        assert_eq!(history.pinned_count(), 0);
    }

    #[test]
    fn clear_keeps_pinned() {
        let mut history = empty_history("clear");
        for hash in ["a", "b", "c"] {
            history.add(text_entry(hash), hash.as_bytes()).unwrap();
        }
        history.toggle_pin(1).unwrap();

        history.clear().unwrap();
        assert_eq!(hashes(&history), ["b"]);
        assert!(history.data("b").is_ok());
        assert!(history.data("a").is_err());
    }

    #[test]
    fn pinned_entries_are_never_dropped() {
        let mut history = empty_history("pin-limit");
        history.add(text_entry("pinned"), b"x").unwrap();
        history.toggle_pin(0).unwrap();
        for i in 0..=MAX_ENTRIES {
            history.add(text_entry(&i.to_string()), b"x").unwrap();
        }

        assert_eq!(history.entries().len(), MAX_ENTRIES + 1);
        assert_eq!(history.entries()[0].hash, "pinned");
    }

    #[test]
    fn drops_oldest_over_limit() {
        let mut history = empty_history("limit");
        for i in 0..MAX_ENTRIES {
            history.add(text_entry(&i.to_string()), b"x").unwrap();
        }

        assert_eq!(history.add(text_entry("new"), b"x").unwrap(), (0, 1));
        assert_eq!(history.entries().len(), MAX_ENTRIES);
        assert!(history.data("0").is_err());
    }
}
