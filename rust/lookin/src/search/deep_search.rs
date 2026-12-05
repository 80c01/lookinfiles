//! A deep search below a folder (src/search/deep_search.h): folders read
//! one at a time in name order on this machine, or find and grep run on a
//! remote one.

use crate::glib::{self, cstr, strdup, Gboolean, GHashTable, GPtrArray};
use crate::search::deep_query::{
    deep_filter_excluded, deep_filter_free, deep_filter_has_content, deep_filter_match_entry, deep_filter_new, deep_query_clear,
    deep_query_copy, DeepFilter, DeepQuery,
};
use crate::search::deep_search_remote::{deep_remote_find_command, deep_remote_parse_entry, deep_remote_parse_matches, DeepRemoteEntry, DeepRemoteMatch};
use crate::search::remote_search::remote_search_grep_input_command;
use crate::search::text_search::{text_file_match_clear, text_matcher_free, text_matcher_new, text_matcher_search_file, TextFileMatch, TextMatcher};
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;
use std::sync::Mutex;

const MAX_HITS: u64 = 1_000_000; // DEEP_SEARCH_MAX_HITS
const MAX_COUNT: c_uint = 9999; // DEEP_SEARCH_MAX_COUNT
const REMOTE_BATCH_FILES: usize = 256; // files whose content one grep searches

// DeepSearchState
const DONE: c_int = 1;
const STOPPED: c_int = 2;
const FULL: c_int = 3;
const NO_FOLDER: c_int = 4;

extern "C" {
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_path_skip_root(file_name: *const c_char) -> *const c_char;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_hash_table_lookup(table: *mut GHashTable, key: *const c_void) -> *mut c_void;
    fn g_hash_table_destroy(table: *mut GHashTable);
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_read_upto(
        stream: *mut c_void,
        stop_chars: *const c_char,
        stop_chars_len: isize,
        length: *mut usize,
        cancellable: *mut c_void,
        error: *mut *mut c_void,
    ) -> *mut c_char;
    fn g_data_input_stream_read_byte(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> u8;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_object_unref(object: *mut c_void);
    // src/core/vfs.h
    fn vfs_is_remote(path: *const c_char) -> Gboolean;
    fn vfs_exec(
        path: *const c_char,
        command: *const c_char,
        input: *mut c_void,
        cancel: *mut c_void,
        status: *mut c_int,
        out: *mut *mut c_void,
        error: *mut *mut c_void,
    ) -> Gboolean;
    fn vfs_spawn(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut c_void;
    // src/core/ssh_process.h
    fn ssh_process_get_stdin(p: *mut c_void) -> *mut c_void;
    fn ssh_process_get_stdout(p: *mut c_void) -> *mut c_void;
    fn ssh_process_force_exit(p: *mut c_void);
    fn ssh_process_wait(p: *mut c_void) -> c_int;
    fn ssh_process_free(p: *mut c_void);
}

/// DeepHit
#[repr(C)]
pub struct DeepHit {
    pub path: *mut c_char,
    pub is_dir: Gboolean,
    pub is_link: Gboolean,
    pub size: u64,
    pub mtime: i64,
    pub matches: c_uint,
    pub more: Gboolean,
    pub line: c_int,
    pub column: c_int,
    pub length: c_int,
    pub text: *mut c_char,
}

/// DeepSearchProgress
#[repr(C)]
pub struct DeepSearchProgress {
    pub state: c_int,
    pub dirs: u64,
    pub entries: u64,
    pub searched: u64,
    pub bytes: u64,
    pub found: u64,
    pub unreadable: u64,
    pub binary: u64,
    pub current: *mut c_char,
}

/// What deep_search_take() shares with the worker
struct Shared {
    progress: DeepSearchProgress,
    pending: *mut GPtrArray, // DeepHit* not taken yet
}

// SAFETY: the pointers are owned by the search, used under the lock
unsafe impl Send for Shared {}

/// DeepSearch (opaque to C)
pub struct DeepSearch {
    root: *mut c_char,
    query: DeepQuery,
    filter: *mut DeepFilter,
    matcher: *mut TextMatcher, // worker only
    root_dev: u64,
    cancel: *mut c_void, // borrowed during deep_search_run()
    shared: Mutex<Shared>,
}

impl DeepSearch {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    unsafe fn cancelled(&self) -> bool {
        g_cancellable_is_cancelled(self.cancel) != 0
    }
}

/// # Safety
/// `data` is NULL or a DeepHit.
#[no_mangle]
pub unsafe extern "C" fn deep_hit_free(data: *mut c_void) {
    let h = data.cast::<DeepHit>();
    if h.is_null() {
        return;
    }
    glib::g_free((*h).path.cast());
    glib::g_free((*h).text.cast());
    glib::g_free(h.cast());
}

unsafe extern "C" fn hit_free(data: *mut c_void) {
    deep_hit_free(data);
}

unsafe fn new_hit() -> *mut DeepHit {
    glib::g_malloc0(std::mem::size_of::<DeepHit>()).cast()
}

unsafe fn new_pending() -> *mut GPtrArray {
    glib::g_ptr_array_new_with_free_func(Some(hit_free))
}

/// # Safety
/// `p` is NULL or a progress.
#[no_mangle]
pub unsafe extern "C" fn deep_search_progress_clear(p: *mut DeepSearchProgress) {
    if p.is_null() {
        return;
    }
    glib::g_free((*p).current.cast());
    std::ptr::write_bytes(p, 0, 1);
}

fn is_dir_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}

/// # Safety
/// `root` is NULL or a C string, `q` NULL or a query.
#[no_mangle]
pub unsafe extern "C" fn deep_search_new(root: *const c_char, q: *const DeepQuery) -> *mut DeepSearch {
    let Some(r) = cstr(root) else { return null_mut() };
    if q.is_null() {
        return null_mut();
    }
    let filter = deep_filter_new(q);
    if filter.is_null() {
        return null_mut();
    }
    let path = strdup(if r.is_empty() { b"." } else { r });
    // No trailing separator, but a filesystem root keeps its own
    let mut len = cstr(path).unwrap_or_default().len();
    while len > 1 && is_dir_separator(*path.add(len - 1) as u8) && g_path_skip_root(path) != path.add(len).cast_const() {
        len -= 1;
        *path.add(len) = 0;
    }
    let mut query: DeepQuery = std::mem::zeroed();
    deep_query_copy(&mut query, q);
    Box::into_raw(Box::new(DeepSearch {
        root: path,
        query,
        filter,
        matcher: null_mut(),
        root_dev: 0,
        cancel: null_mut(),
        shared: Mutex::new(Shared { progress: std::mem::zeroed(), pending: new_pending() }),
    }))
}

/// # Safety
/// `s` is NULL or a search, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn deep_search_free(s: *mut DeepSearch) {
    if s.is_null() {
        return;
    }
    let mut s = Box::from_raw(s);
    deep_filter_free(s.filter);
    text_matcher_free(s.matcher);
    deep_query_clear(&mut s.query);
    let shared = s.shared.get_mut().unwrap_or_else(|e| e.into_inner());
    glib::g_ptr_array_unref(shared.pending);
    deep_search_progress_clear(&mut shared.progress);
    glib::g_free(s.root.cast());
}

