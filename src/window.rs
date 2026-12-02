use std::rc::Rc;

use gtk::{gdk, gio, glib, prelude::*};

use crate::{
    entry::{Entry, Kind},
    layer,
    row::{self, Item},
    search::Filter,
    style,
};

const PANEL_SIZE: (i32, i32) = (600, 500);

const TABS: [(&str, Option<Kind>); 4] = [
    ("All", None),
    ("Text", Some(Kind::Text)),
    ("Images", Some(Kind::Image)),
    ("Files", Some(Kind::Files)),
];

#[derive(Clone)]
pub struct HistoryWindow {
    /// All entries, in the same order as `History::entries()`.
    pub items: gio::ListStore,
    /// The entries that match the search and tab.
    visible: gtk::SingleSelection,
    window: gtk::ApplicationWindow,
    list: gtk::ListView,
    search: gtk::SearchEntry,
    tabs: Vec<gtk::ToggleButton>,
    paused_badge: gtk::Label,
}

impl HistoryWindow {
    pub fn new(app: &gtk::Application) -> Self {
        let items = gio::ListStore::new::<glib::BoxedAnyObject>();

        let filter = Rc::new(Filter::default());
        let list_filter = gtk::CustomFilter::new(glib::clone!(
            #[strong]
            filter,
            move |object| {
                object
                    .downcast_ref::<glib::BoxedAnyObject>()
                    .is_some_and(|item| filter.matches(&item.borrow::<Item>()))
            }
        ));

        let filtered = gtk::FilterListModel::new(Some(items.clone()), Some(list_filter.clone()));
        let visible = gtk::SingleSelection::new(Some(filtered));

        let list = gtk::ListView::builder()
            .model(&visible)
            .factory(&row::factory())
            .single_click_activate(true)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search")
            .hexpand(true)
            .valign(gtk::Align::Center)
            .css_classes(["search"])
            .build();

        search.connect_search_changed(glib::clone!(
            #[strong]
            filter,
            #[strong]
            list_filter,
            move |search| {
                filter.set_query(&search.text());
                list_filter.changed(gtk::FilterChange::Different);
            }
        ));

        let tabs = new_tabs(&filter, &list_filter);
        let tab_bar = gtk::Box::builder().css_classes(["tabs"]).build();
        for tab in &tabs {
            tab_bar.append(tab);
        }

        let paused_badge = gtk::Label::builder()
            .label("Paused")
            .valign(gtk::Align::Center)
            .visible(false)
            .css_classes(["paused-badge"])
            .build();
        let header = gtk::Box::builder()
            .spacing(8)
            .css_classes(["header"])
            .build();

        header.append(&search);
        header.append(&paused_badge);
        header.append(&tab_bar);

        let (width, height) = PANEL_SIZE;
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(width)
            .height_request(height)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["panel"])
            .build();

        panel.append(&header);
        panel.append(&scroll);

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(env!("CARGO_PKG_NAME"))
            .hide_on_close(true)
            .css_classes(["recopy"])
            .child(&panel)
            .build();

        layer::cover_screen(&window);
        style::load(&WidgetExt::display(&window));
        search.set_key_capture_widget(Some(&window));
        layer::on_click_outside(
            &window,
            glib::clone!(
                #[weak]
                window,
                move || window.set_visible(false)
            ),
        );

        Self {
            items,
            visible,
            window,
            list,
            search,
            tabs,
            paused_badge,
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused_badge.set_visible(paused);
    }

    /// Replaces the entry at `index` in `items`. Without a new thumbnail, the old one is kept.
    pub fn update(&self, index: usize, entry: Entry, thumbnail: Option<gdk::Texture>) {
        let Ok(index) = u32::try_from(index) else {
            return;
        };

        let Some(old) = self
            .items
            .item(index)
            .and_downcast::<glib::BoxedAnyObject>()
        else {
            return;
        };

        let thumbnail = thumbnail.or_else(|| old.borrow::<Item>().thumbnail.clone());
        self.items
            .splice(index, 1, &[Item::boxed(entry, thumbnail)]);
    }

