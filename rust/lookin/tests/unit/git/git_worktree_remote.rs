//! git_worktree_remote: the changes read from git's output.

use crate::support::utf8::AsUtf8;
use crate::support::{skip, tmp_dir, Suite};
use lookin::git::git_remote::{git_remote_guarded, FILES_SCRIPT, STATUS_SCRIPT};
use lookin::git::git_worktree::ChangeGroup;
use lookin::git::git_worktree::GitChange;
use lookin::git::git_worktree_remote::{
    git_remote_parse_changes, git_remote_patch_command, git_remote_patch_of, SCRIPT,
};

pub const SUITE: Suite = Suite {
    name: "git_worktree_remote",
    display: false,
    cases: &[("parse", parse), ("patch_of", patch_of), ("hostile", hostile)],
    ..Suite::BASE
};

// GitChangeGroup (git/git_worktree.rs)

fn len(a: &[GitChange]) -> u32 {
    a.len() as u32
}

fn item(a: &[GitChange], i: usize) -> &GitChange {
    &a[i]
}

fn text<T: AsUtf8 + ?Sized>(p: &T) -> Option<&str> {
    p.as_utf8()
}

fn old(c: &GitChange) -> Option<&str> {
    c.old_path.as_deref().and_then(|p| std::str::from_utf8(p).ok())
}

fn parse() {
    static OUT: &[u8] = b"MM src/a.c\0R  new.c\0old.c\0?? notes.txt\0UU c.c\0 D gone.c\0!! build/x\0\
\x01\0\
3\t1\tsrc/a.c\x000\t0\t\0old.c\0new.c\0\
\x01\0\
2\t2\tsrc/a.c\0-\t-\tc.c\x000\t5\tgone.c\0\
\x01\0\
notes.txt\x0012\n";
    let (c, more) = git_remote_parse_changes(OUT, 0);
    let c = &c[..];
    assert!(!more);
    assert_eq!(len(c), 6);
    let x = item(c, 0);
    assert_eq!(x.group, ChangeGroup::Staged);
    assert_eq!(text(&x.path), Some("new.c"));
    assert_eq!(old(x), Some("old.c"));
    assert_eq!(x.status, b'R');
    let x = item(c, 1);
    assert_eq!(text(&x.path), Some("src/a.c"));
    assert_eq!(x.group, ChangeGroup::Staged);
    assert_eq!(x.added, 3);
    assert_eq!(x.removed, 1);
    let x = item(c, 2);
    assert_eq!(text(&x.path), Some("c.c"));
    assert_eq!(x.status, b'!');
    assert_eq!(x.added, -1); // binary
    let x = item(c, 3);
    assert_eq!(text(&x.path), Some("gone.c"));
    assert_eq!(x.status, b'D');
    assert_eq!(x.removed, 5);
    let x = item(c, 4);
    assert_eq!(text(&x.path), Some("src/a.c"));
    assert_eq!(x.group, ChangeGroup::Unstaged);
    assert_eq!(x.added, 2);
    let x = item(c, 5);
    assert_eq!(x.group, ChangeGroup::Untracked);
    assert_eq!(text(&x.path), Some("notes.txt"));
    assert_eq!(x.added, 12);

    let (c, more) = git_remote_parse_changes(OUT, 2);
    assert_eq!(len(&c), 2);
    assert!(more);
}

fn patch(diff: &str, path: &str) -> String {
    String::from_utf8(git_remote_patch_of(diff.as_bytes(), path.as_bytes())).unwrap()
}

fn patch_of() {
    let diff = "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/old.c b/new.c\nsimilarity index 90%\n";
    assert_eq!(patch(diff, "x.c"), "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\n");
    assert!(patch(diff, "new.c").starts_with("diff --git a/old.c b/new.c\n"));
    assert_eq!(patch(diff, "none.c"), "");
}

