use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

use crate::entry::{Entry, Kind};

const KEEP: usize = 10;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// `<dir>/<hash>/image 2026-12-02 21-14-05.png`. The folder per entry keeps names from
/// colliding, and the time is when it was copied, so exporting it again gives the same path.
pub fn path(dir: &Path, entry: &Entry, local_time: &str) -> Option<PathBuf> {
    let (name, extension) = match (entry.kind, entry.mime.as_str()) {
        (Kind::Text, _) => ("text", "txt"),
        (Kind::Image, "image/png") => ("image", "png"),
        (Kind::Image, "image/jpeg") => ("image", "jpg"),
        _ => return None,
    };

    Some(
        dir.join(&entry.hash)
            .join(format!("{name} {local_time}.{extension}")),
    )
}

/// A hard link to the stored data when possible: instant and takes no space.
/// Otherwise a copy, written to a temp file first so it never shows up half-written.
pub fn create(blob: &Path, target: &Path) -> io::Result<()> {
    let folder = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;

    // the same hash means the same content, so an earlier export can be reused
    if target.exists() {
        touch(folder);
        return Ok(());
    }

    match fs::hard_link(blob, target) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }

    let temp = folder.join(format!(
        ".partial-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));

    let copied = fs::copy(blob, &temp).and_then(|_| fs::rename(&temp, target));
    if copied.is_err() {
        let _ = fs::remove_file(&temp);
    }

    copied
}

/// Deletes all but the most recently used exports.
pub fn remove_old(dir: &Path) {
    let Ok(folders) = fs::read_dir(dir) else {
        return;
    };

    let mut folders: Vec<(SystemTime, PathBuf)> = folders
        .flatten()
        .filter_map(|folder| {
            let modified = folder.metadata().and_then(|m| m.modified()).ok()?;
            Some((modified, folder.path()))
        })
        .collect();

    folders.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    for (_, folder) in folders.into_iter().skip(KEEP) {
        let _ = fs::remove_dir_all(folder);
    }
}

/// Our own exports come back through the clipboard watcher, they aren't new copies.
pub fn is_ours(uri_list: &[u8], dir: &Path) -> bool {
    let uri_list = String::from_utf8_lossy(uri_list);
    let mut uris = uri_list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();

    uris.peek().is_some()
        && uris.all(|uri| {
            gtk::glib::filename_from_uri(uri).is_ok_and(|(path, _)| path.starts_with(dir))
        })
}

fn touch(folder: &Path) {
    if let Ok(folder) = fs::File::open(folder) {
        let _ = folder.set_modified(SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(test_name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("recopy-export-{test_name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        dir
    }

    fn entry(kind: Kind, mime: &str) -> Entry {
        Entry {
            hash: "abc".into(),
            kind,
            mime: mime.into(),
            text: String::new(),
            copied_at: 0,
            pinned: false,
            image_text: None,
        }
    }

    #[test]
    fn names_exports() {
        let dir = Path::new("/exports");
        let time = "2026-12-02 21-14-05";

        assert_eq!(
            path(dir, &entry(Kind::Image, "image/png"), time).unwrap(),
            Path::new("/exports/abc/image 2026-12-02 21-14-05.png")
        );
        assert_eq!(
            path(dir, &entry(Kind::Image, "image/jpeg"), time).unwrap(),
            Path::new("/exports/abc/image 2026-12-02 21-14-05.jpg")
        );
        assert_eq!(
            path(dir, &entry(Kind::Text, "text/plain"), time).unwrap(),
            Path::new("/exports/abc/text 2026-12-02 21-14-05.txt")
        );
        assert_eq!(path(dir, &entry(Kind::Files, "text/uri-list"), time), None);
    }

    #[test]
    fn creates_and_reuses_exports() {
        let dir = temp_dir("create");
        let blob = dir.join("blob");
        fs::write(&blob, "line one\n    indented\n").unwrap();

        let target = dir.join("exports/abc/text.txt");
        create(&blob, &target).unwrap();
        create(&blob, &target).unwrap();

        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "line one\n    indented\n"
        );
        assert_eq!(fs::read_dir(dir.join("exports/abc")).unwrap().count(), 1);
    }

    #[test]
    fn export_outlives_the_blob() {
        let dir = temp_dir("outlive");
        let blob = dir.join("blob");
        fs::write(&blob, "data").unwrap();

        let target = dir.join("exports/abc/text.txt");
        create(&blob, &target).unwrap();
        fs::remove_file(&blob).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "data");
    }

    #[test]
    fn missing_blob_is_an_error() {
        let dir = temp_dir("missing");
        let target = dir.join("exports/abc/text.txt");

        assert!(create(&dir.join("nope"), &target).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn keeps_only_recent_exports() {
        let dir = temp_dir("old");
        for i in 0..KEEP + 3 {
            let folder = dir.join(i.to_string());
            fs::create_dir_all(&folder).unwrap();

            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(i as u64 * 60);
            fs::File::open(&folder).unwrap().set_modified(time).unwrap();
        }

        remove_old(&dir);

        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP);
        assert!(!dir.join("0").exists());
        assert!(dir.join((KEEP + 2).to_string()).exists());
    }

    #[test]
    fn recognises_own_exports() {
        let dir = Path::new("/home/me/.cache/recopy/files");
        let ours = b"file:///home/me/.cache/recopy/files/abc/image%202026.png\n";
        let theirs = b"file:///home/me/Pictures/image.png\n";

        assert!(is_ours(ours, dir));
        assert!(!is_ours(theirs, dir));
        assert!(!is_ours(b"", dir));
    }
}