    /// Moves the entry at `from` to `to`, showing its new state (like being pinned).
    pub fn move_entry(&self, from: usize, to: usize, entry: Entry) {
        let (Ok(from), Ok(to)) = (u32::try_from(from), u32::try_from(to)) else {
            return;
        };

        let Some(old) = self.items.item(from).and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };

        let thumbnail = old.borrow::<Item>().thumbnail.clone();
        self.items.remove(from);
        self.items.insert(to, &Item::boxed(entry, thumbnail));
    }

    /// Removes every entry from `start` to the end.
    pub fn remove_from(&self, start: usize) {
        let start = u32::try_from(start).unwrap_or(u32::MAX);
        while self.items.n_items() > start {
            self.items.remove(self.items.n_items() - 1);
        }
    }

    /// Runs when a row is clicked.
    pub fn on_activate(&self, callback: impl Fn(Entry) + 'static) {
        let window = self.clone();
        self.list.connect_activate(move |_, position| {
            if let Some(entry) = window.entry_at(position) {
                callback(entry);
            }
        });
    }

    /// Runs on every key press, before the search field sees it.
    pub fn on_key(
        &self,
        callback: impl Fn(gdk::Key, gdk::ModifierType) -> glib::Propagation + 'static,
    ) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, modifiers| callback(key, modifiers));
        self.window.add_controller(keys);
    }

    pub fn clipboard(&self) -> gdk::Clipboard {
        WidgetExt::display(&self.window).clipboard()
    }

    pub fn toggle(&self) {
        if self.window.is_visible() {
            self.hide();
        } else {
            self.show();
        }
    }

    pub fn show(&self) {
        self.search.set_text("");
        self.tabs[0].set_active(true);
        self.select(0);
        self.window.present();
        self.search.grab_focus();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// Moves the selection by `steps` rows (negative moves up), stopping at the ends.
    pub fn move_selection(&self, steps: i32) {
        let Some(current) = self.selected_position() else {
            return self.select(0);
        };

        let target = current.saturating_add_signed(steps);
        self.select(target.min(self.last_position()));
    }

    pub fn select_first(&self) {
        self.select(0);
    }

    pub fn select_last(&self) {
        self.select(self.last_position());
    }

    fn last_position(&self) -> u32 {
        self.visible.n_items().saturating_sub(1)
    }

    pub fn next_tab(&self) {
        self.switch_tab(1);
    }

    pub fn previous_tab(&self) {
        self.switch_tab(self.tabs.len() - 1);
    }

    pub fn selected(&self) -> Option<Entry> {
        self.entry_at(self.selected_position()?)
    }

    fn switch_tab(&self, steps: usize) {
        let current = self
            .tabs
            .iter()
            .position(gtk::ToggleButton::is_active)
            .unwrap_or(0);
        self.tabs[(current + steps) % self.tabs.len()].set_active(true);
        self.select(0);
    }

    fn selected_position(&self) -> Option<u32> {
        Some(self.visible.selected()).filter(|&i| i != gtk::INVALID_LIST_POSITION)
    }

    fn entry_at(&self, position: u32) -> Option<Entry> {
        let item = self
            .visible
            .item(position)
            .and_downcast::<glib::BoxedAnyObject>()?;
        Some(item.borrow::<Item>().entry.clone())
    }

    fn select(&self, position: u32) {
        if position < self.visible.n_items() {
            self.visible.set_selected(position);
            self.list
                .scroll_to(position, gtk::ListScrollFlags::NONE, None);
        }
    }
}

fn new_tabs(filter: &Rc<Filter>, list_filter: &gtk::CustomFilter) -> Vec<gtk::ToggleButton> {
    let tabs: Vec<_> = TABS
        .iter()
        .map(|(label, _)| {
            gtk::ToggleButton::builder()
                .label(*label)
                .focusable(false)
                .build()
        })
        .collect();

    for (tab, (_, kind)) in tabs.iter().zip(TABS) {
        if tab != &tabs[0] {
            tab.set_group(Some(&tabs[0]));
        }

        tab.connect_toggled(glib::clone!(
            #[strong]
            filter,
            #[strong]
            list_filter,
            move |tab| {
                if tab.is_active() {
                    filter.set_kind(kind);
                    list_filter.changed(gtk::FilterChange::Different);
                }
            }
        ));
    }

    tabs[0].set_active(true);
    tabs
}
