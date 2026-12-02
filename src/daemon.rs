use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

use gtk::{gdk, gio, glib, prelude::*};

use crate::{
    confirm::Confirm,
    entry::{self, Entry, Kind},
    extract,
    row::Item,
    storage::History,
    window::HistoryWindow,
};

#[derive(Clone)]
pub struct Daemon {
    pub window: HistoryWindow,
    confirm: Confirm,
    app: gtk::Application,
    history: Rc<RefCell<History>>,
    paused: Rc<Cell<bool>>,
}

impl Daemon {
    pub fn start(app: &gtk::Application) -> anyhow::Result<Self> {
        let history = History::load()?;
        let window = HistoryWindow::new(app);

        let items: Vec<_> = history
            .entries()
            .iter()
            .map(|entry| Item::boxed(entry.clone(), load_thumbnail(&history, entry)))
            .collect();
        window.set_items(&items);

        let daemon = Self {
            window,
            confirm: Confirm::new(app),
            app: app.clone(),
            history: Rc::new(RefCell::new(history)),
            paused: Rc::default(),
        };

        daemon.connect_window();
        glib::spawn_future_local(daemon.clone().finish_old_images());

        Ok(daemon)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.get()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        self.window.set_paused(paused);

        let (title, body) = if paused {
            (
                "Clipboard history paused",
                "New copies aren't saved until you resume it from the tray.",
            )
        } else {
            ("Clipboard history resumed", "New copies are saved again.")
        };

        let notification = gio::Notification::new(title);
        notification.set_body(Some(body));
        notification.set_icon(&gio::ThemedIcon::new("edit-paste"));

        self.app.send_notification(Some("recording"), &notification);
    }

    pub async fn add(&self, data: Vec<u8>) {
        if self.paused.get() {
            return;
        }

        let Ok(Some(data)) = gio::spawn_blocking(move || extract::resolve(data)).await else {
            return;
        };

        let Some((kind, mime)) = entry::detect(&data) else {
            return;
        };

        let hash = entry::hash(kind, &data);
        if self.move_to_top(&hash) {
            return;
        }

        let (blob_path, thumbnail_path) = self.paths(&hash);
        let saved =
            gio::spawn_blocking(move || save(kind, data, &blob_path, &thumbnail_path)).await;

        let (text, data) = match saved {
            Ok(Ok(saved)) => saved,
            Ok(Err(e)) => return eprintln!("could not save the copy: {e:#}"),
            Err(_) => return,
        };

        // copied again while it was being saved
        if self.move_to_top(&hash) {
            return;
        }

        let entry = Entry {
            hash: hash.clone(),
            kind,
            mime: mime.into(),
            text,
            copied_at: entry::now(),
            pinned: false,
            image_text: None,
        };

        let added = self.history.borrow_mut().add(entry.clone());
        let (index, dropped) = match added {
            Ok(added) => added,
            Err(e) => return eprintln!("could not save history: {e:#}"),
        };

        let thumbnail = load_thumbnail(&self.history.borrow(), &entry);
        self.window.insert(index, &Item::boxed(entry, thumbnail));
        self.window.remove_last(dropped);

        if kind == Kind::Image {
            self.read_image_text(&hash, data).await;
        }
    }

    pub fn clear(&self) {
        let (total, pinned) = {
            let history = self.history.borrow();
            (history.entries().len(), history.pinned_count())
        };

        let unpinned = total - pinned;
        if unpinned == 0 {
            return;
        }

        let question = match unpinned {
            1 => "Clear 1 entry?".to_owned(),
            n => format!("Clear {n} entries?"),
        };

        let detail = match pinned {
            0 => "This can't be undone.".to_owned(),
            1 => "Your pinned entry is kept. This can't be undone.".to_owned(),
            n => format!("Your {n} pinned entries are kept. This can't be undone."),
        };

        let daemon = self.clone();
        self.confirm.ask(&question, &detail, "Clear", move || {
            let cleared = daemon.history.borrow_mut().clear();
            match cleared {
                Ok(()) => daemon.window.remove_from(pinned),
                Err(e) => eprintln!("could not clear history: {e:#}"),
            }
        });
    }

