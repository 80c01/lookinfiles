//! git_show_commit() of git_utils: the text of `git show --stat --patch`

use super::DiffDelta;
use crate::glib::{self, cstr, GString};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use crate::git::git_lib::{git_lib_open, git_lib_patch_line, git_lib_short_id, git_lib_signature_date};

type Repo = c_void;
type Object = c_void;
type Diff = c_void;
type Patch = c_void;

#[repr(C)]
struct Oid {
    id: [u8; 20],
}

#[repr(C)]
struct StrArray {
    strings: *mut *mut c_char,
    count: usize,
}

#[repr(C)]
struct DiffOptions {
    version: c_uint,
    flags: u32,
    ignore_submodules: c_int,
    pathspec: StrArray,
    notify_cb: *mut c_void,
    progress_cb: *mut c_void,
    payload: *mut c_void,
    context_lines: u32,
    interhunk_lines: u32,
    oid_type: c_int,
    id_abbrev: u16,
    max_size: i64,
    old_prefix: *const c_char,
    new_prefix: *const c_char,
}

#[repr(C)]
struct DiffFindOptions {
    version: c_uint,
    flags: u32,
    rename_threshold: u16,
    rename_from_rewrite_threshold: u16,
    copy_threshold: u16,
    break_rewrite_threshold: u16,
    rename_limit: usize,
    metric: *mut c_void,
}

#[repr(C)]
struct GitTime {
    time: i64,
    offset: c_int,
    sign: c_char,
}

#[repr(C)]
struct Signature {
    name: *mut c_char,
    email: *mut c_char,
    when: GitTime,
}

const OBJECT_COMMIT: c_int = 1;
const DELTA_RENAMED: c_int = 4;
const DELTA_COPIED: c_int = 5;
const DIFF_INDENT_HEURISTIC: u32 = 0x40000;
const DIFF_FLAG_BINARY: u32 = 0x1;
const DIFF_FIND_RENAMES: u32 = 0x1;
const DIFF_FORMAT_PATCH: c_int = 1;

type LineCb = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void, *mut c_void) -> c_int;

