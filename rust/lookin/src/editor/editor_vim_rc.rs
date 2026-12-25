//! ~/.config/lookinfiles/vimrc: options and mappings of the Vim mode, read
//! by the first Vim tab and by :source

#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{app_base_dir, tab_path};
use crate::editor::editor_vim_files::ExError;
use crate::glib::{dirname, path_from_bytes};
use crate::vim::vim_engine::VimEngine;
use crate::vim::vim_engine_map::{apply_view_options, source};
use std::cell::Cell;
use std::path::PathBuf;

thread_local! {
    static READ: Cell<bool> = const { Cell::new(false) };
}

fn vimrc_path() -> PathBuf {
    gtk4::glib::user_config_dir().join("lookinfiles").join("vimrc")
}

/// Run a file; the error to show
fn run(e: &VimEngine, path: &PathBuf) -> Result<(), ExError> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let text = std::fs::read(path).map_err(|_| format!("E484: Can't open file {}", path.display()).into_bytes())?;
    match source(e, &text) {
        Some((line, err)) => Err(format!("{name}, line {line}: {}", String::from_utf8_lossy(&err)).into_bytes()),
        None => Ok(()),
    }
}

/// The options of a new Vim tab: the first one reads the vimrc, whose error
/// is returned
pub fn start(e: &VimEngine) -> Result<(), ExError> {
    if !READ.replace(true) {
        let path = vimrc_path();
        return if path.is_file() { run(e, &path) } else { Ok(()) };
    }
    apply_view_options(e);
    Ok(())
}

/// :source [file] (the vimrc by default)
pub fn source_file(tab: &Tab, e: &VimEngine, args: &[u8]) -> Result<(), ExError> {
    let name = String::from_utf8_lossy(args.trim_ascii()).into_owned();
    if name.is_empty() || name == "$MYVIMRC" {
        return run(e, &vimrc_path());
    }
    let path = match name.strip_prefix("~/") {
        Some(rest) => gtk4::glib::home_dir().join(rest),
        None => {
            let dir = tab_path(tab).map(|p| dirname(&p)).or_else(|| tab.app.get().and_then(app_base_dir));
            path_from_bytes(&dir.unwrap_or_default()).join(name)
        }
    };
    run(e, &path)
}
