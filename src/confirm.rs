use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, glib, prelude::*};

use crate::layer;

type Callback = Box<dyn FnOnce()>;

/// A small yes/no question in its own window, styled by our CSS like the panel.
#[derive(Clone)]
pub struct Confirm {
    window: gtk::ApplicationWindow,
    question: gtk::Label,
    detail: gtk::Label,
    cancel: gtk::Button,
    accept: gtk::Button,
    on_accept: Rc<RefCell<Option<Callback>>>,
}

impl Confirm {
    pub fn new(app: &gtk::Application) -> Self {
        let question = gtk::Label::builder()
            .css_classes(["confirm-question"])
            .build();
        let detail = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["confirm-detail"])
            .build();

        let cancel = gtk::Button::with_label("Cancel");
        let accept = gtk::Button::builder().css_classes(["danger"]).build();

        let buttons = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .homogeneous(true)
            .build();

        buttons.append(&cancel);
        buttons.append(&accept);

        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .css_classes(["confirm"])
            .build();

        card.append(&question);
        card.append(&detail);
        card.append(&buttons);

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(env!("CARGO_PKG_NAME"))
            .hide_on_close(true)
            .css_classes(["recopy"])
            .child(&card)
            .build();

        layer::cover_screen(&window);

        let confirm = Self {
            window,
            question,
            detail,
            cancel,
            accept,
            on_accept: Rc::default(),
        };

        confirm.connect_signals();
        confirm
    }

    /// `on_accept` runs only if the accept button is clicked.
    /// Cancel, Escape and clicking outside just close the question.
    pub fn ask(
        &self,
        question: &str,
        detail: &str,
        accept: &str,
        on_accept: impl FnOnce() + 'static,
    ) {
        self.question.set_label(question);
        self.detail.set_label(detail);
        self.accept.set_label(accept);
        self.on_accept.replace(Some(Box::new(on_accept)));
        self.window.present();
        self.cancel.grab_focus();
    }

    fn close(&self) {
        self.on_accept.take();
        self.window.set_visible(false);
    }

    fn connect_signals(&self) {
        let this = self.clone();
        self.cancel.connect_clicked(move |_| this.close());

        let this = self.clone();
        self.accept.connect_clicked(move |_| {
            let on_accept = this.on_accept.take();
            this.close();
            if let Some(on_accept) = on_accept {
                on_accept();
            }
        });

        let this = self.clone();
        layer::on_click_outside(&self.window, move || this.close());

        let keys = gtk::EventControllerKey::new();
        let this = self.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                this.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.window.add_controller(keys);
    }
}
