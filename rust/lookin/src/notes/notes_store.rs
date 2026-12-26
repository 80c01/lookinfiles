//! The notes on disk: notebooks, notes, trash and the notes.xml manifest
//! (notes/notes_store.rs)
#![forbid(unsafe_code)]

use crate::glib::{self, markup_escape, MarkupFlow, MarkupHandler};
use crate::notes::note_types::NoteType;
use crate::notes::note_types::{note_type_from_filename, note_type_from_str, note_type_has_note_ext};
use crate::notes::notebook_icons::notebook_icon_normalize;
use std::path::Path;

pub const NOTES_STORE_TRASH: &[u8] = b".trash";

const MANIFEST: &[u8] = b"notes.xml";
const ICON_DEFAULT: &[u8] = b"notebook";
const GENERAL: &[u8] = b"General";

/// A note of a notebook
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteItem {
    pub filename: Vec<u8>,
    pub title: Vec<u8>,
    pub path: Vec<u8>,
    pub type_: NoteType,
}

impl NoteItem {
    pub fn new(filename: &[u8], title: &[u8], path: &[u8], type_: NoteType) -> Box<NoteItem> {
        Box::new(NoteItem { filename: filename.to_vec(), title: title.to_vec(), path: path.to_vec(), type_ })
    }
}

/// A notebook: a folder of notes (boxed: the explorer keeps pointers to
/// the items while they are listed)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotebookItem {
    pub name: Vec<u8>,
    pub icon: String,
    pub path: Vec<u8>,
    pub expanded: bool,
    pub notes: Vec<Box<NoteItem>>,
}

impl NotebookItem {
    /// A notebook, expanded, its icon normalized (None: the default)
    pub fn new(name: &[u8], icon: Option<&[u8]>, path: &[u8]) -> Box<NotebookItem> {
        Box::new(NotebookItem {
            name: name.to_vec(),
            icon: notebook_icon_normalize(icon).to_owned(),
            path: path.to_vec(),
            expanded: true,
            notes: Vec::new(),
        })
    }
}

/// A note in the trash, with the notebook it came from
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrashNoteItem {
    pub filename: Vec<u8>,
    pub title: Vec<u8>,
    pub path: Vec<u8>,
    pub original_nb: Vec<u8>,
    pub trashed_at: i64,
    pub type_: NoteType,
}

impl TrashNoteItem {
    pub fn new(
        filename: &[u8],
        title: &[u8],
        path: &[u8],
        original_nb: &[u8],
        trashed_at: i64,
        type_: NoteType,
    ) -> Box<TrashNoteItem> {
        Box::new(TrashNoteItem {
            filename: filename.to_vec(),
            title: title.to_vec(),
            path: path.to_vec(),
            original_nb: original_nb.to_vec(),
            trashed_at,
            type_,
        })
    }
}

/// The notebooks and the trash of a notes folder
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotesManager {
    pub root: Vec<u8>,
    pub notebooks: Vec<Box<NotebookItem>>,
    pub trash: Vec<Box<TrashNoteItem>>,
    pub trash_expanded: bool,
    pub sort_mode: i32,
    pub next_note_id: i32,
}

/// g_mkdir_with_parents(path, 0755)
fn mkdirs(p: &[u8]) {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o755);
    let _ = b.create(glib::path_from_bytes(p));
}

fn exists(p: &[u8]) -> bool {
    glib::path_from_bytes(p).exists()
}

fn is_dir(p: &[u8]) -> bool {
    glib::path_from_bytes(p).is_dir()
}

/// g_get_real_time() in seconds
fn now() -> i64 {
    gtk4::glib::real_time() / 1_000_000
}

fn true_false(b: bool) -> &'static [u8] {
    if b {
        b"true"
    } else {
        b"false"
    }
}

