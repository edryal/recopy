mod confirm;
mod daemon;
mod entry;
mod export;
mod extract;
mod layer;
mod row;
mod search;
mod storage;
mod style;
mod tray;
mod window;

use std::{cell::OnceCell, rc::Rc};

use gtk::{gio, glib, prelude::*};

use crate::daemon::Daemon;

const APP_ID: &str = concat!("org.codeberg.edryal.", env!("CARGO_PKG_NAME"));
const MAX_COPY_SIZE: usize = 50 * 1024 * 1024;

/// - `recopy`           starts the daemon, or shows the window if it's running
/// - `recopy --toggle`  shows or hides the window
/// - `recopy store`     adds what's on stdin (for `wl-paste --watch`)
///
/// Only the first process becomes the daemon. Later ones pass their
/// arguments and stdin to it over D-Bus and exit.
fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    app.add_main_option(
        "toggle",
        glib::Char::from(b't'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Show or hide the history window",
        None,
    );

    if std::env::args().nth(1).as_deref() == Some("store") && !daemon_is_running(&app) {
        return glib::ExitCode::SUCCESS;
    }

    let daemon = Rc::new(OnceCell::new());

    app.connect_startup(glib::clone!(
        #[strong]
        daemon,
        move |app| match Daemon::start(app) {
            Ok(started) => {
                tray::start(app.clone(), started.clone());
                let _ = daemon.set(started);
            }
            Err(e) => {
                eprintln!("could not start: {e:#}");
                app.quit();
            }
        }
    ));

    app.connect_command_line(move |_, command| {
        if let Some(daemon) = daemon.get() {
            run_command(daemon, command);
        }

        glib::ExitCode::SUCCESS
    });

    app.run()
}

fn daemon_is_running(app: &gtk::Application) -> bool {
    app.register(gio::Cancellable::NONE).is_ok() && app.is_remote()
}

fn run_command(daemon: &Daemon, command: &gio::ApplicationCommandLine) {
    if command.options_dict().contains("toggle") {
        daemon.window.toggle();
        return;
    }

    let is_store = command.arguments().get(1).and_then(|arg| arg.to_str()) == Some("store");
    if !is_store {
        if command.is_remote() {
            daemon.window.show();
        }
        return;
    }

    // wl-paste sets this to "sensitive" for passwords and "clear" when the clipboard is emptied.
    let has_data = command
        .getenv("CLIPBOARD_STATE")
        .is_none_or(|state| state == "data");

    if has_data && let Some(stdin) = command.stdin() {
        let daemon = daemon.clone();

        // Holding on to `command` keeps the `store` process waiting until we're done reading.
        let command = command.clone();
        glib::spawn_future_local(async move {
            match read_all(&stdin).await {
                Ok(data) => daemon.add(data).await,
                Err(e) => {
                    eprintln!("store: {e:#}");
                    daemon.notify("Copy not saved to the history", &format!("{e:#}"));
                }
            }
            drop(command);
        });
    }
}

async fn read_all(stream: &gio::InputStream) -> anyhow::Result<Vec<u8>> {
    let mut data = Vec::new();

    loop {
        let chunk = stream
            .read_bytes_future(1024 * 1024, glib::Priority::DEFAULT)
            .await?;

        if chunk.is_empty() {
            return Ok(data);
        }

        if data.len() + chunk.len() > MAX_COPY_SIZE {
            anyhow::bail!("It's larger than {} MB.", MAX_COPY_SIZE / 1024 / 1024);
        }

        data.extend_from_slice(&chunk);
    }
}
