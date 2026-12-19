//! debug_config: the debug settings of each project kept in a file (the
//! defaults, saved when changed, the file of earlier versions), the program
//! path, the arguments and environment split, the environment merged.

use crate::support::{tmp_dir, Suite};
use lookin::debug::debug_config::*;
use std::ffi::OsString;

pub const SUITE: Suite = Suite {
    name: "debug_config",
    display: false,
    cases: &[("store", defaults_and_store), ("path", path), ("split", split), ("merge", merge)],
    ..Suite::BASE
};

fn defaults_and_store() {
    let dir = tmp_dir("debug_config_XXXXXX");
    let file = dir.join("sub").join("debug.ini");
    let mut s = DebugConfigStore::new(Some(file.clone())); // missing: none
    assert!(!s.has("/p"));
    let c = s.get("/p");
    assert_eq!(c.program, "");
    assert!(c.build_first);
    assert!(c.just_my_code);
    assert!(!c.stop_on_entry);
    assert!(!s.has("/p")); // defaults
    let c = s.get("/p");
    c.args = "-v \"a b\"".into();
    c.env = "LOG=debug".into();
    c.build_first = false;
    s.get("/q"); // left with the defaults: not written
    assert!(s.has("/p"));
    assert!(s.save().is_ok());
    drop(s);
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("[/p]"));
    assert!(!saved.contains("[/q]"));
    let mut s = DebugConfigStore::new(Some(file.clone()));
    let c = s.get("/p");
    assert_eq!(c.args, "-v \"a b\"");
    assert_eq!(c.env, "LOG=debug");
    assert!(!c.build_first);
    assert!(c.just_my_code);
    // The file of the earlier versions: program and args only
    std::fs::write(&file, "[/old]\nprogram=build/app\nargs=-x\n").unwrap();
    let mut s = DebugConfigStore::new(Some(file.clone()));
    let c = s.get("/old");
    assert_eq!(c.program, "build/app");
    assert_eq!(c.args, "-x");
    assert_eq!(c.cwd, "");
    assert!(c.build_first);
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(file.parent().unwrap()).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn config_path(text: &str) -> Option<String> {
    debug_config_path(Some(b"/p"), text).map(|p| String::from_utf8(p).unwrap())
}

fn path() {
    assert_eq!(config_path(""), None);
    assert_eq!(config_path("  "), None);
    assert_eq!(config_path("build/app").as_deref(), Some("/p/build/app"));
    assert_eq!(config_path("./x/../y").as_deref(), Some("/p/y"));
    assert_eq!(config_path("/usr/bin/x").as_deref(), Some("/usr/bin/x"));
    let want = glib::home_dir().join("a");
    assert_eq!(config_path("~/a").as_deref(), want.to_str());
}

fn split() {
    assert_eq!(debug_config_split_args("").unwrap(), Vec::<String>::new());
    assert_eq!(debug_config_split_args("  -v 'a b' c\\ d ").unwrap(), vec!["-v", "a b", "c d"]);
    assert!(debug_config_split_args("\"open").is_err());
    assert_eq!(debug_config_split_env("A=1 B_2=\"x y\" C=").unwrap(), vec!["A=1", "B_2=x y", "C="]);
    let err = debug_config_split_env("A=1 nope").unwrap_err();
    assert!(err.message().contains("nope"));
    assert!(debug_config_split_env("1A=x").is_err());
    assert!(debug_config_split_env("=x").is_err());
}

fn merge() {
    let envp = vec![OsString::from("PATH=/bin"), OsString::from("A=old")];
    let envp = debug_config_merge_env(envp, &["A=new".to_string(), "B=b=c".to_string()]);
    let get = |name: &str| glib::environ_getenv(&envp, name).map(|v| v.to_string_lossy().into_owned());
    assert_eq!(get("PATH").as_deref(), Some("/bin"));
    assert_eq!(get("A").as_deref(), Some("new"));
    assert_eq!(get("B").as_deref(), Some("b=c"));
}
