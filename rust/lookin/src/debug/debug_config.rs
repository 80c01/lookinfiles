//! How a project's program is debugged (debug/debug_config.rs)
#![forbid(unsafe_code)]

use crate::gettext::tr;
use gtk4::glib;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::Rc;

/// DebugConfig: the settings of one project
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugConfig {
    pub program: String,
    pub args: String,
    pub cwd: String,
    pub env: String,
    pub python: String,
    pub module: String,
    pub stop_on_entry: bool,
    pub build_first: bool,
    pub just_my_code: bool,
}

impl Default for DebugConfig {
    fn default() -> Self {
        DebugConfig {
            program: String::new(),
            args: String::new(),
            cwd: String::new(),
            env: String::new(),
            python: String::new(),
            module: String::new(),
            stop_on_entry: false,
            build_first: true,
            just_my_code: true,
        }
    }
}

impl DebugConfig {
    fn is_default(&self) -> bool {
        *self == DebugConfig::default()
    }
}

/// The configurations of the projects, kept in a file (debug.ini)
#[derive(Debug, Default)]
pub struct DebugConfigStore {
    file: Option<PathBuf>,
    configs: HashMap<String, DebugConfig>, // root -> configuration
}

/// The store shared by the session and the Configuration section
pub type DebugConfigShared = Rc<RefCell<DebugConfigStore>>;

const STRING_KEYS: [&str; 6] = ["program", "args", "cwd", "env", "python", "module"];

impl DebugConfig {
    fn strings_mut(&mut self) -> [&mut String; 6] {
        [&mut self.program, &mut self.args, &mut self.cwd, &mut self.env, &mut self.python, &mut self.module]
    }
}

impl DebugConfigStore {
    /// The configurations of file (none when it is missing or None)
    pub fn new(file: Option<PathBuf>) -> DebugConfigStore {
        let mut configs = HashMap::new();
        let kf = glib::KeyFile::new();
        if file.as_ref().is_some_and(|f| kf.load_from_file(f, glib::KeyFileFlags::NONE).is_ok()) {
            for root in kf.groups().iter() {
                let mut c = DebugConfig::default();
                for (field, key) in c.strings_mut().into_iter().zip(STRING_KEYS) {
                    *field = kf.string(root, key).map(|v| v.to_string()).unwrap_or_default();
                }
                let get_bool = |key: &str, fallback: bool| kf.boolean(root, key).unwrap_or(fallback);
                c.stop_on_entry = get_bool("stop-on-entry", false);
                c.build_first = get_bool("build-first", true);
                c.just_my_code = get_bool("just-my-code", true);
                configs.insert(root.to_string(), c);
            }
        }
        DebugConfigStore { file, configs }
    }

    /// The configuration of root (the defaults when it has none yet)
    pub fn get(&mut self, root: &str) -> &mut DebugConfig {
        self.configs.entry(root.to_string()).or_default()
    }

    /// Whether root has settings other than the defaults
    pub fn has(&self, root: &str) -> bool {
        self.configs.get(root).is_some_and(|c| !c.is_default())
    }

    /// Write the configurations other than the defaults to the file
    pub fn save(&self) -> Result<(), glib::Error> {
        let Some(file) = &self.file else { return Ok(()) };
        let kf = glib::KeyFile::new();
        let mut roots: Vec<(&String, &DebugConfig)> =
            self.configs.iter().filter(|(k, c)| !k.is_empty() && !c.is_default()).collect();
        roots.sort_by(|a, b| a.0.cmp(b.0)); // the same file for the same configurations
        for (root, c) in roots {
            let values = [&c.program, &c.args, &c.cwd, &c.env, &c.python, &c.module];
            for (key, value) in STRING_KEYS.into_iter().zip(values) {
                kf.set_string(root, key, value);
            }
            kf.set_boolean(root, "stop-on-entry", c.stop_on_entry);
            kf.set_boolean(root, "build-first", c.build_first);
            kf.set_boolean(root, "just-my-code", c.just_my_code);
        }
        if let Some(dir) = file.parent() {
            glib::mkdir_with_parents(dir, 0o700);
        }
        kf.save_to_file(file)
    }
}

/// A path the user typed: "~" and "~/..." in the home folder, relative ones
/// in root; canonical (None when text is blank)
pub fn debug_config_path(root: Option<&[u8]>, text: &str) -> Option<Vec<u8>> {
    let t = std::str::from_utf8(crate::glib::strip(text.as_bytes())).unwrap_or_default();
    if t.is_empty() {
        return None;
    }
    let home = glib::home_dir();
    let home = crate::glib::path_bytes(&home);
    let build = |a: &[u8], b: &[u8]| {
        let mut p = crate::glib::path_from_bytes(a);
        p.push(crate::glib::path_from_bytes(b));
        crate::glib::path_bytes(&p).into_owned()
    };
    let out = if t == "~" {
        home.to_vec()
    } else if let Some(rest) = t.strip_prefix("~/") {
        build(&home, rest.as_bytes())
    } else if std::path::Path::new(t).is_absolute() || root.is_none() {
        t.as_bytes().to_vec()
    } else {
        build(root.unwrap_or_default(), t.as_bytes())
    };
    Some(crate::glib::canonicalize_filename(&out, None)) // "./build/app", "../x"
}

/// Arguments split as the shell does (none for blank text)
pub fn debug_config_split_args(text: &str) -> Result<Vec<String>, glib::Error> {
    let rest = text.trim_start_matches([' ', '\t', '\n']);
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    Ok(glib::shell_parse_argv(rest)?.into_iter().map(|a| a.to_string_lossy().into_owned()).collect())
}

/// G_SHELL_ERROR_FAILED, the error of a wrong pair
#[derive(Clone, Copy)]
struct ShellFailed;

impl glib::error::ErrorDomain for ShellFailed {
    fn domain() -> glib::Quark {
        glib::Quark::from_str("g-shell-error-quark")
    }

    fn code(self) -> i32 {
        2 // G_SHELL_ERROR_FAILED
    }

    fn from(code: i32) -> Option<Self> {
        (code == 2).then_some(ShellFailed)
    }
}

/// A variable name: letters, digits and '_', not starting with a digit
fn is_name(s: &str) -> bool {
    !s.is_empty() && !s.as_bytes()[0].is_ascii_digit() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// NAME=value pairs split as the shell does
pub fn debug_config_split_env(text: &str) -> Result<Vec<String>, glib::Error> {
    let pairs = debug_config_split_args(text)?;
    if let Some(bad) = pairs.iter().find(|p| !p.find('=').is_some_and(|eq| is_name(&p[..eq]))) {
        let message = tr("Not a NAME=value pair: %s").replacen("%s", bad, 1);
        return Err(glib::Error::new(ShellFailed, &message));
    }
    Ok(pairs)
}

/// envp with the variables of pairs set (g_environ_setenv())
pub fn debug_config_merge_env(mut envp: Vec<OsString>, pairs: &[String]) -> Vec<OsString> {
    for pair in pairs {
        let Some(eq) = pair.find('=') else { continue };
        let name = &pair.as_bytes()[..=eq];
        match envp.iter_mut().find(|v| v.as_encoded_bytes().starts_with(name)) {
            Some(v) => *v = OsString::from(pair),
            None => envp.push(OsString::from(pair)),
        }
    }
    envp
}
