//! containers: the containers of docker or podman, their commands.

use crate::support::Suite;
use lookin::core::containers::{self, Container};

pub const SUITE: Suite = Suite {
    name: "containers",
    display: false,
    cases: &[("parse", parse), ("commands", commands), ("error_text", error_text)],
    ..Suite::BASE
};

// core/containers.rs
const CONTAINER_ENGINE_DOCKER: i32 = 0;
const CONTAINER_ENGINE_PODMAN: i32 = 1;
use lookin::core::containers::{CONTAINER_RESTART, CONTAINER_STOP};
const CONTAINERS_FORMAT: &str = "{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.CreatedAt}}|{{.Ports}}";

fn parse_of(out: Option<&str>) -> Vec<Container> {
    containers::parse(out.unwrap_or_default().as_bytes())
}

fn s(c: &std::ffi::CStr) -> Option<&str> {
    c.to_str().ok()
}

fn parse() {
    let out = "a1b2c3d4e5f6|old-test|alpine:3.20|exited|Exited (0) 2 days ago|2024-05-01 10:00:00 +0200 CEST|\n\
0123456789ab|web|nginx:1.27|running|Up 3 hours (healthy)|2024-05-03 09:00:00 +0200 CEST|0.0.0.0:8080->80/tcp, [::]:8080->80/tcp\n\
ffffffffffff|db|postgres:16|running|Up 3 hours|2024-05-03 09:00:01 +0200 CEST|5432/tcp\n\
garbage line\n\
\n\
eeeeeeeeeeee|legacy|busybox||Up 5 minutes|2024-05-03|\n";
    let c = parse_of(Some(out));
    let find = |id: &str| containers::find(&c, id.as_bytes());
    assert_eq!(c.len(), 4);
    assert_eq!(s(&c[0].name), Some("db"));
    assert!(c[0].running);
    assert_eq!(s(&c[1].name), Some("legacy")); // empty .State: "Up ..."
    assert!(c[1].running);
    assert_eq!(s(&c[2].name), Some("web"));
    assert_eq!(s(&c[2].ports), Some("0.0.0.0:8080->80/tcp, [::]:8080->80/tcp"));
    assert_eq!(s(&c[2].status), Some("Up 3 hours (healthy)"));
    assert_eq!(s(&c[3].name), Some("old-test"));
    assert!(!c[3].running);
    assert_eq!(s(&c[3].ports), Some(""));
    assert_eq!(s(&find("0123456789ab").expect("web").name), Some("web"));
    assert!(find("nope").is_none());
    assert_eq!(parse_of(None).len(), 0);
    // An error message is not a list
    assert_eq!(parse_of(Some("permission denied while trying to connect to the Docker daemon socket\n")).len(), 0);
}

fn strs(v: Vec<Vec<u8>>) -> Vec<String> {
    v.into_iter().map(|a| String::from_utf8(a).unwrap()).collect()
}

fn text(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

fn commands() {
    let argv = strs(containers::list_argv(CONTAINER_ENGINE_PODMAN));
    assert_eq!(argv[0], "podman");
    assert_eq!(argv[4], CONTAINERS_FORMAT);
    let line = text(containers::list_command(CONTAINER_ENGINE_DOCKER));
    assert!(line.starts_with("command -v docker >/dev/null 2>&1 || exit 127; docker ps -a --format '"));
    let argv = strs(containers::action_argv(CONTAINER_ENGINE_DOCKER, CONTAINER_STOP, b"web"));
    assert_eq!(argv[1], "stop");
    assert_eq!(argv[2], "web");
    let line = text(containers::action_command(CONTAINER_ENGINE_PODMAN, CONTAINER_RESTART, b"a b"));
    assert_eq!(line, "podman restart 'a b' 2>&1");
    let argv = strs(containers::shell_argv(CONTAINER_ENGINE_DOCKER, b"web"));
    assert_eq!(argv[1], "exec");
    assert_eq!(argv[2], "-it");
    assert_eq!(argv[3], "web");
    let line = text(containers::shell_command(CONTAINER_ENGINE_DOCKER, b"web"));
    assert!(line.starts_with("docker exec -it 'web' sh -c '"));
    assert_eq!(containers::engine_from_program(b"podman"), CONTAINER_ENGINE_PODMAN);
    assert_eq!(containers::engine_from_program(b"lxc"), -1);
    assert_eq!(containers::engine_name(CONTAINER_ENGINE_DOCKER), c"Docker");
}

fn error_text_of(output: Option<&str>) -> String {
    text(containers::error_text(output.unwrap_or_default().as_bytes()))
}
fn error_text() {
    assert_eq!(
        error_text_of(Some("\n  Cannot connect to the Docker daemon. Is it running?\nmore\n")),
        "Cannot connect to the Docker daemon. Is it running?"
    );
    assert_eq!(error_text_of(None), "");
    let longer = "x".repeat(300);
    assert_eq!(error_text_of(Some(&longer)).chars().count(), 201);
}