extern "C" {
    fn git_revparse_single(out: *mut *mut Object, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn git_object_peel(out: *mut *mut Object, obj: *const Object, kind: c_int) -> c_int;
    fn git_object_free(object: *mut Object);
    fn git_oid_tostr_s(oid: *const c_void) -> *mut c_char;
    fn git_commit_id(commit: *const Object) -> *const Oid;
    fn git_commit_parentcount(commit: *const Object) -> c_uint;
    fn git_commit_parent(out: *mut *mut Object, commit: *const Object, n: c_uint) -> c_int;
    fn git_commit_author(commit: *const Object) -> *const Signature;
    fn git_commit_message(commit: *const Object) -> *const c_char;
    fn git_commit_tree(out: *mut *mut c_void, commit: *const Object) -> c_int;
    fn git_commit_free(commit: *mut Object);
    fn git_tree_free(tree: *mut c_void);
    fn git_diff_options_init(opts: *mut DiffOptions, version: c_uint) -> c_int;
    fn git_diff_find_options_init(opts: *mut DiffFindOptions, version: c_uint) -> c_int;
    fn git_diff_tree_to_tree(diff: *mut *mut Diff, repo: *mut Repo, old_tree: *mut c_void, new_tree: *mut c_void, opts: *const DiffOptions) -> c_int;
    fn git_diff_find_similar(diff: *mut Diff, options: *const DiffFindOptions) -> c_int;
    fn git_diff_num_deltas(diff: *const Diff) -> usize;
    fn git_diff_get_delta(diff: *const Diff, idx: usize) -> *const DiffDelta;
    fn git_diff_print(diff: *mut Diff, format: c_int, print_cb: LineCb, payload: *mut c_void) -> c_int;
    fn git_diff_free(diff: *mut Diff);
    fn git_patch_from_diff(out: *mut *mut Patch, diff: *mut Diff, idx: usize) -> c_int;
    fn git_patch_get_delta(patch: *const Patch) -> *const DiffDelta;
    fn git_patch_line_stats(context: *mut usize, additions: *mut usize, deletions: *mut usize, patch: *const Patch) -> c_int;
    fn git_patch_free(patch: *mut Patch);
}

/// g_utf8_strlen(s, -1): the characters of a C string, a cut last one too
fn utf8_len(s: &[u8]) -> i64 {
    let c = glib::cstring(s);
    // SAFETY: a C string
    unsafe { glib::g_utf8_strlen(c.as_ptr(), -1) as i64 }
}

/// g_utf8_next_char()
fn utf8_skip(c: u8) -> usize {
    match c {
        0..=0xbf => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        _ => 6,
    }
}

/// g_strchomp()
fn chomp(s: &[u8]) -> &[u8] {
    let mut n = s.len();
    while n > 0 && glib::is_space(s[n - 1]) {
        n -= 1;
    }
    &s[..n]
}

/// "commit", "Merge", "Author" and "Date" lines, then the message indented
/// (blank lines too, as git does)
unsafe fn append_commit_header(out: &mut Vec<u8>, c: *mut Object) {
    let id = cstr(git_oid_tostr_s(git_commit_id(c).cast())).unwrap_or_default();
    out.extend_from_slice(&[b"commit ", id, b"\n"].concat());
    let count = git_commit_parentcount(c);
    if count > 1 {
        out.extend_from_slice(b"Merge:");
        for i in 0..count {
            let mut p: *mut Object = null_mut();
            if git_commit_parent(&mut p, c, i) == 0 {
                let id = git_lib_short_id(p);
                out.push(b' ');
                out.extend_from_slice(&id);
                git_commit_free(p);
            }
        }
        out.push(b'\n');
    }
    if let Some(author) = git_commit_author(c).as_ref() {
        let date = git_lib_signature_date(author.when.time, author.when.offset).into_bytes();
        let field = |p: *mut c_char| cstr(p).unwrap_or(b"(null)");
        out.extend_from_slice(&[b"Author: ", field(author.name), b" <", field(author.email), b">\n"].concat());
        out.extend_from_slice(&[&b"Date:   "[..], &date, b"\n"].concat());
    }
    out.push(b'\n');
    let message = chomp(cstr(git_commit_message(c)).unwrap_or_default());
    if !message.is_empty() {
        // g_strsplit() gives no line for an empty message
        for line in message.split(|&ch| ch == b'\n') {
            out.extend_from_slice(&[b"    ", chomp(line), b"\n"].concat());
        }
    }
}

/// Name of a file in the diffstat: "a/{old => new}/c" for a rename, as git
/// prints it (pprint_rename() in diff.c)
unsafe fn stat_name(d: &DiffDelta) -> Vec<u8> {
    let a = cstr(d.old_file.path);
    let b = cstr(d.new_file.path);
    if d.status != DELTA_RENAMED && d.status != DELTA_COPIED {
        return b.or(a).unwrap_or(b"(null)").to_vec();
    }
    let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
    let at = |s: &[u8], k: i32| s.get(k as usize).copied().unwrap_or(0);
    let (len_a, len_b) = (a.len() as i32, b.len() as i32);
    let mut pfx = 0;
    let mut k = 0;
    while at(a, k) != 0 && at(a, k) == at(b, k) {
        if at(a, k) == b'/' {
            pfx = k + 1;
        }
        k += 1;
    }
    // A common suffix starts at a slash; it may reach back to the prefix's slash
    let mut sfx = 0;
    let adjust = if pfx > 0 { 1 } else { 0 };
    let (mut i, mut j) = (len_a, len_b);
    while pfx - adjust <= i && pfx - adjust <= j && at(a, i) == at(b, j) {
        if at(a, i) == b'/' {
            sfx = len_a - i;
        }
        i -= 1;
        j -= 1;
    }
    let a_mid = (len_a - pfx - sfx).max(0) as usize;
    let b_mid = (len_b - pfx - sfx).max(0) as usize;
    let (pfx, sfx) = (pfx as usize, sfx as usize);
    let mut name = Vec::new();
    if pfx + sfx > 0 {
        name.extend_from_slice(&a[..pfx]);
        name.push(b'{');
    }
    name.extend_from_slice(&a[pfx..pfx + a_mid]);
    name.extend_from_slice(b" => ");
    name.extend_from_slice(&b[pfx..pfx + b_mid]);
    if pfx + sfx > 0 {
        name.push(b'}');
        name.extend_from_slice(&a[a.len() - sfx..]);
    }
    name
}

/// One line of the diffstat
#[derive(Default)]
struct StatLine {
    name: Vec<u8>,
    binary: bool,
    /// lines; for a binary file, the new and old sizes
    added: usize,
    deleted: usize,
}

fn decimal_width(mut n: usize) -> i32 {
    let mut w = 1;
    while n >= 10 {
        w += 1;
        n /= 10;
    }
    w
}

fn scale_linear(it: usize, width: i32, max_change: usize) -> usize {
    if it == 0 {
        0
    } else {
        1 + it.wrapping_mul((width - 1) as isize as usize) / max_change
    }
}

fn append_count(out: &mut Vec<u8>, n: usize, unit: &str, sign: &str) {
    out.extend_from_slice(format!(", {n} {unit}{}({sign})", if n == 1 { "" } else { "s" }).as_bytes());
}

/// The diffstat of `git show --stat` (80 columns), same layout and scaling
/// as git (show_stats() in diff.c)
unsafe fn append_diffstat(out: &mut Vec<u8>, diff: *mut Diff) {
    let n = git_diff_num_deltas(diff);
    let mut lines: Vec<StatLine> = Vec::with_capacity(n);
    let (mut max_len, mut bin_width) = (0i32, 0i32);
    let (mut max_change, mut insertions, mut deletions) = (0usize, 0usize, 0usize);
    for i in 0..n {
        let mut line = StatLine { name: stat_name(&*git_diff_get_delta(diff, i)), ..Default::default() };
        max_len = max_len.max(utf8_len(&line.name) as i32);
        let mut patch: *mut Patch = null_mut();
        if git_patch_from_diff(&mut patch, diff, i) == 0 {
            let d = &*git_patch_get_delta(patch);
            line.binary = d.flags & DIFF_FLAG_BINARY != 0;
            if line.binary {
                line.added = d.new_file.size as usize;
                line.deleted = d.old_file.size as usize;
                bin_width = bin_width.max(format!("Bin {} -> {} bytes", line.deleted, line.added).len() as i32);
            } else {
                let (mut adds, mut dels) = (0usize, 0usize);
                git_patch_line_stats(null_mut(), &mut adds, &mut dels, patch);
                line.added = adds;
                line.deleted = dels;
                insertions += adds;
                deletions += dels;
                max_change = max_change.max(adds + dels);
            }
            git_patch_free(patch);
        }
        lines.push(line);
    }

    let mut number_width = decimal_width(max_change);
    if bin_width > 0 {
        number_width = number_width.max(3); // "Bin"
    }
    let width = 80.max(16 + 6 + number_width);
    let mut graph_width = if (max_change as i32).wrapping_add(4) > bin_width { max_change as i32 } else { bin_width - 4 };
    let mut name_width = max_len;
    if name_width + number_width + 6 + graph_width > width {
        if graph_width > width * 3 / 8 - number_width - 6 {
            graph_width = (width * 3 / 8 - number_width - 6).max(6);
        }
        if name_width > width - number_width - 6 - graph_width {
            name_width = width - number_width - 6 - graph_width;
        } else {
            graph_width = width - number_width - 6 - name_width;
        }
    }

    for l in &lines {
        // A name too long keeps its end, from a slash: ".../dir/file.c"
        let mut name = &l.name[..];
        let mut prefix = &b""[..];
        let mut len = name_width;
        let mut name_len = utf8_len(name);
        if (name_width as i64) < name_len {
            prefix = b"...";
            len = (len - 3).max(0);
            let mut p = 0;
            while name_len > len as i64 {
                p = (p + utf8_skip(name.get(p).copied().unwrap_or(0))).min(name.len());
                name_len -= 1;
            }
            name = &name[p..];
            if let Some(slash) = name.iter().position(|&c| c == b'/') {
                name = &name[slash..];
            }
        }
        let padding = (len as i64 - utf8_len(name)).max(0) as usize;
        out.push(b' ');
        out.extend_from_slice(prefix);
        out.extend_from_slice(name);
        out.extend(std::iter::repeat_n(b' ', padding));
        out.extend_from_slice(b" |");
        if l.binary {
            out.extend_from_slice(format!(" {:>w$}", "Bin", w = number_width.max(0) as usize).as_bytes());
            if l.added != 0 || l.deleted != 0 {
                out.extend_from_slice(format!(" {} -> {} bytes", l.deleted, l.added).as_bytes());
            }
            out.push(b'\n');
            continue;
        }
        let (mut add, mut del) = (l.added, l.deleted);
        if graph_width <= max_change as i32 {
            let mut total = scale_linear(add + del, graph_width, max_change);
            if total < 2 && add > 0 && del > 0 {
                total = 2;
            }
            if add < del {
                add = scale_linear(add, graph_width, max_change);
                del = total.wrapping_sub(add);
            } else {
                del = scale_linear(del, graph_width, max_change);
                add = total.wrapping_sub(del);
            }
        }
        let sum = l.added + l.deleted;
        out.extend_from_slice(format!(" {:>w$}{}", sum, if sum > 0 { " " } else { "" }, w = number_width.max(0) as usize).as_bytes());
        out.extend(std::iter::repeat_n(b'+', add));
        out.extend(std::iter::repeat_n(b'-', del));
        out.push(b'\n');
    }

    out.extend_from_slice(format!(" {n} file{} changed", if n == 1 { "" } else { "s" }).as_bytes());
    if insertions > 0 || deletions == 0 {
        append_count(out, insertions, "insertion", "+");
    }
    if deletions > 0 || insertions == 0 {
        append_count(out, deletions, "deletion", "-");
    }
    out.push(b'\n');
}

unsafe fn append_bytes(out: *mut GString, bytes: &[u8]) {
    glib::g_string_append_len(out, bytes.as_ptr().cast(), bytes.len() as isize);
}

/// "---", diffstat then patch of commit c against its first parent (the
/// empty tree for a root commit)
unsafe fn append_commit_diff(out: *mut GString, repo: *mut Repo, c: *mut Object) {
    let (mut tree, mut parent_tree, mut parent, mut diff) = (null_mut(), null_mut(), null_mut(), null_mut());
    if git_commit_tree(&mut tree, c) != 0 {
        return;
    }
    if git_commit_parentcount(c) > 0 && git_commit_parent(&mut parent, c, 0) == 0 {
        git_commit_tree(&mut parent_tree, parent);
    }
    let mut opts: DiffOptions = std::mem::zeroed();
    git_diff_options_init(&mut opts, 1);
    opts.flags |= DIFF_INDENT_HEURISTIC; // git's default since 2.14
    if git_diff_tree_to_tree(&mut diff, repo, parent_tree, tree, &opts) == 0 {
        let mut find: DiffFindOptions = std::mem::zeroed();
        git_diff_find_options_init(&mut find, 1);
        find.flags = DIFF_FIND_RENAMES;
        git_diff_find_similar(diff, &find);
        if git_diff_num_deltas(diff) > 0 {
            let mut text = b"---\n".to_vec();
            append_diffstat(&mut text, diff);
            text.push(b'\n');
            append_bytes(out, &text);
            git_diff_print(diff, DIFF_FORMAT_PATCH, git_lib_patch_line, out.cast());
        }
    }
    git_diff_free(diff);
    git_tree_free(parent_tree);
    git_commit_free(parent);
    git_tree_free(tree);
}

/// The text of `git show --stat --patch` of the commit hash names in the
/// work tree at root, valid UTF-8; None if it cannot be read
pub fn git_show_commit(root: &[u8], hash: &[u8]) -> Option<Vec<u8>> {
    let hash = Some(glib::until_nul(hash)).filter(|h| !h.is_empty())?;
    let repo = git_lib_open(root)?;
    let hash = glib::cstring(hash);
    let repo = repo.as_raw();
    // SAFETY: the repository opened, kept until the end; a C string; the
    // objects looked up freed here
    unsafe {
        let (mut obj, mut commit) = (null_mut(), null_mut());
        let mut text = None;
        if git_revparse_single(&mut obj, repo, hash.as_ptr()) == 0 && git_object_peel(&mut commit, obj, OBJECT_COMMIT) == 0 {
            let mut header = Vec::new();
            append_commit_header(&mut header, commit);
            let out = glib::g_string_new(std::ptr::null());
            append_bytes(out, &header);
            append_commit_diff(out, repo, commit);
            let s: &GString = &*out;
            let len = s.len;
            text = Some(glib::make_valid(if len == 0 { &[] } else { std::slice::from_raw_parts(s.str.cast::<u8>(), len) }));
            glib::g_string_free(out, 1);
        }
        git_object_free(commit);
        git_object_free(obj);
        text
    }
}
