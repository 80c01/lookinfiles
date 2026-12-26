//! The containers of a machine, with Docker or Podman
//! (core/containers.rs)

#![forbid(unsafe_code)]

use crate::glib;

/// What is asked of a container
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
}

/// Exit status of Engine::list_command() when the program is missing
pub const CONTAINERS_MISSING: i32 = 127;

/// The program that runs the containers
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Engine {
    Docker,
    Podman,
}

impl Engine {
    pub const ALL: [Engine; 2] = [Engine::Docker, Engine::Podman];
}

/// CONTAINERS_FORMAT
const FORMAT: &[u8] = b"{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.CreatedAt}}|{{.Ports}}";
/// CONTAINERS_MISSING
const MISSING: i32 = 127;
/// The shell run in a container: bash when there is one, else sh
const SHELL: &[u8] = b"command -v bash >/dev/null 2>&1 && exec bash || exec sh";

/// A container of a listing
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub created: String,
    pub ports: String,
    pub running: bool,
}

fn program(engine: Engine) -> &'static [u8] {
    engine.program().as_bytes()
}

impl Engine {
    /// The program of engine: "docker" or "podman"
    pub fn program(self) -> &'static str {
        if self == Engine::Podman {
            "podman"
        } else {
            "docker"
        }
    }

    /// The name of engine: "Docker" or "Podman"
    pub fn name(self) -> &'static str {
        if self == Engine::Podman {
            "Podman"
        } else {
            "Docker"
        }
    }
}

/// The engine whose program is name
pub fn engine_from_program(name: &[u8]) -> Option<Engine> {
    Engine::ALL.into_iter().find(|&e| name == program(e))
}

impl Engine {
    /// The command listing the containers here
    pub fn list_argv(self) -> Vec<Vec<u8>> {
        [program(self), b"ps", b"-a", b"--format", FORMAT].map(<[u8]>::to_vec).to_vec()
    }

    /// The shell command listing the containers on a remote machine (exit
    /// status CONTAINERS_MISSING when the program is not installed)
    pub fn list_command(self) -> Vec<u8> {
        let p = String::from_utf8_lossy(program(self));
        let format = String::from_utf8_lossy(&glib::shell_quote(FORMAT)).into_owned();
        format!("command -v {p} >/dev/null 2>&1 || exit {MISSING}; {p} ps -a --format {format} 2>&1").into_bytes()
    }
}

/// The containers in the output of Engine::list_argv() / Engine::list_command(): the
/// running ones first, then by name
pub fn parse(output: &[u8]) -> Vec<Container> {
    let mut out: Vec<Container> = Vec::new();
    for line in output.split(|&c| c == b'\n') {
        let end = line.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(0, |e| e + 1);
        let f: Vec<&[u8]> = line[..end].splitn(7, |&c| c == b'|').collect();
        if f.len() != 7 || f[0].is_empty() || f[1].is_empty() {
            continue;
        }
        let mut fields: [Vec<u8>; 7] = Default::default();
        for (i, v) in f.iter().enumerate() {
            fields[i] = glib::strip(v).to_vec();
        }
        fields[3].make_ascii_lowercase();
        // Older engines leave .State empty: "Up ..." in the status
        let running = if fields[3].is_empty() { fields[4].starts_with(b"Up") } else { fields[3] == b"running" };
        let [id, name, image, state, status, created, ports] = fields.map(|f| glib::lossy(&f));
        out.push(Container { id, name, image, state, status, created, ports, running });
    }
    out.sort_by(|a, b| {
        b.running.cmp(&a.running).then_with(|| glib::ascii_casecmp(a.name.as_bytes(), b.name.as_bytes()))
    });
    out
}

/// The container of id in containers
pub fn find<'a>(containers: &'a [Container], id: &[u8]) -> Option<&'a Container> {
    containers.iter().find(|c| c.id.as_bytes() == id)
}

impl ContainerAction {
    fn verb(self) -> &'static [u8] {
        match self {
            ContainerAction::Stop => b"stop",
            ContainerAction::Restart => b"restart",
            _ => b"start",
        }
    }
}

impl Engine {
    /// The command starting, stopping or restarting the container id here
    pub fn action_argv(self, action: ContainerAction, id: &[u8]) -> Vec<Vec<u8>> {
        [program(self), action.verb(), id].map(<[u8]>::to_vec).to_vec()
    }

    /// The same command on a remote machine
    pub fn action_command(self, action: ContainerAction, id: &[u8]) -> Vec<u8> {
        let q = glib::shell_quote(id);
        [program(self), b" ", action.verb(), b" ", &q, b" 2>&1"].concat()
    }

    /// The command opening a shell in the container id here
    pub fn shell_argv(self, id: &[u8]) -> Vec<Vec<u8>> {
        [program(self), b"exec", b"-it", id, b"sh", b"-c", SHELL].map(<[u8]>::to_vec).to_vec()
    }

    /// The same command on a remote machine
    pub fn shell_command(self, id: &[u8]) -> Vec<u8> {
        let q = glib::shell_quote(id);
        let shell = glib::shell_quote(SHELL);
        [program(self), b" exec -it ", &q, b" sh -c ", &shell].concat()
    }
}

/// The first line of the output of a failed command, at most 200 characters
pub fn error_text(output: &[u8]) -> Vec<u8> {
    let Some(line) = output.split(|&c| c == b'\n').map(glib::strip).find(|l| !l.is_empty()) else { return Vec::new() };
    let found = String::from_utf8(glib::make_valid(line)).unwrap_or_default();
    if found.chars().count() > 200 {
        let cut: String = found.chars().take(200).collect();
        return format!("{cut}…").into_bytes();
    }
    found.into_bytes()
}
