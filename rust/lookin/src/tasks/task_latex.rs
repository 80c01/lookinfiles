//! The LaTeX tasks of a .tex file (tasks/task_latex.rs)

use crate::glib::{self, cstr, cstring, Gboolean};
use crate::latex::latex_root::{latex_root_choose, latex_root_engine, latex_root_engine_name, latex_root_is_main, latex_root_magic};
use crate::tasks::task_def::TaskDef;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;
use crate::core::vfs::{vfs_file_get_contents, vfs_file_test, vfs_is_remote, vfs_list, vfs_mount_of};

/// Candidate main documents read at most, and their size
const ROOT_CANDIDATES: usize = 64;
const ROOT_MAX_BYTES: u64 = 1024 * 1024;
// GFileTest
const FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
// LatexEngine
const ENGINE_XELATEX: c_int = 1;
const ENGINE_LUALATEX: c_int = 2;

/// VfsEntry (vfs.rs)
#[repr(C)]
struct VfsEntry {
    name: *mut c_char,
    is_dir: Gboolean,
    is_link: Gboolean,
    mtime: i64,
    size: i64,
}

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: u32, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
}

/// A g_malloc'd string as an owned C string (None for NULL)
unsafe fn owned(p: *mut c_char) -> Option<CString> {
    glib::take(p).map(|v| cstring(&v))
}

unsafe fn read_text(path: *const c_char) -> Option<CString> {
    let mut text: *mut c_char = null_mut();
    let mut len = 0;
    if vfs_file_get_contents(path, ROOT_MAX_BYTES, &mut text, &mut len, null_mut()) == 0 {
        return None;
    }
    owned(text)
}

unsafe fn build(a: *const c_char, b: *const c_char) -> CString {
    owned(g_build_filename(a, b, std::ptr::null::<c_char>())).unwrap_or_default()
}

/// The .tex files of dir, sorted
unsafe fn tex_files(dir: *const c_char) -> Vec<CString> {
    let mut names = Vec::new();
    if vfs_is_remote(crate::glib::cstr(dir).unwrap_or_default()) {
        let entries = vfs_list(dir, null_mut(), null_mut());
        for &e in glib::ptr_array_items::<VfsEntry>(entries) {
            let n = cstr((*e).name).unwrap_or_default();
            if (*e).is_dir == 0 && n.ends_with(b".tex") {
                names.push(cstring(n));
            }
        }
        if !entries.is_null() {
            glib::g_ptr_array_unref(entries);
        }
    } else {
        let d = g_dir_open(dir, 0, null_mut());
        if !d.is_null() {
            loop {
                let e = g_dir_read_name(d);
                if e.is_null() {
                    break;
                }
                let n = CStr::from_ptr(e);
                if n.to_bytes().ends_with(b".tex") {
                    names.push(n.to_owned());
                }
            }
            g_dir_close(d);
        }
    }
    names.sort();
    names
}

/// The main documents of a folder, with their text and the saved file
/// seen from there
#[derive(Default)]
struct Candidates {
    names: Vec<CString>,
    texts: Vec<CString>,
    stems: Vec<CString>,
}

