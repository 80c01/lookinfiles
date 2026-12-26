//! task_detect: the tasks of a project.

use crate::support::utf8::AsUtf8;
use crate::support::{tmp_dir, Suite};
use lookin::tasks::task_def::{task_def_equal, TaskDef};
use lookin::tasks::task_detect;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "task_detect",
    display: false,
    cases: &[("make_targets", make_targets), ("npm_scripts", npm_scripts), ("projects", projects)],
    ..Suite::BASE
};

fn make_targets_of(text: Option<&str>) -> String {
    let t = text.unwrap_or_default();
    task_detect::make_targets(t.as_bytes())
        .iter()
        .map(|n| std::str::from_utf8(n).unwrap())
        .collect::<Vec<_>>()
        .join(",")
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
    task_detect::npm_scripts(text.as_bytes())
        .iter()
        .map(|n| String::from_utf8(n.clone()).unwrap())
        .collect::<Vec<_>>()
        .join(",")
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

fn task(tasks: &[TaskDef], i: usize) -> &TaskDef {
    assert!(i < tasks.len());
    &tasks[i]
}

fn text<T: AsUtf8 + ?Sized>(s: &T) -> Option<&str> {
    s.as_utf8()
}

fn len(tasks: &[TaskDef]) -> u32 {
    tasks.len() as u32
}

/// The labels of the tasks joined with commas
fn labels(tasks: Vec<TaskDef>) -> String {
    let v: Vec<&str> = (0..len(&tasks) as usize).map(|i| text(&task(&tasks, i).label).unwrap()).collect();
    v.join(",")
}

fn detect(dir: &Path, problem: Option<&mut Option<String>>) -> Vec<TaskDef> {
    let (tasks, found) = task_detect::task_detect(dir.to_str().unwrap().as_bytes(), 0);
    if let Some(problem) = problem {
        *problem = found.map(|p| String::from_utf8(p).unwrap());
    }
    tasks
}

fn project_dir(start: &Path) -> Option<String> {
    task_detect::task_detect_project_dir(start.to_str().unwrap().as_bytes()).map(|d| String::from_utf8(d).unwrap())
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
    let s = labels(detect(Path::new(&dir), None));
    // Every processor: make -j<n> (plain make on a single one)
    let n = glib::num_processors();
    let want_labels = if n > 1 {
        format!("make -j{n},make -j{n} all,make -j{n} test")
    } else {
        "make,make all,make test".to_string()
    };
    assert_eq!(s, want_labels);

    let dir = tmp.join("web");
    let tasks = detect(&dir, None);
    let first = task(&tasks, 0);
    assert_eq!(text(&first.argv[0]), Some("pnpm"));
    assert_eq!(text(&first.argv[2]), Some("build"));
    assert_eq!(text(&first.dir), dir.to_str());
    let s = labels(tasks);
    assert_eq!(s, "pnpm run build,pnpm run dev");

    // A crate of a Cargo workspace builds from the workspace's folder
    let tasks = detect(&tmp.join("rs/crates/a"), None);
    assert_eq!(len(&tasks), 5);
    let root = t("rs");
    assert_eq!(text(&task(&tasks, 0).dir), Some(root.as_str()));
    assert_eq!(text(&task(&tasks, 0).label), Some("cargo build"));
    let copy = task(&tasks, 0).clone();
    assert!(task_def_equal(Some(&copy), Some(task(&tasks, 0))));
    assert!(!task_def_equal(Some(&copy), Some(task(&tasks, 1))));

    let s = labels(detect(&tmp.join("cm"), None));
    let want_cmake = format!("cmake --build build --parallel {n}");
    assert_eq!(s, want_cmake);

    let tasks = detect(&tmp.join("empty"), None);
    assert_eq!(len(&tasks), 0);

    // The project's own tasks come first; the file alone makes a project
    let dir = project_dir(&tmp.join("own/sub")).unwrap();
    assert_eq!(dir, t("own"));
    let tasks = detect(Path::new(&dir), None);
    assert_eq!(text(&task(&tasks, 0).label), Some("lint"));
    assert_eq!(len(&tasks), 3);

    // A broken file is said and left out, the other tasks kept
    let mut problem = None;
    let tasks = detect(&tmp.join("bad"), Some(&mut problem));
    assert!(problem.is_some());
    assert!(problem.unwrap().contains("tasks.toml"));
    assert_eq!(len(&tasks), 3);
    assert_eq!(text(&task(&tasks, 0).label), Some("go build ./..."));

    std::fs::remove_dir_all(&tmp).unwrap();
}
