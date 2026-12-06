//! Persistence: serde model plus atomic load/save of `%APPDATA%\Notes\notes.json`.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 4;
/// Notes per window.
pub const MAX_NOTES: usize = 9;
/// Default window size (logical px); older files are raised to at least this.
pub const DEFAULT_SIZE: (f32, f32) = (400., 420.);
const FILE: &str = "notes.json";

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct NoteData {
    pub text: String,
    pub bold: Vec<Range<usize>>,
}

/// Per-window look.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Appearance {
    pub font: String,
    pub font_size: u32,
    /// Text color: 0 = Auto (theme ink), then accents. See `theme::text_color`.
    pub color: usize,
    /// Index into the note color themes.
    pub theme: usize,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            font: "Segoe UI".into(),
            font_size: 16,
            color: 0,
            theme: crate::theme::DEFAULT_THEME,
        }
    }
}

/// Settings shared by every window.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub auto_list: bool,
    pub always_on_top: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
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

/// One note window: up to `MAX_NOTES` notes plus its own look and geometry.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct WindowData {
    pub id: u64,
    pub notes: Vec<NoteData>,
    pub active: usize,
    pub geometry: Option<WinState>,
    pub appearance: Appearance,
}

impl Default for WindowData {
    fn default() -> Self {
        Self {
            id: 1,
            notes: vec![NoteData::default()],
            active: 0,
            geometry: None,
            appearance: Appearance::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Store {
    pub version: u32,
    pub windows: Vec<WindowData>,
    pub settings: Settings,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: VERSION,
            windows: vec![WindowData::default()],
            settings: Settings::default(),
        }
    }
}

/// The single-window shape of versions 1 to 3.
#[derive(Deserialize)]
#[serde(default)]
struct Legacy {
    version: u32,
    notes: Vec<NoteData>,
    active: usize,
    window: Option<WinState>,
    settings: LegacySettings,
}

impl Default for Legacy {
    fn default() -> Self {
        Self {
            version: 3,
            notes: Vec::new(),
            active: 0,
            window: None,
            settings: LegacySettings::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct LegacySettings {
    font: String,
    font_size: u32,
    color: usize,
    theme: usize,
    auto_list: bool,
    always_on_top: bool,
}

impl Default for LegacySettings {
    fn default() -> Self {
        let (a, s) = (Appearance::default(), Settings::default());
        Self {
            font: a.font,
            font_size: a.font_size,
            color: a.color,
            theme: a.theme,
            auto_list: s.auto_list,
            always_on_top: s.always_on_top,
        }
    }
}

impl Legacy {
    /// Upgrade to the current model. More than `MAX_NOTES` notes spill into extra windows.
    fn into_store(self) -> Store {
        let Legacy {
            version,
            mut notes,
            active,
            mut window,
            mut settings,
        } = self;
        if version < 2 {
            // v1 defaults were a 320x300 window and 14 px text; the new defaults are bigger.
            if let Some(w) = &mut window {
                w.w = w.w.max(DEFAULT_SIZE.0);
                w.expanded_h = w.expanded_h.max(DEFAULT_SIZE.1);
                if !w.collapsed {
                    w.h = w.h.max(DEFAULT_SIZE.1);
                }
            }
            if settings.font_size == 14 {
                settings.font_size = Appearance::default().font_size;
            }
        }
        if version == 2 {
            // OLED was inserted before Charcoal, shifting every theme index up by one.
            settings.theme += 1;
        }
        if notes.is_empty() {
            notes.push(NoteData::default());
        }
        let appearance = Appearance {
            font: settings.font,
            font_size: settings.font_size,
            color: settings.color,
            theme: settings.theme,
        };
        let windows = notes
            .chunks(MAX_NOTES)
            .enumerate()
            .map(|(i, chunk)| WindowData {
                id: i as u64 + 1,
                notes: chunk.to_vec(),
                active: if i == active / MAX_NOTES {
                    active % MAX_NOTES
                } else {
                    0
                },
                geometry: if i == 0 { window } else { None },
                appearance: appearance.clone(),
            })
            .collect();
        Store {
            version: VERSION,
            windows,
            settings: Settings {
                auto_list: settings.auto_list,
                always_on_top: settings.always_on_top,
            },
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
        if store.windows.is_empty() {
            store.windows.push(WindowData::default());
        }
        for w in &mut store.windows {
            if w.notes.is_empty() {
                w.notes.push(NoteData::default());
            }
            w.active = w.active.min(w.notes.len() - 1);
        }
        store.version = VERSION;
        store
    }

    /// Write `notes.json.tmp`, fsync, keep the previous file as `.bak`, then rename into place.
    /// The JSON is streamed through a buffer, so no whole-store byte vector is allocated.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let main = dir.join(FILE);
        let tmp = dir.join("notes.json.tmp");
        let mut file = BufWriter::new(File::create(&tmp)?);
        serde_json::to_writer_pretty(&mut file, self).map_err(io::Error::other)?;
        file.flush()?;
        file.get_ref().sync_all()?;
        drop(file);
        if main.exists() {
            fs::copy(&main, dir.join("notes.json.bak"))?;
        }
        fs::rename(&tmp, &main)
    }
}

/// `None` = missing file, `Some(Err)` = unreadable or invalid JSON. Files from before windows
/// existed (no `windows` key) are migrated.
fn read(path: &Path) -> Option<Result<Store, ()>> {
    let bytes = fs::read(path).ok()?;
    let parse = || {
        let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        if value.get("windows").is_some() {
            serde_json::from_value(value).ok()
        } else {
            serde_json::from_value::<Legacy>(value)
                .ok()
                .map(Legacy::into_store)
        }
    };
    Some(parse().ok_or(()))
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
        let a = WindowData {
            id: 1,
            notes: vec![
                NoteData {
                    text: "héllo
- a"
                    .into(),
                    bold: vec![0..3],
                },
                NoteData::default(),
            ],
            active: 1,
            geometry: Some(WinState {
                x: 10.,
                y: 20.,
                w: 320.,
                h: 300.,
                collapsed: true,
                expanded_h: 300.,
            }),
            appearance: Appearance {
                font: "Georgia".into(),
                font_size: 18,
                color: 3,
                theme: 4,
            },
        };
        let b = WindowData {
            id: 7,
            notes: vec![NoteData {
                text: "second".into(),
                bold: vec![],
            }],
            ..WindowData::default()
        };
        Store {
            windows: vec![a, b],
            settings: Settings {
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

    fn load_json(name: &str, json: &str) -> Store {
        let dir = temp(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(FILE), json).unwrap();
        Store::load(&dir)
    }

    #[test]
    fn v1_file_is_migrated() {
        let v1 = r#"{"version": 1, "notes": [{"text": "x"}], "settings": {"font_size": 14, "color": 2},
            "window": {"x": 5, "y": 6, "w": 320, "h": 300, "collapsed": false, "expanded_h": 300}}"#;
        let s = load_json("v1", v1);
        let w = &s.windows[0];
        let g = w.geometry.unwrap();
        assert_eq!(
            (s.version, w.appearance.font_size, w.appearance.color),
            (4, 16, 2)
        );
        assert_eq!((g.x, g.w, g.h, g.expanded_h), (5., 400., 420., 420.));
        assert_eq!(w.appearance.theme, crate::theme::DEFAULT_THEME);

        let custom = v1.replace("14", "18").replace(
            "\"h\": 300, \"collapsed\": false",
            "\"h\": 40, \"collapsed\": true",
        );
        let w = &load_json("v1b", &custom).windows[0];
        let g = w.geometry.unwrap();
        assert_eq!(w.appearance.font_size, 18, "custom size is kept");
        assert_eq!((g.h, g.expanded_h), (40., 420.), "collapsed height is kept");
    }

    #[test]
    fn v2_theme_index_shifts_past_oled() {
        let s = load_json(
            "v2",
            r#"{"version": 2, "notes": [{"text": "x"}], "settings": {"theme": 0}}"#,
        );
        assert_eq!(s.windows[0].appearance.theme, crate::theme::DEFAULT_THEME);
    }

    #[test]
    fn v3_file_becomes_one_window() {
        let v3 = r#"{"version": 3, "active": 1, "notes": [{"text": "a"}, {"text": "b"}],
            "window": {"x": 1, "y": 2, "w": 500, "h": 450, "collapsed": false, "expanded_h": 450},
            "settings": {"font": "Inter", "font_size": 20, "color": 1, "theme": 5,
                         "auto_list": false, "always_on_top": false}}"#;
        let s = load_json("v3", v3);
        assert_eq!(s.windows.len(), 1);
        let w = &s.windows[0];
        assert_eq!(
            (w.notes.len(), w.active, w.geometry.unwrap().w),
            (2, 1, 500.)
        );
        assert_eq!(
            w.appearance,
            Appearance {
                font: "Inter".into(),
                font_size: 20,
                color: 1,
                theme: 5
            }
        );
        assert_eq!(
            s.settings,
            Settings {
                auto_list: false,
                always_on_top: false
            }
        );
    }

    #[test]
    fn v3_overflow_spills_into_more_windows() {
        let notes: Vec<_> = (0..11).map(|i| format!(r#"{{"text": "n{i}"}}"#)).collect();
        let v3 = format!(
            r#"{{"version": 3, "active": 10, "notes": [{}]}}"#,
            notes.join(",")
        );
        let s = load_json("v3-overflow", &v3);
        let lens: Vec<_> = s.windows.iter().map(|w| w.notes.len()).collect();
        assert_eq!(lens, [9, 2]);
        assert_eq!(s.windows[1].notes[1].text, "n10");
        assert_eq!((s.windows[0].active, s.windows[1].active), (0, 1));
        assert_ne!(s.windows[0].id, s.windows[1].id);
    }

    #[test]
    fn missing_file_gives_default() {
        assert_eq!(Store::load(&temp("missing")), Store::default());
    }

    #[test]
    fn partial_json_fills_defaults_and_clamps() {
        let s = load_json(
            "partial",
            r#"{"windows": [{"active": 9, "notes": [{"text": "x"}]}]}"#,
        );
        let w = &s.windows[0];
        assert_eq!((w.active, w.notes[0].text.as_str()), (0, "x"));
        assert_eq!(w.appearance, Appearance::default());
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
