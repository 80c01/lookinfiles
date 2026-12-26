//! settings_store: settings.ini.

use crate::support::{tmp_dir, Suite};
use lookin::core::settings_store::{
    load as load_into, settings_editor_name, settings_editor_parse, settings_store_save, Settings,
};
use std::ffi::c_int;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "settings_store",
    display: false,
    cases: &[
        ("editor_names", editor_names),
        ("missing_file", missing_file),
        ("save_load", save_load),
        ("invalid_values", invalid_values),
    ],
    ..Suite::BASE
};

// The enums of core/settings_store.rs
// SettingsEditor
use lookin::core::settings_store::{SETTINGS_EDITOR_EMACS, SETTINGS_EDITOR_NOTEPAD, SETTINGS_EDITOR_VIM};
// SettingsPanel
use lookin::core::settings_store::{SETTINGS_PANEL_HIDE, SETTINGS_PANEL_KEEP, SETTINGS_PANEL_SHOW};
// SettingsPlace
use lookin::core::settings_store::{SETTINGS_PLACE_BESIDE, SETTINGS_PLACE_KEEP};
// SettingsSsh
use lookin::core::settings_store::{SETTINGS_SSH_AUTO, SETTINGS_SSH_OPENSSH};
// SettingsExpiry
use lookin::core::settings_store::{SETTINGS_EXPIRY_COUNT_ON, SETTINGS_EXPIRY_RESTART};

fn parse(name: Option<&str>, e: &mut c_int) -> bool {
    match name.and_then(|n| settings_editor_parse(n.as_bytes())) {
        Some(i) => {
            *e = i;
            true
        }
        None => false,
    }
}

fn editor_names() {
    let mut e = SETTINGS_EDITOR_NOTEPAD;
    assert!(parse(Some("Vim"), &mut e));
    assert_eq!(e, SETTINGS_EDITOR_VIM);
    assert!(parse(Some("emacs"), &mut e));
    assert_eq!(e, SETTINGS_EDITOR_EMACS);
    assert!(!parse(Some("nano"), &mut e));
    assert!(!parse(None, &mut e));
    assert_eq!(e, SETTINGS_EDITOR_EMACS); // unchanged
    assert_eq!(settings_editor_name(SETTINGS_EDITOR_NOTEPAD), c"notepad");
    assert_eq!(settings_editor_name(SETTINGS_EDITOR_VIM), c"vim");
}

fn load(path: &Path, s: &mut Settings) -> bool {
    load_into(Some(path), s)
}

fn save(path: &Path, s: &Settings) -> bool {
    settings_store_save(path, s).is_ok()
}

/// Settings with defaults (their state before a load fills them)
fn defaults() -> Settings {
    Settings::default()
}

fn missing_file() {
    let mut s = defaults();
    s.width = 1;
    assert!(!load(Path::new("/nonexistent/settings.ini"), &mut s));
    assert_eq!(s.editor, SETTINGS_EDITOR_NOTEPAD);
    assert!(s.line_numbers == 0);
    assert!(s.wrap == 0);
    assert!(s.tagbar == 0);
    assert!(s.preview_tagbar == 0);
    assert!(s.minimap != 0);
    assert!(s.update_preview != 0);
    assert!(s.task_save_first != 0);
    assert!(s.latex_on_save != 0);
    assert_eq!(s.auto_terminal, SETTINGS_PANEL_KEEP);
    assert_eq!(s.auto_preview, SETTINGS_PANEL_KEEP);
    assert_eq!(s.auto_tagbar, SETTINGS_PANEL_KEEP);
    assert_eq!(s.auto_terminal_place, SETTINGS_PLACE_KEEP);
    assert_eq!(s.color_column, 81);
    assert_eq!(s.timer_minutes, 60);
    assert_eq!(s.timer_expiry, SETTINGS_EXPIRY_RESTART);
    assert_eq!(s.ssh, SETTINGS_SSH_AUTO);
    assert_eq!(s.solitaire_deal, 0);
    assert_eq!(s.tarot_players, 4);
    assert!(s.clock_shown != 0);
    assert!(s.clock_12h == 0);
    assert!(s.clock_seconds == 0);
    assert!(s.timers_shown != 0);
    assert!(s.welcome == 0);
    assert_eq!(s.width, 1000);
    assert_eq!(s.height, 600);
}

