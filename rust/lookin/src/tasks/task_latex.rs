//! The LaTeX tasks of a .tex file (tasks/task_latex.rs)

#![forbid(unsafe_code)]

use crate::core::vfs::{vfs_file_contents, vfs_file_test, vfs_is_remote, vfs_list_entries, vfs_mount_of};
use crate::glib::{self};
use crate::latex::latex_root::LatexEngine;
use crate::latex::latex_root::{latex_root_choose, latex_root_engine, latex_root_is_main, latex_root_magic};
use crate::tasks::task_def::TaskDef;

/// Candidate main documents read at most, and their size
const ROOT_CANDIDATES: usize = 64;
const ROOT_MAX_BYTES: u64 = 1024 * 1024;
// GFileTest
const FILE_TEST_IS_REGULAR: i32 = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as i32;
const FILE_TEST_EXISTS: i32 = gtk4::glib::ffi::G_FILE_TEST_EXISTS as i32;
// LatexEngine

/// The text of path up to its first NUL (vfs: a remote machine's over SFTP)
fn read_text(path: &[u8]) -> Option<Vec<u8>> {
    let mut text = vfs_file_contents(path, ROOT_MAX_BYTES).ok()?;
    if let Some(nul) = text.iter().position(|&c| c == 0) {
        text.truncate(nul);
    }
    Some(text)
}

/// g_find_program_in_path() of program, as a C string
fn find_program(program: &str) -> Option<Vec<u8>> {
    let path = gtk4::glib::find_program_in_path(program)?;
    Some(glib::path_bytes(&path).into_owned())
}

/// The .tex files of dir, sorted
fn tex_files(dir: &[u8]) -> Vec<Vec<u8>> {
    let mut names: Vec<Vec<u8>> = if vfs_is_remote(dir) {
        vfs_list_entries(dir, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| !e.is_dir && e.name.ends_with(b".tex"))
            .map(|e| e.name)
            .collect()
    } else {
        std::fs::read_dir(glib::path_from_bytes(dir))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
            .filter(|n| n.ends_with(b".tex"))
            .collect()
    };
    names.sort();
    names
}

/// The main documents of a folder, with their text and the saved file
/// seen from there
#[derive(Default)]
struct Candidates {
    names: Vec<Vec<u8>>,
    texts: Vec<Vec<u8>>,
    stems: Vec<Vec<u8>>,
}

/// The main documents of dir (prefix: how dir is written from the saved
/// file's directory, "" or "../"), excluding skip; stem: the saved file
/// seen from dir
fn add_candidates(dir: &[u8], prefix: &[u8], skip: &[u8], stem: &[u8], c: &mut Candidates) {
    for entry in tex_files(dir) {
        if c.names.len() >= ROOT_CANDIDATES {
            break;
        }
        let path = glib::build_filename(dir, &entry);
        let text = if path != skip { read_text(&path) } else { None };
        if let Some(text) = text.filter(|t| latex_root_is_main(t)) {
            c.names.push([prefix, &entry].concat());
            c.texts.push(text);
            c.stems.push(stem.to_vec());
        }
    }
}

/// The main document of the .tex file at path: itself, the one its "%
/// !TEX root" names or the one of its folder (or the folder above) that
/// includes it; None when there is none
pub fn task_latex_root(path: &[u8]) -> Option<Vec<u8>> {
    let path = glib::until_nul(path);
    if !path.ends_with(b".tex") {
        return None;
    }
    let own = read_text(path)?;
    let dir = glib::dirname(path);
    if let Some(magic) = latex_root_magic(&own) {
        let mut root = glib::canonicalize_filename(&magic, Some(&dir));
        if !vfs_file_test(&root, FILE_TEST_IS_REGULAR) && !root.ends_with(b".tex") {
            root.extend_from_slice(b".tex");
        }
        return vfs_file_test(&root, FILE_TEST_IS_REGULAR).then_some(root);
    }
    if latex_root_is_main(&own) {
        return Some(path.to_vec());
    }
    // A chapter: the document of its folder or of the one above that
    // includes it
    let b = glib::basename(path);
    let base = &b[..b.len() - 4];
    let stem_up = glib::build_filename(glib::basename(&dir), base);
    let parent = glib::dirname(&dir);
    let mut c = Candidates::default();
    add_candidates(&dir, b"", path, base, &mut c);
    // Not above the folder a remote machine is seen at
    if c.names.is_empty() && parent != dir && vfs_mount_of(&dir).as_ref() != Some(&dir) {
        add_candidates(&parent, b"../", path, &stem_up, &mut c);
    }
    let candidates: Vec<(&[u8], &[u8], &[u8])> = c
        .names
        .iter()
        .zip(&c.texts)
        .zip(&c.stems)
        .map(|((n, t), s)| (n.as_slice(), t.as_slice(), s.as_slice()))
        .collect();
    let i = latex_root_choose(&candidates);
    (i >= 0).then(|| glib::canonicalize_filename(&c.names[i as usize], Some(&dir)))
}

