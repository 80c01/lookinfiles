//! User preferences kept in settings.ini (core/settings_store.rs)

#![forbid(unsafe_code)]

use crate::glib::{self};
use gtk4::glib::KeyFileFlags;
use std::ffi::{c_int, CStr};
use std::path::{Path, PathBuf};

/// SettingsEditor
pub const SETTINGS_EDITOR_NOTEPAD: c_int = 0;
pub const SETTINGS_EDITOR_VIM: c_int = 1;
pub const SETTINGS_EDITOR_EMACS: c_int = 2;

pub const SETTINGS_MIN_WIDTH: c_int = 400;
pub const SETTINGS_MIN_HEIGHT: c_int = 300;
pub const SETTINGS_MAX_SIZE: c_int = 16384;
pub const SETTINGS_MAX_COLUMN: c_int = 1000;
pub const SETTINGS_MAX_TIMER_MINUTES: c_int = 1440;

/// SettingsPanel
pub const SETTINGS_PANEL_KEEP: c_int = 0;
pub const SETTINGS_PANEL_SHOW: c_int = 1;
pub const SETTINGS_PANEL_HIDE: c_int = 2;

/// SettingsPlace
pub const SETTINGS_PLACE_KEEP: c_int = 0;
pub const SETTINGS_PLACE_BELOW: c_int = 1;
pub const SETTINGS_PLACE_BESIDE: c_int = 2;

/// SettingsSsh
pub const SETTINGS_SSH_AUTO: c_int = 0;
pub const SETTINGS_SSH_LIBSSH: c_int = 1;
pub const SETTINGS_SSH_OPENSSH: c_int = 2;

/// SettingsExpiry
pub const SETTINGS_EXPIRY_RESTART: c_int = 0;
pub const SETTINGS_EXPIRY_STOP: c_int = 1;
pub const SETTINGS_EXPIRY_COUNT_ON: c_int = 2;

const MIN_WIDTH: c_int = 400;
const MIN_HEIGHT: c_int = 300;
const MAX_SIZE: c_int = 16384;
const MAX_COLUMN: c_int = 1000;
const MAX_TIMER_MINUTES: c_int = 1440;

// SettingsPanel
const PANEL_KEEP: c_int = 0;
const PANEL_SHOW: c_int = 1;
const PANEL_HIDE: c_int = 2;
// SettingsPlace
const PLACE_KEEP: c_int = 0;
const PLACE_BELOW: c_int = 1;
const PLACE_BESIDE: c_int = 2;

const EXPIRY_NAMES: [&CStr; 3] = [c"restart", c"stop", c"count-on"];
const SSH_NAMES: [&CStr; 3] = [c"auto", c"libssh", c"openssh"];
/// The first is the default, not written
const SOLITAIRE_NAMES: [&CStr; 4] = [c"random", c"easy", c"medium", c"hard"];
const EDITOR_NAMES: [&CStr; 3] = [c"notepad", c"vim", c"emacs"];

/// The preferences
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Settings {
    pub editor: c_int,
    pub line_numbers: bool,
    pub wrap: bool,
    pub color_column: c_int,
    pub tagbar: bool,
    pub preview_tagbar: bool,
    pub minimap: bool,
    pub update_preview: bool,
    pub task_save_first: bool,
    pub latex_on_save: bool,
    pub auto_terminal: c_int,
    pub auto_preview: c_int,
    pub auto_tagbar: c_int,
    pub auto_terminal_place: c_int,
    pub clock_shown: bool,
    pub clock_12h: bool,
    pub clock_seconds: bool,
    pub timers_shown: bool,
    pub timer_minutes: c_int,
    pub timer_expiry: c_int,
    pub ssh: c_int,
    pub width: c_int,
    pub height: c_int,
    pub welcome: bool,
    pub solitaire_deal: c_int, // the deals of Solitaire: random, easy, medium, hard
    pub tarot_players: c_int,  // 3 to 5
}