fn save_load() {
    let dir = tmp_dir("settings-XXXXXX");
    let path = dir.join("sub").join("settings.ini");
    // Another group is kept by a save
    let sub = path.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(&path, "[Other]\nkey=value\n").unwrap();

    let mut s = defaults();
    s.editor = SETTINGS_EDITOR_VIM;
    s.line_numbers = 1;
    s.wrap = 1;
    s.tagbar = 1;
    s.preview_tagbar = 1;
    s.minimap = 0;
    s.update_preview = 0;
    s.task_save_first = 0;
    s.latex_on_save = 0;
    s.auto_terminal = SETTINGS_PANEL_SHOW;
    s.auto_preview = SETTINGS_PANEL_HIDE;
    s.auto_tagbar = SETTINGS_PANEL_HIDE;
    s.auto_terminal_place = SETTINGS_PLACE_BESIDE;
    s.color_column = 81;
    s.timer_minutes = 0;
    s.timer_expiry = SETTINGS_EXPIRY_COUNT_ON;
    s.ssh = SETTINGS_SSH_OPENSSH;
    s.solitaire_deal = 2;
    s.tarot_players = 5;
    s.clock_shown = 0;
    s.clock_12h = 1;
    s.clock_seconds = 1;
    s.timers_shown = 0;
    s.width = 1920;
    s.height = 1080;
    s.welcome = 1;
    assert!(save(&path, &s));
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("[Preview]\ntagbar=true"));
    assert!(written.contains("timer-expiry=count-on"));
    assert!(written.contains("solitaire-deal=medium"));
    assert!(written.contains("clock-format=12h"));

    let mut r = defaults();
    assert!(load(&path, &mut r));
    assert_eq!(r.editor, SETTINGS_EDITOR_VIM);
    assert!(r.line_numbers != 0);
    assert!(r.wrap != 0);
    assert!(r.tagbar != 0);
    assert!(r.preview_tagbar != 0);
    assert!(r.minimap == 0);
    assert!(r.update_preview == 0);
    assert!(r.task_save_first == 0);
    assert!(r.latex_on_save == 0);
    assert_eq!(r.auto_terminal, SETTINGS_PANEL_SHOW);
    assert_eq!(r.auto_preview, SETTINGS_PANEL_HIDE);
    assert_eq!(r.auto_tagbar, SETTINGS_PANEL_HIDE);
    assert_eq!(r.auto_terminal_place, SETTINGS_PLACE_BESIDE);
    assert_eq!(r.color_column, 81);
    assert_eq!(r.timer_minutes, 0);
    assert_eq!(r.timer_expiry, SETTINGS_EXPIRY_COUNT_ON);
    assert_eq!(r.ssh, SETTINGS_SSH_OPENSSH);
    assert_eq!(r.solitaire_deal, 2);
    assert_eq!(r.tarot_players, 5);
    assert!(r.clock_shown == 0);
    assert!(r.clock_12h != 0);
    assert!(r.clock_seconds != 0);
    assert!(r.timers_shown == 0);
    assert!(r.welcome != 0);
    assert_eq!(r.width, 1920);
    assert_eq!(r.height, 1080);

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("key=value"));

    // Back to keeping the panels: the keys go away
    r.auto_terminal = SETTINGS_PANEL_KEEP;
    r.auto_preview = SETTINGS_PANEL_KEEP;
    r.auto_tagbar = SETTINGS_PANEL_KEEP;
    r.auto_terminal_place = SETTINGS_PLACE_KEEP;
    assert!(save(&path, &r));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("auto-"));
    assert!(load(&path, &mut r));
    assert_eq!(r.auto_terminal, SETTINGS_PANEL_KEEP);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&sub);
    let _ = std::fs::remove_dir(&dir);
}

fn invalid_values() {
    let dir = tmp_dir("settings-XXXXXX");
    let path = dir.join("settings.ini");
    std::fs::write(
        &path,
        "[Editor]\nmode=nano\nline-numbers=maybe\nwrap=true\ncolor-column=-3\n\
         [Clock]\ntimer-minutes=5000\ntimer-expiry=never\nclock=yes\nclock-format=13h\n[Remote]\nssh=putty\n[Games]\nsolitaire-deal=cheat\n[Window]\nwidth=10\nheight=abc\nwelcome=sometimes\n",
    )
    .unwrap();
    let mut s = defaults();
    assert!(load(&path, &mut s));
    assert_eq!(s.editor, SETTINGS_EDITOR_NOTEPAD);
    assert!(s.line_numbers == 0);
    assert!(s.wrap != 0);
    assert_eq!(s.color_column, 81);
    assert_eq!(s.timer_minutes, 60);
    assert_eq!(s.timer_expiry, SETTINGS_EXPIRY_RESTART);
    assert_eq!(s.ssh, SETTINGS_SSH_AUTO);
    assert_eq!(s.solitaire_deal, 0);
    assert!(s.clock_shown != 0);
    assert!(s.clock_12h == 0);
    assert_eq!(s.width, 1000);
    assert_eq!(s.height, 600);
    assert!(s.welcome == 0);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}
