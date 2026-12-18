//! The containers of a machine, with Docker or Podman
//! (src/core/containers.h)

use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};

/// ContainerAction
pub const CONTAINER_START: c_int = 0;
pub const CONTAINER_STOP: c_int = 1;
pub const CONTAINER_RESTART: c_int = 2;

/// Exit status of containers_list_command() when the program is missing
pub const CONTAINERS_MISSING: c_int = 127;

const PODMAN: c_int = 1;
const ENGINE_COUNT: c_int = 2;

/// CONTAINERS_FORMAT
const FORMAT: &[u8] = b"{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.CreatedAt}}|{{.Ports}}";
/// CONTAINERS_MISSING
const MISSING: c_int = 127;
/// The shell run in a container: bash when there is one, else sh
const SHELL: &[u8] = b"command -v bash >/dev/null 2>&1 && exec bash || exec sh";

/// Container: allocated with g_malloc0, freed by container_free()
#[repr(C)]
pub struct Container {
    pub id: *mut c_char,
    pub name: *mut c_char,
    pub image: *mut c_char,
    pub state: *mut c_char,
    pub status: *mut c_char,
    pub created: *mut c_char,
    pub ports: *mut c_char,
    pub running: Gboolean,
}

/// # Safety
/// `data` is NULL or a Container of this module.
pub unsafe extern "C" fn container_free(data: *mut c_void) {
    let c = data as *mut Container;
    if c.is_null() {
        return;
    }
    for s in [(*c).id, (*c).name, (*c).image, (*c).state, (*c).status, (*c).created, (*c).ports] {
        glib::g_free(s.cast());
    }
    glib::g_free(c.cast());
}

fn program(engine: c_int) -> &'static [u8] {
    if engine == PODMAN {
        b"podman"
    } else {
        b"docker"
    }
}

pub extern "C" fn container_engine_program(engine: c_int) -> *const c_char {
    if engine == PODMAN { c"podman" } else { c"docker" }.as_ptr()
}

pub extern "C" fn container_engine_name(engine: c_int) -> *const c_char {
    if engine == PODMAN { c"Podman" } else { c"Docker" }.as_ptr()
}

/// # Safety
/// `name` is NULL or a C string.
pub unsafe extern "C" fn container_engine_from_program(name: *const c_char) -> c_int {
    let name = cstr(name);
    (0..ENGINE_COUNT).find(|&e| name == Some(program(e))).unwrap_or(-1)
}

pub extern "C" fn containers_list_argv(engine: c_int) -> *mut *mut c_char {
    glib::strv(&[program(engine), b"ps", b"-a", b"--format", FORMAT])
}

pub extern "C" fn containers_list_command(engine: c_int) -> *mut c_char {
    let p = String::from_utf8_lossy(program(engine));
    let format = String::from_utf8_lossy(&glib::shell_quote(FORMAT)).into_owned();
    strdup(format!("command -v {p} >/dev/null 2>&1 || exit {MISSING}; {p} ps -a --format {format} 2>&1").as_bytes())
}

struct Parsed {
    fields: [Vec<u8>; 7],
    running: bool,
}

fn parse(output: &[u8]) -> Vec<Parsed> {
    let mut out: Vec<Parsed> = Vec::new();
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
        out.push(Parsed { fields, running });
    }
    out.sort_by(|a, b| b.running.cmp(&a.running).then_with(|| glib::ascii_casecmp(&a.fields[1], &b.fields[1])));
    out
}

/// # Safety
/// `output` is NULL or a C string.
pub unsafe extern "C" fn containers_parse(output: *const c_char) -> *mut GPtrArray {
    let items: Vec<*mut Container> = parse(cstr(output).unwrap_or_default())
        .into_iter()
        .map(|p| {
            let c = glib::g_malloc0(std::mem::size_of::<Container>()) as *mut Container;
            let [id, name, image, state, status, created, ports] = p.fields.map(|f| strdup(&f));
            *c = Container { id, name, image, state, status, created, ports, running: p.running as Gboolean };
            c
        })
        .collect();
    glib::ptr_array_from(&items, container_free)
}

/// # Safety
/// `containers` is NULL or from containers_parse(); `id` is NULL or a C string.
pub unsafe extern "C" fn containers_find(containers: *mut GPtrArray, id: *const c_char) -> *mut Container {
    let Some(id) = cstr(id) else { return std::ptr::null_mut() };
    glib::ptr_array_items::<Container>(containers).iter().copied().find(|&c| cstr((*c).id) == Some(id)).unwrap_or(std::ptr::null_mut())
}

fn action_verb(action: c_int) -> &'static [u8] {
    match action {
        1 => b"stop",
        2 => b"restart",
        _ => b"start",
    }
}

/// g_strdupv() stops at the first NULL: a NULL id ends the vector there
fn argv(parts: &[Option<&[u8]>]) -> *mut *mut c_char {
    let given: Vec<&[u8]> = parts.iter().map_while(|p| *p).collect();
    glib::strv(&given)
}

/// # Safety
/// `id` is NULL or a C string.
pub unsafe extern "C" fn container_action_argv(engine: c_int, action: c_int, id: *const c_char) -> *mut *mut c_char {
    argv(&[Some(program(engine)), Some(action_verb(action)), cstr(id)])
}

/// # Safety
/// `id` is NULL or a C string.
pub unsafe extern "C" fn container_action_command(engine: c_int, action: c_int, id: *const c_char) -> *mut c_char {
    let q = glib::shell_quote(cstr(id).unwrap_or_default());
    strdup(&[program(engine), b" ", action_verb(action), b" ", &q, b" 2>&1"].concat())
}

/// # Safety
/// `id` is NULL or a C string.
pub unsafe extern "C" fn container_shell_argv(engine: c_int, id: *const c_char) -> *mut *mut c_char {
    argv(&[Some(program(engine)), Some(b"exec"), Some(b"-it"), cstr(id), Some(b"sh"), Some(b"-c"), Some(SHELL)])
}

/// # Safety
/// `id` is NULL or a C string.
pub unsafe extern "C" fn container_shell_command(engine: c_int, id: *const c_char) -> *mut c_char {
    let q = glib::shell_quote(cstr(id).unwrap_or_default());
    let shell = glib::shell_quote(SHELL);
    strdup(&[program(engine), b" exec -it ", &q, b" sh -c ", &shell].concat())
}

pub fn error_text(output: &[u8]) -> Vec<u8> {
    let Some(line) = output.split(|&c| c == b'\n').map(glib::strip).find(|l| !l.is_empty()) else { return Vec::new() };
    let found = String::from_utf8(glib::make_valid(line)).unwrap_or_default();
    if found.chars().count() > 200 {
        let cut: String = found.chars().take(200).collect();
        return format!("{cut}…").into_bytes();
    }
    found.into_bytes()
}

/// # Safety
/// `output` is NULL or a C string.
pub unsafe extern "C" fn containers_error_text(output: *const c_char) -> *mut c_char {
    strdup(&cstr(output).map(error_text).unwrap_or_default())
}