impl Settings {
    /// Every field 0: the settings of an AppData before settings_load()
    pub const ZERO: Settings = Settings {
        editor: 0,
        line_numbers: false,
        wrap: false,
        color_column: 0,
        tagbar: false,
        preview_tagbar: false,
        minimap: false,
        update_preview: false,
        task_save_first: false,
        latex_on_save: false,
        auto_terminal: 0,
        auto_preview: 0,
        auto_tagbar: 0,
        auto_terminal_place: 0,
        clock_shown: false,
        clock_12h: false,
        clock_seconds: false,
        timers_shown: false,
        timer_minutes: 0,
        timer_expiry: 0,
        ssh: 0,
        width: 0,
        height: 0,
        welcome: false,
        solitaire_deal: 0,
        tarot_players: 0,
    };
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            editor: 0,
            line_numbers: false,
            wrap: false,
            color_column: 81,
            tagbar: false,
            preview_tagbar: false,
            minimap: true,
            update_preview: true,
            task_save_first: true,
            latex_on_save: true,
            auto_terminal: PANEL_KEEP,
            auto_preview: PANEL_KEEP,
            auto_tagbar: PANEL_KEEP,
            auto_terminal_place: PLACE_KEEP,
            clock_shown: true,
            clock_12h: false,
            clock_seconds: false,
            timers_shown: true,
            timer_minutes: 60,
            timer_expiry: 0,
            ssh: 0,
            width: 1000,
            height: 600,
            welcome: false,
            solitaire_deal: 0,
            tarot_players: 4,
        }
    }
}

/// The index of name in names (any case)
fn index_of(name: &[u8], names: &[&CStr]) -> Option<c_int> {
    names.iter().position(|n| n.to_bytes().eq_ignore_ascii_case(name)).map(|i| i as c_int)
}

/// The editor (SETTINGS_EDITOR_*) named name (any case)
pub fn settings_editor_parse(name: &[u8]) -> Option<c_int> {
    index_of(name, &EDITOR_NAMES)
}

/// The name of an editor ("notepad" when unknown)
pub fn settings_editor_name(editor: c_int) -> &'static CStr {
    EDITOR_NAMES.get(editor as u32 as usize).unwrap_or(&EDITOR_NAMES[0])
}

/// app_config_path()/settings.ini
pub fn settings_store_path() -> PathBuf {
    crate::core::app_paths::app_config_path().join("settings.ini")
}

const LAYOUTS: &CStr = c"Layouts";

/// A GKeyFile, its groups and keys as C string literals (ASCII)
struct KeyFile(gtk4::glib::KeyFile);

fn name(s: &CStr) -> &str {
    s.to_str().unwrap_or_default()
}

impl KeyFile {
    fn new() -> Self {
        KeyFile(gtk4::glib::KeyFile::new())
    }

    fn load(&self, path: &Path, flags: KeyFileFlags) -> bool {
        self.0.load_from_file(path, flags).is_ok()
    }

    fn has_key(&self, group: &CStr, key: &CStr) -> bool {
        self.0.has_key(name(group), name(key)).unwrap_or(false)
    }

    fn string(&self, group: &CStr, key: &CStr) -> Option<Vec<u8>> {
        self.0.string(name(group), name(key)).ok().map(|v| v.as_bytes().to_vec())
    }

    fn boolean(&self, group: &CStr, key: &CStr) -> Option<bool> {
        self.0.boolean(name(group), name(key)).ok()
    }

    fn integer(&self, group: &CStr, key: &CStr) -> Option<c_int> {
        self.0.integer(name(group), name(key)).ok()
    }

    fn set_string(&self, group: &CStr, key: &CStr, value: &CStr) {
        self.0.set_string(name(group), name(key), name(value));
    }

    fn set_boolean(&self, group: &CStr, key: &CStr, value: bool) {
        self.0.set_boolean(name(group), name(key), value);
    }

    fn set_integer(&self, group: &CStr, key: &CStr, value: c_int) {
        self.0.set_integer(name(group), name(key), value);
    }

    fn remove_key(&self, group: &CStr, key: &CStr) {
        let _ = self.0.remove_key(name(group), name(key));
    }

