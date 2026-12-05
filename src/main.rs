//! Notes: a tiny always-on-top note window for Windows, built on GPUI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod doc;
mod editor;
mod store;
mod theme;
mod update;
mod win;

use gpui::{
    App, AppContext, Application, Bounds, KeyBinding, Pixels, TitlebarOptions, WindowBounds,
    WindowOptions, point, px, size,
};

use app::{
    Assets, COLLAPSED_H, CloseSettings, DeleteNote, MIN_W, NewNote, NextNote, NotesApp, PrevNote,
    ToggleSettings,
};
use store::{DEFAULT_SIZE, Store};

const SCREEN_MARGIN: f32 = 24.;

fn main() {
    // Dev hook: a separate data dir runs as an independent instance next to the installed app.
    let dev_dir = std::env::var_os("NOTES_DATA_DIR").map(std::path::PathBuf::from);
    if dev_dir.is_none() && !win::claim_single_instance() {
        return;
    }
    let dir = dev_dir.unwrap_or_else(store::default_dir);
    let store = Store::load(&dir);
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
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
            let bounds = initial_bounds(&store, cx);
            let on_top = store.settings.always_on_top;
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Notes".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                window_min_size: Some(size(px(MIN_W), px(COLLAPSED_H))),
                ..Default::default()
            };
            let Ok(window) = cx.open_window(options, |window, cx| {
                cx.new(|cx| NotesApp::new(store, dir, window, cx))
            }) else {
                eprintln!("notes: could not open window");
                cx.quit();
                return;
            };
            window
                .update(cx, |_, window, _| {
                    win::place_client_origin(window, bounds.origin);
                    win::set_topmost(window, on_top);
                })
                .ok();
            cx.activate(true);
        });
}

/// Saved geometry if its titlebar is still on a display, else the primary display's top-right.
fn initial_bounds(store: &Store, cx: &App) -> Bounds<Pixels> {
    let (w, h) = store
        .window
        .map_or(DEFAULT_SIZE, |ws| (ws.w.max(MIN_W), ws.h.max(COLLAPSED_H)));
    let window_size = size(px(w), px(h));
    if let Some(ws) = store.window {
        let grab = point(px(ws.x + 40.), px(ws.y + 15.));
        if let Some(area) = cx
            .displays()
            .iter()
            .map(|d| d.bounds())
            .find(|b| b.contains(&grab))
        {
            // Keep the whole window on the display it was last on.
            let x = px(ws.x)
                .min(area.right() - window_size.width)
                .max(area.left());
            let y = px(ws.y)
                .min(area.bottom() - window_size.height)
                .max(area.top());
            return Bounds::new(point(x, y), window_size);
        }
    }
    match cx.primary_display() {
        Some(d) => {
            let area = d.bounds();
            let origin = point(
                area.right() - window_size.width - px(SCREEN_MARGIN),
                area.top() + px(SCREEN_MARGIN),
            );
            Bounds::new(origin, window_size)
        }
        None => Bounds::centered(None, window_size, cx),
    }
}
