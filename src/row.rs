use gtk::{gdk, glib, pango, prelude::*};

use crate::entry::{Entry, Kind};

const THUMBNAIL_HEIGHT: i32 = 120;
const LABEL_LENGTH: usize = 200;

/// One row of the list.
pub struct Item {
    pub entry: Entry,
    pub thumbnail: Option<gdk::Texture>,
    pub search_text: String,
    label: String,
}

impl Item {
    pub fn boxed(entry: Entry, thumbnail: Option<gdk::Texture>) -> glib::BoxedAnyObject {
        glib::BoxedAnyObject::new(Self {
            search_text: entry.text.to_lowercase(),
            label: entry.text.chars().take(LABEL_LENGTH).collect(),
            entry,
            thumbnail,
        })
    }
}

/// Rows are created once in `setup` and reused for different entries in `bind`,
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
    let icon = gtk::Image::from_icon_name("folder-documents-symbolic");
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Contain)
        .height_request(THUMBNAIL_HEIGHT)
        .halign(gtk::Align::Start)
        .build();
    let label = gtk::Label::builder()
        .xalign(0.0)
        .hexpand(true)
        .single_line_mode(true)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    let pin = gtk::Image::builder()
        .icon_name("view-pin-symbolic")
        .halign(gtk::Align::End)
        .hexpand(true)
        .build();

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&picture);
    row.append(&icon);
    row.append(&label);
    row.append(&pin);

    row
}

fn bind_row(list_item: &gtk::ListItem) -> Option<()> {
    let item = list_item.item().and_downcast::<glib::BoxedAnyObject>()?;
    let row = list_item.child()?;

    let picture = row.first_child().and_downcast::<gtk::Picture>()?;
    let icon = picture.next_sibling()?;
    let label = icon.next_sibling().and_downcast::<gtk::Label>()?;
    let pin = label.next_sibling()?;

    let item = item.borrow::<Item>();
    let kind = item.entry.kind;

    picture.set_visible(kind == Kind::Image);
    picture.set_paintable(item.thumbnail.as_ref());
    icon.set_visible(kind == Kind::Files);
    label.set_visible(item.thumbnail.is_none());
    label.set_label(&item.label);
    pin.set_visible(item.entry.pinned);

    Some(())
}
