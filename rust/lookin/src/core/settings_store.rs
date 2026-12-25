//! User preferences kept in settings.ini (core/settings_store.rs)

#![forbid(unsafe_code)]

use crate::core::countdown::TimerExpiry;
use crate::glib::{self};
use gtk4::glib::KeyFileFlags;
use std::ffi::{c_int, CStr};
use std::path::{Path, PathBuf};

/// The keys of the editor a new tab has
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EditorKeys {
    Notepad,
    Vim,
    Emacs,
}

pub const SETTINGS_MIN_WIDTH: c_int = 400;
pub const SETTINGS_MIN_HEIGHT: c_int = 300;
pub const SETTINGS_MAX_SIZE: c_int = 16384;
pub const SETTINGS_MAX_COLUMN: c_int = 1000;
pub const SETTINGS_MAX_TIMER_MINUTES: c_int = 1440;

/// What selecting a file does to a panel
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PanelRule {
    Keep,
    Show,
    Hide,
}

/// Where selecting a file puts the terminal
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlaceRule {
    Keep,
    Below,
    Beside,
}

/// The program or library that connects to the machines
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SshChoice {
    Auto,
    Libssh,
    Openssh,
}

const MIN_WIDTH: c_int = 400;
const MIN_HEIGHT: c_int = 300;
const MAX_SIZE: c_int = 16384;
const MAX_COLUMN: c_int = 1000;
const MAX_TIMER_MINUTES: c_int = 1440;

// SettingsPanel
// SettingsPlace

const EXPIRIES: [(&CStr, TimerExpiry); 3] =
    [(c"restart", TimerExpiry::Restart), (c"stop", TimerExpiry::Stop), (c"count-on", TimerExpiry::CountOn)];
const SSH_CHOICES: [(&CStr, SshChoice); 3] =
    [(c"auto", SshChoice::Auto), (c"libssh", SshChoice::Libssh), (c"openssh", SshChoice::Openssh)];
/// The first is the default, not written
const SOLITAIRE_NAMES: [&CStr; 4] = [c"random", c"easy", c"medium", c"hard"];
const EDITORS: [(&CStr, EditorKeys); 3] =
    [(c"notepad", EditorKeys::Notepad), (c"vim", EditorKeys::Vim), (c"emacs", EditorKeys::Emacs)];

/// The preferences
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Settings {
    pub editor: EditorKeys,
    pub line_numbers: bool,
    pub wrap: bool,
    pub color_column: c_int,
    pub tagbar: bool,
    pub preview_tagbar: bool,
    pub minimap: bool,
    pub update_preview: bool,
    pub task_save_first: bool,
    pub latex_on_save: bool,
    pub auto_terminal: PanelRule,
    pub auto_preview: PanelRule,
    pub auto_tagbar: PanelRule,
    pub auto_terminal_place: PlaceRule,
    pub clock_shown: bool,
    pub clock_12h: bool,
    pub clock_seconds: bool,
    pub timers_shown: bool,
    pub timer_minutes: c_int,
    pub timer_expiry: TimerExpiry,
    pub ssh: SshChoice,
    pub width: c_int,
    pub height: c_int,
    pub welcome: bool,
    pub solitaire_deal: c_int, // the deals of Solitaire: random, easy, medium, hard
    pub tarot_players: c_int,  // 3 to 5
}