    async fn read_image_text(&self, hash: &str, data: Vec<u8>) {
        let found = match gio::spawn_blocking(move || extract::text_in_image(&data)).await {
            Ok(Ok(Some(found))) => entry::clean_text(&found),
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(e)) => return eprintln!("text recognition failed: {e:#}"),
        };

        let updated = self.history.borrow_mut().set_image_text(hash, found);
        match updated {
            Ok(Some(index)) => self.window.update(index, self.entry(index), None),
            Ok(None) => {}
            Err(e) => eprintln!("could not save history: {e:#}"),
        }
    }

    /// Images from older versions, or copied while tesseract wasn't installed,
    /// may still lack a thumbnail or their text. One at a time, so startup stays fast.
    async fn finish_old_images(self) {
        let unfinished: Vec<Entry> = self
            .history
            .borrow()
            .entries()
            .iter()
            .filter(|entry| entry.kind == Kind::Image)
            .filter(|entry| entry.image_text.is_none() || !self.has_thumbnail(entry))
            .cloned()
            .collect();

        for entry in unfinished {
            let needs_thumbnail = !self.has_thumbnail(&entry);
            let (blob_path, thumbnail_path) = self.paths(&entry.hash);
            let thread_path = thumbnail_path.clone();

            let loaded = gio::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
                let data = fs::read(blob_path)?;
                if needs_thumbnail {
                    extract::save_thumbnail(&data, &thread_path)?;
                }

                Ok(data)
            })
            .await;

            let Ok(Ok(data)) = loaded else {
                continue;
            };

            if needs_thumbnail
                && let Ok(thumbnail) = gdk::Texture::from_filename(&thumbnail_path)
                && let Some(index) = self.history.borrow().index_of(&entry.hash)
            {
                self.window
                    .update(index, self.entry(index), Some(thumbnail));
            }

            if entry.image_text.is_none() {
                self.read_image_text(&entry.hash, data).await;
            }
        }
    }

    /// Returns `false` if it isn't in the history.
    fn move_to_top(&self, hash: &str) -> bool {
        let Some(from) = self.history.borrow().index_of(hash) else {
            return false;
        };

        let moved = self.history.borrow_mut().move_to_top(from);
        match moved {
            Ok(to) => self.window.move_entry(from, to, self.entry(to)),
            Err(e) => eprintln!("could not save history: {e:#}"),
        }

        true
    }

    fn toggle_pin(&self, entry: &Entry) {
        let Some(from) = self.history.borrow().index_of(&entry.hash) else {
            return;
        };

        let moved = self.history.borrow_mut().toggle_pin(from);
        match moved {
            Ok(to) => self.window.move_entry(from, to, self.entry(to)),
            Err(e) => eprintln!("could not save history: {e:#}"),
        }
    }

    fn remove(&self, entry: &Entry) {
        let Some(index) = self.history.borrow().index_of(&entry.hash) else {
            return;
        };

        let removed = self.history.borrow_mut().remove(index);
        if let Err(e) = removed {
            eprintln!("could not save history: {e:#}");
        }

        self.window.remove(index);
    }

    /// The original bytes go back on the clipboard, so wl-paste sees the same
    /// hash again and the entry just moves to the top.
    fn paste(&self, entry: &Entry) {
        let data = match self.history.borrow().data(&entry.hash) {
            Ok(data) => data,
            Err(e) => {
                eprintln!("{e:#}, removing the entry");
                return self.remove(entry);
            }
        };

        let clipboard = self.window.clipboard();
        let content = match entry.kind {
            Kind::Text => {
                clipboard.set_text(&String::from_utf8_lossy(&data));
                None
            }
            Kind::Image => Some(gdk::ContentProvider::for_bytes(
                &entry.mime,
                &glib::Bytes::from_owned(data),
            )),
            Kind::Files => Some(files_content(data)),
        };

        if let Some(content) = content
            && let Err(e) = clipboard.set_content(Some(&content))
        {
            eprintln!("could not set the clipboard: {e}");
        }

        self.window.hide();
    }

    fn entry(&self, index: usize) -> Entry {
        self.history.borrow().entries()[index].clone()
    }

    fn paths(&self, hash: &str) -> (PathBuf, PathBuf) {
        let history = self.history.borrow();
        (history.blob_path(hash), history.thumbnail_path(hash))
    }

    fn has_thumbnail(&self, entry: &Entry) -> bool {
        self.history.borrow().thumbnail_path(&entry.hash).is_file()
    }

    fn connect_window(&self) {
        let daemon = self.clone();
        self.window.on_activate(move |entry| daemon.paste(&entry));

        let daemon = self.clone();
        self.window
            .on_key(move |key, modifiers| daemon.on_key(key, modifiers));
    }

    fn on_key(&self, key: gdk::Key, modifiers: gdk::ModifierType) -> glib::Propagation {
        const JUMP: i32 = 5;

        let ctrl = modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
        let window = &self.window;

        match key {
            gdk::Key::Escape => window.hide(),
            gdk::Key::Tab => window.next_tab(),
            gdk::Key::ISO_Left_Tab => window.previous_tab(),

            gdk::Key::Down => window.move_selection(1),
            gdk::Key::Up => window.move_selection(-1),
            gdk::Key::j | gdk::Key::n if ctrl => window.move_selection(1),
            gdk::Key::k | gdk::Key::p if ctrl => window.move_selection(-1),
            gdk::Key::Page_Down => window.move_selection(JUMP),
            gdk::Key::Page_Up => window.move_selection(-JUMP),
            gdk::Key::d if ctrl => window.move_selection(JUMP),
            gdk::Key::u if ctrl => window.move_selection(-JUMP),
            gdk::Key::Home | gdk::Key::g if ctrl => window.select_first(),
            gdk::Key::End | gdk::Key::G if ctrl => window.select_last(),

            gdk::Key::Return | gdk::Key::KP_Enter => {
                if let Some(entry) = window.selected() {
                    self.paste(&entry);
                }
            }
            gdk::Key::s if ctrl => {
                if let Some(entry) = window.selected() {
                    self.toggle_pin(&entry);
                }
            }
            gdk::Key::Delete if shift => {
                if let Some(entry) = window.selected() {
                    self.remove(&entry);
                }
            }

            _ => return glib::Propagation::Proceed,
        }

        glib::Propagation::Stop
    }
}

