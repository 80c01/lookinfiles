//! User preferences kept in settings.ini (core/settings_store.rs)

use crate::glib::{self, cstr, Gboolean, KeyFile, KEY_FILE_KEEP_COMMENTS};
use std::ffi::{c_char, c_int, c_void, CStr};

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
const EDITOR_NAMES: [&CStr; 3] = [c"notepad", c"vim", c"emacs"];

/// Settings
#[repr(C)]
pub struct Settings {
    pub editor: c_int,
    pub line_numbers: Gboolean,
    pub wrap: Gboolean,
    pub color_column: c_int,
    pub tagbar: Gboolean,
    pub preview_tagbar: Gboolean,
    pub minimap: Gboolean,
    pub update_preview: Gboolean,
    pub task_save_first: Gboolean,
    pub latex_on_save: Gboolean,
    pub auto_terminal: c_int,
    pub auto_preview: c_int,
    pub auto_tagbar: c_int,
    pub auto_terminal_place: c_int,
    pub clock_shown: Gboolean,
    pub clock_12h: Gboolean,
    pub clock_seconds: Gboolean,
    pub timers_shown: Gboolean,
    pub timer_minutes: c_int,
    pub timer_expiry: c_int,
    pub ssh: c_int,
    pub width: c_int,
    pub height: c_int,
    pub welcome: Gboolean,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            editor: 0,
            line_numbers: 0,
            wrap: 0,
            color_column: 81,
            tagbar: 0,
            preview_tagbar: 0,
            minimap: 1,
            update_preview: 1,
            task_save_first: 1,
            latex_on_save: 1,
            auto_terminal: PANEL_KEEP,
            auto_preview: PANEL_KEEP,
            auto_tagbar: PANEL_KEEP,
            auto_terminal_place: PLACE_KEEP,
            clock_shown: 1,
            clock_12h: 0,
            clock_seconds: 0,
            timers_shown: 1,
            timer_minutes: 60,
            timer_expiry: 0,
            ssh: 0,
            width: 1000,
            height: 600,
            welcome: 0,
        }
    }
}

/// # Safety
/// `s` points to a Settings.
pub unsafe extern "C" fn settings_defaults(s: *mut Settings) {
    s.write(Settings::default());
}

/// The index of name in names (any case)
fn index_of(name: &[u8], names: &[&CStr]) -> Option<c_int> {
    names.iter().position(|n| n.to_bytes().eq_ignore_ascii_case(name)).map(|i| i as c_int)
}

/// # Safety
/// `name` is NULL or a C string; `editor` points to a SettingsEditor.
pub unsafe extern "C" fn settings_editor_parse(name: *const c_char, editor: *mut c_int) -> Gboolean {
    match cstr(name).and_then(|n| index_of(n, &EDITOR_NAMES)) {
        Some(i) => {
            *editor = i;
            1
        }
        None => 0,
    }
}

pub extern "C" fn settings_editor_name(editor: c_int) -> *const c_char {
    EDITOR_NAMES.get(editor as u32 as usize).unwrap_or(&EDITOR_NAMES[0]).as_ptr()
}

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

pub extern "C" fn settings_store_path() -> *mut c_char {
    let dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    // SAFETY: dir is a C string, freed after the join
    unsafe {
        let path = g_build_filename(dir, c"settings.ini".as_ptr(), std::ptr::null::<c_char>());
        glib::g_free(dir.cast());
        path
    }
}

const LAYOUTS: &CStr = c"Layouts";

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

pub fn load(path: Option<&CStr>, s: &mut Settings) -> bool {
    *s = Settings::default();
    let kf = KeyFile::new();
    if !path.is_some_and(|p| kf.load(p, 0)) {
        return false;
    }
    let bool_of = |group: &CStr, key: &CStr, def: Gboolean| kf.boolean(group, key).map_or(def, Gboolean::from);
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
        Some(b"12h") => 1,
        Some(b"24h") => 0,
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
    true
}

/// # Safety
/// `path` is NULL or a C string; `s` points to a Settings.
pub unsafe extern "C" fn settings_store_load(path: *const c_char, s: *mut Settings) -> Gboolean {
    let path = (!path.is_null()).then(|| CStr::from_ptr(path));
    load(path, &mut *s) as Gboolean
}

/// # Safety
/// `path` is a C string; `s` a Settings; `error` NULL or a GError location.
pub unsafe extern "C" fn settings_store_save(path: *const c_char, s: *const Settings, error: *mut *mut c_void) -> Gboolean {
    let s = &*s;
    let path = CStr::from_ptr(path);
    let kf = KeyFile::new();
    kf.load(path, KEY_FILE_KEEP_COMMENTS);
    let on = |v: Gboolean| v != 0;
    kf.set_string(c"Editor", c"mode", CStr::from_ptr(settings_editor_name(s.editor)));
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
        kf.set_string(LAYOUTS, c"auto-terminal-place", if s.auto_terminal_place == PLACE_BELOW { c"below" } else { c"beside" });
    }
    kf.set_boolean(c"Clock", c"clock", on(s.clock_shown));
    kf.set_string(c"Clock", c"clock-format", if on(s.clock_12h) { c"12h" } else { c"24h" });
    kf.set_boolean(c"Clock", c"clock-seconds", on(s.clock_seconds));
    kf.set_boolean(c"Clock", c"timers", on(s.timers_shown));
    kf.set_integer(c"Clock", c"timer-minutes", s.timer_minutes);
    kf.set_string(c"Clock", c"timer-expiry", EXPIRY_NAMES.get(s.timer_expiry as u32 as usize).unwrap_or(&EXPIRY_NAMES[0]));
    kf.set_string(c"Remote", c"ssh", SSH_NAMES.get(s.ssh as u32 as usize).unwrap_or(&SSH_NAMES[0]));
    kf.set_integer(c"Window", c"width", s.width);
    kf.set_integer(c"Window", c"height", s.height);
    kf.set_boolean(c"Window", c"welcome", on(s.welcome));
    kf.save(path, error)
}
