use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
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

/// The running app. Cloning it is cheap: the clones share the same data.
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

        for entry in history.entries() {
            let thumbnail = load_thumbnail(&history, entry);
            window.items.append(&Item::boxed(entry.clone(), thumbnail));
        }

        let daemon = Self {
            window,
            confirm: Confirm::new(app),
            app: app.clone(),
            history: Rc::new(RefCell::new(history)),
            paused: Rc::default(),
        };
        daemon.connect_window();
        glib::spawn_future_local(daemon.clone().repair_old_images());

        Ok(daemon)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.get()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        self.window.set_paused(paused);

        let notification = if paused {
            gio::Notification::new("Clipboard history paused")
        } else {
            gio::Notification::new("Clipboard history resumed")
        };

        notification.set_body(Some(if paused {
            "New copies aren't saved until you resume it from the tray."
        } else {
            "New copies are saved again."
        }));

        notification.set_icon(&gio::ThemedIcon::new("edit-paste"));
        self.app.send_notification(Some("recording"), &notification);
    }

    pub async fn add(&self, mut data: Vec<u8>) {
        if self.paused.get() {
            return;
        }

        if extract::looks_like_paths(&data)
            && let Ok(Some(uri_list)) = gio::spawn_blocking(extract::copied_files).await
        {
            data = uri_list;
        }

        let Some((kind, mime)) = entry::detect(&data) else {
            return;
        };

        let hash = blake3::hash(&data).to_string();
        if self.move_to_top(&hash) {
            return;
        }

        let data: Arc<[u8]> = data.into();
        let (text, thumbnail) = match kind {
            Kind::Text => (entry::clean_text(&String::from_utf8_lossy(&data)), None),
            Kind::Files => (entry::file_names(&String::from_utf8_lossy(&data)), None),
            Kind::Image => match self.create_thumbnail(&hash, data.clone()).await {
                Ok((size, thumbnail)) => (size, Some(thumbnail)),
                Err(e) => return eprintln!("could not read copied image: {e:#}"),
            },
        };

        // The same data may have been copied again while the thumbnail was made.
        if self.move_to_top(&hash) {
            return;
        }

        let entry = Entry {
            hash,
            kind,
            mime: mime.into(),
            text,
            copied_at: unix_time(),
            text_recognized: false,
            pinned: false,
        };

        let (index, dropped) = match self.history.borrow_mut().add(entry.clone(), &data) {
            Ok(result) => result,
            Err(e) => return eprintln!("could not save clipboard entry: {e:#}"),
        };

        let hash = entry.hash.clone();
        let items = &self.window.items;
        items.insert(
            u32::try_from(index).unwrap_or(0),
            &Item::boxed(entry, thumbnail),
        );

        for _ in 0..dropped {
            items.remove(items.n_items() - 1);
        }

        if kind == Kind::Image {
            self.recognize_text(&hash, data).await;
        }
    }

    /// Makes an image searchable by the text in it. Takes a moment, so the
    /// entry is already in the list while this runs.
    async fn recognize_text(&self, hash: &str, data: Arc<[u8]>) {
        let found = match gio::spawn_blocking(move || extract::text_in_image(&data)).await {
            Ok(Ok(Some(found))) => entry::clean_text(&found),
            Ok(Ok(None)) | Err(_) => return,
            Ok(Err(e)) => return eprintln!("text recognition failed: {e:#}"),
        };

        let updated = self.history.borrow_mut().add_recognized_text(hash, &found);
        match updated {
            Ok(Some((index, entry))) => self.window.update(index, entry, None),
            Ok(None) => {}
            Err(e) => eprintln!("could not save history: {e:#}"),
        }
    }

    /// Images saved by older versions may lack a thumbnail or their text.
    /// Fixed one at a time in the background, so startup stays fast.
    async fn repair_old_images(self) {
        let unfinished: Vec<Entry> = self
            .history
            .borrow()
            .entries()
            .iter()
            .filter(|entry| entry.kind == Kind::Image)
            .filter(|entry| !entry.text_recognized || !self.has_thumbnail(entry))
            .cloned()
            .collect();

        for entry in unfinished {
            let Ok(data) = self.history.borrow().data(&entry.hash) else {
                continue;
            };
            let data: Arc<[u8]> = data.into();

            if !self.has_thumbnail(&entry)
                && let Ok((_, thumbnail)) = self.create_thumbnail(&entry.hash, data.clone()).await
                && let Some(index) = self.history.borrow().index_of(&entry.hash)
            {
                self.window.update(index, entry.clone(), Some(thumbnail));
            }

            if !entry.text_recognized {
                self.recognize_text(&entry.hash, data).await;
            }
        }
    }

    fn has_thumbnail(&self, entry: &Entry) -> bool {
        self.history.borrow().thumbnail_path(&entry.hash).is_file()
    }

    /// Asks first, then deletes every entry except the pinned ones.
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
            let result = daemon.history.borrow_mut().clear();
            match result {
                Ok(()) => daemon
                    .window
                    .remove_from(daemon.history.borrow().pinned_count()),
                Err(e) => eprintln!("could not clear history: {e:#}"),
            }
        });
    }

    /// Returns the image size as text ("Image 1920 × 1080") and the thumbnail.
    async fn create_thumbnail(
        &self,
        hash: &str,
        data: Arc<[u8]>,
    ) -> anyhow::Result<(String, gdk::Texture)> {
        let path = self.history.borrow().thumbnail_path(hash);
        let thread_path = path.clone();

        let (width, height) =
            gio::spawn_blocking(move || extract::save_thumbnail(&data, &thread_path))
                .await
                .map_err(|_| anyhow::anyhow!("thumbnail thread panicked"))??;

        let texture = gdk::Texture::from_filename(&path)?;
        Ok((format!("Image {width} × {height}"), texture))
    }

    /// Moves an existing entry to the top. Returns `false` if it isn't in the history.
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

    fn entry(&self, index: usize) -> Entry {
        self.history.borrow().entries()[index].clone()
    }

    fn remove(&self, entry: &Entry) {
        let Some(index) = self.history.borrow().index_of(&entry.hash) else {
            return;
        };

        if let Err(e) = self.history.borrow_mut().remove(index) {
            eprintln!("could not save history: {e:#}");
        }

        if let Ok(index) = u32::try_from(index) {
            self.window.items.remove(index);
        }
    }

    /// Puts the entry on the clipboard. The original bytes are used, so when
    /// wl-paste picks it up again it has the same hash and just moves to the top.
    fn paste(&self, entry: &Entry) {
        let data = match self.history.borrow().data(&entry.hash) {
            Ok(data) => data,
            Err(e) => return eprintln!("{e:#}"),
        };

        let clipboard = self.window.clipboard();
        match entry.kind {
            Kind::Text => clipboard.set_text(&String::from_utf8_lossy(&data)),
            Kind::Image => clipboard
                .set_content(Some(&gdk::ContentProvider::for_bytes(
                    &entry.mime,
                    &glib::Bytes::from_owned(data),
                )))
                .unwrap_or_else(|e| eprintln!("could not set clipboard: {e}")),
            Kind::Files => clipboard
                .set_content(Some(&files_content(data)))
                .unwrap_or_else(|e| eprintln!("could not set clipboard: {e}")),
        }

        self.window.hide();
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

/// File managers read `text/uri-list` or the GNOME format, editors and terminals plain text.
fn files_content(uri_list: Vec<u8>) -> gdk::ContentProvider {
    let mut gnome_format = b"copy\n".to_vec();
    gnome_format.extend_from_slice(&uri_list);
    let uri_list = glib::Bytes::from_owned(uri_list);

    gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_bytes("text/uri-list", &uri_list),
        gdk::ContentProvider::for_bytes(
            "x-special/gnome-copied-files",
            &glib::Bytes::from_owned(gnome_format),
        ),
        gdk::ContentProvider::for_bytes("text/plain;charset=utf-8", &uri_list),
    ])
}

fn load_thumbnail(history: &History, entry: &Entry) -> Option<gdk::Texture> {
    if entry.kind != Kind::Image {
        return None;
    }
    gdk::Texture::from_filename(history.thumbnail_path(&entry.hash)).ok()
}

fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}
