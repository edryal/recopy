use gtk::{glib, prelude::*};
use ksni::{MenuItem, TrayMethods, menu::StandardItem};

use crate::daemon::Daemon;

#[derive(Clone, Copy)]
enum Action {
    Show,
    Pause(bool),
    Clear,
    Quit,
}

/// Lives on ksni's thread, so it can't touch GTK.
/// It sends actions to the GTK thread instead, which runs them in `start`.
struct Tray {
    paused: bool,
    actions: async_channel::Sender<Action>,
}

impl Tray {
    fn send(&self, action: Action) {
        let _ = self.actions.try_send(action);
    }

    fn item(label: &str, icon: &str, action: Action) -> MenuItem<Self> {
        StandardItem {
            label: label.into(),
            icon_name: icon.into(),
            activate: Box::new(move |tray: &mut Self| {
                if let Action::Pause(paused) = action {
                    tray.paused = paused;
                }
                tray.send(action);
            }),
            ..Default::default()
        }
        .into()
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        env!("CARGO_PKG_NAME").into()
    }

    fn title(&self) -> String {
        "Recopy".into()
    }

    fn icon_name(&self) -> String {
        if self.paused {
            "media-playback-pause".into()
        } else {
            "edit-paste".into()
        }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: if self.paused {
                "Recopy (paused)".into()
            } else {
                "Recopy".into()
            },
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(Action::Show);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let pause = if self.paused {
            Self::item(
                "Resume recording",
                "media-playback-start",
                Action::Pause(false),
            )
        } else {
            Self::item(
                "Pause recording",
                "media-playback-pause",
                Action::Pause(true),
            )
        };

        vec![
            Self::item("Show history", "edit-paste", Action::Show),
            pause,
            MenuItem::Separator,
            Self::item("Clear history", "edit-clear-all", Action::Clear),
            MenuItem::Separator,
            Self::item("Quit", "application-exit", Action::Quit),
        ]
    }
}

pub fn start(app: gtk::Application, daemon: Daemon) {
    let (sender, receiver) = async_channel::unbounded();
    let tray = Tray {
        paused: daemon.is_paused(),
        actions: sender,
    };

    glib::spawn_future_local(async move {
        let _handle = match tray.spawn().await {
            Ok(handle) => handle,
            Err(e) => return eprintln!("tray icon unavailable: {e}"),
        };

        while let Ok(action) = receiver.recv().await {
            match action {
                Action::Show => daemon.window.show(),
                Action::Pause(paused) => daemon.set_paused(paused),
                Action::Clear => daemon.clear(),
                Action::Quit => app.quit(),
            }
        }
    });
}