/// # Safety
/// `s` is NULL or a search.
#[no_mangle]
pub unsafe extern "C" fn deep_search_root(s: *const DeepSearch) -> *const c_char {
    if s.is_null() {
        null_mut()
    } else {
        (*s).root
    }
}

/// # Safety
/// `s` is NULL or a search; `progress` NULL or a progress to fill.
#[no_mangle]
pub unsafe extern "C" fn deep_search_take(s: *mut DeepSearch, progress: *mut DeepSearchProgress) -> *mut GPtrArray {
    if s.is_null() {
        return null_mut();
    }
    let mut shared = (*s).lock();
    if !progress.is_null() {
        std::ptr::copy_nonoverlapping(&shared.progress, progress, 1);
        (*progress).current = glib::g_strdup(shared.progress.current);
    }
    if (*shared.pending).len > 0 {
        std::mem::replace(&mut shared.pending, new_pending())
    } else {
        null_mut()
    }
}

/// The kernel's pseudo filesystems: endless or blocking files
fn is_pseudo_dir(path: &[u8]) -> bool {
    cfg!(unix) && matches!(path, b"/proc" | b"/sys" | b"/dev")
}

/// The path below the root ("a/b.c")
unsafe fn relative(s: &DeepSearch, path: &[u8]) -> CString {
    let n = cstr(s.root).unwrap_or_default().len();
    let mut rel = &path[n.min(path.len())..];
    while let [c, rest @ ..] = rel {
        if !is_dir_separator(*c) {
            break;
        }
        rel = rest;
    }
    glib::cstring(rel)
}

/// Counters changed under the lock; false when the search is full
unsafe fn add_hit(s: &DeepSearch, hit: *mut DeepHit) -> bool {
    let mut shared = s.lock();
    glib::g_ptr_array_add(shared.pending, hit.cast());
    shared.progress.found += 1;
    shared.progress.found < MAX_HITS
}