impl NotesManager {
    /// Writes the manifest of mgr (notes.xml in its root)
    pub fn save(&self) -> Result<(), gtk4::glib::Error> {
        let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_vec();
        out.extend(
            format!(
                "<notes version=\"1\" sort=\"{}\" next_id=\"{}\" trash_expanded=\"{}\">\n",
                self.sort_mode,
                self.next_note_id,
                if self.trash_expanded { "true" } else { "false" }
            )
            .as_bytes(),
        );
        let esc = |c: &[u8]| markup_escape(c);
        for nb in &self.notebooks {
            out.extend(
                [
                    &b"  <notebook name=\""[..],
                    &esc(&nb.name),
                    b"\" icon=\"",
                    &esc(nb.icon.as_bytes()),
                    b"\" expanded=\"",
                    true_false(nb.expanded),
                    b"\">\n",
                ]
                .concat(),
            );
            for note in &nb.notes {
                out.extend(
                    [
                        &b"    <note filename=\""[..],
                        &esc(&note.filename),
                        b"\" title=\"",
                        &esc(&note.title),
                        b"\" type=\"",
                        &esc(note.type_.to_str().as_bytes()),
                        b"\"/>\n",
                    ]
                    .concat(),
                );
            }
            out.extend_from_slice(b"  </notebook>\n");
        }
        out.extend_from_slice(b"  <trash>\n");
        for t in &self.trash {
            out.extend(
                [
                    &b"    <trashed_note filename=\""[..],
                    &esc(&t.filename),
                    b"\" title=\"",
                    &esc(&t.title),
                    b"\" original_nb=\"",
                    &esc(&t.original_nb),
                    b"\" trashed_at=\"",
                    t.trashed_at.to_string().as_bytes(),
                    b"\" type=\"",
                    &esc(t.type_.to_str().as_bytes()),
                    b"\"/>\n",
                ]
                .concat(),
            );
        }
        out.extend_from_slice(b"  </trash>\n</notes>\n");
        gtk4::glib::file_set_contents(glib::path_from_bytes(&glib::build_filename(&self.root, MANIFEST)), &out)
    }
}

/// title when not empty, else filename
fn title_or<'a>(title: Option<&'a [u8]>, filename: &'a [u8]) -> &'a [u8] {
    title.filter(|t| !t.is_empty()).unwrap_or(filename)
}

/// The base-10 number at the start of s, as g_ascii_strtoll()
fn number(s: &[u8]) -> i64 {
    glib::ascii_strtoll(s).0
}

struct Parse<'a> {
    mgr: &'a mut NotesManager,
    /// the notebook being read (an index of mgr.notebooks)
    current_nb: Option<usize>,
}

impl MarkupHandler for Parse<'_> {
    fn start(&mut self, element: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        const KEYS: [&[u8]; 10] = [
            b"name",
            b"icon",
            b"filename",
            b"title",
            b"original_nb",
            b"expanded",
            b"sort",
            b"next_id",
            b"trashed_at",
            b"type",
        ];
        let mgr = &mut *self.mgr;
        let mut a: [Option<&[u8]>; 10] = [None; 10];
        for &(n, v) in attrs {
            if let Some(k) = KEYS.iter().position(|k| n == *k) {
                a[k] = Some(v);
            } else if n == b"trash_expanded" {
                mgr.trash_expanded = v == b"true";
            }
        }
        let [name, icon, filename, title, original_nb, expanded, sort, next_id, trashed_at, type_] = a;
        match element {
            b"notes" => {
                if let Some(s) = sort {
                    mgr.sort_mode = number(s) as i32;
                }
                if let Some(n) = next_id {
                    mgr.next_note_id = number(n) as i32;
                }
            }
            b"notebook" => {
                if let Some(name) = name.filter(|n| !n.is_empty()) {
                    let nb_dir = glib::build_filename(&mgr.root, name);
                    mkdirs(&nb_dir);
                    let mut nb = NotebookItem::new(name, icon, &nb_dir);
                    if let Some(e) = expanded {
                        nb.expanded = e == b"true";
                    }
                    mgr.notebooks.push(nb);
                    self.current_nb = Some(mgr.notebooks.len() - 1);
                }
            }
            b"note" => {
                if let (Some(filename), Some(cur)) = (filename, self.current_nb) {
                    let cur = &mut mgr.notebooks[cur];
                    let note_path = glib::build_filename(&cur.path, filename);
                    if exists(&note_path) {
                        cur.notes.push(NoteItem::new(
                            filename,
                            title_or(title, filename),
                            &note_path,
                            note_type_from_str(type_, filename),
                        ));
                    }
                }
            }
            b"trashed_note" => {
                if let Some(filename) = filename {
                    let t_path = glib::build_filename(&mgr.trash_dir(), filename);
                    if exists(&t_path) {
                        let tat = trashed_at.map_or_else(now, number);
                        let item = TrashNoteItem::new(
                            filename,
                            title_or(title, filename),
                            &t_path,
                            original_nb.unwrap_or(GENERAL),
                            tat,
                            note_type_from_str(type_, filename),
                        );
                        mgr.trash.push(item);
                    }
                }
            }
            _ => {}
        }
        MarkupFlow::Go
    }

    fn end(&mut self, element: &[u8]) -> MarkupFlow {
        if element == b"notebook" {
            self.current_nb = None;
        }
        MarkupFlow::Go
    }
}