impl Settings {
    /// Every field 0: the settings of an AppData before settings_load()
    pub const ZERO: Settings = Settings {
        editor: EditorKeys::Notepad,
        line_numbers: false,
        wrap: false,
        color_column: 0,
        tagbar: false,
        preview_tagbar: false,
        minimap: false,
        update_preview: false,
        task_save_first: false,
        latex_on_save: false,
        auto_terminal: PanelRule::Keep,
        auto_preview: PanelRule::Keep,
        auto_tagbar: PanelRule::Keep,
        auto_terminal_place: PlaceRule::Keep,
        clock_shown: false,
        clock_12h: false,
        clock_seconds: false,
        timers_shown: false,
        timer_minutes: 0,
        timer_expiry: TimerExpiry::Restart,
        ssh: SshChoice::Auto,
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
            editor: EditorKeys::Notepad,
            line_numbers: false,
            wrap: false,
            color_column: 81,
            tagbar: false,
            preview_tagbar: false,
            minimap: true,
            update_preview: true,
            task_save_first: true,
            latex_on_save: true,
            auto_terminal: PanelRule::Keep,
            auto_preview: PanelRule::Keep,
            auto_tagbar: PanelRule::Keep,
            auto_terminal_place: PlaceRule::Keep,
            clock_shown: true,
            clock_12h: false,
            clock_seconds: false,
            timers_shown: true,
            timer_minutes: 60,
            timer_expiry: TimerExpiry::Restart,
            ssh: SshChoice::Auto,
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

/// The choice named name (any case)
fn choice_named<T: Copy>(name: &[u8], choices: &[(&CStr, T)]) -> Option<T> {
    choices.iter().find(|(n, _)| n.to_bytes().eq_ignore_ascii_case(name)).map(|&(_, v)| v)
}

/// The name of a choice in the file
fn choice_name<T: PartialEq>(value: T, choices: &[(&'static CStr, T)]) -> &'static CStr {
    choices.iter().find(|(_, v)| *v == value).unwrap_or(&choices[0]).0
}

/// The editor keys named name (any case)
pub fn settings_editor_parse(name: &[u8]) -> Option<EditorKeys> {
    choice_named(name, &EDITORS)
}

/// The name of the editor keys
pub fn settings_editor_name(editor: EditorKeys) -> &'static CStr {
    choice_name(editor, &EDITORS)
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
fn read_panel(kf: &KeyFile, key: &CStr) -> PanelRule {
    if !kf.has_key(LAYOUTS, key) {
        return PanelRule::Keep;
    }
    match kf.boolean(LAYOUTS, key) {
        Some(true) => PanelRule::Show,
        Some(false) => PanelRule::Hide,
        None => PanelRule::Keep,
    }
}

fn write_panel(kf: &KeyFile, key: &CStr, panel: PanelRule) {
    if panel == PanelRule::Keep {
        kf.remove_key(LAYOUTS, key);
    } else {
        kf.set_boolean(LAYOUTS, key, panel == PanelRule::Show);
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
    let bool_of = |group: &CStr, key: &CStr, def: bool| kf.boolean(group, key).unwrap_or(def);
    if let Some(i) = kf.string(c"Editor", c"mode").and_then(|m| choice_named(&m, &EDITORS)) {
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
        Some(b"below") => PlaceRule::Below,
        Some(b"beside") => PlaceRule::Beside,
        _ => PlaceRule::Keep,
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
    if let Some(i) = kf.string(c"Clock", c"timer-expiry").and_then(|v| choice_named(&v, &EXPIRIES)) {
        s.timer_expiry = i;
    }
    s.ssh = kf
        .string(c"Remote", c"ssh")
        .and_then(|v| choice_named(glib::strip(&v), &SSH_CHOICES))
        .unwrap_or(SshChoice::Auto);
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
    kf.set_string(c"Editor", c"mode", settings_editor_name(s.editor));
    kf.set_boolean(c"Editor", c"line-numbers", s.line_numbers);
    kf.set_boolean(c"Editor", c"wrap", s.wrap);
    kf.set_boolean(c"Editor", c"tagbar", s.tagbar);
    kf.set_boolean(c"Editor", c"minimap", s.minimap);
    kf.set_boolean(c"Editor", c"update-preview", s.update_preview);
    kf.set_boolean(c"Tasks", c"save-first", s.task_save_first);
    kf.set_boolean(c"LaTeX", c"compile-on-save", s.latex_on_save);
    kf.set_boolean(c"Preview", c"tagbar", s.preview_tagbar);
    kf.set_integer(c"Editor", c"color-column", s.color_column);
    write_panel(&kf, c"auto-terminal", s.auto_terminal);
    write_panel(&kf, c"auto-preview", s.auto_preview);
    write_panel(&kf, c"auto-tagbar", s.auto_tagbar);
    if s.auto_terminal_place == PlaceRule::Keep {
        kf.remove_key(LAYOUTS, c"auto-terminal-place");
    } else {
        kf.set_string(
            LAYOUTS,
            c"auto-terminal-place",
            if s.auto_terminal_place == PlaceRule::Below { c"below" } else { c"beside" },
        );
    }
    kf.set_boolean(c"Clock", c"clock", s.clock_shown);
    kf.set_string(c"Clock", c"clock-format", if s.clock_12h { c"12h" } else { c"24h" });
    kf.set_boolean(c"Clock", c"clock-seconds", s.clock_seconds);
    kf.set_boolean(c"Clock", c"timers", s.timers_shown);
    kf.set_integer(c"Clock", c"timer-minutes", s.timer_minutes);
    kf.set_string(c"Clock", c"timer-expiry", choice_name(s.timer_expiry, &EXPIRIES));
    kf.set_string(c"Remote", c"ssh", choice_name(s.ssh, &SSH_CHOICES));
    kf.set_integer(c"Window", c"width", s.width);
    kf.set_integer(c"Window", c"height", s.height);
    kf.set_boolean(c"Window", c"welcome", s.welcome);
    match SOLITAIRE_NAMES.get(s.solitaire_deal as u32 as usize) {
        Some(deal) if s.solitaire_deal != 0 => kf.set_string(c"Games", c"solitaire-deal", deal),
        _ => kf.remove_key(c"Games", c"solitaire-deal"),
    }
    kf.set_integer(c"Games", c"tarot-players", s.tarot_players);
    kf.save(path)
}