    /// Creates the file's folder (0700), then saves
    fn save(&self, path: &Path) -> Result<(), gtk4::glib::Error> {
        if let Some(dir) = path.parent() {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            let _ = builder.create(dir);
        }
        self.0.save_to_file(path)
    }
}

/// A panel rule: true shows, false hides, missing or invalid keeps
fn read_panel(kf: &KeyFile, key: &CStr) -> c_int {
    if !kf.has_key(LAYOUTS, key) {
        return PANEL_KEEP;
    }
    match kf.boolean(LAYOUTS, key) {
        Some(true) => PANEL_SHOW,
        Some(false) => PANEL_HIDE,
        None => PANEL_KEEP,
    }
}

fn write_panel(kf: &KeyFile, key: &CStr, panel: c_int) {
    if panel == PANEL_KEEP {
        kf.remove_key(LAYOUTS, key);
    } else {
        kf.set_boolean(LAYOUTS, key, panel == PANEL_SHOW);
    }
}

fn read_int(kf: &KeyFile, group: &CStr, key: &CStr, min: c_int, max: c_int, def: c_int) -> c_int {
    kf.integer(group, key).filter(|v| (min..=max).contains(v)).unwrap_or(def)
}

/// The settings of the file at path in s (the defaults first); false
/// when it cannot be read
pub fn load(path: Option<&Path>, s: &mut Settings) -> bool {
    *s = Settings::default();
    let kf = KeyFile::new();
    if !path.is_some_and(|p| kf.load(p, KeyFileFlags::NONE)) {
        return false;
    }
    let bool_of = |group: &CStr, key: &CStr, def: bool| kf.boolean(group, key).map_or(def, bool::from);
    if let Some(i) = kf.string(c"Editor", c"mode").and_then(|m| index_of(&m, &EDITOR_NAMES)) {
        s.editor = i;
    }
    s.line_numbers = bool_of(c"Editor", c"line-numbers", s.line_numbers);
    s.wrap = bool_of(c"Editor", c"wrap", s.wrap);
    s.tagbar = bool_of(c"Editor", c"tagbar", s.tagbar);
    s.preview_tagbar = bool_of(c"Preview", c"tagbar", s.preview_tagbar);
    s.minimap = bool_of(c"Editor", c"minimap", s.minimap);
    s.update_preview = bool_of(c"Editor", c"update-preview", s.update_preview);
    s.task_save_first = bool_of(c"Tasks", c"save-first", s.task_save_first);
    s.latex_on_save = bool_of(c"LaTeX", c"compile-on-save", s.latex_on_save);
    s.auto_terminal = read_panel(&kf, c"auto-terminal");
    s.auto_preview = read_panel(&kf, c"auto-preview");
    s.auto_tagbar = read_panel(&kf, c"auto-tagbar");
    s.auto_terminal_place = match kf.string(LAYOUTS, c"auto-terminal-place").as_deref() {
        Some(b"below") => PLACE_BELOW,
        Some(b"beside") => PLACE_BESIDE,
        _ => PLACE_KEEP,
    };
    s.color_column = read_int(&kf, c"Editor", c"color-column", 0, MAX_COLUMN, s.color_column);
    s.clock_shown = bool_of(c"Clock", c"clock", s.clock_shown);
    s.clock_12h = match kf.string(c"Clock", c"clock-format").as_deref() {
        Some(b"12h") => true,
        Some(b"24h") => false,
        _ => s.clock_12h,
    };
    s.clock_seconds = bool_of(c"Clock", c"clock-seconds", s.clock_seconds);
    s.timers_shown = bool_of(c"Clock", c"timers", s.timers_shown);
    s.timer_minutes = read_int(&kf, c"Clock", c"timer-minutes", 0, MAX_TIMER_MINUTES, s.timer_minutes);
    if let Some(i) = kf.string(c"Clock", c"timer-expiry").and_then(|v| index_of(&v, &EXPIRY_NAMES)) {
        s.timer_expiry = i;
    }
    s.ssh = kf.string(c"Remote", c"ssh").and_then(|v| index_of(glib::strip(&v), &SSH_NAMES)).unwrap_or(0);
    s.width = read_int(&kf, c"Window", c"width", MIN_WIDTH, MAX_SIZE, s.width);
    s.height = read_int(&kf, c"Window", c"height", MIN_HEIGHT, MAX_SIZE, s.height);
    s.welcome = bool_of(c"Window", c"welcome", s.welcome);
    s.solitaire_deal = kf.string(c"Games", c"solitaire-deal").and_then(|v| index_of(&v, &SOLITAIRE_NAMES)).unwrap_or(0);
    s.tarot_players = read_int(&kf, c"Games", c"tarot-players", 3, 5, s.tarot_players);
    true
}