/// The content of a file passing the other criteria: true when it matches
/// (hit filled)
unsafe fn search_content(s: &DeepSearch, path: *const c_char, hit: *mut DeepHit) -> bool {
    let mut fm = TextFileMatch::empty();
    let found = text_matcher_search_file(s.matcher, path, MAX_COUNT, s.cancel, &mut fm) != 0;
    {
        let mut shared = s.lock();
        shared.progress.bytes += fm.bytes_read;
        if fm.binary != 0 {
            shared.progress.binary += 1;
        } else if fm.unreadable != 0 {
            shared.progress.unreadable += 1;
        } else {
            shared.progress.searched += 1;
        }
    }
    if found {
        (*hit).matches = fm.count;
        (*hit).more = fm.capped;
        (*hit).line = fm.line;
        (*hit).column = fm.column;
        (*hit).length = fm.length;
        (*hit).text = std::mem::replace(&mut fm.text, null_mut());
    }
    text_file_match_clear(&mut fm);
    found
}

/// What g_lstat() gives the search
struct Stat {
    is_dir: bool,
    is_reg: bool,
    is_link: bool,
    size: u64,
    mtime: i64,
    dev: u64,
}

fn stat_of(meta: &std::fs::Metadata) -> Stat {
    let t = meta.file_type();
    #[cfg(unix)]
    let (mtime, dev) = {
        use std::os::unix::fs::MetadataExt;
        (meta.mtime(), meta.dev())
    };
    #[cfg(not(unix))]
    let (mtime, dev) = (
        match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
            Ok(Ok(d)) => d.as_secs() as i64,
            Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
            Err(_) => 0,
        },
        0, // GLib's st_dev on Windows: the drive of the path, the root's for all
    );
    Stat { is_dir: t.is_dir(), is_reg: t.is_file(), is_link: t.is_symlink(), size: meta.len(), mtime, dev }
}

fn lstat(path: &[u8]) -> Option<Stat> {
    std::fs::symlink_metadata(glib::path_from_bytes(path)).ok().map(|m| stat_of(&m))
}

/// A folder to read: its path and its depth (1: the entries of the root)
struct DirTodo {
    path: Vec<u8>,
    depth: u32,
}

/// Read one folder: test its entries, add its subfolders to todo (in name
/// order once popped); false when the search ends
unsafe fn read_dir(s: &DeepSearch, dir: &DirTodo, todo: &mut VecDeque<DirTodo>) -> bool {
    let dir_c = glib::cstring(&dir.path);
    {
        let mut shared = s.lock();
        glib::g_free(shared.progress.current.cast());
        shared.progress.current = strdup(&dir.path);
    }
    let d = g_dir_open(dir_c.as_ptr(), 0, null_mut());
    if d.is_null() {
        s.lock().progress.unreadable += 1;
        return true;
    }
    let mut names: Vec<Vec<u8>> = Vec::new();
    loop {
        let name = g_dir_read_name(d);
        if name.is_null() {
            break;
        }
        names.push(cstr(name).unwrap_or_default().to_vec());
    }
    g_dir_close(d);
    names.sort();

    let q = &s.query;
    let mut go_on = true;
    let mut subdirs: Vec<DirTodo> = Vec::new();
    let mut tested = 0u64;
    for (i, name) in names.iter().enumerate() {
        if (i & 255) == 0 && s.cancelled() {
            go_on = false;
            break;
        }
        if name.first() == Some(&b'.') && q.hidden == 0 {
            continue;
        }
        let name_c = glib::cstring(name);
        let path_p = g_build_filename(dir_c.as_ptr(), name_c.as_ptr(), null_mut::<c_char>());
        let path = glib::take(path_p).unwrap_or_default();
        let Some(st) = lstat(&path) else {
            s.lock().progress.unreadable += 1;
            continue;
        };
        if deep_filter_excluded(s.filter, relative(s, &path).as_ptr(), st.is_dir as Gboolean) != 0 {
            continue;
        }
        tested += 1;
        if deep_filter_match_entry(s.filter, name_c.as_ptr(), st.is_dir as Gboolean, st.size, st.mtime) != 0 {
            let hit = new_hit();
            (*hit).is_dir = st.is_dir as Gboolean;
            (*hit).is_link = st.is_link as Gboolean;
            (*hit).size = st.size;
            (*hit).mtime = st.mtime;
            let path_c = glib::cstring(&path);
            let keep = s.matcher.is_null() || (st.is_reg && search_content(s, path_c.as_ptr(), hit));
            if keep && !s.cancelled() {
                (*hit).path = strdup(&path);
                if !add_hit(s, hit) {
                    go_on = false;
                }
            } else {
                deep_hit_free(hit.cast());
            }
        }
        let enter = st.is_dir
            && (q.max_depth <= 0 || dir.depth < q.max_depth as u32)
            && !is_pseudo_dir(&path)
            && !(q.one_filesystem != 0 && st.dev != s.root_dev);
        if enter {
            subdirs.push(DirTodo { path, depth: dir.depth + 1 });
        }
        if !go_on {
            break;
        }
    }
    // Pushed last first: the first name comes out first
    for sub in subdirs.into_iter().rev() {
        todo.push_front(sub);
    }
    let mut shared = s.lock();
    shared.progress.dirs += 1;
    shared.progress.entries += tested;
    go_on
}

