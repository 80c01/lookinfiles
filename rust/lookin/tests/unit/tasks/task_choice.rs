//! task_choice: the task chosen in each project.

use crate::support::{borrowed, cstr, tmp_dir, CStrv, Suite};
use glib::ffi::{g_hash_table_lookup, g_hash_table_replace, g_hash_table_size, g_hash_table_unref, g_strdup, g_strdupv};
use lookin::tasks::task_choice::{task_choice_load, task_choice_save};
use lookin::tasks::task_def::{task_def_equal, task_def_new, TaskDef};
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite { name: "task_choice", display: false, cases: &[("round_trip", round_trip)], ..Suite::BASE };

fn lookup(t: *mut c_void, key: &str) -> *mut TaskDef {
    let k = cstr(key);
    // SAFETY: t is a hash table of strings to TaskDefs
    unsafe { g_hash_table_lookup(t.cast(), k.as_ptr().cast()) as *mut TaskDef }
}

/// The i-th string of a NULL-terminated array
fn nth(v: *mut *mut c_char, i: usize) -> Option<&'static str> {
    // SAFETY: v has at least i + 1 items; the strings outlive the check
    unsafe { borrowed(*v.add(i)) }
}

fn round_trip() {
    let tmp = tmp_dir("task-choice-XXXXXX");
    let path = tmp.join("sub").join("tasks.ini");
    let path_c = cstr(path.to_str().unwrap());

    // SAFETY: valid C strings and arrays; the tables are freed at the end
    unsafe {
        let chosen: *mut c_void = task_choice_load(path_c.as_ptr()).cast(); // missing: empty
        assert_eq!(g_hash_table_size(chosen.cast()), 0);
        let make_argv = CStrv::new(&["make", "-j8", "test; with = signs"]);
        g_hash_table_replace(
            chosen.cast(),
            g_strdup(c"/home/u/proj".as_ptr()).cast(),
            task_def_new(c"make -j8 test".as_ptr(), make_argv.as_ptr(), c"/home/u/proj".as_ptr()).cast(),
        );
        let sh_argv = CStrv::new(&["sh", "-c", "./run.sh --fast"]);
        let own = task_def_new(c"fast tests".as_ptr(), sh_argv.as_ptr(), c"/home/u/web/tests".as_ptr());
        let env = CStrv::new(&["CC=clang", "V=1"]);
        (*own).env = g_strdupv(env.as_ptr() as *mut *mut c_char);
        g_hash_table_replace(chosen.cast(), g_strdup(c"/home/u/web".as_ptr()).cast(), own.cast());
        let bad_argv = CStrv::new(&["x"]);
        g_hash_table_replace(
            chosen.cast(),
            g_strdup(c"/odd[name]".as_ptr()).cast(),
            task_def_new(c"x".as_ptr(), bad_argv.as_ptr(), c"/odd".as_ptr()).cast(),
        );
        assert!(task_choice_save(path_c.as_ptr(), chosen.cast(), null_mut()) != 0);

        let back: *mut c_void = task_choice_load(path_c.as_ptr()).cast();
        assert_eq!(g_hash_table_size(back.cast()), 2);
        assert!(task_def_equal(lookup(back, "/home/u/proj"), lookup(chosen, "/home/u/proj")) != 0);
        let web = lookup(back, "/home/u/web");
        assert!(task_def_equal(web, own) != 0);
        assert_eq!(borrowed((*web).label), Some("fast tests"));
        assert_eq!(nth((*web).env, 1), Some("V=1"));
        g_hash_table_unref(back.cast());
        g_hash_table_unref(chosen.cast());

        // A group that cannot be read is skipped
        std::fs::write(&path, "[/a]\nlabel=x\n[/b]\nlabel=y\ndir=/b\nargv=go;build;\n").unwrap();
        let back: *mut c_void = task_choice_load(path_c.as_ptr()).cast();
        assert_eq!(g_hash_table_size(back.cast()), 1);
        assert_eq!(nth((*lookup(back, "/b")).argv, 1), Some("build"));
        g_hash_table_unref(back.cast());
    }

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(path.parent().unwrap()).unwrap();
    std::fs::remove_dir(&tmp).unwrap();
}
