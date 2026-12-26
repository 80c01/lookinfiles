//! git_show_commit() of git_utils: the text of `git show --stat --patch`

#![forbid(unsafe_code)]

use crate::git::git_lib::{git_lib_object_short_id, git_lib_patch_text, git_lib_repo, git_lib_signature_date};
use crate::glib;
use git2::Delta;

/// g_utf8_strlen(s, -1): the characters of a C string, a cut last one too
/// (read up to the end of s, where GLib would read past it)
fn utf8_len(s: &[u8]) -> i64 {
    let s = glib::until_nul(s);
    let (mut p, mut len) = (0, 0i64);
    while p < s.len() {
        p += utf8_skip(s[p]);
        len += 1;
    }
    len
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
fn append_commit_header(out: &mut Vec<u8>, c: &git2::Commit) {
    let id = c.id().to_string();
    out.extend_from_slice(&[b"commit ", id.as_bytes(), b"\n"].concat());
    let count = c.parent_count();
    if count > 1 {
        out.extend_from_slice(b"Merge:");
        for i in 0..count {
            if let Ok(p) = c.parent(i) {
                let id = git_lib_object_short_id(p.as_object());
                out.push(b' ');
                out.extend_from_slice(&id);
            }
        }
        out.push(b'\n');
    }
    let author = c.author();
    let when = author.when();
    let date = git_lib_signature_date(when.seconds(), when.offset_minutes()).into_bytes();
    out.extend_from_slice(&[b"Author: ", author.name_bytes(), b" <", author.email_bytes(), b">\n"].concat());
    out.extend_from_slice(&[&b"Date:   "[..], &date, b"\n"].concat());
    out.push(b'\n');
    let message = chomp(c.message_bytes());
    if !message.is_empty() {
        // g_strsplit() gives no line for an empty message
        for line in message.split(|&ch| ch == b'\n') {
            out.extend_from_slice(&[b"    ", chomp(line), b"\n"].concat());
        }
    }
}

/// Name of a file in the diffstat: "a/{old => new}/" for a rename, as git
/// prints it (pprint_rename() in diff.c)
fn stat_name(d: &git2::DiffDelta) -> Vec<u8> {
    let a = d.old_file().path_bytes();
    let b = d.new_file().path_bytes();
    if d.status() != Delta::Renamed && d.status() != Delta::Copied {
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
/// as git (Inner::show_stats() in diff.c)
fn append_diffstat(out: &mut Vec<u8>, diff: &git2::Diff) {
    let n = diff.deltas().len();
    let mut lines: Vec<StatLine> = Vec::with_capacity(n);
    let (mut max_len, mut bin_width) = (0i32, 0i32);
    let (mut max_change, mut insertions, mut deletions) = (0usize, 0usize, 0usize);
    for (i, delta) in diff.deltas().enumerate() {
        let mut line = StatLine { name: stat_name(&delta), ..Default::default() };
        max_len = max_len.max(utf8_len(&line.name) as i32);
        if let Ok(Some(patch)) = git2::Patch::from_diff(diff, i) {
            let d = patch.delta();
            line.binary = d.flags().is_binary();
            if line.binary {
                line.added = d.new_file().size() as usize;
                line.deleted = d.old_file().size() as usize;
                bin_width = bin_width.max(format!("Bin {} -> {} bytes", line.deleted, line.added).len() as i32);
            } else {
                let (_, adds, dels) = patch.line_stats().unwrap_or((0, 0, 0));
                line.added = adds;
                line.deleted = dels;
                insertions += adds;
                deletions += dels;
                max_change = max_change.max(adds + dels);
            }
        }
        lines.push(line);
    }

    let mut number_width = decimal_width(max_change);
    if bin_width > 0 {
        number_width = number_width.max(3); // "Bin"
    }
    let width = 80.max(16 + 6 + number_width);
    let mut graph_width =
        if (max_change as i32).wrapping_add(4) > bin_width { max_change as i32 } else { bin_width - 4 };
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
        // A name too long keeps its end, from a slash: ".../dir/file."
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
        out.extend_from_slice(
            format!(" {:>w$}{}", sum, if sum > 0 { " " } else { "" }, w = number_width.max(0) as usize).as_bytes(),
        );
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

/// "---", diffstat then patch of commit c against its first parent (the
/// empty tree for a root commit)
fn append_commit_diff(out: &mut Vec<u8>, repo: &git2::Repository, c: &git2::Commit) {
    let Ok(tree) = c.tree() else { return };
    let parent_tree = if c.parent_count() > 0 { c.parent(0).ok().and_then(|p| p.tree().ok()) } else { None };
    let mut opts = git2::DiffOptions::new();
    opts.indent_heuristic(true); // git's default since 2.14
    let Ok(mut diff) = repo.diff_tree_to_tree(parent_tree.as_ref(), Some(&tree), Some(&mut opts)) else { return };
    let _ = diff.find_similar(Some(git2::DiffFindOptions::new().renames(true)));
    if diff.deltas().len() > 0 {
        out.extend_from_slice(b"---\n");
        append_diffstat(out, &diff);
        out.push(b'\n');
        // git_lib_diff_patch(), but what is printed before an error is kept
        let _ = diff.print(git2::DiffFormat::Patch, |delta, _hunk, line| {
            let no_content = delta.old_file().size() == 0 && delta.new_file().size() == 0;
            git_lib_patch_text(out, line.origin() as u8, line.content(), no_content);
            true
        });
    }
}

/// The text of `git show --stat --patch` of the commit hash names in the
/// work tree at root, valid UTF-8; None if it cannot be read
pub fn git_show_commit(root: &[u8], hash: &[u8]) -> Option<Vec<u8>> {
    let hash = Some(glib::until_nul(hash)).filter(|h| !h.is_empty())?;
    let repo = git_lib_repo(root)?;
    // git2 takes the name as text: one not in UTF-8 is not found
    let hash = std::str::from_utf8(hash).ok()?;
    let commit = repo.revparse_single(hash).ok()?.peel_to_commit().ok()?;
    let mut out = Vec::new();
    append_commit_header(&mut out, &commit);
    append_commit_diff(&mut out, &repo, &commit);
    Some(glib::make_valid(&out))
}
