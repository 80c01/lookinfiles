//! containers: the containers of docker or podman, their commands.

use crate::support::garray::{ptr_item, ptr_len, strv};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::GPtrArray;
use lookin::core::containers::{
    container_action_argv, container_action_command, container_engine_from_program, container_engine_name, container_shell_argv,
    container_shell_command, containers_error_text, containers_find, containers_list_argv, containers_list_command, containers_parse,
    Container,
};

pub const SUITE: Suite = Suite {
    name: "containers",
    display: false,
    cases: &[("parse", parse), ("commands", commands), ("error_text", error_text)],
    ..Suite::BASE
};

// src/core/containers.h
const CONTAINER_ENGINE_DOCKER: i32 = 0;
const CONTAINER_ENGINE_PODMAN: i32 = 1;
use lookin::core::containers::{CONTAINER_RESTART, CONTAINER_STOP};
const CONTAINERS_FORMAT: &str = "{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.CreatedAt}}|{{.Ports}}";

/// The containers parsed, freed with it
struct List(*mut GPtrArray);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: the array of containers_parse(), unreferenced once
        unsafe { glib::ffi::g_ptr_array_unref(self.0) };
    }
}

impl List {
    fn len(&self) -> usize {
        // SAFETY: a live array
        unsafe { ptr_len(self.0) }
    }
    fn at(&self, i: usize) -> &Container {
        // SAFETY: a live array of Container
        unsafe { ptr_item(self.0, i) }
    }
    fn find(&self, id: &str) -> Option<&Container> {
        let i = cstr(id);
        // SAFETY: a live array, a C string; the result is one of its items
        unsafe { containers_find(self.0.cast(), i.as_ptr()).as_ref() }
    }
}

fn parse_of(out: Option<&str>) -> List {
    let o = out.map(cstr);
    // SAFETY: NULL or a C string; the array handed over
    List(unsafe { containers_parse(o.as_ref().map_or(std::ptr::null(), |o| o.as_ptr())).cast() })
}

fn s<'a>(p: *mut std::ffi::c_char) -> Option<&'a str> {
    // SAFETY: a string of a live container, or a static one
    unsafe { borrowed(p) }
}

fn parse() {
    let out = "a1b2c3d4e5f6|old-test|alpine:3.20|exited|Exited (0) 2 days ago|2024-05-01 10:00:00 +0200 CEST|\n\
0123456789ab|web|nginx:1.27|running|Up 3 hours (healthy)|2024-05-03 09:00:00 +0200 CEST|0.0.0.0:8080->80/tcp, [::]:8080->80/tcp\n\
ffffffffffff|db|postgres:16|running|Up 3 hours|2024-05-03 09:00:01 +0200 CEST|5432/tcp\n\
garbage line\n\
\n\
eeeeeeeeeeee|legacy|busybox||Up 5 minutes|2024-05-03|\n";
    let c = parse_of(Some(out));
    assert_eq!(c.len(), 4);
    assert_eq!(s(c.at(0).name), Some("db"));
    assert!(c.at(0).running != 0);
    assert_eq!(s(c.at(1).name), Some("legacy")); // empty .State: "Up ..."
    assert!(c.at(1).running != 0);
    assert_eq!(s(c.at(2).name), Some("web"));
    assert_eq!(s(c.at(2).ports), Some("0.0.0.0:8080->80/tcp, [::]:8080->80/tcp"));
    assert_eq!(s(c.at(2).status), Some("Up 3 hours (healthy)"));
    assert_eq!(s(c.at(3).name), Some("old-test"));
    assert!(c.at(3).running == 0);
    assert_eq!(s(c.at(3).ports), Some(""));
    assert_eq!(s(c.find("0123456789ab").expect("web").name), Some("web"));
    assert!(c.find("nope").is_none());
    assert_eq!(parse_of(None).len(), 0);
    // An error message is not a list
    assert_eq!(parse_of(Some("permission denied while trying to connect to the Docker daemon socket\n")).len(), 0);
}

fn commands() {
    // SAFETY: vectors and strings handed over; C strings; a static name
    unsafe {
        let argv = strv(containers_list_argv(CONTAINER_ENGINE_PODMAN));
        assert_eq!(argv[0], "podman");
        assert_eq!(argv[4], CONTAINERS_FORMAT);
        let line = owned(containers_list_command(CONTAINER_ENGINE_DOCKER)).unwrap();
        assert!(line.starts_with("command -v docker >/dev/null 2>&1 || exit 127; docker ps -a --format '"));
        let argv = strv(container_action_argv(CONTAINER_ENGINE_DOCKER, CONTAINER_STOP, c"web".as_ptr()));
        assert_eq!(argv[1], "stop");
        assert_eq!(argv[2], "web");
        let line = owned(container_action_command(CONTAINER_ENGINE_PODMAN, CONTAINER_RESTART, c"a b".as_ptr()));
        assert_eq!(line.as_deref(), Some("podman restart 'a b' 2>&1"));
        let argv = strv(container_shell_argv(CONTAINER_ENGINE_DOCKER, c"web".as_ptr()));
        assert_eq!(argv[1], "exec");
        assert_eq!(argv[2], "-it");
        assert_eq!(argv[3], "web");
        let line = owned(container_shell_command(CONTAINER_ENGINE_DOCKER, c"web".as_ptr())).unwrap();
        assert!(line.starts_with("docker exec -it 'web' sh -c '"));
        assert_eq!(container_engine_from_program(c"podman".as_ptr()), CONTAINER_ENGINE_PODMAN);
        assert_eq!(container_engine_from_program(c"lxc".as_ptr()), -1);
        assert_eq!(borrowed(container_engine_name(CONTAINER_ENGINE_DOCKER)), Some("Docker"));
    }
}

fn error_text_of(output: Option<&str>) -> String {
    let o = output.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    unsafe { owned(containers_error_text(o.as_ref().map_or(std::ptr::null(), |o| o.as_ptr()))) }.unwrap()
}

fn error_text() {
    assert_eq!(error_text_of(Some("\n  Cannot connect to the Docker daemon. Is it running?\nmore\n")), "Cannot connect to the Docker daemon. Is it running?");
    assert_eq!(error_text_of(None), "");
    let longer = "x".repeat(300);
    assert_eq!(error_text_of(Some(&longer)).chars().count(), 201);
}
