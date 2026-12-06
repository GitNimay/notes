//! Notes: a tiny always-on-top note window for Windows, built on GPUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod doc;
mod editor;
mod hub;
mod store;
mod theme;
mod update;
mod win;

use gpui::{AppContext, Application, KeyBinding};

use app::{Assets, CloseSettings, DeleteNote, NewNote, NextNote, PrevNote, ToggleSettings};
use hub::{Hub, Place};
use store::Store;

fn main() {
    // Dev hook: a separate data dir runs as an independent instance next to the installed app.
    let dev_dir = std::env::var_os("NOTES_DATA_DIR").map(std::path::PathBuf::from);
    if dev_dir.is_none() && !win::claim_single_instance() {
        return;
    }
    let dir = dev_dir.unwrap_or_else(store::default_dir);
    // Load off the main thread so the disk read overlaps platform setup and font registration.
    let load = {
        let dir = dir.clone();
        std::thread::spawn(move || Store::load(&dir))
    };
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut gpui::App| {
            app::register_fonts(cx);
            editor::bind_keys(cx);
            cx.bind_keys([
                KeyBinding::new("secondary-n", NewNote, None),
                KeyBinding::new("secondary-w", DeleteNote, None),
                KeyBinding::new("ctrl-tab", NextNote, None),
                KeyBinding::new("ctrl-shift-tab", PrevNote, None),
                KeyBinding::new("secondary-,", ToggleSettings, None),
                KeyBinding::new("escape", CloseSettings, None),
            ]);
            // If the loader thread failed, loading here keeps the same behaviour (and data).
            let store = load.join().unwrap_or_else(|_| Store::load(&dir));
            let windows = store.windows.clone();
            let hub = cx.new(|_| Hub::new(dir, store));
            // Every saved window comes back, in saved order (the first shows the update card).
            let opened = windows
                .into_iter()
                .enumerate()
                .filter_map(|(i, data)| hub::open_note_window(cx, &hub, data, Place::Restore(i)))
                .count();
            if opened == 0 {
                cx.quit();
                return;
            }
            hub.update(cx, |h, cx| h.start_update_loop(cx));
            cx.activate(true);
        });
}
