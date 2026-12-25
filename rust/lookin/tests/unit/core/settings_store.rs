//! settings_store: settings.ini.

use crate::support::{tmp_dir, Suite};
use lookin::core::countdown::TimerExpiry;
use lookin::core::settings_store::EditorKeys;
use lookin::core::settings_store::PanelRule;
use lookin::core::settings_store::PlaceRule;
use lookin::core::settings_store::SshChoice;
use lookin::core::settings_store::{
    load as load_into, settings_editor_name, settings_editor_parse, settings_store_save, Settings,
};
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
// SettingsPanel
// SettingsPlace
// SettingsSsh
// SettingsExpiry

fn parse(name: Option<&str>, e: &mut EditorKeys) -> bool {
    match name.and_then(|n| settings_editor_parse(n.as_bytes())) {
        Some(i) => {
            *e = i;
            true
        }
        None => false,
    }
}

fn editor_names() {
    let mut e = EditorKeys::Notepad;
    assert!(parse(Some("Vim"), &mut e));
    assert_eq!(e, EditorKeys::Vim);
    assert!(parse(Some("emacs"), &mut e));
    assert_eq!(e, EditorKeys::Emacs);
    assert!(!parse(Some("nano"), &mut e));
    assert!(!parse(None, &mut e));
    assert_eq!(e, EditorKeys::Emacs); // unchanged
    assert_eq!(settings_editor_name(EditorKeys::Notepad), c"notepad");
    assert_eq!(settings_editor_name(EditorKeys::Vim), c"vim");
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
    assert_eq!(s.editor, EditorKeys::Notepad);
    assert!(!s.line_numbers);
    assert!(!s.wrap);
    assert!(!s.tagbar);
    assert!(!s.preview_tagbar);
    assert!(s.minimap);
    assert!(s.update_preview);
    assert!(s.task_save_first);
    assert!(s.latex_on_save);
    assert_eq!(s.auto_terminal, PanelRule::Keep);
    assert_eq!(s.auto_preview, PanelRule::Keep);
    assert_eq!(s.auto_tagbar, PanelRule::Keep);
    assert_eq!(s.auto_terminal_place, PlaceRule::Keep);
    assert_eq!(s.color_column, 81);
    assert_eq!(s.timer_minutes, 60);
    assert_eq!(s.timer_expiry, TimerExpiry::Restart);
    assert_eq!(s.ssh, SshChoice::Auto);
    assert_eq!(s.solitaire_deal, 0);
    assert_eq!(s.tarot_players, 4);
    assert!(s.clock_shown);
    assert!(!s.clock_12h);
    assert!(!s.clock_seconds);
    assert!(s.timers_shown);
    assert!(!s.welcome);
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
    s.editor = EditorKeys::Vim;
    s.line_numbers = true;
    s.wrap = true;
    s.tagbar = true;
    s.preview_tagbar = true;
    s.minimap = false;
    s.update_preview = false;
    s.task_save_first = false;
    s.latex_on_save = false;
    s.auto_terminal = PanelRule::Show;
    s.auto_preview = PanelRule::Hide;
    s.auto_tagbar = PanelRule::Hide;
    s.auto_terminal_place = PlaceRule::Beside;
    s.color_column = 81;
    s.timer_minutes = 0;
    s.timer_expiry = TimerExpiry::CountOn;
    s.ssh = SshChoice::Openssh;
    s.solitaire_deal = 2;
    s.tarot_players = 5;
    s.clock_shown = false;
    s.clock_12h = true;
    s.clock_seconds = true;
    s.timers_shown = false;
    s.width = 1920;
    s.height = 1080;
    s.welcome = true;
    assert!(save(&path, &s));
    let written = std::fs::read_to_string(&path).unwrap();
    assert!(written.contains("[Preview]\ntagbar=true"));
    assert!(written.contains("timer-expiry=count-on"));
    assert!(written.contains("solitaire-deal=medium"));
    assert!(written.contains("clock-format=12h"));

    let mut r = defaults();
    assert!(load(&path, &mut r));
    assert_eq!(r.editor, EditorKeys::Vim);
    assert!(r.line_numbers);
    assert!(r.wrap);
    assert!(r.tagbar);
    assert!(r.preview_tagbar);
    assert!(!r.minimap);
    assert!(!r.update_preview);
    assert!(!r.task_save_first);
    assert!(!r.latex_on_save);
    assert_eq!(r.auto_terminal, PanelRule::Show);
    assert_eq!(r.auto_preview, PanelRule::Hide);
    assert_eq!(r.auto_tagbar, PanelRule::Hide);
    assert_eq!(r.auto_terminal_place, PlaceRule::Beside);
    assert_eq!(r.color_column, 81);
    assert_eq!(r.timer_minutes, 0);
    assert_eq!(r.timer_expiry, TimerExpiry::CountOn);
    assert_eq!(r.ssh, SshChoice::Openssh);
    assert_eq!(r.solitaire_deal, 2);
    assert_eq!(r.tarot_players, 5);
    assert!(!r.clock_shown);
    assert!(r.clock_12h);
    assert!(r.clock_seconds);
    assert!(!r.timers_shown);
    assert!(r.welcome);
    assert_eq!(r.width, 1920);
    assert_eq!(r.height, 1080);

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("key=value"));

    // Back to keeping the panels: the keys go away
    r.auto_terminal = PanelRule::Keep;
    r.auto_preview = PanelRule::Keep;
    r.auto_tagbar = PanelRule::Keep;
    r.auto_terminal_place = PlaceRule::Keep;
    assert!(save(&path, &r));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("auto-"));
    assert!(load(&path, &mut r));
    assert_eq!(r.auto_terminal, PanelRule::Keep);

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
    assert_eq!(s.editor, EditorKeys::Notepad);
    assert!(!s.line_numbers);
    assert!(s.wrap);
    assert_eq!(s.color_column, 81);
    assert_eq!(s.timer_minutes, 60);
    assert_eq!(s.timer_expiry, TimerExpiry::Restart);
    assert_eq!(s.ssh, SshChoice::Auto);
    assert_eq!(s.solitaire_deal, 0);
    assert!(s.clock_shown);
    assert!(!s.clock_12h);
    assert_eq!(s.width, 1000);
    assert_eq!(s.height, 600);
    assert!(!s.welcome);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}
