use gtk::{glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

/// Turns the window into a transparent layer over the whole monitor. It keeps
/// the keyboard while it's shown, so moving the mouse can't take focus away.
pub fn cover_screen(window: &gtk::ApplicationWindow) {
    window.init_layer_shell();
    window.set_namespace(Some(env!("CARGO_PKG_NAME")));
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_exclusive_zone(-1);
    for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
        window.set_anchor(edge, true);
    }
}

/// Runs `callback` when the empty, transparent part of the window is clicked.
pub fn on_click_outside(window: &gtk::ApplicationWindow, callback: impl Fn() + 'static) {
    let click = gtk::GestureClick::new();
    click.connect_released(glib::clone!(
        #[weak]
        window,
        move |_, _, x, y| {
            let clicked = window.pick(x, y, gtk::PickFlags::DEFAULT);
            if clicked.as_ref() == Some(window.upcast_ref()) {
                callback();
            }
        }
    ));
    window.add_controller(click);
}