// --- On a remote machine: find and grep run there ---

/// A file passing the other criteria, its content to search
struct Pending {
    rel: CString,
    hit: *mut DeepHit,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // SAFETY: the hit is ours until stolen (then NULL)
        unsafe { deep_hit_free(self.hit.cast()) };
    }
}

/// Search the content of the files of batch (emptied); false when the
/// search ends
unsafe fn grep_batch(s: &DeepSearch, batch: &mut Vec<Pending>) -> bool {
    if batch.is_empty() {
        return true;
    }
    let mut names = Vec::new();
    let mut bytes = 0u64;
    for p in batch.iter() {
        names.extend_from_slice(p.rel.as_bytes_with_nul()); // with its NUL
        bytes += (*p.hit).size;
    }
    let cmd = remote_search_grep_input_command(s.query.content, &s.query.content_opts, MAX_COUNT);
    let input = g_bytes_new(names.as_ptr().cast(), names.len());
    let mut status = 0;
    let mut out = null_mut();
    let ran = vfs_exec(s.root, cmd, input, s.cancel, &mut status, &mut out, null_mut()) != 0;
    g_bytes_unref(input);
    glib::g_free(cmd.cast());
    let mut found: *mut GHashTable = null_mut();
    if ran {
        let mut len = 0usize;
        let data = g_bytes_get_data(out, &mut len).cast::<c_char>();
        found = deep_remote_parse_matches(if data.is_null() { c"".as_ptr() } else { data }, len, s.query.content, &s.query.content_opts, MAX_COUNT);
        g_bytes_unref(out);
    }
    {
        let mut shared = s.lock();
        if ran {
            shared.progress.searched += batch.len() as u64;
            shared.progress.bytes += bytes;
        } else {
            shared.progress.unreadable += batch.len() as u64;
        }
    }
    let mut go_on = true;
    for p in batch.iter_mut() {
        if !go_on {
            break;
        }
        let m = if found.is_null() { null_mut() } else { g_hash_table_lookup(found, p.rel.as_ptr().cast()).cast::<DeepRemoteMatch>() };
        if m.is_null() || s.cancelled() {
            continue;
        }
        let hit = std::mem::replace(&mut p.hit, null_mut());
        (*hit).matches = (*m).count;
        (*hit).more = (*m).more;
        (*hit).line = (*m).line;
        (*hit).column = (*m).column;
        (*hit).length = (*m).length;
        (*hit).text = std::mem::replace(&mut (*m).text, null_mut());
        go_on = add_hit(s, hit);
    }
    if !found.is_null() {
        g_hash_table_destroy(found);
    }
    batch.clear();
    go_on
}

/// rel, or a folder above it, was left out (excluded: their paths)
fn below_excluded(excluded: &HashSet<Vec<u8>>, rel: &[u8]) -> bool {
    if excluded.is_empty() {
        return false;
    }
    let mut path = rel;
    while let Some(slash) = path.iter().rposition(|&c| c == b'/') {
        path = &path[..slash];
        if excluded.contains(path) {
            return true;
        }
    }
    false
}

