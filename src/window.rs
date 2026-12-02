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
    /// Same order as `History::entries()`, so indexes can be shared.
    items: gio::ListStore,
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

        let (list, visible, list_area) = new_list(&items, &list_filter);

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
        panel.append(&list_area);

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

    pub fn set_items(&self, items: &[glib::BoxedAnyObject]) {
        self.items.splice(0, self.items.n_items(), items);
    }

    pub fn insert(&self, index: usize, item: &glib::BoxedAnyObject) {
        self.items.insert(position(index), item);
    }

    /// Without a new thumbnail, the old one is kept.
    pub fn update(&self, index: usize, entry: Entry, thumbnail: Option<gdk::Texture>) {
        let index = position(index);
        let thumbnail = thumbnail.or_else(|| self.thumbnail_at(index));

        self.items
            .splice(index, 1, &[Item::boxed(entry, thumbnail)]);
    }

    pub fn move_entry(&self, from: usize, to: usize, entry: Entry) {
        let (from, to) = (position(from), position(to));
        let thumbnail = self.thumbnail_at(from);

        self.items.remove(from);
        self.items.insert(to, &Item::boxed(entry, thumbnail));
    }

    pub fn remove(&self, index: usize) {
        self.items.remove(position(index));
    }

    pub fn remove_last(&self, count: usize) {
        let count = position(count).min(self.items.n_items());
        self.remove_from_position(self.items.n_items() - count);
    }

    pub fn remove_from(&self, index: usize) {
        self.remove_from_position(position(index).min(self.items.n_items()));
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused_badge.set_visible(paused);
    }

    /// `callback` gets whether Ctrl was held, to copy the entry as a file.
    pub fn on_activate(&self, callback: impl Fn(Entry, bool) + 'static) {
        let window = self.clone();
        self.list.connect_activate(move |list, position| {
            let ctrl = WidgetExt::display(list)
                .default_seat()
                .and_then(|seat| seat.keyboard())
                .is_some_and(|keyboard| {
                    keyboard
                        .modifier_state()
                        .contains(gdk::ModifierType::CONTROL_MASK)
                });

            if let Some(entry) = window.entry_at(position) {
                callback(entry, ctrl);
            }
        });
    }

    /// Runs before the search field sees the key.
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

        // the ages ("5m") are worked out when rows are bound, rebind them
        self.list.set_factory(Some(&row::factory()));

        self.window.present();
        self.search.grab_focus();
    }

    pub fn hide(&self) {
        self.window.set_visible(false);
    }

    /// Negative steps move up. Stops at both ends.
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

    fn last_position(&self) -> u32 {
        self.visible.n_items().saturating_sub(1)
    }

    fn entry_at(&self, position: u32) -> Option<Entry> {
        let item = self
            .visible
            .item(position)
            .and_downcast::<glib::BoxedAnyObject>()?;

        Some(item.borrow::<Item>().entry.clone())
    }

    fn thumbnail_at(&self, position: u32) -> Option<gdk::Texture> {
        let item = self
            .items
            .item(position)
            .and_downcast::<glib::BoxedAnyObject>()?;

        item.borrow::<Item>().thumbnail.clone()
    }

    fn select(&self, position: u32) {
        if position < self.visible.n_items() {
            self.visible.set_selected(position);
            self.list
                .scroll_to(position, gtk::ListScrollFlags::NONE, None);
        }
    }

    fn remove_from_position(&self, start: u32) {
        let count = self.items.n_items() - start;
        self.items
            .splice(start, count, &[] as &[glib::BoxedAnyObject]);
    }
}

/// History indexes are `usize`, list positions `u32`.
fn position(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn new_list(
    items: &gio::ListStore,
    filter: &gtk::CustomFilter,
) -> (gtk::ListView, gtk::SingleSelection, gtk::Overlay) {
    let filtered = gtk::FilterListModel::new(Some(items.clone()), Some(filter.clone()));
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

    let empty = gtk::Label::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .can_target(false)
        .css_classes(["empty"])
        .build();
    show_empty(&empty, 0, 0);

    visible.connect_items_changed(glib::clone!(
        #[weak]
        items,
        #[weak]
        empty,
        move |visible, _, _, _| show_empty(&empty, visible.n_items(), items.n_items())
    ));

    let list_area = gtk::Overlay::builder().child(&scroll).build();
    list_area.add_overlay(&empty);

    (list, visible, list_area)
}

fn show_empty(label: &gtk::Label, shown: u32, total: u32) {
    label.set_visible(shown == 0);
    label.set_label(if total == 0 {
        "Nothing copied yet"
    } else {
        "No matches"
    });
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