/// The names of the entries of a directory (g_dir_read_name() order)
fn dir_names(dir: &[u8]) -> Vec<Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(glib::path_from_bytes(dir)) else { return Vec::new() };
    entries.map_while(Result::ok).map(|e| glib::path_bytes(Path::new(&e.file_name())).into_owned()).collect()
}

const WELCOME: &[u8] = b"# Welcome to Notes!\n\n\
This notebook manager lets you organize and order your notes:\n\
- 4 Note Types: Plain Text, Markdown (with tables and images), Org-mode,\n  and Canvas (text boxes and pasted pictures placed freely)\n\
- Create notebooks (carnets) and give each one an icon\n\
- Move notes between notebooks easily\n\
- Reorder notes and notebooks using Shift+J / Shift+K\n\
- Delete notes to the Trash bin (corbeille) and restore them anytime\n\
- Right-click any note or notebook for full action menus\n";

impl NotesManager {
    fn reconcile_with_disk(&mut self) {
        let root = &self.root.to_vec();
        for name in dir_names(root) {
            if name.first() == Some(&b'.') || name == MANIFEST {
                continue;
            }
            let full_dir = glib::build_filename(root, &name);
            if !is_dir(&full_dir) {
                continue;
            }
            // Find if notebook already registered
            let target = match self.notebooks.iter().position(|nb| nb.name == name) {
                Some(i) => i,
                None => {
                    self.notebooks.push(NotebookItem::new(&name, Some(ICON_DEFAULT), &full_dir));
                    self.notebooks.len() - 1
                }
            };
            let target = &mut self.notebooks[target];
            // Scan files inside notebook directory
            for fname in dir_names(&full_dir) {
                if fname.first() == Some(&b'.') {
                    continue;
                }
                let fpath = glib::build_filename(&full_dir, &fname);
                // Notes are files, and Canvas directories
                if !is_dir(&fpath) || note_type_from_filename(&fname) == NoteType::Canvas {
                    let found = target.notes.iter().any(|note| note.filename == fname);
                    if !found {
                        // Strip extension for display title if present
                        let mut title = &fname[..];
                        if note_type_has_note_ext(&fname) {
                            if let Some(dot) = title.iter().rposition(|&c| c == b'.') {
                                title = &title[..dot];
                            }
                        }
                        target.notes.push(NoteItem::new(&fname, title, &fpath, note_type_from_filename(&fname)));
                    }
                }
            }
        }

        // If no notebooks exist, create default General notebook with a welcome note
        if self.notebooks.is_empty() {
            let gen_path = glib::build_filename(root, GENERAL);
            mkdirs(&gen_path);
            let mut gen = NotebookItem::new(GENERAL, Some(ICON_DEFAULT), &gen_path);
            let note_path = glib::build_filename(&gen_path, b"Welcome Note.txt");
            let _ = std::fs::write(glib::path_from_bytes(&note_path), WELCOME);
            gen.notes.push(NoteItem::new(b"Welcome Note.txt", b"Welcome Note", &note_path, NoteType::Text));
            self.notebooks.push(gen);
        }
    }

    /// The trash folder of mgr (made if missing)
    pub fn trash_dir(&self) -> Vec<u8> {
        let trash = glib::build_filename(&self.root, NOTES_STORE_TRASH);
        mkdirs(&trash);
        trash
    }
}

/// The notes of root: the manifest read, then the folders on disk added
pub fn notes_store_load(root: &[u8]) -> Box<NotesManager> {
    let mut mgr = Box::new(NotesManager { root: root.to_vec(), next_note_id: 1, ..NotesManager::default() });
    mkdirs(root);
    mgr.trash_dir();

    let xml_path = glib::build_filename(root, MANIFEST);
    if let Ok(content) = std::fs::read(glib::path_from_bytes(&xml_path)) {
        let mut st = Parse { mgr: &mut mgr, current_nb: None };
        if glib::markup_parse(&content, 0, &mut st).is_err() {
            gtk4::glib::g_log!(
                gtk4::glib::LogLevel::Warning,
                "Notes manifest {} was malformed; recovering from disk",
                String::from_utf8_lossy(&xml_path)
            );
        }
    }
    mgr.reconcile_with_disk();
    mgr
}

impl NotesManager {
    /// The notebook and the note (indexes) whose path is path, or a file of a
    /// note folder (a Canvas note)
    pub fn find_path(&self, p: &[u8]) -> Option<(usize, usize)> {
        for (i, b) in self.notebooks.iter().enumerate() {
            for (j, it) in b.notes.iter().enumerate() {
                let ip = &it.path;
                if !ip.is_empty() && p.starts_with(ip) && matches!(p.get(ip.len()), None | Some(b'/')) {
                    return Some((i, j));
                }
            }
        }
        None
    }
}
