//! task_choice: the task chosen in each project.

use crate::support::{tmp_dir, Suite};
use lookin::tasks::task_choice::{task_choice_load, task_choice_save};
use lookin::tasks::task_def::{task_def_equal, TaskDef};
use std::collections::HashMap;

pub const SUITE: Suite =
    Suite { name: "task_choice", display: false, cases: &[("round_trip", round_trip)], ..Suite::BASE };

fn lookup<'a>(t: &'a HashMap<Vec<u8>, TaskDef>, key: &str) -> Option<&'a TaskDef> {
    t.get(key.as_bytes())
}

fn round_trip() {
    let tmp = tmp_dir("task-choice-XXXXXX");
    let path = tmp.join("sub").join("tasks.ini");

    let mut chosen = task_choice_load(&path); // missing: empty
    assert_eq!(chosen.len(), 0);
    chosen.insert(
        b"/home/u/proj".to_vec(),
        TaskDef::new(b"make -j8 test", &["make", "-j8", "test; with = signs"], b"/home/u/proj"),
    );
    let mut own = TaskDef::new(b"fast tests", &["sh", "-c", "./run.sh --fast"], b"/home/u/web/tests");
    own.env = vec![c"CC=clang".into(), c"V=1".into()];
    chosen.insert(b"/home/u/web".to_vec(), own.clone());
    chosen.insert(b"/odd[name]".to_vec(), TaskDef::new(b"x", &["x"], b"/odd"));
    assert!(task_choice_save(&path, &chosen).is_ok());

    let back = task_choice_load(&path);
    assert_eq!(back.len(), 2);
    assert!(task_def_equal(lookup(&back, "/home/u/proj"), lookup(&chosen, "/home/u/proj")));
    let web = lookup(&back, "/home/u/web").unwrap();
    assert!(task_def_equal(Some(web), Some(&own)));
    assert_eq!(web.label.to_str(), Ok("fast tests"));
    assert_eq!(web.env[1].to_str(), Ok("V=1"));

    // A group that cannot be read is skipped
    std::fs::write(&path, "[/a]\nlabel=x\n[/b]\nlabel=y\ndir=/b\nargv=go;build;\n").unwrap();
    let back = task_choice_load(&path);
    assert_eq!(back.len(), 1);
    assert_eq!(lookup(&back, "/b").unwrap().argv[1].to_str(), Ok("build"));

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
    std::fs::remove_dir(&tmp).unwrap();
}
