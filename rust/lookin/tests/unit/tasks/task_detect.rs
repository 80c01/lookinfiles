//! task_detect: the tasks of a project.

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_get_num_processors, g_ptr_array_unref};
use lookin::glib::GPtrArray;
use lookin::tasks::task_def::{task_def_copy, task_def_equal, task_def_free, TaskDef};
use lookin::tasks::task_detect::*;
use std::ffi::c_char;
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "task_detect",
    display: false,
    cases: &[("make_targets", make_targets), ("npm_scripts", npm_scripts), ("projects", projects)],
    ..Suite::BASE
};

/// The strings of an array joined with commas; the array freed
fn join(names: *mut GPtrArray) -> String {
    // SAFETY: a live array of C strings, freed here
    unsafe {
        let v: Vec<&str> = (0..(*names).len as usize).map(|i| borrowed(*(*names).pdata.add(i) as *const c_char).unwrap()).collect();
        let s = v.join(",");
        g_ptr_array_unref(names.cast());
        s
    }
}

fn make_targets_of(text: Option<&str>) -> String {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string
    join(unsafe { task_detect_make_targets(t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr())) }.cast())
}

fn make_targets() {
    let mk = "CC ?= gcc\n\
              SRCS := $(wildcard src/*.c)\n\
              BUILD_DIR = build\n\
              all: lookin\n\
              \n\
              lookin: $(OBJS)\n\
              \t$(CC) -o $@ $^\n\
              $(BUILD_DIR)/%.o: src/%.c\n\
              build/x.o: x.c\n\
              test check: all\n\
              \t./run\n\
              .PHONY: all test check clean  # comment\n\
              clean:\n\
              \trm -rf build\n\
              install:: all\n";
    assert_eq!(make_targets_of(Some(mk)), "all,test,check,clean");
    // Without .PHONY: every plain rule
    assert_eq!(make_targets_of(Some("all: app\napp: main.o\nmain.o: main.c\ndocs:\n")), "all,app,docs");
    assert_eq!(make_targets_of(None), "");
}

fn npm_of(text: &str) -> String {
    let t = cstr(text);
    // SAFETY: a C string
    join(unsafe { task_detect_npm_scripts(t.as_ptr()) }.cast())
}

fn npm_scripts() {
    let pkg = "{\n\
               \x20 \"name\": \"demo\",\n\
               \x20 \"scripts\": {\n\
               \x20   \"dev\": \"vite\",\n\
               \x20   \"build\": \"tsc && vite build\",\n\
               \x20   \"lint\": \"eslint \\\"src/**\\\"\"\n\
               \x20 },\n\
               \x20 \"dependencies\": {}\n\
               }\n";
    assert_eq!(npm_of(pkg), "dev,build,lint");
    assert_eq!(npm_of("{\"scripts\": {}}"), "");
    assert_eq!(npm_of("{\"name\": \"x\"}"), "");
}

fn write_file(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn task(tasks: *mut GPtrArray, i: usize) -> &'static TaskDef {
    // SAFETY: a live array of TaskDefs; the case stops using the task
    // before the array is freed
    unsafe {
        assert!(i < (*tasks).len as usize);
        &*(*(*tasks).pdata.add(i) as *const TaskDef)
    }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live task
    unsafe { borrowed(p) }
}

fn len(tasks: *mut GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*tasks).len }
}

fn unref(tasks: *mut GPtrArray) {
    // SAFETY: a live array, not used after
    unsafe { g_ptr_array_unref(tasks.cast()) };
}

/// The labels of the tasks joined with commas; the array freed
fn labels(tasks: *mut GPtrArray) -> String {
    let v: Vec<&str> = (0..len(tasks) as usize).map(|i| text(task(tasks, i).label).unwrap()).collect();
    let s = v.join(",");
    unref(tasks);
    s
}

fn detect(dir: &Path, problem: *mut *mut c_char) -> *mut GPtrArray {
    let d = cstr(dir.to_str().unwrap());
    // SAFETY: a C string, NULL or a location
    unsafe { task_detect(d.as_ptr(), 0, problem) }.cast()
}

fn project_dir(start: &Path) -> Option<String> {
    let s = cstr(start.to_str().unwrap());
    // SAFETY: a C string; the result handed over
    unsafe { owned(task_detect_project_dir(s.as_ptr())) }
}

