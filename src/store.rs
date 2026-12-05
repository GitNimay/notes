//! Persistence: serde model plus atomic load/save of `%APPDATA%\Notes\notes.json`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 3;
/// Default window size (logical px); older files are raised to at least this.
pub const DEFAULT_SIZE: (f32, f32) = (400., 420.);
const FILE: &str = "notes.json";

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct NoteData {
    pub text: String,
    pub bold: Vec<Range<usize>>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub font: String,
    pub font_size: u32,
    /// Text color: 0 = Auto (theme ink), then accents. See `theme::text_color`.
    pub color: usize,
    /// Index into the note color themes.
    pub theme: usize,
    pub auto_list: bool,
    pub always_on_top: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font: "Segoe UI".into(),
            font_size: 16,
            color: 0,
            theme: crate::theme::DEFAULT_THEME,
            auto_list: true,
            always_on_top: true,
        }
    }
}

/// Window geometry in logical pixels. `h` is the current height, `expanded_h` the height to
/// return to when `collapsed`.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct WinState {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub collapsed: bool,
    pub expanded_h: f32,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Store {
    pub version: u32,
    pub notes: Vec<NoteData>,
    pub active: usize,
    pub window: Option<WinState>,
    pub settings: Settings,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: VERSION,
            notes: vec![NoteData::default()],
            active: 0,
            window: None,
            settings: Settings::default(),
        }
    }
}

pub fn default_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Notes")
}

impl Store {
    /// Load from `dir`; on corruption fall back to the backup, else start fresh.
    /// A corrupt file is moved aside, never overwritten.
    pub fn load(dir: &Path) -> Self {
        let main = dir.join(FILE);
        let mut store = match read(&main) {
            Some(Ok(store)) => store,
            found => {
                if matches!(found, Some(Err(()))) {
                    // Best effort: if the rename fails we just keep the file where it is.
                    let _ = fs::rename(&main, dir.join("notes.corrupt.json"));
                }
                read(&dir.join("notes.json.bak"))
                    .and_then(Result::ok)
                    .unwrap_or_default()
            }
        };
        if store.notes.is_empty() {
            store.notes.push(NoteData::default());
        }
        store.active = store.active.min(store.notes.len() - 1);
        store.migrate();
        store
    }

    /// Upgrade a file written by an older version.
    fn migrate(&mut self) {
        if self.version < 2 {
            // v1 defaults were a 320x300 window and 14 px text; the new defaults are bigger.
            if let Some(w) = &mut self.window {
                w.w = w.w.max(DEFAULT_SIZE.0);
                w.expanded_h = w.expanded_h.max(DEFAULT_SIZE.1);
                if !w.collapsed {
                    w.h = w.h.max(DEFAULT_SIZE.1);
                }
            }
            if self.settings.font_size == 14 {
                self.settings.font_size = Settings::default().font_size;
            }
        }
        if self.version == 2 {
            // OLED was inserted before Charcoal, shifting every theme index up by one.
            self.settings.theme += 1;
        }
        self.version = VERSION;
    }

    /// Write `notes.json.tmp`, fsync, keep the previous file as `.bak`, then rename into place.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let main = dir.join(FILE);
        let tmp = dir.join("notes.json.tmp");
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(self).map_err(io::Error::other)?)?;
        file.sync_all()?;
        drop(file);
        if main.exists() {
            fs::copy(&main, dir.join("notes.json.bak"))?;
        }
        fs::rename(&tmp, &main)
    }
}