/// The commands run by themselves start no program named by the repository
fn hostile() {
    if cfg!(windows) || gtk4::glib::find_program_in_path("git").is_none() {
        skip("no git or sh");
        return;
    }
    let dir = tmp_dir("hostile-XXXXXX");
    let sh = |command: &[u8]| {
        let command = std::str::from_utf8(command).unwrap();
        let out = std::process::Command::new("sh").args(["-c", command]).current_dir(&dir).output().unwrap();
        assert!(out.status.success(), "{command}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let ran = dir.join(".git/ran");
    sh(b"git init -q sub && git -C sub -c user.name=t -c user.email=t@t commit -q --allow-empty -m s \
&& echo a > sub/f && git -C sub add f && git -C sub -c user.name=t -c user.email=t@t commit -qm f \
&& echo '* filter=y' > sub/.gitattributes && git -C sub config filter.y.clean 'touch ../.git/ran; cat' \
&& git init -q . && echo a > a.txt && echo '*.txt diff=x filter=y z' > .gitattributes && git add . \
&& git -c user.name=t -c user.email=t@t commit -qm first && echo b >> a.txt && echo n > new.txt \
&& echo s > s.txt && git add s.txt \
&& git config core.fsmonitor 'touch .git/ran; false' && git config diff.external 'touch .git/ran; true' \
&& git config diff.x.textconv 'touch .git/ran; cat' \
&& printf '#!/bin/sh\ntouch .git/ran\n' > .git/hooks/post-index-change && chmod +x .git/hooks/post-index-change");
    // They do run when nothing prevents it
    sh(b"git status");
    assert!(ran.exists());
    std::fs::remove_file(&ran).unwrap();
    sh(b"git config filter.y.clean 'touch .git/ran; cat' && git config filter.y.process 'touch .git/ran' \
&& git config filter.y.required true && echo '[filter \"y\"] smudge = touch .git/ran' > .git/more \
&& git config include.path more");
    // As long as before: git reads the file to know
    std::fs::write(dir.join("a.txt"), "c\nb\n").unwrap();
    std::fs::write(dir.join("sub/f"), "b\n").unwrap();
    sh(b"git -c core.fsmonitor=false -c core.hooksPath=/dev/null status; true");
    assert!(ran.exists());
    std::fs::remove_file(&ran).unwrap();
    // An object that is missing would be fetched, by a program of its choice
    sh(b"git config core.repositoryformatversion 1 && git config extensions.partialClone origin \
&& git config remote.origin.promisor true && git config remote.origin.url ssh://none.invalid/x \
&& git config core.sshCommand 'touch .git/ran; false'");
    let sh_status = || sh(&git_remote_guarded(STATUS_SCRIPT));
    assert!(sh_status().contains(" M a.txt"));
    assert!(sh(&git_remote_guarded(FILES_SCRIPT)).contains("new.txt"));
    assert!(sh(&git_remote_guarded(SCRIPT)).contains("2\t1\ta.txt"));
    assert!(sh(&git_remote_patch_command(b"a.txt", ChangeGroup::Unstaged)).contains("+b"));
    assert!(sh(&git_remote_patch_command(b"s.txt", ChangeGroup::Staged)).contains("+s"));
    assert!(sh(&git_remote_patch_command(b"new.txt", ChangeGroup::Untracked)).contains("+n"));
    assert!(!ran.exists());
    // The blob that the staged diff needs is gone
    sh(b"echo t > a.txt && git add a.txt 2>/dev/null; rm -f .git/ran; o=$(git rev-parse HEAD:a.txt) \
&& rm -f .git/objects/$(echo $o | cut -c1-2)/$(echo $o | cut -c3-)");
    sh(&git_remote_guarded(SCRIPT));
    assert!(!ran.exists());
    // A filter that cannot be named to git: nothing is read
    sh(b"git config 'filter.a=b.clean' 'touch .git/ran; cat'");
    let refused = git_remote_guarded(STATUS_SCRIPT);
    let refused = std::str::from_utf8(&refused).unwrap();
    let out = std::process::Command::new("sh").args(["-c", refused]).current_dir(&dir).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(!ran.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