/// Returns the entry's text and hands the data back. Slow for big copies.
fn save(
    kind: Kind,
    data: Vec<u8>,
    blob_path: &Path,
    thumbnail_path: &Path,
) -> anyhow::Result<(String, Vec<u8>)> {
    let text = match kind {
        Kind::Text => entry::clean_text(&String::from_utf8_lossy(&data)),
        Kind::Files => entry::file_names(&String::from_utf8_lossy(&data)),
        Kind::Image => {
            let (width, height) = extract::save_thumbnail(&data, thumbnail_path)?;
            format!("Image {width} × {height}")
        }
    };

    fs::write(blob_path, &data)?;

    Ok((text, data))
}

/// File managers read `text/uri-list` or the GNOME format, editors and terminals plain text.
fn files_content(uri_list: Vec<u8>) -> gdk::ContentProvider {
    let mut gnome_format = b"copy\n".to_vec();
    gnome_format.extend_from_slice(&uri_list);

    let uri_list = glib::Bytes::from_owned(uri_list);
    let gnome_format = glib::Bytes::from_owned(gnome_format);

    gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_bytes("text/uri-list", &uri_list),
        gdk::ContentProvider::for_bytes("x-special/gnome-copied-files", &gnome_format),
        gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &uri_list),
    ])
}

fn load_thumbnail(history: &History, entry: &Entry) -> Option<gdk::Texture> {
    if entry.kind != Kind::Image {
        return None;
    }

    gdk::Texture::from_filename(history.thumbnail_path(&entry.hash)).ok()
}