/// `None` = missing file, `Some(Err)` = unreadable or invalid JSON.
fn read(path: &Path) -> Option<Result<Store, ()>> {
    let bytes = fs::read(path).ok()?;
    Some(serde_json::from_slice(&bytes).map_err(|_| ()))
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notes-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample() -> Store {
        Store {
            notes: vec![
                NoteData {
                    text: "héllo\n- a".into(),
                    bold: vec![0..3],
                },
                NoteData::default(),
            ],
            active: 1,
            window: Some(WinState {
                x: 10.,
                y: 20.,
                w: 320.,
                h: 300.,
                collapsed: true,
                expanded_h: 300.,
            }),
            settings: Settings {
                font: "Georgia".into(),
                font_size: 18,
                color: 3,
                theme: 4,
                auto_list: false,
                always_on_top: false,
            },
            ..Store::default()
        }
    }

    #[test]
    fn roundtrip() {
        let dir = temp("roundtrip");
        sample().save(&dir).unwrap();
        assert_eq!(Store::load(&dir), sample());
        assert!(!dir.join("notes.json.tmp").exists());
    }

    #[test]
    fn v1_file_is_migrated() {
        let dir = temp("v1");
        fs::create_dir_all(&dir).unwrap();
        let v1 = r#"{"version": 1, "notes": [{"text": "x"}], "settings": {"font_size": 14, "color": 2},
            "window": {"x": 5, "y": 6, "w": 320, "h": 300, "collapsed": false, "expanded_h": 300}}"#;
        fs::write(dir.join(FILE), v1).unwrap();
        let s = Store::load(&dir);
        let w = s.window.unwrap();
        assert_eq!(
            (s.version, s.settings.font_size, s.settings.color),
            (3, 16, 2)
        );
        assert_eq!((w.x, w.w, w.h, w.expanded_h), (5., 400., 420., 420.));
        assert_eq!(s.settings.theme, crate::theme::DEFAULT_THEME);

        let custom = v1.replace("14", "18").replace(
            "\"h\": 300, \"collapsed\": false",
            "\"h\": 40, \"collapsed\": true",
        );
        fs::write(dir.join(FILE), custom).unwrap();
        let s = Store::load(&dir);
        let w = s.window.unwrap();
        assert_eq!(s.settings.font_size, 18, "custom size is kept");
        assert_eq!((w.h, w.expanded_h), (40., 420.), "collapsed height is kept");
    }

    #[test]
    fn v2_theme_index_shifts_past_oled() {
        let dir = temp("v2");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(FILE),
            r#"{"version": 2, "notes": [{"text": "x"}], "settings": {"theme": 0}}"#,
        )
        .unwrap();
        assert_eq!(
            Store::load(&dir).settings.theme,
            crate::theme::DEFAULT_THEME
        );
    }

    #[test]
    fn missing_file_gives_default() {
        assert_eq!(Store::load(&temp("missing")), Store::default());
    }

    #[test]
    fn partial_json_fills_defaults_and_clamps() {
        let dir = temp("partial");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE), r#"{"active": 9, "notes": [{"text": "x"}]}"#).unwrap();
        let s = Store::load(&dir);
        assert_eq!((s.active, s.notes[0].text.as_str()), (0, "x"));
        assert_eq!(s.settings, Settings::default());
    }

    #[test]
    fn second_save_keeps_backup() {
        let dir = temp("bak");
        Store::default().save(&dir).unwrap();
        sample().save(&dir).unwrap();
        let bak: Store =
            serde_json::from_slice(&fs::read(dir.join("notes.json.bak")).unwrap()).unwrap();
        assert_eq!(bak, Store::default());
    }

    #[test]
    fn corrupt_main_falls_back_to_bak_and_is_kept() {
        let dir = temp("corrupt-bak");
        Store::default().save(&dir).unwrap();
        sample().save(&dir).unwrap();
        fs::write(dir.join(FILE), "{ nope").unwrap();
        assert_eq!(Store::load(&dir), Store::default());
        assert_eq!(
            fs::read_to_string(dir.join("notes.corrupt.json")).unwrap(),
            "{ nope"
        );
    }

    #[test]
    fn corrupt_everything_starts_fresh() {
        let dir = temp("corrupt-all");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE), "garbage").unwrap();
        fs::write(dir.join("notes.json.bak"), "also garbage").unwrap();
        assert_eq!(Store::load(&dir), Store::default());
        assert!(dir.join("notes.corrupt.json").exists());
    }
}
