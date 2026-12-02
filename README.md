# recopy

Small clipboard history for wayland

![recopy](screenshots/recopy.png)

## Features

- Remembers text, images and copied files
- Opens instantly, everything is ready before you press the key
- Fuzzy search, also inside images (with `tesseract`)
- Filter by text, images or files
- Pin entries so they stay on top and are never cleared
- Copy images and text as files, to paste them into a file manager
- Tray icon to pause recording or clear the history
- Skips passwords copied from password managers

## Requirements

- A Wayland compositor with layer-shell support
- GTK 4.14 or newer and `gtk4-layer-shell`
- `wl-clipboard`
- Optional: `tesseract` to search the text inside images

On Arch:

```sh
sudo pacman -S gtk4 gtk4-layer-shell wl-clipboard
sudo pacman -S tesseract tesseract-data-eng   # optional
```

## Installation

```sh
git clone https://codeberg.org/edryal/recopy.git
cd recopy
make install
```

This installs `recopy` to `~/.local/bin` and adds it to your app launcher.
Make sure `~/.local/bin` is in your `PATH`.

## Usage

Start the daemon and the clipboard watchers with your session, and bind a key
to toggle the window. For example on Hyprland:

```lua
hl.exec_cmd("recopy")
hl.exec_cmd("wl-paste --type text --watch recopy store")
hl.exec_cmd("wl-paste --type image --watch recopy store")

hl.bind("F4", hl.dsp.exec_cmd("recopy --toggle"))
```

Selecting an entry copies it back to the clipboard. The history is stored in `~/.local/share/recopy`

## Keybinds

| Key | Action |
|---|---|
| Up, Ctrl + K, Ctrl + P | Move up one row |
| Down, Ctrl + J, Ctrl + N | Move down one row |
| Ctrl + U, Page Up | Jump 5 rows up |
| Ctrl + D, Page Down | Jump 5 rows down |
| Ctrl + G, Ctrl + Home | Jump to the top |
| Ctrl + Shift + G, Ctrl + End | Jump to the bottom |
| Enter, Click | Copy |
| Ctrl + Enter, Ctrl + Click | Copy as a file |
| Ctrl + S | Pin / unpin |
| Shift + Delete | Delete the entry |
| Tab / Shift + Tab | Next / previous filter tab |
| Esc | Close |

## Built with

- `gtk4`: bindings for GTK 4
- `gtk4-layer-shell`: turns the GTK window into a Wayland layer-shell surface
- `ksni`: system tray (async-io)
- `async-channel`: sending tray clicks to the GTK thread
- `blake3`: hashing copies to find duplicates
- `image`: thumbnails
- `serde` + `serde_json`: saving the history
- `directories`: standard locations that respect XDG
- `anyhow`: easy error handling

## License

[GPL-3.0](LICENSE)