/// One entry listed by find; false when the search ends
unsafe fn remote_entry(s: &DeepSearch, e: &DeepRemoteEntry, excluded: &mut HashSet<Vec<u8>>, batch: &mut Vec<Pending>) -> bool {
    let is_dir = e.type_ as u8 == b'd';
    let rel = cstr(e.rel).unwrap_or_default();
    if below_excluded(excluded, rel) {
        return true;
    }
    if deep_filter_excluded(s.filter, e.rel, is_dir as Gboolean) != 0 {
        if is_dir {
            excluded.insert(rel.to_vec());
        }
        return true;
    }
    {
        let mut shared = s.lock();
        shared.progress.entries += 1;
        if is_dir {
            shared.progress.dirs += 1;
            glib::g_free(shared.progress.current.cast());
            shared.progress.current = g_build_filename(s.root, e.rel, null_mut::<c_char>());
        }
    }
    let name = match rel.iter().rposition(|&c| c == b'/') {
        Some(i) => e.rel.add(i + 1),
        None => e.rel,
    };
    if deep_filter_match_entry(s.filter, name, is_dir as Gboolean, e.size, e.mtime) == 0 {
        return true;
    }
    let hit = new_hit();
    (*hit).path = g_build_filename(s.root, e.rel, null_mut::<c_char>());
    (*hit).is_dir = is_dir as Gboolean;
    (*hit).is_link = (e.type_ as u8 == b'l') as Gboolean;
    (*hit).size = e.size;
    (*hit).mtime = e.mtime;
    if cstr(s.query.content).map_or(true, |c| c.is_empty()) || deep_filter_has_content(s.filter) == 0 {
        return add_hit(s, hit);
    }
    if e.type_ as u8 != b'f' {
        deep_hit_free(hit.cast());
        return true;
    }
    batch.push(Pending { rel: glib::cstring(rel), hit });
    batch.len() < REMOTE_BATCH_FILES || grep_batch(s, batch)
}

unsafe fn run_remote(s: &DeepSearch) -> c_int {
    let cmd = deep_remote_find_command(&s.query);
    let proc_ = vfs_spawn(s.root, cmd, null_mut());
    glib::g_free(cmd.cast());
    if proc_.is_null() {
        return NO_FOLDER;
    }
    g_output_stream_close(ssh_process_get_stdin(proc_), null_mut(), null_mut());
    let input = g_data_input_stream_new(ssh_process_get_stdout(proc_));
    let mut excluded = HashSet::new();
    let mut batch: Vec<Pending> = Vec::new();
    let mut go_on = true;
    let mut entered = false; // the folder could be read
    while go_on && !s.cancelled() {
        let mut len = 0usize;
        let rec = g_data_input_stream_read_upto(input, c"".as_ptr(), 1, &mut len, s.cancel, null_mut()); // up to the NUL
        if rec.is_null() {
            break; // the end of the output
        }
        g_data_input_stream_read_byte(input, null_mut(), null_mut()); // the NUL
        let mut e: DeepRemoteEntry = std::mem::zeroed();
        if len > 0 && deep_remote_parse_entry(rec, &mut e) != 0 {
            if e.type_ as u8 == b'r' {
                entered = true;
            } else {
                go_on = remote_entry(s, &e, &mut excluded, &mut batch);
            }
        }
        glib::g_free(rec.cast());
    }
    if go_on && !s.cancelled() {
        go_on = grep_batch(s, &mut batch);
    }
    drop(batch);
    g_object_unref(input);
    if !go_on || s.cancelled() {
        ssh_process_force_exit(proc_);
    }
    ssh_process_wait(proc_);
    ssh_process_free(proc_);
    if s.cancelled() {
        STOPPED
    } else if !go_on {
        FULL
    } else if entered {
        DONE
    } else {
        NO_FOLDER
    }
}

unsafe fn finish(s: &DeepSearch, end: c_int) {
    let mut shared = s.lock();
    shared.progress.state = end;
    glib::g_free(shared.progress.current.cast());
    shared.progress.current = null_mut();
}

/// # Safety
/// `s` is NULL or a search; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn deep_search_run(s: *mut DeepSearch, cancel: *mut c_void) {
    if s.is_null() {
        return;
    }
    (*s).cancel = cancel;
    if vfs_is_remote((*s).root) != 0 {
        let end = run_remote(&*s);
        finish(&*s, end);
        (*s).cancel = null_mut();
        return;
    }
    let mut end = DONE;
    let root = cstr((*s).root).unwrap_or_default().to_vec();
    match std::fs::metadata(glib::path_from_bytes(&root)).map(|m| stat_of(&m)) {
        Ok(st) if st.is_dir => {
            (*s).root_dev = st.dev;
            if deep_filter_has_content((*s).filter) != 0 {
                // deep_query has its own copy of the TextSearchOptions layout
                (*s).matcher = text_matcher_new((*s).query.content, std::ptr::addr_of!((*s).query.content_opts).cast());
            }
            let mut todo = VecDeque::new();
            todo.push_front(DirTodo { path: root, depth: 1 });
            while let Some(dir) = todo.pop_front() {
                let go_on = g_cancellable_is_cancelled(cancel) == 0 && read_dir(&*s, &dir, &mut todo);
                if !go_on {
                    end = if g_cancellable_is_cancelled(cancel) != 0 { STOPPED } else { FULL };
                    break;
                }
            }
        }
        _ => end = NO_FOLDER,
    }
    finish(&*s, end);
    (*s).cancel = null_mut();
}