fn projects() {
    let tmp = tmp_dir("task-detect-XXXXXX");
    let t = |p: &str| tmp.join(p).to_str().unwrap().to_string();

    write_file(&tmp, "c/Makefile", ".PHONY: all test\nall:\n\tcc x.c\ntest: all\n");
    write_file(&tmp, "c/src/deep/x.c", "int x;\n");
    write_file(&tmp, "web/package.json", "{\"scripts\": {\"dev\": \"vite\", \"build\": \"vite build\"}}");
    write_file(&tmp, "web/pnpm-lock.yaml", "");
    write_file(&tmp, "rs/Cargo.toml", "[workspace]\nmembers = [\"crates/a\"]\n");
    write_file(&tmp, "rs/crates/a/Cargo.toml", "[package]\nname = \"a\"\n");
    write_file(&tmp, "cm/CMakeLists.txt", "project(x)\n");
    write_file(&tmp, "cm/build/CMakeCache.txt", "");
    write_file(&tmp, "empty/readme.txt", "");
    write_file(&tmp, "own/.lookinfiles/tasks.toml", "[[task]]\nname = \"lint\"\ncommand = \"./lint.sh\"\n");
    write_file(&tmp, "own/Makefile", "all:\n");
    write_file(&tmp, "own/sub/x.txt", "");
    write_file(&tmp, "bad/.lookinfiles/tasks.toml", "[[task]]\nname = 3\n");
    write_file(&tmp, "bad/go.mod", "module x\n");

    let dir = project_dir(&tmp.join("c/src/deep")).unwrap();
    assert_eq!(dir, t("c"));
    let s = labels(detect(Path::new(&dir), null_mut()));
    // Every processor: make -j<n> (plain make on a single one)
    // SAFETY: no precondition
    let n = unsafe { g_get_num_processors() };
    let want_labels = if n > 1 { format!("make -j{n},make -j{n} all,make -j{n} test") } else { "make,make all,make test".to_string() };
    assert_eq!(s, want_labels);

    let dir = tmp.join("web");
    let tasks = detect(&dir, null_mut());
    let first = task(tasks, 0);
    // SAFETY: argv of a live task holds the program and its arguments
    unsafe {
        assert_eq!(text(*first.argv), Some("pnpm"));
        assert_eq!(text(*first.argv.add(2)), Some("build"));
    }
    assert_eq!(text(first.dir), dir.to_str());
    let s = labels(tasks);
    assert_eq!(s, "pnpm run build,pnpm run dev");

    // A crate of a Cargo workspace builds from the workspace's folder
    let tasks = detect(&tmp.join("rs/crates/a"), null_mut());
    assert_eq!(len(tasks), 5);
    let root = t("rs");
    assert_eq!(text(task(tasks, 0).dir), Some(root.as_str()));
    assert_eq!(text(task(tasks, 0).label), Some("cargo build"));
    // SAFETY: tasks of a live array; the copy freed here
    unsafe {
        let copy = task_def_copy(task(tasks, 0));
        assert!(task_def_equal(copy, task(tasks, 0)) != 0);
        assert!(task_def_equal(copy, task(tasks, 1)) == 0);
        task_def_free(copy);
    }
    unref(tasks);

    let s = labels(detect(&tmp.join("cm"), null_mut()));
    let want_cmake = format!("cmake --build build --parallel {n}");
    assert_eq!(s, want_cmake);

    let tasks = detect(&tmp.join("empty"), null_mut());
    assert_eq!(len(tasks), 0);
    unref(tasks);

    // The project's own tasks come first; the file alone makes a project
    let dir = project_dir(&tmp.join("own/sub")).unwrap();
    assert_eq!(dir, t("own"));
    let tasks = detect(Path::new(&dir), null_mut());
    assert_eq!(text(task(tasks, 0).label), Some("lint"));
    assert_eq!(len(tasks), 3);
    unref(tasks);

    // A broken file is said and left out, the other tasks kept
    let mut problem: *mut c_char = null_mut();
    let tasks = detect(&tmp.join("bad"), &mut problem);
    // SAFETY: the message handed over
    let problem = unsafe { owned(problem) };
    assert!(problem.is_some());
    assert!(problem.unwrap().contains("tasks.toml"));
    assert_eq!(len(tasks), 3);
    assert_eq!(text(task(tasks, 0).label), Some("go build ./..."));
    unref(tasks);

    std::fs::remove_dir_all(&tmp).unwrap();
}