/// The main documents of dir (prefix: how dir is written from the saved
/// file's directory, "" or "../"), excluding skip; stem: the saved file
/// seen from dir
unsafe fn add_candidates(dir: *const c_char, prefix: &[u8], skip: *const c_char, stem: &CStr, c: &mut Candidates) {
    for entry in tex_files(dir) {
        if c.names.len() >= ROOT_CANDIDATES {
            break;
        }
        let path = build(dir, entry.as_ptr());
        let text = if cstr(path.as_ptr()) != cstr(skip) { read_text(path.as_ptr()) } else { None };
        if let Some(text) = text.filter(|t| latex_root_is_main(t.to_bytes())) {
            c.names.push(cstring(&[prefix, entry.as_bytes()].concat()));
            c.texts.push(text);
            c.stems.push(stem.to_owned());
        }
    }
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn task_latex_root(path: *const c_char) -> *mut c_char {
    let Some(p) = cstr(path).filter(|p| p.ends_with(b".tex")) else { return null_mut() };
    let Some(own) = read_text(path) else { return null_mut() };
    let dir = owned(glib::g_path_get_dirname(path)).unwrap_or_default();
    let mut root: *mut c_char = null_mut();
    if let Some(magic) = latex_root_magic(own.to_bytes()) {
        let magic = cstring(&magic);
        root = g_canonicalize_filename(magic.as_ptr(), dir.as_ptr());
        if !vfs_file_test(crate::glib::cstr(root).unwrap_or_default(), FILE_TEST_IS_REGULAR) && !cstr(root).unwrap_or_default().ends_with(b".tex") {
            let with_ext = glib::strdup(&[cstr(root).unwrap_or_default(), b".tex"].concat());
            glib::g_free(root.cast());
            root = with_ext;
        }
        if !vfs_file_test(crate::glib::cstr(root).unwrap_or_default(), FILE_TEST_IS_REGULAR) {
            glib::g_free(root.cast());
            root = null_mut();
        }
    } else if latex_root_is_main(own.to_bytes()) {
        root = glib::strdup(p);
    } else {
        // A chapter: the document of its folder or of the one above that
        // includes it
        let base_full = owned(g_path_get_basename(path)).unwrap_or_default();
        let b = base_full.as_bytes();
        let base = cstring(&b[..b.len() - 4]);
        let sub = owned(g_path_get_basename(dir.as_ptr())).unwrap_or_default();
        let stem_up = build(sub.as_ptr(), base.as_ptr());
        let parent = owned(glib::g_path_get_dirname(dir.as_ptr())).unwrap_or_default();
        let mut c = Candidates::default();
        add_candidates(dir.as_ptr(), b"", path, &base, &mut c);
        let mount = vfs_mount_of(dir.to_bytes()).map(|m| cstring(&m));
        // Not above the folder a remote machine is seen at
        if c.names.is_empty() && parent != dir && mount.as_ref() != Some(&dir) {
            add_candidates(parent.as_ptr(), b"../", path, &stem_up, &mut c);
        }
        let candidates: Vec<(&[u8], &[u8], &[u8])> =
            c.names.iter().zip(&c.texts).zip(&c.stems).map(|((n, t), s)| (n.to_bytes(), t.to_bytes(), s.to_bytes())).collect();
        let i = latex_root_choose(&candidates);
        if i >= 0 {
            root = g_canonicalize_filename(c.names[i as usize].as_ptr(), dir.as_ptr());
        }
    }
    root
}

/// # Safety
/// `root` and `ext` are C strings.
pub unsafe extern "C" fn task_latex_output(root: *const c_char, ext: *const c_char) -> *mut c_char {
    let r = cstr(root).unwrap_or_default();
    let stem = r.strip_suffix(b".tex").unwrap_or(r);
    glib::strdup(&[stem, cstr(ext).unwrap_or_default()].concat())
}

/// Add the task argv (the name of root last)
unsafe fn add_task(tasks: &mut Vec<TaskDef>, dir: &CStr, name: &CStr, argv: &[&CStr], root: Option<&CStr>) {
    let v: Vec<&[u8]> = argv.iter().chain([&name]).map(|a| a.to_bytes()).collect();
    let program = owned(g_path_get_basename(argv[0].as_ptr())).unwrap_or_default();
    let label = if root.is_none() {
        // latexmk -C main.tex
        [program.as_bytes(), b" ", argv[1].to_bytes(), b" ", name.to_bytes()].concat()
    } else {
        [program.as_bytes(), b" ", name.to_bytes()].concat()
    };
    let mut def = TaskDef::new(&label, &v, dir.to_bytes());
    def.tex_root = root.map(CStr::to_owned);
    tasks.push(def);
}

/// The tasks compiling the main document root (None: none): with latexmk,
/// else Tectonic, else the engine of the document
pub fn task_latex_tasks(root: Option<&CStr>) -> Vec<TaskDef> {
    let mut tasks = Vec::new();
    let Some(root_c) = root else { return tasks };
    // SAFETY: C strings
    unsafe { latex_tasks(&mut tasks, root_c) };
    tasks
}

unsafe fn latex_tasks(tasks: &mut Vec<TaskDef>, root_c: &CStr) {
    let root = root_c.as_ptr();
    let dir = owned(glib::g_path_get_dirname(root)).unwrap_or_default();
    let name = owned(g_path_get_basename(root)).unwrap_or_default();
    let text = read_text(root);
    let engine = latex_root_engine(text.as_ref().map_or(&b""[..], |t| t.to_bytes()));
    // On a remote machine latexmk is run there (TeX Live has it)
    let remote = vfs_is_remote(crate::glib::cstr(root).unwrap_or_default());
    let latexmk = if remote { Some(c"latexmk".to_owned()) } else { owned(g_find_program_in_path(c"latexmk".as_ptr())) };
    let tectonic = if latexmk.is_none() { owned(g_find_program_in_path(c"tectonic".as_ptr())) } else { None };
    let engine_name = latex_root_engine_name(engine);
    let tex = if latexmk.is_none() && tectonic.is_none() { owned(g_find_program_in_path(engine_name.as_ptr())) } else { None };
    let (interaction, file_line, synctex) = (c"-interaction=nonstopmode", c"-file-line-error", c"-synctex=1");
    if let Some(latexmk) = latexmk {
        let base = owned(g_path_get_basename(latexmk.as_ptr())).unwrap_or_default();
        let mut argv: Vec<&CStr> = vec![&base];
        // A latexmkrc of the project chooses the engine itself
        let rc = build(dir.as_ptr(), c"latexmkrc".as_ptr());
        let dot_rc = build(dir.as_ptr(), c".latexmkrc".as_ptr());
        if !vfs_file_test(rc.to_bytes(), FILE_TEST_EXISTS) && !vfs_file_test(dot_rc.to_bytes(), FILE_TEST_EXISTS) {
            argv.push(match engine {
                ENGINE_XELATEX => c"-pdfxe",
                ENGINE_LUALATEX => c"-pdflua",
                _ => c"-pdf",
            });
        }
        argv.extend([interaction, file_line, synctex]);
        add_task(tasks, &dir, &name, &argv, Some(root_c));
        add_task(tasks, &dir, &name, &[&base, c"-C"], None);
    } else if tectonic.is_some() {
        add_task(tasks, &dir, &name, &[c"tectonic", c"--keep-logs", c"--synctex"], Some(root_c));
    } else if tex.is_some() {
        add_task(tasks, &dir, &name, &[engine_name, interaction, file_line, synctex], Some(root_c));
    }
}