/// The settings of the file at path (the defaults where it has none)
pub fn settings_store_load(path: &Path) -> Settings {
    let mut s = Settings::default();
    load(Some(path), &mut s);
    s
}

/// Write s into the file at path (its other groups and comments kept),
/// its folder created
pub fn settings_store_save(path: &Path, s: &Settings) -> Result<(), gtk4::glib::Error> {
    let kf = KeyFile::new();
    kf.load(path, KeyFileFlags::KEEP_COMMENTS);
    let on = |v: bool| v;
    kf.set_string(c"Editor", c"mode", settings_editor_name(s.editor));
    kf.set_boolean(c"Editor", c"line-numbers", on(s.line_numbers));
    kf.set_boolean(c"Editor", c"wrap", on(s.wrap));
    kf.set_boolean(c"Editor", c"tagbar", on(s.tagbar));
    kf.set_boolean(c"Editor", c"minimap", on(s.minimap));
    kf.set_boolean(c"Editor", c"update-preview", on(s.update_preview));
    kf.set_boolean(c"Tasks", c"save-first", on(s.task_save_first));
    kf.set_boolean(c"LaTeX", c"compile-on-save", on(s.latex_on_save));
    kf.set_boolean(c"Preview", c"tagbar", on(s.preview_tagbar));
    kf.set_integer(c"Editor", c"color-column", s.color_column);
    write_panel(&kf, c"auto-terminal", s.auto_terminal);
    write_panel(&kf, c"auto-preview", s.auto_preview);
    write_panel(&kf, c"auto-tagbar", s.auto_tagbar);
    if s.auto_terminal_place == PLACE_KEEP {
        kf.remove_key(LAYOUTS, c"auto-terminal-place");
    } else {
        kf.set_string(
            LAYOUTS,
            c"auto-terminal-place",
            if s.auto_terminal_place == PLACE_BELOW { c"below" } else { c"beside" },
        );
    }
    kf.set_boolean(c"Clock", c"clock", on(s.clock_shown));
    kf.set_string(c"Clock", c"clock-format", if on(s.clock_12h) { c"12h" } else { c"24h" });
    kf.set_boolean(c"Clock", c"clock-seconds", on(s.clock_seconds));
    kf.set_boolean(c"Clock", c"timers", on(s.timers_shown));
    kf.set_integer(c"Clock", c"timer-minutes", s.timer_minutes);
    kf.set_string(
        c"Clock",
        c"timer-expiry",
        EXPIRY_NAMES.get(s.timer_expiry as u32 as usize).unwrap_or(&EXPIRY_NAMES[0]),
    );
    kf.set_string(c"Remote", c"ssh", SSH_NAMES.get(s.ssh as u32 as usize).unwrap_or(&SSH_NAMES[0]));
    kf.set_integer(c"Window", c"width", s.width);
    kf.set_integer(c"Window", c"height", s.height);
    kf.set_boolean(c"Window", c"welcome", on(s.welcome));
    match SOLITAIRE_NAMES.get(s.solitaire_deal as u32 as usize) {
        Some(deal) if s.solitaire_deal != 0 => kf.set_string(c"Games", c"solitaire-deal", deal),
        _ => kf.remove_key(c"Games", c"solitaire-deal"),
    }
    kf.set_integer(c"Games", c"tarot-players", s.tarot_players);
    kf.save(path)
}