/// The output of the main document root with the extension ext (".pdf")
pub fn task_latex_output(root: &[u8], ext: &[u8]) -> Vec<u8> {
    let stem = root.strip_suffix(b".tex").unwrap_or(root);
    [stem, ext].concat()
}

/// What every engine is given
const TEX_OPTIONS: [&[u8]; 3] = [b"-interaction=nonstopmode", b"-file-line-error", b"-synctex=1"];

fn build_arguments<'a>(first: &[&'a [u8]]) -> Vec<&'a [u8]> {
    first.iter().copied().chain(TEX_OPTIONS).collect()
}

/// The files of the document's folder that latexmk runs
const RC_NAMES: [&[u8]; 2] = [b"latexmkrc", b".latexmkrc"];

/// The latexmkrc of the user
fn user_rc() -> Option<Vec<u8>> {
    let (home, config) = (gtk4::glib::home_dir(), gtk4::glib::user_config_dir());
    let all = [config.join("latexmk/latexmkrc"), home.join(".latexmkrc"), home.join(".config/latexmk/latexmkrc")];
    all.into_iter().find(|p| p.is_file()).map(|p| glib::path_bytes(&p).into_owned())
}

/// The name of a file of the folder as an argument: never an option
fn file_argument(name: &[u8]) -> Vec<u8> {
    [b"./", name].concat()
}

/// Add the task argv (the name of root last)
fn add_task(tasks: &mut Vec<TaskDef>, dir: &[u8], name: &[u8], argv: &[&[u8]], root: Option<&[u8]>) {
    let file = file_argument(name);
    let v: Vec<&[u8]> = argv.iter().copied().chain([&file[..]]).collect();
    let program = glib::basename(argv[0]);
    let label = if root.is_none() {
        // latexmk -C main.tex
        [program, b" ", argv[1], b" ", name].concat()
    } else {
        [program, b" ", name].concat()
    };
    let mut def = TaskDef::new(&label, &v, dir);
    def.tex_root = root.map(<[u8]>::to_vec);
    tasks.push(def);
}

/// The tasks compiling the main document root (None: none): with latexmk,
/// else Tectonic, else the engine of the document
pub fn task_latex_tasks(root: Option<&[u8]>) -> Vec<TaskDef> {
    let mut tasks = Vec::new();
    let Some(root_c) = root else { return tasks };
    latex_tasks(&mut tasks, root_c);
    tasks
}

fn latex_tasks(tasks: &mut Vec<TaskDef>, root_c: &[u8]) {
    let root = &root_c;
    let dir = glib::dirname(root);
    let name = glib::basename(root).to_vec();
    let text = read_text(root);
    let engine = latex_root_engine(text.as_deref().unwrap_or_default());
    // On a remote machine latexmk is run there (TeX Live has it)
    let remote = vfs_is_remote(root);
    let latexmk = if remote { Some(b"latexmk".to_vec()) } else { find_program("latexmk") };
    let tectonic = if latexmk.is_none() { find_program("tectonic") } else { None };
    let engine_name = engine.engine_name();
    let tex = if latexmk.is_none() && tectonic.is_none() { find_program(engine_name) } else { None };
    let [interaction, file_line, synctex] = TEX_OPTIONS;
    if let Some(latexmk) = latexmk {
        let base = glib::basename(&latexmk).to_vec();
        let engine: &[u8] = match engine {
            LatexEngine::XeLatex => b"-pdfxe",
            LatexEngine::LuaLatex => b"-pdflua",
            _ => b"-pdf",
        };
        // A latexmkrc of the project chooses the engine itself: it is a program
        let is_there = |rc: &&[u8]| vfs_file_test(&glib::build_filename(&dir, rc), FILE_TEST_EXISTS);
        let has_rc = RC_NAMES.iter().any(is_there);
        let mut without = vec![base.clone(), b"-norc".to_vec()];
        if let Some(own) = user_rc().filter(|_| !remote) {
            without.extend([b"-r".to_vec(), own]); // left out by -norc too
        }
        let engine_first = [&base[..], engine];
        add_task(
            tasks,
            &dir,
            &name,
            &build_arguments(if has_rc { &engine_first[..1] } else { &engine_first }),
            Some(root_c),
        );
        add_task(tasks, &dir, &name, &[&base, b"-C"], None);
        if has_rc {
            let file = file_argument(&name);
            let with = |more: &[&[u8]]| {
                without.iter().cloned().chain(more.iter().map(|a| a.to_vec())).chain([file.clone()]).collect()
            };
            let n = tasks.len();
            tasks[n - 2].without_rc = Some(with(&build_arguments(&[engine])));
            tasks[n - 1].without_rc = Some(with(&[b"-C"]));
        }
    } else if tectonic.is_some() {
        add_task(tasks, &dir, &name, &[b"tectonic", b"--keep-logs", b"--synctex"], Some(root_c));
    } else if tex.is_some() {
        add_task(tasks, &dir, &name, &[engine_name.as_bytes(), interaction, file_line, synctex], Some(root_c));
    }
}
