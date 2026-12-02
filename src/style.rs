use gtk::gdk;

/// Above the user's GTK theme (`~/.config/gtk-4.0/gtk.css`), so the theme can't override it.
const PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_USER + 1;

pub fn load(display: &gdk::Display) {
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("../assets/style.css"));
    gtk::style_context_add_provider_for_display(display, &css, PRIORITY);
}
