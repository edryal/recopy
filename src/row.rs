use gtk::{gdk, glib, pango, prelude::*};

use crate::entry::{self, Entry, Kind};

const THUMBNAIL_HEIGHT: i32 = 120;
const LABEL_LENGTH: usize = 200;

pub struct Item {
    pub entry: Entry,
    pub thumbnail: Option<gdk::Texture>,
    pub search_text: String,
    label: String,
}

impl Item {
    pub fn boxed(entry: Entry, thumbnail: Option<gdk::Texture>) -> glib::BoxedAnyObject {
        let search_text = match &entry.image_text {
            Some(image_text) => format!("{} {image_text}", entry.text),
            None => entry.text.clone(),
        };

        glib::BoxedAnyObject::new(Self {
            search_text: search_text.to_lowercase(),
            label: entry.text.chars().take(LABEL_LENGTH).collect(),
            entry,
            thumbnail,
        })
    }
}

/// Rows are created once in `setup` and reused for other entries in `bind`,
/// so `bind` has to set every widget of the row.
pub fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();

    factory.connect_setup(|_, list_item| {
        if let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() {
            list_item.set_child(Some(&new_row()));
        }
    });

    factory.connect_bind(|_, list_item| {
        if let Some(list_item) = list_item.downcast_ref::<gtk::ListItem>() {
            bind_row(list_item);
        }
    });

    factory
}

fn new_row() -> gtk::Box {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .height_request(THUMBNAIL_HEIGHT)
        .hexpand(true)
        .halign(gtk::Align::Start)
        .build();

    let icon = gtk::Image::from_icon_name("folder-documents-symbolic");

    let label = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .single_line_mode(true)
        .ellipsize(pango::EllipsizeMode::End)
        .build();

    let pin = gtk::Image::from_icon_name("view-pin-symbolic");

    let age = gtk::Label::builder()
        .valign(gtk::Align::Start)
        .css_classes(["age"])
        .build();

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&picture);
    row.append(&icon);
    row.append(&label);
    row.append(&pin);
    row.append(&age);

    row
}

fn bind_row(list_item: &gtk::ListItem) -> Option<()> {
    let item = list_item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let row = list_item.child()?;

    let picture = row.first_child().and_downcast::<gtk::Picture>()?;
    let icon = picture.next_sibling()?;
    let label = icon.next_sibling().and_downcast::<gtk::Label>()?;
    let pin = label.next_sibling()?;
    let age = pin.next_sibling().and_downcast::<gtk::Label>()?;

    let item = item.borrow::<Item>();
    let kind = item.entry.kind;

    picture.set_visible(kind == Kind::Image);
    picture.set_paintable(item.thumbnail.as_ref());
    icon.set_visible(kind == Kind::Files);
    label.set_visible(item.thumbnail.is_none());
    label.set_label(&item.label);
    pin.set_visible(item.entry.pinned);
    age.set_label(&entry::age(item.entry.copied_at, entry::now()));

    Some(())
}
